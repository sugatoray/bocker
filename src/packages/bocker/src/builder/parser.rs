//! The Dockerfile syntax: parser directives, comments, continued lines and
//! heredocs, read as BuildKit reads them.

use std::ops::Range;

use anyhow::{Context, Result, bail, ensure};

/// The instructions a Dockerfile can hold.
const KNOWN: [&str; 18] = [
    "ADD",
    "ARG",
    "CMD",
    "COPY",
    "ENTRYPOINT",
    "ENV",
    "EXPOSE",
    "FROM",
    "HEALTHCHECK",
    "LABEL",
    "MAINTAINER",
    "ONBUILD",
    "RUN",
    "SHELL",
    "STOPSIGNAL",
    "USER",
    "VOLUME",
    "WORKDIR",
];

/// A Dockerfile, or the text of a `--change` or an `ONBUILD` trigger.
#[derive(Debug)]
pub struct Dockerfile {
    /// The escape character: `\`, or the one of `# escape=`.
    pub escape: char,
    pub instructions: Vec<Instruction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instruction {
    /// The line it starts on.
    pub line: usize,
    /// In upper case.
    pub name: String,
    /// What follows the name, in one line, without the heredocs' content.
    pub args: String,
    pub heredocs: Vec<Heredoc>,
}

/// A `<<NAME` word and the lines up to `NAME`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heredoc {
    pub name: String,
    /// Whether `COPY` and `ADD` replace variables in it: not when a part of
    /// the name is quoted.
    pub expand: bool,
    /// `<<-`: without the tabs that lines start with.
    chomp: bool,
    /// The lines as they are in the Dockerfile.
    text: String,
    /// Where the word is in the instruction's arguments.
    word: Range<usize>,
}

impl Heredoc {
    pub fn content(&self) -> String {
        if !self.chomp {
            return self.text.clone();
        }
        self.text
            .split_inclusive('\n')
            .map(|line| line.trim_start_matches('\t'))
            .collect()
    }
}

impl Instruction {
    /// The instruction's arguments and, on the next lines, its heredocs.
    pub fn text(&self) -> String {
        self.with_heredocs(&self.args)
    }

    /// `command` and, on the next lines, the instruction's heredocs.
    pub fn with_heredocs(&self, command: &str) -> String {
        let mut text = command.to_owned();
        for heredoc in &self.heredocs {
            text.push('\n');
            text.push_str(&heredoc.text);
            text.push_str(&heredoc.name);
        }
        text
    }

    /// The arguments without the `<<NAME` words.
    pub fn without_heredocs(&self) -> String {
        let mut args = self.args.clone();
        for heredoc in self.heredocs.iter().rev() {
            args.replace_range(heredoc.word.clone(), "");
        }
        args
    }

    /// The script of a `RUN` that is nothing but a heredoc. `command` is
    /// what follows the options of `RUN`.
    pub fn script(&self, command: &str) -> Option<&Heredoc> {
        match self.heredocs.as_slice() {
            [heredoc] if self.args.get(heredoc.word.clone()) == Some(command) => Some(heredoc),
            _ => None,
        }
    }

    /// The instruction in one line, for the progress of a build. As in
    /// Docker, it has the start of a `RUN` heredoc.
    pub fn summary(&self) -> String {
        let mut line = format!("{} {}", self.name, self.args);
        if self.name == "RUN"
            && let [heredoc] = self.heredocs.as_slice()
            && self.args.get(heredoc.word.clone()) == self.args.split_whitespace().last()
        {
            let content = heredoc.content();
            let mut lines = content.trim().lines();
            let first = lines.next().unwrap_or_default();
            let more = if lines.next().is_some() { "..." } else { "" };
            line.push_str(&format!(" ({first}{more})"));
        }
        line.trim_end().to_owned()
    }
}

pub fn parse(source: &str) -> Result<Dockerfile> {
    // Windows editors can start a UTF-8 file with a byte order mark.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let escape = escape(source)?;
    let mut instructions = Vec::new();
    let mut lines = source.split_inclusive('\n').zip(1..);
    while let Some((line, start)) = lines.next() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (part, mut open) = continued(line, escape);
        let mut text = part.to_owned();
        while open {
            // As in Docker, the last line can end with the escape character.
            let Some((line, _)) = lines.next() else {
                break;
            };
            let line = line.trim_end_matches(['\n', '\r']);
            // Comments and empty lines can be between the parts.
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let (part, more) = continued(line, escape);
            text.push_str(part);
            open = more;
        }
        let text = text.trim();
        let (name, args) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let given = name;
        let name = name.to_ascii_uppercase();
        ensure!(
            KNOWN.contains(&name.as_str()),
            "line {start}: unknown instruction: {given}"
        );
        let args = args.trim();
        ensure!(
            !args.is_empty() || name == "CMD" || name == "ENTRYPOINT",
            "line {start}: {name} requires at least one argument"
        );
        let mut heredocs =
            heredocs(&name, args).with_context(|| format!("line {start}: {name}"))?;
        for heredoc in &mut heredocs {
            loop {
                let Some((line, _)) = lines.next() else {
                    bail!("line {start}: unterminated heredoc");
                };
                let mut end = line.strip_suffix('\n').unwrap_or(line);
                end = end.strip_suffix('\r').unwrap_or(end);
                if heredoc.chomp {
                    end = end.trim_start_matches('\t');
                }
                if end == heredoc.name {
                    break;
                }
                heredoc.text.push_str(line);
            }
        }
        ensure!(
            !matches!(name.as_str(), "COPY" | "ADD")
                || heredocs
                    .last()
                    .is_none_or(|last| last.word.end < args.len()),
            "line {start}: {name} cannot accept a heredoc as a destination"
        );
        instructions.push(Instruction {
            line: start,
            name,
            args: args.to_owned(),
            heredocs,
        });
    }
    Ok(Dockerfile {
        escape,
        instructions,
    })
}

