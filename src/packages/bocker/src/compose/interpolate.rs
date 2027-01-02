//! Compose variable interpolation: `$NAME`, `${NAME}`, `${NAME:-default}`,
//! `${NAME-default}`, `${NAME:?error}`, `${NAME?error}`, `${NAME:+other}` and
//! `${NAME+other}` in the string values of a parsed Compose file, and `$$`
//! for a literal dollar. Working on the parsed tree means that a value can't
//! add YAML of its own.

use std::collections::BTreeMap;

use anyhow::{Result, anyhow};
use serde_yaml_ng::Value;

use super::variables::Variables;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// A `${` that isn't a valid substitution.
    Invalid,
    /// A `${NAME?message}` whose variable isn't set.
    Missing { name: String, message: String },
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid interpolation format"),
            Self::Missing { name, message } => {
                write!(f, "required variable {name} is missing a value")?;
                if !message.is_empty() {
                    write!(f, ": {message}")?;
                }
                Ok(())
            }
        }
    }
}

/// Expands the variables in `text`. The names of variables without a value
/// or a default go to `unset`.
pub fn substitute(
    text: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    unset: &mut Vec<String>,
) -> Result<String, Failure> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(dollar) = rest.find('$') {
        out.push_str(&rest[..dollar]);
        rest = &rest[dollar + 1..];
        if let Some(after) = rest.strip_prefix('$') {
            out.push('$');
            rest = after;
        } else if let Some(inner) = rest.strip_prefix('{') {
            let end = closing_brace(inner).ok_or(Failure::Invalid)?;
            out.push_str(&braced(&inner[..end], lookup, unset)?);
            rest = &inner[end + 1..];
        } else {
            let name = &rest[..name_length(rest)];
            if name.is_empty() {
                out.push('$');
            } else {
                out.push_str(&value(name, lookup, unset));
                rest = &rest[name.len()..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

fn name_length(text: &str) -> usize {
    if text.starts_with(|c: char| c.is_ascii_digit()) {
        return 0;
    }
    text.bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        .count()
}

/// The index of the brace that ends a `${`: the one that balances the braces
/// between, or the first if none does.
fn closing_brace(text: &str) -> Option<usize> {
    let mut depth = 1;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(index);
        }
    }
    text.find('}')
}

fn value(name: &str, lookup: &dyn Fn(&str) -> Option<String>, unset: &mut Vec<String>) -> String {
    lookup(name).unwrap_or_else(|| {
        unset.push(name.to_owned());
        String::new()
    })
}

/// The value of `${text}`.
fn braced(
    text: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    unset: &mut Vec<String>,
) -> Result<String, Failure> {
    let (name, rest) = text.split_at(name_length(text));
    if name.is_empty() {
        return Err(Failure::Invalid);
    }
    if rest.is_empty() {
        return Ok(value(name, lookup, unset));
    }
    // With a colon, an empty value counts as unset.
    let (colon, rest) = match rest.strip_prefix(':') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let current = lookup(name).filter(|value| !colon || !value.is_empty());
    let mut chars = rest.chars();
    let operator = chars.next();
    let word = chars.as_str();
    match (operator, current) {
        (Some('-' | '?'), Some(value)) => Ok(value),
        (Some('-'), None) | (Some('+'), Some(_)) => substitute(word, lookup, unset),
        (Some('+'), None) => Ok(String::new()),
        (Some('?'), None) => Err(Failure::Missing {
            name: name.to_owned(),
            message: substitute(word, lookup, unset)?,
        }),
        _ => Err(Failure::Invalid),
    }
}

/// Expands the variables in every string value under `value`. Keys stay as
/// they are. Values become text, so fields that aren't text are converted
/// here by their place in the file; everything else stays text, such as an
/// environment value of `010` or `true`.
pub fn tree(value: &mut Value, path: &mut Vec<String>, variables: &Variables) -> Result<()> {
    match value {
        Value::String(text) => {
            let expanded = variables.expand(text).map_err(|failure| match failure {
                Failure::Invalid => anyhow!(
                    "invalid interpolation format for {}.\nYou may need to escape any $ with another $.\n{text}",
                    path.join(".")
                ),
                missing => {
                    anyhow!("error while interpolating {}: {missing}", path.join("."))
                }
            })?;
            *value = cast(expanded, path).map_err(|message| {
                anyhow!(
                    "error while interpolating {}: failed to cast to expected type: {message}",
                    path.join(".")
                )
            })?;
        }
        Value::Sequence(items) => {
            path.push("[]".into());
            for item in items {
                tree(item, path, variables)?;
            }
            path.pop();
        }
        Value::Mapping(entries) => {
            for (key, item) in entries.iter_mut() {
                path.push(key_text(key));
                tree(item, path, variables)?;
                path.pop();
            }
        }
        Value::Tagged(tagged) => tree(&mut tagged.value, path, variables)?,
        _ => {}
    }
    Ok(())
}

/// A mapping's key, as messages show it.
pub fn key_text(key: &Value) -> String {
    match key {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        _ => "?".into(),
    }
}

/// `text` as the type of the Compose field at `path`.
fn cast(text: String, path: &[String]) -> Result<Value, String> {
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    match path[..] {
        [
            "services",
            _,
            "pids_limit" | "cpu_shares" | "cpu_period" | "cpu_quota" | "oom_score_adj" | "scale",
        ]
        | ["services", _, "healthcheck", "retries"]
        | ["services", _, "ulimits", _]
        | ["services", _, "ulimits", _, "soft" | "hard"]
        | ["services", _, "build", "ulimits", _]
        | ["services", _, "build", "ulimits", _, "soft" | "hard"]
        | ["services", _, "networks", _, "priority" | "gw_priority"]
        | ["services", _, "deploy", "replicas"]
        | ["services", _, "deploy", "restart_policy", "max_attempts"]
        | ["services", _, "deploy", "resources", "limits", "pids"] => text
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_| format!("invalid integer: {text}")),
        [
            "services",
            _,
            "read_only" | "privileged" | "init" | "tty" | "stdin_open",
        ]
        | ["services", _, "build", "no_cache" | "pull" | "privileged"]
        | ["services", _, "volumes", "[]", "read_only"]
        | ["services", _, "volumes", "[]", "bind", "create_host_path"]
        | ["services", _, "volumes", "[]", "volume", "nocopy"]
        | [
            "networks" | "volumes" | "secrets" | "configs",
            _,
            "external",
        ]
        | ["services", _, "healthcheck", "disable"]
        | ["services", _, "develop", "watch", "[]", "initial_sync"]
        | [
            "services",
            _,
            "develop",
            "watch",
            "[]",
            "exec",
            "privileged",
        ]
        | ["services", _, "depends_on", _, "required" | "restart"]
        | ["services", _, "env_file", "[]", "required"]
        | [
            "networks",
            _,
            "internal" | "attachable" | "enable_ipv4" | "enable_ipv6",
        ] => match text.to_ascii_lowercase().as_str() {
            "true" | "y" | "yes" | "on" => Ok(Value::Bool(true)),
            "false" | "n" | "no" | "off" => Ok(Value::Bool(false)),
            _ => Err(format!("invalid boolean: {text}")),
        },
        _ => Ok(Value::String(text)),
    }
}

/// A variable that a file uses.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Variable {
    pub name: String,
    #[serde(rename = "DefaultValue")]
    pub default: String,
    #[serde(rename = "PresenceValue")]
    pub alternate: String,
    pub required: bool,
}

