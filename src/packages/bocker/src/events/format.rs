use std::io::Write;

use anyhow::{Context, Result, anyhow};
use gtmpl::{
    Context as TemplateContext, Func, FuncError, Template, Value, error::ExecError, funcs,
};
use serde::Serialize;
use serde_json::Value as Json;

/// The `--format` of a command that lists rows: a table, one JSON object for
/// each row, or the text of a Go template for each row.
pub(crate) struct RowFormat {
    /// None for JSON.
    template: Option<Template>,
    table: bool,
}

impl RowFormat {
    /// `columns` is the template of the default table.
    pub(crate) fn parse(name: &str, format: &str, columns: &str) -> Result<Self> {
        Self::parse_with(name, format, columns, &[])
    }

    /// Parses a format whose template can also call `functions`.
    pub(crate) fn parse_with(
        name: &str,
        format: &str,
        columns: &str,
        functions: &[(&str, Func)],
    ) -> Result<Self> {
        let (body, table) = match format {
            "json" => {
                return Ok(Self {
                    template: None,
                    table: false,
                });
            }
            "" | "table" => (columns, true),
            _ => match format.strip_prefix("table") {
                Some(body) => (body, true),
                None => (format, false),
            },
        };
        let body = unescaped(body.trim_matches(' '));
        Ok(Self {
            template: Some(parse_template_with(name, &body, functions)?),
            table,
        })
    }

    pub(crate) fn is_json(&self) -> bool {
        self.template.is_none()
    }

    /// Writes the rows. Templates use the names of the JSON fields, and
    /// `header` has the heading of each.
    pub(crate) fn write<R: Serialize>(
        &self,
        mut out: impl Write,
        header: &R,
        rows: &[R],
    ) -> Result<()> {
        if self.is_json() {
            for row in rows {
                serde_json::to_writer(&mut out, row)?;
                writeln!(out)?;
            }
            return Ok(());
        }
        let context = |row: &R| Ok(template_value(&serde_json::to_value(row)?));
        let rows: Vec<_> = rows.iter().map(context).collect::<Result<_>>()?;
        self.write_contexts(out, context(header)?, rows)
    }

    /// Writes the text of a template, or a table, for rows that are already
    /// template data.
    pub(crate) fn write_contexts(
        &self,
        mut out: impl Write,
        header: TemplateContext,
        rows: impl IntoIterator<Item = TemplateContext>,
    ) -> Result<()> {
        let Some(template) = &self.template else {
            return Ok(());
        };
        // Render every row before printing one, so that a template that fails
        // leaves no partial output.
        let header = self.table.then_some(header);
        let mut text = String::new();
        for context in header.into_iter().chain(rows) {
            text.push_str(&render(template, context)?);
            text.push('\n');
        }
        if self.table {
            text = aligned(&text);
        }
        out.write_all(text.as_bytes())?;
        Ok(())
    }
}

/// The two escapes that Docker's lists replace before they read a template,
/// because most shells pass them on literally.
pub(crate) fn unescaped(format: &str) -> String {
    format.replace("\\t", "\t").replace("\\n", "\n")
}

/// Aligns text with tabs as the tabwriter of Docker's lists does: a column is
/// at least 10 characters wide, 3 of them padding, and ends at a line that
/// does not have it.
fn aligned(text: &str) -> String {
    let lines: Vec<Vec<&str>> = text
        .lines()
        .map(|line| line.split('\t').collect())
        .collect();
    let mut widths: Vec<Vec<usize>> = lines
        .iter()
        .map(|cells| {
            let width = |cell: &&str| (cell.chars().count() + 3).max(10);
            cells[..cells.len() - 1].iter().map(width).collect()
        })
        .collect();
    let columns = widths.iter().map(Vec::len).max().unwrap_or(0);
    for column in 0..columns {
        for block in widths.chunk_by_mut(|a, b| (a.len() > column) == (b.len() > column)) {
            let widest = block.iter().filter_map(|line| line.get(column)).max();
            if let Some(&widest) = widest {
                block.iter_mut().for_each(|line| line[column] = widest);
            }
        }
    }
    let mut out = String::new();
    for (cells, widths) in lines.iter().zip(&widths) {
        for (cell, width) in cells.iter().zip(widths) {
            out.push_str(&format!("{cell:<width$}"));
        }
        out.push_str(cells[cells.len() - 1]);
        out.push('\n');
    }
    out
}

