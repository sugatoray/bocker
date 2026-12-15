//! Dockerfile variable substitution: `$NAME`, `${NAME}`, and `${NAME-word}`,
//! `${NAME:-word}`, `${NAME+word}`, `${NAME:+word}`, `${NAME?message}` and
//! `${NAME:?message}`, as Docker's builder expands them in `FROM`, `ARG`,
//! `ENV`, `LABEL`, `WORKDIR`, `USER`, `COPY`, `ADD`, `EXPOSE`, `VOLUME` and
//! `STOPSIGNAL`.
//!
//! Nothing expands inside single quotes, and `\$` stays a literal dollar.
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
}

/// Expands the variables in `text`, looking each name up with `lookup`.
pub fn expand(text: &str, lookup: &dyn Fn(&str) -> Option<String>, words: Words) -> Result<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let (mut single, mut double) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' if !single && i + 1 < chars.len() => {
                let next = chars[i + 1];
                if words == Words::Raw && next == '$' {
                    out.push('$');
                } else {
                    out.push(c);
                    out.push(next);
                }
                i += 2;
                continue;
            }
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

/// The value of the variable starting at `chars[start]` (a `$`) and the
/// index after it, or `None` when no name follows the `$`.
fn variable(
    chars: &[char],
    start: usize,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<(String, usize)>> {
    let mut i = start + 1;
    if chars.get(i).is_some_and(|c| is_name_start(*c)) {
        let begin = i;
        while chars.get(i).is_some_and(|c| is_name(*c)) {
            i += 1;
        }
        let name: String = chars[begin..i].iter().collect();
        return Ok(Some((lookup(&name).unwrap_or_default(), i)));
    }
    if chars.get(i) != Some(&'{') {
        return Ok(None);
    }
    i += 1;
    let begin = i;
    while chars.get(i).is_some_and(|c| is_name(*c)) {
        i += 1;
    }
    let name: String = chars[begin..i].iter().collect();
    if name.is_empty() || !name.starts_with(is_name_start) {
        bail!(
            "bad substitution in {}",
            chars[start..].iter().collect::<String>()
        );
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
    let mut depth = 1;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '{' if i > 0 && chars[i - 1] == '$' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        bail!("missing '}}' in ${{{name}");
    }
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

/// Escapes an inserted value for the parser that reads the text next.
fn escape(value: &str, words: Words, double: bool) -> String {
    let mut out = String::new();
    for c in value.chars() {
        let special = match (words, double) {
            (Words::Raw, _) => false,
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
        assert_eq!(raw("cost $5"), "cost $5");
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
