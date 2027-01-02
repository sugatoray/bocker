//! YAML merge keys (`<<: *base`) and `x-` extension fields.

use anyhow::{Result, bail};
use serde_yaml_ng::{Mapping, Value};

use super::interpolate::key_text;

const MERGE: &str = "<<";

/// Copies the fields of every `<<` into the mapping that has it. A mapping's
/// own fields win, then those of the earlier merged ones. Inner merges come
/// first, so that a merged mapping can merge others itself.
pub fn merge(value: &mut Value, path: &mut Vec<String>) -> Result<()> {
    match value {
        Value::Sequence(items) => {
            for item in items {
                merge(item, path)?;
            }
        }
        Value::Mapping(entries) => {
            for (key, item) in entries.iter_mut() {
                path.push(key_text(key));
                merge(item, path)?;
                path.pop();
            }
            let bases = match entries.shift_remove(MERGE) {
                None => return Ok(()),
                Some(Value::Sequence(bases)) => bases,
                Some(base) => vec![base],
            };
            for base in bases {
                let Value::Mapping(base) = base else {
                    bail!(
                        "{}: << needs a mapping or a list of mappings",
                        path.join(".")
                    );
                };
                for (key, item) in base {
                    entries.entry(key).or_insert(item);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Drops the `x-` fields, which Bocker has no use for. Names that the user
/// chooses, such as a service's or a variable's, may start with `x-` too.
pub fn drop_fields(document: &mut Value) {
    let Value::Mapping(project) = document else {
        return;
    };
    drop_from(project);
    for (section, items) in project.iter_mut() {
        if section == "services" {
            each(items, drop_from_service);
        } else if section == "networks" {
            each(items, drop_from_network);
        } else if ["volumes", "secrets", "configs"]
            .iter()
            .any(|name| section == *name)
        {
            each(items, drop_from);
        }
    }
}

fn drop_from_service(service: &mut Mapping) {
    drop_from(service);
    for (field, value) in service.iter_mut() {
        match (field.as_str(), value) {
            (Some("build" | "healthcheck" | "logging" | "deploy"), Value::Mapping(options)) => {
                drop_from(options)
            }
            (
                Some(
                    "networks" | "depends_on" | "env_file" | "devices" | "ulimits" | "secrets"
                    | "configs",
                ),
                value,
            ) => each(value, drop_from),
            (Some("volumes"), value) => each(value, drop_from_mount),
            (Some("develop"), Value::Mapping(develop)) => {
                drop_from(develop);
                if let Some(rules) = develop.get_mut("watch") {
                    // `exec` is the only mapping in a rule.
                    each(rules, drop_from_mount);
                }
            }
            _ => {}
        }
    }
}

fn drop_from_mount(mount: &mut Mapping) {
    drop_from(mount);
    for (_, options) in mount.iter_mut() {
        if let Value::Mapping(options) = options {
            drop_from(options);
        }
    }
}

fn drop_from_network(network: &mut Mapping) {
    drop_from(network);
    if let Some(Value::Mapping(ipam)) = network.get_mut("ipam") {
        drop_from(ipam);
        if let Some(config) = ipam.get_mut("config") {
            each(config, drop_from);
        }
    }
}

fn drop_from(fields: &mut Mapping) {
    fields.retain(|key, _| !key.as_str().is_some_and(|key| key.starts_with("x-")));
}

/// Applies `change` to the mappings directly inside a mapping or a list.
fn each(items: &mut Value, change: fn(&mut Mapping)) {
    let items: Vec<&mut Value> = match items {
        Value::Mapping(items) => items.iter_mut().map(|(_, item)| item).collect(),
        Value::Sequence(items) => items.iter_mut().collect(),
        _ => return,
    };
    for item in items {
        if let Value::Mapping(item) = item {
            change(item);
        }
    }
}