/// Starts the names of fields meant for template functions; `json` leaves
/// them out.
pub(crate) const PRIVATE: char = '\0';

/// The field with the text of a value that Docker prints in its own way.
pub(crate) const TEXT: &str = "\0text";
const _: () = assert!(TEXT.as_bytes()[0] == PRIVATE as u8);

pub(crate) fn parse_template(name: &str, body: &str) -> Result<Template> {
    parse_template_with(name, body, &[])
}

/// Parses a template that can also call `functions`.
pub(crate) fn parse_template_with(
    name: &str,
    body: &str,
    functions: &[(&str, Func)],
) -> Result<Template> {
    let mut template = Template::with_name(name);
    template.add_funcs(functions);
    template.add_funcs(&[
        ("json", encode_json as Func),
        ("lower", lower),
        ("upper", upper),
        ("title", title),
        ("split", split),
        ("join", join),
        ("truncate", truncate),
        ("pad", pad),
        // The engine prints lists and maps in the way of Rust.
        ("print", print),
        ("len", len),
        ("println", println),
        ("printf", printf),
        (PRINTED, printed),
    ]);
    template
        .parse(printing_calls(body))
        .with_context(|| format!("parse {name} template"))?;
    Ok(template)
}

pub(crate) fn render(template: &Template, context: TemplateContext) -> Result<String> {
    template
        .render(&context)
        .map_err(|error| match error {
            // The engine's message prints the whole value the field is missing from.
            ExecError::NoFiledFor(field, _) => anyhow!("no field {field}"),
            error => error.into(),
        })
        .with_context(|| format!("execute {} template", template.name))
}

/// A JSON document as template data. An unknown top-level key is an error;
/// deeper ones have no value, because documents leave out empty fields.
pub(crate) fn template_value(document: &Json) -> TemplateContext {
    fn value(json: &Json) -> Value {
        match json {
            Json::Null => Value::Nil,
            Json::Bool(value) => Value::from(*value),
            Json::String(text) => Value::from(text.as_str()),
            Json::Number(number) => match (number.as_u64(), number.as_i64()) {
                (Some(number), _) => Value::from(number),
                (_, Some(number)) => Value::from(number),
                _ => Value::from(number.as_f64().unwrap_or_default()),
            },
            Json::Array(items) => Value::Array(items.iter().map(value).collect()),
            Json::Object(fields) => Value::Map(
                fields
                    .iter()
                    .map(|(name, field)| (name.clone(), value(field)))
                    .collect(),
            ),
        }
    }
    TemplateContext::from(match value(document) {
        Value::Map(fields) => Value::Object(fields),
        other => other,
    })
}

/// The function that turns the value of an action into text.
const PRINTED: &str = "goText";

/// The words that start an action without a value to print.
const CONTROL: [&str; 10] = [
    "block", "break", "continue", "define", "else", "end", "if", "range", "template", "with",
];

