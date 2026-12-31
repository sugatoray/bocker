use std::io::Write;

use anyhow::{Context, Result, anyhow};
use gtmpl::{Context as TemplateContext, Func, FuncError, Template, Value, error::ExecError};
use serde::Serialize;
use serde_json::Value as Json;

use crate::containers::listing::write_table;

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct HistoryRow<'a> {
    pub comment: &'a str,
    pub created_at: String,
    pub created_by: String,
    pub created_since: String,
    #[serde(rename = "ID")]
    pub id: &'a str,
    pub size: String,
}

impl HistoryRow<'_> {
    fn context(&self) -> TemplateContext {
        TemplateContext::from(Value::Object(
            [
                ("Comment".into(), Value::from(self.comment)),
                ("CreatedAt".into(), Value::from(self.created_at.as_str())),
                ("CreatedBy".into(), Value::from(self.created_by.as_str())),
                (
                    "CreatedSince".into(),
                    Value::from(self.created_since.as_str()),
                ),
                ("ID".into(), Value::from(self.id)),
                ("Size".into(), Value::from(self.size.as_str())),
            ]
            .into_iter()
            .collect(),
        ))
    }
}

pub enum HistoryFormat {
    Quiet,
    Table,
    Json,
    Template { template: Template, table: bool },
}

impl HistoryFormat {
    pub fn parse(format: &str, quiet: bool) -> Result<Self> {
        if quiet {
            return Ok(Self::Quiet);
        }
        match format {
            "table" => Ok(Self::Table),
            "json" => Ok(Self::Json),
            _ => {
                let table_body = format.strip_prefix("table ");
                let template = parse_template("history", table_body.unwrap_or(format))?;
                Ok(Self::Template {
                    template,
                    table: table_body.is_some(),
                })
            }
        }
    }

    pub fn write(self, mut output: impl Write, rows: Vec<HistoryRow<'_>>) -> Result<()> {
        match self {
            Self::Quiet => {
                for row in rows {
                    writeln!(output, "{}", row.id)?;
                }
            }
            Self::Json => {
                for row in rows {
                    serde_json::to_writer(&mut output, &row)?;
                    writeln!(output)?;
                }
            }
            Self::Table => {
                let headings = ["IMAGE", "CREATED", "CREATED BY", "SIZE", "COMMENT"];
                let rows = rows.into_iter().map(|row| {
                    vec![
                        row.id.to_owned(),
                        row.created_since,
                        row.created_by,
                        row.size,
                        row.comment.to_owned(),
                    ]
                });
                let headings = headings.map(str::to_owned).to_vec();
                write_table(&mut output, std::iter::once(headings).chain(rows))?;
            }
            Self::Template { template, table } => {
                let header = HistoryRow {
                    comment: "COMMENT",
                    created_at: "CREATED AT".into(),
                    created_by: "CREATED BY".into(),
                    created_since: "CREATED".into(),
                    id: "IMAGE",
                    size: "SIZE".into(),
                };
                let contexts = table
                    .then(|| header.context())
                    .into_iter()
                    .chain(rows.iter().map(HistoryRow::context));
                write_template(output, &template, table, contexts)?;
            }
        }
        Ok(())
    }
}

/// Starts the names of fields meant for template functions; `json` leaves
/// them out.
pub(crate) const PRIVATE: char = '\0';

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
    ]);
    template
        .parse(body)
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
            Json::Null => Value::NoValue,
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

pub(crate) fn write_template(
    mut output: impl Write,
    template: &Template,
    table: bool,
    contexts: impl IntoIterator<Item = TemplateContext>,
) -> Result<()> {
    // Finish rendering before printing any rows so invalid templates produce no partial output.
    let rendered: Vec<_> = contexts
        .into_iter()
        .map(|context| render(template, context))
        .collect::<Result<_>>()?;
    if table {
        write_columns(output, &rendered)?;
    } else {
        for line in rendered {
            writeln!(output, "{line}")?;
        }
    }
    Ok(())
}

fn write_columns(mut output: impl Write, rows: &[String]) -> Result<()> {
    let table: Vec<_> = rows
        .iter()
        .map(|line| line.replace("\\t", "\t").replace("\\n", "\n"))
        .collect();
    let mut widths = Vec::new();
    for line in table.iter().flat_map(|row| row.split('\n')) {
        for (column, field) in line.split('\t').enumerate() {
            let width = field.chars().count();
            if column == widths.len() {
                widths.push(width);
            } else {
                widths[column] = widths[column].max(width);
            }
        }
    }
    for line in table.iter().flat_map(|row| row.split('\n')) {
        let mut fields = line.split('\t').enumerate().peekable();
        while let Some((column, field)) = fields.next() {
            if fields.peek().is_some() {
                write!(output, "{:<width$}", field, width = widths[column] + 3)?;
            } else {
                writeln!(output, "{field}")?;
            }
        }
    }
    Ok(())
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
