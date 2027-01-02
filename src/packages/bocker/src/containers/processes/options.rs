//! The options of `ps` that `top` takes: those of UNIX (`-ef`), of BSD
//! (`aux`) and the long ones. Those that choose processes say nothing here,
//! because `top` shows all the processes of its container.

use anyhow::{Context, Result, bail, ensure};

use super::columns::Column;

/// The table to show.
pub(super) struct Table {
    pub(super) columns: Vec<Column>,
    /// The columns to sort by, and whether the order is reversed.
    pub(super) sort: Vec<(Column, bool)>,
    /// Whether to show the children below their parents.
    pub(super) forest: bool,
}

#[derive(Default)]
struct Options {
    /// Letters that choose a format: of UNIX and of BSD.
    unix: String,
    bsd: String,
    is_bsd: bool,
    custom: Vec<Column>,
    sort: Vec<(Column, bool)>,
    forest: bool,
}

const NO_COLUMNS: &str = "format specification must follow -o";

fn named(names: &str) -> Result<Vec<Column>> {
    names
        .split([',', ' '])
        .filter(|name| !name.is_empty())
        .map(|name| Column::named(name).with_context(|| format!("unknown column {name:?}")))
        .collect()
}

impl Options {
    /// Reads `pid,user` or `pid=TITLE,user=`.
    fn add_columns(&mut self, text: &str) -> Result<()> {
        let before = self.custom.len();
        for field in text.split([',', ' ']).filter(|field| !field.is_empty()) {
            let (name, title) = match field.split_once('=') {
                Some((name, title)) => (name, Some(title)),
                None => (field, None),
            };
            // A name of ours that starts with `-` is not for users.
            let mut column = Column::named(name)
                .filter(|_| !name.starts_with('-'))
                .with_context(|| format!("unknown user-defined format specifier {name:?}"))?;
            if let Some(title) = title {
                column.title = title.to_owned();
            }
            self.custom.push(column);
        }
        ensure!(self.custom.len() > before, NO_COLUMNS);
        Ok(())
    }

    fn add_sort(&mut self, text: &str) -> Result<()> {
        for key in text.split(',') {
            let reversed = key.starts_with('-');
            let name = key.trim_start_matches(['-', '+']);
            let column = Column::named(name).context("unknown sort specifier")?;
            self.sort.push((column, reversed));
        }
        Ok(())
    }

    fn add_long(&mut self, option: &str, rest: &mut std::slice::Iter<String>) -> Result<()> {
        let (name, value) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (option, None),
        };
        let mut value = || value.or_else(|| rest.next().map(String::as_str));
        match name {
            "format" => self.add_columns(value().context(NO_COLUMNS)?),
            "sort" => self.add_sort(value().context("long sort specification must follow --sort")?),
            "forest" => {
                self.forest = true;
                Ok(())
            }
            _ => bail!("unsupported option --{name}"),
        }
    }

    /// Reads a group of letters, of which the last may take a value: `-eo pid`.
    fn add_letters(
        &mut self,
        letters: &str,
        bsd: bool,
        rest: &mut std::slice::Iter<String>,
    ) -> Result<()> {
        self.is_bsd |= bsd;
        for (at, letter) in letters.char_indices() {
            let attached = &letters[at + letter.len_utf8()..];
            let mut value = || match attached {
                "" => rest.next().map(String::as_str),
                text => Some(text),
            };
            match (bsd, letter) {
                (_, 'o') => return self.add_columns(value().context(NO_COLUMNS)?),
                (true, 'k') => {
                    return self
                        .add_sort(value().context("long sort specification must follow 'k'")?);
                }
                (_, 'w') | (true, 'a' | 'x' | 'g') | (false, 'e' | 'A') => (),
                (true, 'f') | (false, 'H') => self.forest = true,
                (true, 'u' | 'j' | 'l') => self.bsd.push(letter),
                (false, 'f' | 'F' | 'l' | 'j' | 'y') => self.unix.push(letter),
                (true, _) => bail!("unsupported option {letter}"),
                (false, _) => bail!("unsupported option -{letter}"),
            }
        }
        Ok(())
    }

    /// The columns of the chosen format.
    fn columns(&self) -> Result<String> {
        let conflict = "conflicting format options";
        let mut formats = self.bsd.chars().collect::<Vec<_>>();
        formats.dedup();
        ensure!(
            formats.len() <= 1 && (formats.is_empty() || self.unix.is_empty()),
            conflict
        );
        match formats.first() {
            Some('u') => {
                return Ok("user,pid,%cpu,%mem,vsz,rss,tname,stat,start_time,bsdtime,args".into());
            }
            Some('j') => return Ok("ppid,pid,pgid,sid,tname,tpgid,stat,uid,bsdtime,args".into()),
            Some(_) => {
                return Ok(
                    "f,uid,pid,ppid,priority,ni,vsz,rss,wchan:6,stat,tname,bsdtime,args".into(),
                );
            }
            None if self.is_bsd && self.unix.is_empty() => {
                return Ok("pid,tname,stat,bsdtime,args".into());
            }
            None => (),
        }
        let has = |letter| self.unix.contains(letter);
        let (extra, long, jobs, no_flags) = (has('F'), has('l'), has('j'), has('y'));
        let full = extra || has('f');
        ensure!(
            long || !no_flags,
            "modifier -y without format -l makes no sense"
        );
        let mut names = Vec::new();
        if !long && !full {
            names.push("pid");
            if jobs {
                names.extend(["pgid", "sid"]);
            }
            names.extend(["tname", "time", "ucmd"]);
            return Ok(names.join(","));
        }
        if long {
            names.extend(if no_flags { &["s"][..] } else { &["f", "s"] });
        }
        names.extend([if full { "-uid" } else { "uid" }, "pid", "ppid"]);
        if jobs {
            names.extend(["pgid", "sid"]);
        }
        names.push("c");
        if long {
            let size = if no_flags { "rss" } else { "addr" };
            names.extend(["opri", "ni", size, "sz", "wchan:6"]);
        }
        if extra {
            names.extend(if long {
                &["rss", "psr"][..]
            } else {
                &["sz", "rss", "psr"]
            });
        }
        if full {
            names.push("stime");
        }
        names.extend(["tname", "time", if full { "cmd" } else { "ucmd" }]);
        Ok(names.join(","))
    }
}

pub(super) fn parse(args: &[String]) -> Result<Table> {
    let mut options = Options::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "-aux" {
            // What people mean, and what `ps` takes it for.
            options.add_letters("aux", true, &mut rest)?;
        } else if let Some(option) = arg.strip_prefix("--") {
            options.add_long(option, &mut rest)?;
        } else if let Some(letters) = arg.strip_prefix('-') {
            options.add_letters(letters, false, &mut rest)?;
        } else {
            options.add_letters(arg, true, &mut rest)?;
        }
    }
    if args.is_empty() {
        options.unix.push('f');
    }
    let columns = if options.custom.is_empty() {
        named(&options.columns()?)?
    } else {
        ensure!(
            options.unix.is_empty() && options.bsd.is_empty(),
            "conflicting format options"
        );
        options.custom
    };
    Ok(Table {
        columns,
        sort: options.sort,
        forest: options.forest,
    })
}