/// Finds the variables in every string value under `value`.
pub fn variables(value: &Value, found: &mut BTreeMap<String, Variable>) {
    match value {
        Value::String(text) => variables_of(text, found),
        Value::Sequence(items) => items.iter().for_each(|item| variables(item, found)),
        Value::Mapping(entries) => entries.values().for_each(|item| variables(item, found)),
        Value::Tagged(tagged) => variables(&tagged.value, found),
        _ => {}
    }
}

fn variables_of(text: &str, found: &mut BTreeMap<String, Variable>) {
    let mut rest = text;
    while let Some(dollar) = rest.find('$') {
        rest = &rest[dollar + 1..];
        if let Some(after) = rest.strip_prefix('$') {
            rest = after;
            continue;
        }
        let inner = rest.strip_prefix('{').and_then(|inner| {
            let end = closing_brace(inner)?;
            Some((&inner[..end], &inner[end + 1..]))
        });
        let (used, after) = inner.unwrap_or_else(|| rest.split_at(name_length(rest)));
        rest = after;
        let (name, operation) = used.split_at(name_length(used));
        if name.is_empty() {
            continue;
        }
        let variable = found.entry(name.to_owned()).or_default();
        name.clone_into(&mut variable.name);
        let operation = operation.strip_prefix(':').unwrap_or(operation);
        if let Some(word) = operation.strip_prefix('-') {
            word.clone_into(&mut variable.default);
            variables_of(word, found);
        } else if let Some(word) = operation.strip_prefix('+') {
            word.clone_into(&mut variable.alternate);
            variables_of(word, found);
        } else if operation.starts_with('?') {
            variable.required = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(name: &str) -> Option<String> {
        match name {
            "A" => Some("one".into()),
            "_b2" => Some("$A two".into()),
            "EMPTY" => Some(String::new()),
            _ => None,
        }
    }

    fn expand(text: &str) -> Result<String, Failure> {
        substitute(text, &lookup, &mut Vec::new())
    }

    #[test]
    fn expands_every_form() {
        for (text, expected) in [
            ("plain", "plain"),
            ("$A-${A}.$_b2", "one-one.$A two"),
            ("$Ab|${EMPTY}|", "||"),
            ("${A:-d} ${EMPTY:-d} ${NONE:-d}", "one d d"),
            ("${A-d} ${EMPTY-d} ${NONE-d}", "one  d"),
            ("${A:+r} ${EMPTY:+r} ${NONE:+r}", "r  "),
            ("${A+r} ${EMPTY+r} ${NONE+r}", "r r "),
            ("${A:?e} ${EMPTY?e}", "one "),
            ("${NONE:-${EMPTY:-${A}}}", "one"),
            ("${NONE:-a:-b?c+d}", "a:-b?c+d"),
            // Braces that match stay in the default; a stray one ends it.
            ("${NONE:-{\"a\":{}}}", "{\"a\":{}}"),
            ("${NONE:-{a}", "{a"),
            ("${NONE:-a}b}", "ab}"),
            ("${NONE-}", ""),
            ("${NONE:-é}ü", "éü"),
            // Dollar signs that start no variable are kept.
            ("$$A $${A} $$$$ $$$A", "$A ${A} $$ $one"),
            ("cost: $5, 10$ $-", "cost: $5, 10$ $-"),
            ("${NONE:-$$A}", "$A"),
        ] {
            assert_eq!(expand(text).as_deref(), Ok(expected), "{text}");
        }
    }

    #[test]
    fn refuses_malformed_and_missing_variables() {
        for text in [
            "${",
            "${}",
            "${A",
            "a ${1A}",
            "${A!x}",
            "${A:}",
            "${A:x}",
            "${A b}",
            "${NONE:-${}}",
        ] {
            assert_eq!(expand(text), Err(Failure::Invalid), "{text}");
        }
        for (text, name, message) in [
            ("${NONE:?$A is needed}", "NONE", "one is needed"),
            ("${NONE?}", "NONE", ""),
            ("${EMPTY:?blank}", "EMPTY", "blank"),
            ("${A:+${NONE?x}}", "NONE", "x"),
        ] {
            assert_eq!(
                expand(text),
                Err(Failure::Missing {
                    name: name.into(),
                    message: message.into()
                }),
                "{text}"
            );
        }
        // A word that isn't used isn't expanded.
        assert_eq!(expand("${A:-${NONE?x}}").as_deref(), Ok("one"));
    }

    #[test]
    fn reports_unset_variables_only_without_a_default() {
        let mut unset = Vec::new();
        substitute(
            "$X ${Y} $X ${Z:-} ${Z+a} $EMPTY ${Z:-$W}",
            &lookup,
            &mut unset,
        )
        .unwrap();
        assert_eq!(unset, ["X", "Y", "X", "W"]);
    }
}