/// Ends each action that prints a value with a call of `PRINTED`.
fn printing_calls(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(start) = rest.find("{{") {
        let (text, action) = rest.split_at(start);
        out.push_str(text);
        rest = action;
        let Some(end) = action_end(action) else {
            break;
        };
        let inside = &action[2..end];
        let pipeline = inside.strip_suffix(" -").unwrap_or(inside);
        out.push_str(&action[..2 + pipeline.len()]);
        if prints(pipeline.strip_prefix("- ").unwrap_or(pipeline).trim()) {
            out.push_str(&format!(" | {PRINTED}"));
        }
        out.push_str(&action[2 + pipeline.len()..end + 2]);
        rest = &action[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Where the `}}` of an action is, which quotes and comments can contain.
fn action_end(action: &str) -> Option<usize> {
    let start = action.strip_prefix("{{- ").map_or(2, |_| 4);
    if action[start..].starts_with("/*") {
        let comment = start + action[start..].find("*/")?;
        return Some(comment + action[comment..].find("}}")?);
    }
    let mut quote = None;
    let mut escaped = false;
    for (at, c) in action.char_indices().skip(2) {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(open) => {
                escaped = c == '\\' && open != '`';
                if c == open {
                    quote = None;
                }
            }
            None if matches!(c, '"' | '`' | '\'') => quote = Some(c),
            None if action[at..].starts_with("}}") => return Some(at),
            None => {}
        }
    }
    None
}

fn prints(pipeline: &str) -> bool {
    let word = |text: &str| {
        text.find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(text.len())
    };
    if pipeline.is_empty() || pipeline.starts_with("/*") {
        return false;
    }
    match pipeline.strip_prefix('$') {
        // `$name := value` prints nothing.
        Some(variable) => !variable[word(variable)..].trim_start().starts_with(":="),
        None => !CONTROL.contains(&&pipeline[..word(pipeline)]),
    }
}

/// A value as Go prints it.
fn go_text(value: &Value) -> String {
    go_text_with(value, &|text| text.to_owned())
}

fn go_text_with(value: &Value, string: &dyn Fn(&str) -> String) -> String {
    let text = |value| go_text_with(value, string);
    match value {
        Value::NoValue | Value::Nil => "<nil>".into(),
        Value::String(value) => string(value),
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(text).collect();
            format!("[{}]", items.join(" "))
        }
        Value::Object(fields) | Value::Map(fields) => {
            if let Some(Value::String(text)) = fields.get(TEXT) {
                return text.clone();
            }
            let mut fields: Vec<_> = fields
                .iter()
                .filter(|(name, _)| !name.starts_with(PRIVATE))
                .collect();
            fields.sort_by_key(|(name, _)| *name);
            let fields: Vec<_> = fields
                .into_iter()
                .map(|(name, value)| format!("{}:{}", string(name), text(value)))
                .collect();
            format!("map[{}]", fields.join(" "))
        }
        other => other.to_string(),
    }
}

fn printed(args: &[Value]) -> Result<Value, FuncError> {
    let [value] = args else {
        return Err(FuncError::ExactlyXArgs(PRINTED.into(), 1));
    };
    Ok(match value {
        // Only a missing map key has no value.
        Value::NoValue => Value::from(value.to_string()),
        _ => Value::from(go_text(value)),
    })
}

fn print(args: &[Value]) -> Result<Value, FuncError> {
    let mut text = String::new();
    let mut after_string = true;
    for value in args {
        let string = matches!(value, Value::String(_));
        if !string && !after_string {
            text.push(' ');
        }
        text.push_str(&go_text(value));
        after_string = string;
    }
    Ok(Value::from(text))
}

/// The engine's `len`, which does not count the keys of a map.
fn len(args: &[Value]) -> Result<Value, FuncError> {
    match args {
        [Value::Map(fields)] => Ok(Value::from(fields.len())),
        _ => funcs::len(args),
    }
}

fn println(args: &[Value]) -> Result<Value, FuncError> {
    let words: Vec<_> = args.iter().map(go_text).collect();
    Ok(Value::from(format!("{}\n", words.join(" "))))
}

/// The engine's `printf`, with what it does not have: lists, maps and nil for
/// `%v` and `%s`, quotes for `%q`, and one `%` for `%%`.
fn printf(args: &[Value]) -> Result<Value, FuncError> {
    let Some((Value::String(format), values)) = args.split_first() else {
        return funcs::printf(args);
    };
    let mut values = values.to_vec();
    let mut verbs = String::new();
    let mut next = 0;
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        verbs.push(c);
        if c != '%' {
            continue;
        }
        for c in chars.by_ref() {
            match c {
                '%' => {
                    verbs.pop();
                    verbs.push_str("%s");
                    values.insert(next.min(values.len()), Value::from("%"));
                    next += 1;
                }
                // These choose the value themselves.
                '[' | '*' => return funcs::printf(args),
                _ if !c.is_ascii_alphabetic() => {
                    verbs.push(c);
                    continue;
                }
                _ => {
                    let value = values.get_mut(next);
                    next += 1;
                    let text = match (c, value.as_deref()) {
                        ('q', Some(Value::Number(_) | Value::Bool(_))) | (_, None) => None,
                        ('q', Some(value)) => {
                            Some(go_text_with(value, &|text| format!("{text:?}")))
                        }
                        ('v' | 's', Some(Value::Number(_) | Value::Bool(_))) => None,
                        ('v' | 's', Some(value)) => Some(go_text(value)),
                        _ => None,
                    };
                    match (text, value) {
                        (Some(text), Some(value)) => {
                            *value = Value::from(text);
                            verbs.push('s');
                        }
                        _ => verbs.push(c),
                    }
                }
            }
            break;
        }
    }
    values.insert(0, Value::from(verbs));
    funcs::printf(&values)
}

