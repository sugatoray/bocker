//! Dockerfile variable substitution: `$NAME`, `${NAME}`, and `${NAME-word}`,
//! `${NAME:-word}`, `${NAME+word}`, `${NAME:+word}`, `${NAME?message}` and
//! `${NAME:?message}`, as Docker's builder expands them in `FROM`, `ARG`,
//! `ENV`, `LABEL`, `WORKDIR`, `USER`, `COPY`, `ADD`, `EXPOSE`, `VOLUME` and
//! `STOPSIGNAL`.
//!
//! Nothing expands inside single quotes, and `\$` stays a literal dollar.
//! After `# escape=` with a backtick, the backtick takes the place of `\`.
//! The instruction's own parser runs afterwards, so each inserted value is
//! escaped for it: as one shell word, inside a JSON string, or not at all.

use anyhow::{Result, bail};

/// How the text is parsed after substitution.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Words {
    /// Split into shell words (`ENV`, `LABEL`, `ARG`, `COPY`): a value stays
    /// one word, whatever it holds.
    Shell,
    /// A JSON array (`COPY ["a", "b"]`, `VOLUME ["/data"]`).
    Json,
    /// Used as it is (`FROM`, `WORKDIR`, `USER`, `EXPOSE`, `STOPSIGNAL`):
    /// `\$` becomes `$`.
    Raw,
    /// The lines of a heredoc: quotes are ordinary characters, and `\`
    /// before a character leaves that character.
    Heredoc,
}

/// Expands the variables in the arguments of an instruction whose
/// Dockerfile has the escape character `escape`.
pub fn expand_args(
    text: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    words: Words,
    escape: char,
) -> Result<String> {
    match words {
        Words::Shell | Words::Json if escape != '\\' => {
            expand(&with_backslashes(text, words, escape), lookup, words)
        }
        _ => expand_with(text, lookup, words, escape),
    }
}

/// Writes shell words or JSON with another escape character as if it was
/// `\`, which the parser that reads the text next takes. Each backslash
/// stands for itself.
fn with_backslashes(text: &str, words: Words, escape: char) -> String {
    let mut out = String::new();
    let mut quote = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        match c {
            // JSON has its own escapes, and keeps them.
            '\\' if words == Words::Json => {
                out.push(c);
                out.extend(chars.next());
            }
            '\\' if words == Words::Shell && quote != Some('\'') => out.push_str("\\\\"),
            _ if c == escape && quote != Some('\'') => match next {
                Some('$') if words == Words::Json => {
                    chars.next();
                    out.push_str("\\u0024");
                }
                Some(next)
                    if words == Words::Shell
                        && (quote.is_none() || ['"', '$', escape].contains(&next)) =>
                {
                    chars.next();
                    out.push('\\');
                    out.push(next);
                }
                _ => out.push(c),
            },
            _ => {
                match quote {
                    None if c == '"' || (c == '\'' && words != Words::Json) => quote = Some(c),
                    Some(open) if open == c => quote = None,
                    _ => {}
                }
                out.push(c);
            }
        }
    }
    out
}

/// Expands the variables in `text`, looking each name up with `lookup`.
pub fn expand(text: &str, lookup: &dyn Fn(&str) -> Option<String>, words: Words) -> Result<String> {
    expand_with(text, lookup, words, '\\')
}

fn expand_with(
    text: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    words: Words,
    escape_char: char,
) -> Result<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let (mut single, mut double) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            _ if c == escape_char && !single && i + 1 < chars.len() => {
                let next = chars[i + 1];
                if words == Words::Heredoc || (words == Words::Raw && next == '$') {
                    out.push(next);
                } else {
                    out.push(c);
                    out.push(next);
                }
                i += 2;
                continue;
            }
            '\'' | '"' if words == Words::Heredoc => {}
            '\'' if !double && words != Words::Json => single = !single,
            '"' if !single => double = !double,
            '$' if !single => {
                if let Some((value, end)) = variable(&chars, i, lookup)? {
                    out.push_str(&escape(&value, words, double));
                    i = end;
                    continue;
                }
            }
            _ => {}
        }
        out.push(c);
        i += 1;
    }
    Ok(out)
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The index after the name that starts at `start`. As in a shell, `$1` and
/// `$@` are parameters. A build has none, so they are empty, as in Docker.
fn name_end(chars: &[char], start: usize) -> usize {
    let same: fn(&char) -> bool = match chars.get(start) {
        Some(c) if is_name_start(*c) => |c| is_name(*c),
        Some(c) if c.is_ascii_digit() => char::is_ascii_digit,
        Some('@' | '*' | '#' | '?' | '-' | '$' | '!') => return start + 1,
        _ => return start,
    };
    start + chars[start..].iter().take_while(|c| same(c)).count()
}

