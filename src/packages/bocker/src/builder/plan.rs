//! Which stages a build needs: the target, and the stages it starts from or
//! takes files from. As in Docker, the others don't run, and only the form of
//! their instructions is checked.
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::{copy, declared_args, parser, parser::Instruction, run, step, substitution, trigger};
use crate::{
    builder::substitution::expand_args,
    image::reference::{Reference, is_explicit_id},
};

/// A stage of the Dockerfile.
pub(super) struct Planned {
    /// Its instructions, from `FROM` on.
    pub range: Range<usize>,
    /// The image or the earlier stage that it starts from.
    base: String,
    /// The name after `AS`.
    pub name: Option<String>,
    /// The `--from` of its instructions.
    reads: Vec<String>,
    /// The `--from` of its `ONBUILD` instructions, which the stages that start
    /// from it run.
    passes: Vec<String>,
}

/// The image and the stage name of a `FROM`.
pub(super) fn from_words(args: &str) -> Result<(String, Option<String>)> {
    let words: Vec<_> = args.split_whitespace().collect();
    match words.as_slice() {
        [base] => Ok((base.to_string(), None)),
        [base, by, name] if by.eq_ignore_ascii_case("AS") => {
            Ok((base.to_string(), Some(name.to_string())))
        }
        _ => bail!("expected FROM image [AS stage]"),
    }
}

/// The stages and images that an instruction reads with `--from`.
fn reads(name: &str, args: &str) -> Vec<String> {
    match name {
        "COPY" => copy::given_from(args).into_iter().collect(),
        "RUN" => run::mounted(args),
        _ => Vec::new(),
    }
}

/// What the `ONBUILD` triggers of an image read.
fn trigger_reads(triggers: &Value) -> Vec<String> {
    triggers
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|trigger| parser::parse(trigger.as_str()?).ok())
        .flat_map(|parsed| parsed.instructions)
        .flat_map(|parsed| reads(&parsed.name, &parsed.args))
        .collect()
}

/// The stages of a Dockerfile. Errors name the instruction with `place`.
pub(super) fn stages(
    instructions: &[Instruction],
    escape: char,
    build_args: &BTreeMap<String, String>,
    place: &dyn Fn(&Instruction) -> String,
) -> Result<Vec<Planned>> {
    let mut globals = BTreeMap::<String, Option<String>>::new();
    let mut stages: Vec<Planned> = Vec::new();
    for (position, parsed) in instructions.iter().enumerate() {
        let Instruction { name, args, .. } = parsed;
        let expanded = || match substitution(name, args) {
            Some(words) => {
                let lookup = |name: &str| globals.get(name).cloned().flatten();
                expand_args(args, &lookup, words, escape)
            }
            None => Ok(args.clone()),
        };
        if name == "FROM" {
            let (base, name) = expanded()
                .and_then(|args| from_words(&args))
                .with_context(|| place(parsed))?;
            stages.push(Planned {
                range: position..position,
                base,
                name,
                reads: Vec::new(),
                passes: Vec::new(),
            });
        }
        let Some(stage) = stages.last_mut() else {
            if name == "ARG" {
                let declared = expanded()
                    .and_then(|args| declared_args(&args))
                    .with_context(|| place(parsed))?;
                for (name, default) in declared {
                    let value = build_args.get(&name).cloned().or(default);
                    globals.insert(name, value);
                }
            }
            continue;
        };
        stage.range.end = position + 1;
        if name == "ONBUILD" {
            let text = json!([parsed.text()]);
            stage.passes.extend(trigger_reads(&text));
        } else {
            stage.reads.extend(reads(name, args));
        }
    }
    Ok(stages)
}

/// The last stage with this name, as in Docker.
pub(super) fn named(stages: &[Planned], name: &str) -> Option<usize> {
    stages.iter().rposition(|stage| {
        let alias = stage.name.as_deref();
        alias.is_some_and(|alias| alias.eq_ignore_ascii_case(name))
    })
}

/// The stages that the one at `target` needs, and itself. `triggers` gives the
/// `ONBUILD` triggers of an image. It is asked only when a stage may be left
/// out, because it can pull the image.
pub(super) fn needed(
    stages: &[Planned],
    target: usize,
    triggers: &dyn Fn(&Planned, &str) -> Result<Value>,
) -> Result<BTreeSet<usize>> {
    let mut needed = BTreeSet::new();
    let mut add = |pending: &mut Vec<usize>| {
        while let Some(number) = pending.pop() {
            if !needed.insert(number) {
                continue;
            }
            let stage = &stages[number];
            let before = &stages[..number];
            let mut reads = stage.reads.clone();
            if let Some(base) = named(before, &stage.base) {
                pending.push(base);
                reads.extend(stages[base].passes.iter().cloned());
            }
            pending.extend(reads.iter().flat_map(|from| sources(before, from)));
        }
        needed.clone()
    };
    let mut found = add(&mut vec![target]);
    let mut asked = BTreeSet::new();
    while found.len() <= target {
        let Some(&number) = found.iter().find(|number| !asked.contains(*number)) else {
            break;
        };
        asked.insert(number);
        let stage = &stages[number];
        let before = &stages[..number];
        if named(before, &stage.base).is_none() && !stage.base.eq_ignore_ascii_case("scratch") {
            let reads = trigger_reads(&triggers(stage, &stage.base)?);
            found = add(&mut reads
                .iter()
                .flat_map(|from| sources(before, from))
                .collect());
        }
    }
    Ok(found)
}

/// The stages that `from` can be: none for an image, and all for a variable,
/// whose value only the running build knows.
fn sources(before: &[Planned], from: &str) -> Vec<usize> {
    if from.contains('$') {
        return (0..before.len()).collect();
    }
    named(before, from)
        .or_else(|| from.parse().ok().filter(|number| *number < before.len()))
        .into_iter()
        .collect()
}

/// Checks the form of a stage that doesn't run.
pub(super) fn check(
    stage: &Planned,
    earlier: &[Planned],
    instructions: &[Instruction],
    place: &dyn Fn(&Instruction) -> String,
) -> Result<()> {
    let mut config = json!({"config": {}});
    let mut shell = Vec::new();
    for parsed in &instructions[stage.range.clone()] {
        let Instruction { name, args, .. } = parsed;
        let checked = match name.as_str() {
            "FROM"
                if named(earlier, &stage.base).is_some()
                    || stage.base.eq_ignore_ascii_case("scratch")
                    || is_explicit_id(&stage.base) =>
            {
                Ok(())
            }
            "FROM" => Reference::parse(&stage.base).map(drop),
            "COPY" | "ADD" => copy::check(name, parsed),
            "ONBUILD" => trigger(&parsed.text()).map(drop),
            // What a variable gives isn't known here.
            "ENV" | "LABEL" | "SHELL" | "HEALTHCHECK" if !args.contains('$') => {
                step(&mut config, &mut shell, name, args)
            }
            _ => Ok(()),
        };
        checked.with_context(|| place(parsed))?;
    }
    Ok(())
}