fn json_value(value: &Value) -> Result<Json, FuncError> {
    Ok(match value {
        Value::Bool(value) => Json::Bool(*value),
        Value::String(value) => Json::String(value.clone()),
        Value::Number(value) => {
            serde_json::from_str(&value.to_string()).map_err(anyhow::Error::from)?
        }
        Value::Nil | Value::NoValue => Json::Null,
        Value::Array(items) => Json::Array(items.iter().map(json_value).collect::<Result<_, _>>()?),
        Value::Object(fields) | Value::Map(fields) => Json::Object(
            fields
                .iter()
                .filter(|(name, _)| !name.starts_with(PRIVATE))
                .map(|(name, value)| Ok((name.clone(), json_value(value)?)))
                .collect::<Result<_, FuncError>>()?,
        ),
        Value::Function(_) => {
            return Err(FuncError::Generic(
                "cannot encode a function as JSON".into(),
            ));
        }
    })
}

fn encode_json(args: &[Value]) -> Result<Value, FuncError> {
    let [arg] = args else {
        return Err(FuncError::ExactlyXArgs("json".into(), 1));
    };
    let json = serde_json::to_string(&json_value(arg)?).map_err(anyhow::Error::from)?;
    // Docker's template helper uses Go's JSON encoder with HTML escapes enabled.
    Ok(Value::from(
        json.replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('&', "\\u0026")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029"),
    ))
}

fn one_string<'a>(name: &str, args: &'a [Value]) -> Result<&'a str, FuncError> {
    let [arg] = args else {
        return Err(FuncError::ExactlyXArgs(name.into(), 1));
    };
    as_text(arg)
}

fn as_text(value: &Value) -> Result<&str, FuncError> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(FuncError::UnableToConvertFromValue),
    }
}

fn as_count(value: &Value) -> Result<usize, FuncError> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .and_then(|count| usize::try_from(count).ok())
            .ok_or(FuncError::UnableToConvertFromValue),
        _ => Err(FuncError::UnableToConvertFromValue),
    }
}

fn lower(args: &[Value]) -> Result<Value, FuncError> {
    Ok(Value::from(one_string("lower", args)?.to_lowercase()))
}

fn upper(args: &[Value]) -> Result<Value, FuncError> {
    Ok(Value::from(one_string("upper", args)?.to_uppercase()))
}

fn title(args: &[Value]) -> Result<Value, FuncError> {
    let mut result = String::new();
    let mut boundary = true;
    for character in one_string("title", args)?.chars() {
        if boundary {
            result.extend(character.to_uppercase());
        } else {
            result.push(character);
        }
        boundary = !character.is_alphanumeric() && character != '_';
    }
    Ok(Value::from(result))
}

fn split(args: &[Value]) -> Result<Value, FuncError> {
    let [text, separator] = args else {
        return Err(FuncError::ExactlyXArgs("split".into(), 2));
    };
    let text = as_text(text)?;
    let separator = as_text(separator)?;
    let values = if separator.is_empty() {
        text.chars()
            .map(|character| Value::from(character.to_string()))
            .collect()
    } else {
        text.split(separator).map(Value::from).collect()
    };
    Ok(Value::Array(values))
}

fn join(args: &[Value]) -> Result<Value, FuncError> {
    let [values, separator] = args else {
        return Err(FuncError::ExactlyXArgs("join".into(), 2));
    };
    let Value::Array(values) = values else {
        return Err(FuncError::UnableToConvertFromValue);
    };
    let values: Vec<_> = values.iter().map(as_text).collect::<Result<_, _>>()?;
    Ok(Value::from(values.join(as_text(separator)?)))
}

fn truncate(args: &[Value]) -> Result<Value, FuncError> {
    let [text, count] = args else {
        return Err(FuncError::ExactlyXArgs("truncate".into(), 2));
    };
    Ok(Value::from(
        as_text(text)?
            .chars()
            .take(as_count(count)?)
            .collect::<String>(),
    ))
}

fn pad(args: &[Value]) -> Result<Value, FuncError> {
    let [text, left, right] = args else {
        return Err(FuncError::ExactlyXArgs("pad".into(), 3));
    };
    let text = as_text(text)?;
    let left = as_count(left)?;
    let right = as_count(right)?;
    let capacity = left
        .checked_add(right)
        .and_then(|padding| padding.checked_add(text.len()))
        .ok_or_else(|| FuncError::Generic("padding length overflow".into()))?;
    let mut output = String::new();
    output.try_reserve(capacity).map_err(anyhow::Error::from)?;
    output.extend(std::iter::repeat_n(' ', left));
    output.push_str(text);
    output.extend(std::iter::repeat_n(' ', right));
    Ok(Value::from(output))
}