/// The value of the variable starting at `chars[start]` (a `$`) and the
/// index after it, or `None` when no name follows the `$`.
fn variable(
    chars: &[char],
    start: usize,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<(String, usize)>> {
    let mut i = start + 1;
    let end = name_end(chars, i);
    if end > i {
        let name: String = chars[i..end].iter().collect();
        return Ok(Some((lookup(&name).unwrap_or_default(), end)));
    }
    if chars.get(i) != Some(&'{') {
        return Ok(None);
    }
    i += 1;
    let begin = i;
    i = name_end(chars, begin);
    let name: String = chars[begin..i].iter().collect();
    if name.is_empty() {
        bail!(
            "bad substitution in {}",
            chars[start..].iter().collect::<String>()
        );
    }
    // Pattern removal and replacement: ${NAME#pattern}, ${NAME##pattern},
    // ${NAME%pattern}, ${NAME%%pattern}, ${NAME/pattern/text} and
    // ${NAME//pattern/text}, with shell glob patterns.
    if let Some(op @ ('#' | '%' | '/')) = chars.get(i).copied() {
        let double = chars.get(i + 1) == Some(&op);
        let word_start = i + if double { 2 } else { 1 };
        let end = word_end(chars, word_start, &name)?;
        let word: Vec<char> = chars[word_start..end].to_vec();
        let value: Vec<char> = lookup(&name).unwrap_or_default().chars().collect();
        let result = match op {
            '/' => {
                // The pattern ends at the first unescaped slash.
                let mut split = word.len();
                let mut k = 0;
                while k < word.len() {
                    match word[k] {
                        '\\' => k += 1,
                        '/' => {
                            split = k;
                            break;
                        }
                        _ => {}
                    }
                    k += 1;
                }
                let pattern = pattern_of(&word[..split], lookup)?;
                let replacement = if split < word.len() {
                    expand(
                        &word[split + 1..].iter().collect::<String>(),
                        lookup,
                        Words::Raw,
                    )?
                } else {
                    String::new()
                };
                replace(&value, &pattern, &replacement, double)
            }
            _ => {
                let pattern = pattern_of(&word, lookup)?;
                trim(&value, &pattern, op == '#', double)
            }
        };
        return Ok(Some((result, end + 1)));
    }
    // The operator, then a word up to the matching brace.
    let colon = chars.get(i) == Some(&':');
    if colon {
        i += 1;
    }
    let operator = match chars.get(i) {
        Some('}') if !colon => {
            return Ok(Some((lookup(&name).unwrap_or_default(), i + 1)));
        }
        Some(op @ ('-' | '+' | '?')) => *op,
        _ => bail!("bad substitution in ${{{name}"),
    };
    i += 1;
    let word_start = i;
    i = word_end(chars, word_start, &name)?;
    let word: String = chars[word_start..i].iter().collect();
    let value = lookup(&name);
    let set = if colon {
        value.as_deref().is_some_and(|v| !v.is_empty())
    } else {
        value.is_some()
    };
    let result = match operator {
        '-' if set => value.unwrap_or_default(),
        '-' => expand(&word, lookup, Words::Raw)?,
        '+' if set => expand(&word, lookup, Words::Raw)?,
        '+' => String::new(),
        _ if set => value.unwrap_or_default(),
        _ => {
            let message = expand(&word, lookup, Words::Raw)?;
            if message.is_empty() {
                bail!("{name}: is not allowed to be unset");
            }
            bail!("{name}: {message}");
        }
    };
    Ok(Some((result, i + 1)))
}

/// The index of the `}` that closes a word starting at `start`.
fn word_end(chars: &[char], start: usize, name: &str) -> Result<usize> {
    let mut i = start;
    let mut depth = 1;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '{' if i > 0 && chars[i - 1] == '$' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    bail!("missing '}}' in ${{{name}")
}

/// A pattern word with its variables expanded, as glob characters.
fn pattern_of(word: &[char], lookup: &dyn Fn(&str) -> Option<String>) -> Result<Vec<char>> {
    Ok(
        expand(&word.iter().collect::<String>(), lookup, Words::Raw)?
            .chars()
            .collect(),
    )
}

/// Whether `text` matches the whole shell glob `pattern`: `*`, `?`,
/// `[...]` (with `!` or `^` to negate, and ranges), and `\` escapes.
fn glob(pattern: &[char], text: &[char]) -> bool {
    let Some((&first, rest)) = pattern.split_first() else {
        return text.is_empty();
    };
    match first {
        '*' => (0..=text.len()).any(|skip| glob(rest, &text[skip..])),
        '?' => !text.is_empty() && glob(rest, &text[1..]),
        '[' => match class(rest) {
            Some((matches, after)) => {
                text.first().is_some_and(|c| matches(*c)) && glob(after, &text[1..])
            }
            None => text.first() == Some(&'[') && glob(rest, &text[1..]),
        },
        '\\' if !rest.is_empty() => text.first() == Some(&rest[0]) && glob(&rest[1..], &text[1..]),
        literal => text.first() == Some(&literal) && glob(rest, &text[1..]),
    }
}

/// A bracket expression after its `[`: a matcher and the pattern after the
/// closing `]`, or `None` when there is no closing `]`.
#[allow(clippy::type_complexity)]
fn class(pattern: &[char]) -> Option<(Box<dyn Fn(char) -> bool + '_>, &[char])> {
    let negate = matches!(pattern.first(), Some('!' | '^'));
    let body_start = usize::from(negate);
    // A `]` first in the class is a literal.
    let close = pattern
        .iter()
        .enumerate()
        .skip(body_start + 1)
        .find(|(_, c)| **c == ']')
        .map(|(index, _)| index)?;
    let body = &pattern[body_start..close];
    let matcher = move |c: char| {
        let mut found = false;
        let mut k = 0;
        while k < body.len() {
            if k + 2 < body.len() && body[k + 1] == '-' {
                found |= body[k] <= c && c <= body[k + 2];
                k += 3;
            } else {
                found |= body[k] == c;
                k += 1;
            }
        }
        found != negate
    };
    Some((Box::new(matcher), &pattern[close + 1..]))
}

/// Removes the shortest (or `longest`) prefix (`front`) or suffix matching
/// `pattern`.
fn trim(value: &[char], pattern: &[char], front: bool, longest: bool) -> String {
    let lengths: Vec<usize> = if longest {
        (0..=value.len()).rev().collect()
    } else {
        (0..=value.len()).collect()
    };
    for length in lengths {
        let (part, kept) = if front {
            (&value[..length], &value[length..])
        } else {
            (
                &value[value.len() - length..],
                &value[..value.len() - length],
            )
        };
        if glob(pattern, part) {
            return kept.iter().collect();
        }
    }
    value.iter().collect()
}

/// Replaces the first (or every, with `all`) longest match of `pattern`.
fn replace(value: &[char], pattern: &[char], replacement: &str, all: bool) -> String {
    let mut out = String::new();
    let mut i = 0;
    let mut replaced = false;
    while i < value.len() {
        if !(replaced && !all)
            && let Some(length) = (1..=value.len() - i)
                .rev()
                .find(|length| glob(pattern, &value[i..i + length]))
        {
            out.push_str(replacement);
            i += length;
            replaced = true;
            continue;
        }
        out.push(value[i]);
        i += 1;
    }
    out
}

/// Escapes an inserted value for the parser that reads the text next.
fn escape(value: &str, words: Words, double: bool) -> String {
    let mut out = String::new();
    for c in value.chars() {
        let special = match (words, double) {
            (Words::Raw | Words::Heredoc, _) => false,
            (Words::Json, _) => matches!(c, '"' | '\\'),
            (Words::Shell, true) => matches!(c, '"' | '\\' | '$' | '`'),
            (Words::Shell, false) => {
                !(c.is_ascii_alphanumeric() || "-_./:=@,+%^".contains(c)) || c == '\n'
            }
        };
        if words == Words::Json && c.is_control() {
            out.push_str(&format!("\\u{:04x}", c as u32));
            continue;
        }
        if special {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(name: &str) -> Option<String> {
        match name {
            "A" => Some("one".into()),
            "SPACED" => Some("two words".into()),
            "EMPTY" => Some(String::new()),
            "QUOTE" => Some("say \"hi\"".into()),
            _ => None,
        }
    }

    fn raw(text: &str) -> String {
        expand(text, &vars, Words::Raw).unwrap()
    }

    #[test]
    fn expands_names_and_braces() {
        assert_eq!(raw("$A/${A}x"), "one/onex");
        assert_eq!(raw("$MISSING-$"), "-$");
        assert_eq!(raw("cost $5 $12x $$ $@ ${1}|$/|$"), "cost  x   |$/|$");
        assert_eq!(raw(r"\$A"), "$A");
        assert_eq!(raw("'$A' \"$A\""), "'$A' \"one\"");
    }

    #[test]
    fn applies_dockers_operators() {
        assert_eq!(
            raw("${MISSING:-d} ${EMPTY:-d} ${EMPTY-d} ${A:-d}"),
            "d d  one"
        );
        assert_eq!(raw("${MISSING:+s} ${EMPTY:+s} ${EMPTY+s} ${A:+s}"), "  s s");
        assert_eq!(raw("${MISSING:-${A}}"), "one");
        assert_eq!(raw("${A?x} ${EMPTY?x}"), "one ");
        let error = expand("${EMPTY:?needed}", &vars, Words::Raw).unwrap_err();
        assert_eq!(error.to_string(), "EMPTY: needed");
        assert!(expand("${A", &vars, Words::Raw).is_err());
        assert!(expand("${A:x}", &vars, Words::Raw).is_err());
    }

    #[test]
    fn removes_and_replaces_glob_patterns() {
        let lookup = |name: &str| match name {
            "FILE" => Some("archive.tar.gz".to_owned()),
            "PATHV" => Some("/usr/local/bin".to_owned()),
            "EXT" => Some("gz".to_owned()),
            _ => None,
        };
        let raw = |text| expand(text, &lookup, Words::Raw).unwrap();
        assert_eq!(raw("${FILE#*.}"), "tar.gz");
        assert_eq!(raw("${FILE##*.}"), "gz");
        assert_eq!(raw("${FILE%.*}"), "archive.tar");
        assert_eq!(raw("${FILE%%.*}"), "archive");
        assert_eq!(raw("${FILE%.$EXT}"), "archive.tar");
        assert_eq!(raw("${PATHV/local/opt}"), "/usr/opt/bin");
        assert_eq!(raw("${PATHV//\\//:}"), ":usr:local:bin");
        assert_eq!(raw("${PATHV//[lb]?/X}"), "/usr/XcaXXn");
        assert_eq!(raw("${PATHV/u*/}"), "/");
        assert_eq!(raw("${FILE#nomatch}"), "archive.tar.gz");
        assert_eq!(raw("${MISSING#*}x"), "x");
        assert_eq!(raw("${FILE%[!z]z}"), "archive.tar.");
    }

    #[test]
    fn another_escape_character_takes_the_place_of_the_backslash() {
        let expand = |text, words| expand_args(text, &vars, words, '`').unwrap();
        assert_eq!(
            expand(r"C:\$A\`$A", Words::Raw),
            r"C:\one\$A".replace("\\\\", "\\")
        );
        let shell = |text| shell_words::split(&expand(text, Words::Shell)).unwrap();
        assert_eq!(
            shell(r#"C:\$A "D:\$A`"`x" 'E:\$A`$A' a` b"#),
            [r"C:\one", "D:\\one\"`x", r"E:\$A`$A", "a b"]
        );
        let json: Vec<String> =
            serde_json::from_str(&expand(r#"["C:\\$A", "`$A"]"#, Words::Json)).unwrap();
        assert_eq!(json, [r"C:\one", "$A"]);
    }

    #[test]
    fn a_heredoc_keeps_its_quotes() {
        let text = "'$A' \"${MISSING:-\"d e\"}\" \\n \\$A \\\\ it's\\\n$A$ ";
        assert_eq!(
            expand(text, &vars, Words::Heredoc).unwrap(),
            "'one' \"\"d e\"\" n $A \\ it's\none$ "
        );
    }

    #[test]
    fn keeps_each_value_one_word_for_the_next_parser() {
        let shell = |text| expand(text, &vars, Words::Shell).unwrap();
        assert_eq!(
            shell_words::split(&shell("k=$SPACED q=\"$QUOTE\" e=\\$A")).unwrap(),
            ["k=two words", "q=say \"hi\"", "e=$A"]
        );
        let json = expand(r#"["$QUOTE", "${SPACED}/x"]"#, &vars, Words::Json).unwrap();
        let parsed: Vec<String> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, ["say \"hi\"", "two words/x"]);
    }
}
