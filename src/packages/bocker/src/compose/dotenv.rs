//! `.env` files, read as Docker Compose reads them.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};

use super::interpolate::substitute;

/// Reads `text`, looking up the variables its values use with `lookup` and
/// then among the lines before. The names of unset ones go to `unset`.
/// Errors give a line number and never a value, which may be a secret.
pub fn parse(
    text: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    unset: &mut Vec<String>,
) -> Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    while !rest.is_empty() {
        let line = text[..text.len() - rest.len()].matches('\n').count() + 1;
        rest = entry(rest, &mut values, lookup, unset)
            .with_context(|| format!("line {line}"))
            // One line of text reads better than a chain here.
            .map_err(|error| anyhow::anyhow!("{error:#}"))?
            .trim_start();
    }
    Ok(values)
}

/// Reads one entry or comment, and returns the text after it.
fn entry<'a>(
    text: &'a str,
    values: &mut BTreeMap<String, String>,
    lookup: &dyn Fn(&str) -> Option<String>,
    unset: &mut Vec<String>,
) -> Result<&'a str> {
    let end = text.find('\n').unwrap_or(text.len());
    if text.starts_with('#') {
        return Ok(&text[end..]);
    }
    let start = match text.strip_prefix("export") {
        Some(after) if after.is_empty() || after.starts_with(char::is_whitespace) => 6,
        _ => 0,
    };
    let separator = text[start..end].find(['=', ':']).map(|i| start + i);
    let key = text[start..separator.unwrap_or(end)].trim();
    ensure!(!key.is_empty(), "key cannot be empty");
    ensure!(
        !key.contains(char::is_whitespace),
        "key cannot contain a space"
    );
    if let Some(bad) = key
        .chars()
        .find(|c| !(c.is_alphanumeric() || "_.-[]".contains(*c)))
    {
        bail!(
            "unexpected character {:?} in variable name",
            bad.to_string()
        );
    }
    let Some(separator) = separator else {
        // A name alone passes on the value it already has, if any.
        if let Some(value) = lookup(key) {
            values.insert(key.to_owned(), value);
        }
        return Ok(&text[end..]);
    };
    let value = text[separator + 1..].trim_start_matches([' ', '\t']);
    let (value, rest) = match value.chars().next() {
        Some(quote @ ('\'' | '"')) => {
            let (body, rest) = quoted(&value[1..], quote).context("unterminated quoted value")?;
            if quote == '\'' {
                values.insert(key.to_owned(), body.replace("\\'", "'"));
                return Ok(rest);
            }
            (unescape(body), rest)
        }
        _ => {
            let end = value.find('\n').unwrap_or(value.len());
            let line = &value[..end];
            let line = line.split(" #").next().unwrap_or(line).trim_end();
            (line.to_owned(), &value[end..])
        }
    };
    let expanded = substitute(
        &value,
        &|name| lookup(name).or_else(|| values.get(name).cloned()),
        unset,
    )
    .map_err(|failure| anyhow::anyhow!("{failure}"))?;
    values.insert(key.to_owned(), expanded);
    Ok(rest)
}

/// Splits `text`, which follows an opening quote, at the closing one.
fn quoted(text: &str, quote: char) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if c == quote && !escaped {
            return Some((&text[..index], &text[index + 1..]));
        }
        escaped = c == '\\' && !escaped;
    }
    None
}

/// Replaces the escapes of a double-quoted value. An escaped dollar becomes
/// `$$`, which stays a dollar in the substitution that follows.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('$') => out.push_str("$$"),
            Some(c @ ('"' | '\\')) => out.push(c),
            other => {
                out.push('\\');
                out.extend(other);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<BTreeMap<String, String>> {
        let lookup = |name: &str| (name == "SHELL_VAR").then(|| "shell".to_owned());
        parse(text, &lookup, &mut Vec::new())
    }

    fn value(text: &str) -> String {
        read(text).unwrap().remove("K").unwrap()
    }

    #[test]
    fn reads_values_as_compose_does() {
        for (line, expected) in [
            ("K=plain", "plain"),
            ("  export  K = spaced out  ", "spaced out"),
            ("K: yaml", "yaml"),
            ("K=", ""),
            ("K=x:y=z", "x:y=z"),
            // Only a # after a space starts a comment.
            ("K=a#b # note", "a#b"),
            ("K=#b", "#b"),
            ("K=a\"b\"c", "a\"b\"c"),
            ("K={\"a\": 1}", "{\"a\": 1}"),
            ("K=C:\\new", "C:\\new"),
            ("K=windows\r", "windows"),
            ("\u{feff}K=bom", "bom"),
            // Single quotes keep everything but \'.
            ("K='$A ${B} \\n # it\\'s' # note", "$A ${B} \\n # it's"),
            // Double quotes have escapes and variables.
            (
                "K=\"a\\tb\\nc \\\"d\\\" \\\\ \\q # e\" # note",
                "a\tb\nc \"d\" \\ \\q # e",
            ),
            ("K=\"\\$A $$B\"", "$A $B"),
            ("K=\"two\nlines\"", "two\nlines"),
            ("K='two\nlines'", "two\nlines"),
            ("A=1\nK=${A}-${B:-2}-$SHELL_VAR", "1-2-shell"),
            ("SHELL_VAR=file\nK=$SHELL_VAR", "shell"),
            ("K=$$A", "$A"),
            ("K=1\nK=2", "2"),
        ] {
            assert_eq!(value(line), expected, "{line:?}");
        }
    }

    #[test]
    fn a_name_without_a_value_takes_the_outer_one() {
        let map = read("\n# note\nSHELL_VAR\nexport OTHER\na.b-c=1\nA='x'\nB=2").unwrap();
        assert_eq!(
            map,
            BTreeMap::from(
                [
                    ("SHELL_VAR", "shell"),
                    ("a.b-c", "1"),
                    ("A", "x"),
                    ("B", "2")
                ]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
            )
        );
    }

    #[test]
    fn errors_name_the_line_but_not_the_value() {
        for (text, message) in [
            ("A=1\nB C=secret", "line 2: key cannot contain a space"),
            ("A=\"1\n2\"\n=secret", "line 3: key cannot be empty"),
            ("export", "line 1: key cannot be empty"),
            (
                "A!B=secret",
                "line 1: unexpected character \"!\" in variable name",
            ),
            ("A='secret", "line 1: unterminated quoted value"),
            ("A=\"secret\\\"\n", "line 1: unterminated quoted value"),
            ("A=secret${B", "line 1: invalid interpolation format"),
            (
                "\nA=${B:?why}",
                "line 2: required variable B is missing a value: why",
            ),
        ] {
            let error = read(text).unwrap_err().to_string();
            assert_eq!(error, message, "{text:?}");
        }
    }
}
