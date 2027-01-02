//! `--chmod`: an octal mode, or letters as `chmod` takes them.

use anyhow::{Context, Result};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Mode {
    Octal(u32),
    /// As `u+x,go-r`, checked.
    Letters(String),
}

const EXECUTE: u32 = 0o111;

/// The bits of the users that an operation is for, with the special bits that
/// belong to them.
fn users(letters: &str) -> Option<u32> {
    if letters.is_empty() {
        return Some(0o7777);
    }
    letters.chars().try_fold(0, |bits, letter| {
        Some(
            bits | match letter {
                'u' => 0o4700,
                'g' => 0o2070,
                'o' => 0o0007,
                'a' => 0o7777,
                _ => return None,
            },
        )
    })
}

/// Applies `text` to `original`, or `None` if it has another form.
fn apply(text: &str, original: u32, folder: bool) -> Option<u32> {
    let mut mode = original;
    for clause in text.split(',') {
        let start = clause.find(['+', '-', '='])?;
        let (who, mut rest) = clause.split_at(start);
        let users = users(who)?;
        while let Some(operator) = rest.chars().next() {
            rest = &rest[1..];
            let end = rest.find(['+', '-', '=']).unwrap_or(rest.len());
            let (letters, after) = rest.split_at(end);
            rest = after;
            let bits = match letters {
                // The permissions that others have now.
                "u" => ((mode >> 6 & 7) * EXECUTE) & users,
                "g" => ((mode >> 3 & 7) * EXECUTE) & users,
                "o" => ((mode & 7) * EXECUTE) & users,
                _ => letters.chars().try_fold(0, |bits, letter| {
                    Some(
                        bits | match letter {
                            'r' => 0o444 & users,
                            'w' => 0o222 & users,
                            'x' => EXECUTE & users,
                            'X' if folder || original & EXECUTE != 0 => EXECUTE & users,
                            'X' => 0,
                            's' => 0o6000 & users,
                            't' => 0o1000,
                            _ => return None,
                        },
                    )
                })?,
            };
            mode = match operator {
                '+' => mode | bits,
                '-' => mode & !bits,
                _ => mode & !users | bits,
            };
        }
    }
    Some(mode)
}

impl Mode {
    pub fn parse(text: &str) -> Result<Self> {
        if let Ok(mode) = u32::from_str_radix(text, 8)
            && mode <= 0o7777
            && !text.starts_with('+')
        {
            return Ok(Self::Octal(mode));
        }
        apply(text, 0, false)
            .map(|_| Self::Letters(text.to_owned()))
            .with_context(|| {
                format!("invalid --chmod value {text:?}: use octal, or letters such as u+x,go-w")
            })
    }

    /// The mode of a copied file or folder that has the mode `original`.
    pub fn of(&self, original: u32, folder: bool) -> u32 {
        match self {
            Self::Octal(mode) => *mode,
            Self::Letters(text) => apply(text, original & 0o7777, folder).unwrap_or(original),
        }
    }
}