/// The character of `# escape=`. Parser directives are `# NAME=VALUE` lines
/// before anything else, also before other comments. `syntax` names a
/// BuildKit frontend and `check` configures Docker's linter: both are
/// comments here.
fn escape(source: &str) -> Result<char> {
    let mut seen = Vec::new();
    let mut escape = '\\';
    for line in source.lines() {
        let Some((name, value)) = line
            .trim()
            .strip_prefix('#')
            .and_then(|directive| directive.split_once('='))
        else {
            break;
        };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        if value.is_empty() || !["syntax", "escape", "check"].contains(&name.as_str()) {
            break;
        }
        ensure!(
            !seen.contains(&name),
            "only one {name} parser directive can be used"
        );
        if name == "escape" {
            escape = match value {
                "\\" => '\\',
                "`" => '`',
                _ => bail!("invalid escape token '{value}' does not match ` or \\"),
            };
        }
        seen.push(name);
    }
    Ok(escape)
}

/// A line without the escape character that continues it, and whether it has
/// one. Two escape characters do not continue a line.
fn continued(line: &str, escape: char) -> (&str, bool) {
    match line.trim_end_matches([' ', '\t']).strip_suffix(escape) {
        Some(part) if !part.ends_with(escape) => (part, true),
        _ => (line, false),
    }
}

/// The heredocs that an instruction's arguments announce, without content.
fn heredocs(name: &str, args: &str) -> Result<Vec<Heredoc>> {
    let of = if name == "ONBUILD" {
        args.split_whitespace().next().unwrap_or_default()
    } else {
        name
    };
    if !["ADD", "COPY", "RUN"]
        .iter()
        .any(|name| of.eq_ignore_ascii_case(name))
    {
        return Ok(Vec::new());
    }
    Ok(words(args)
        .into_iter()
        .filter_map(|word| heredoc(&args[word.clone()], word))
        .collect())
}

/// The shell words of `text`, with their quotes. A quote that is not closed
/// ends them.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut start = None;
    let mut quote = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if c.is_whitespace() && quote.is_none() {
            if let Some(start) = start.take() {
                words.push(start..at);
            }
            continue;
        }
        start.get_or_insert(at);
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            (None | Some('"'), '\\') => {
                chars.next();
            }
            _ => {}
        }
    }
    if let (Some(start), None) = (start, quote) {
        words.push(start..text.len());
    }
    words
}

/// `<<NAME`, `<<-NAME` or `<<"NAME"`, after an optional file descriptor.
fn heredoc(text: &str, word: Range<usize>) -> Option<Heredoc> {
    let rest = text
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .strip_prefix("<<")?;
    let (chomp, rest) = match rest.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    if rest.is_empty() || rest.contains('<') {
        return None;
    }
    let [name] = <[String; 1]>::try_from(shell_words::split(rest).ok()?).ok()?;
    Some(Heredoc {
        expand: name == rest,
        name,
        chomp,
        text: String::new(),
        word,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(args: &str) -> Vec<String> {
        heredocs("RUN", args)
            .unwrap()
            .into_iter()
            .map(|heredoc| heredoc.name)
            .collect()
    }

    #[test]
    fn finds_heredocs_only_in_words_of_their_own() {
        assert_eq!(
            names("cat <<A 3<<-B <<'C D' > /x <<\"E\"; echo"),
            ["A", "B", "C D", "E;"]
        );
        for none in [
            "echo $((1<<2))",
            "echo $((1 << 2))",
            "cat <<< text",
            "echo '<<EOF'",
            "echo \"a <<EOF b\"",
            "echo \\<<EOF",
        ] {
            assert_eq!(names(none), [""; 0], "{none}");
        }
    }

    #[test]
    fn an_instruction_keeps_its_text() {
        let source = "FROM a\nONBUILD COPY <<-A b <<'B' /x/\n\tone\n\tA\ntwo\nB\n";
        let parsed = parse(source).unwrap().instructions;
        let copy = &parsed[1];
        assert_eq!(copy.line, 2);
        assert_eq!(copy.without_heredocs(), "COPY  b  /x/");
        assert_eq!(copy.heredocs[0].content(), "one\n");
        assert!(copy.heredocs[0].expand && !copy.heredocs[1].expand);
        // A trigger is stored as text, and read again by the child's build.
        let text = copy.text();
        assert_eq!(text, "COPY <<-A b <<'B' /x/\n\tone\nA\ntwo\nB");
        let trigger = &parse(&text).unwrap().instructions[0];
        assert_eq!(trigger.text(), text["COPY ".len()..]);
    }

    #[test]
    fn a_summary_has_the_start_of_a_script() {
        let summary = |source: &str| parse(source).unwrap().instructions[0].summary();
        assert_eq!(
            summary("RUN <<EOF\necho a\necho b\nEOF"),
            "RUN <<EOF (echo a...)"
        );
        assert_eq!(summary("RUN <<EOF\necho a\nEOF"), "RUN <<EOF (echo a)");
        assert_eq!(summary("COPY <<EOF /x\na\nEOF"), "COPY <<EOF /x");
        assert_eq!(summary("CMD"), "CMD");
    }
}
