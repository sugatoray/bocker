//! File patterns as Docker reads them, for `--exclude` and `.dockerignore`:
//! `*`, `?`, `[a-z]` and `\` in one name, and `**` for any number of folders.
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, ensure};
use regex::Regex;

/// The patterns of `--exclude` or `.dockerignore`. A later one wins, and `!` takes files back.
/// Each is for a whole path, and for all that is below it.
#[derive(Default)]
pub struct Patterns(Vec<Pattern>);

struct Pattern {
    /// Without `!`.
    excludes: bool,
    regex: Regex,
}

impl Patterns {
    pub fn new<'a>(patterns: impl IntoIterator<Item = &'a str>) -> Result<Self> {
        let mut list = Vec::new();
        for given in patterns {
            let given = given.trim();
            let (excludes, pattern) = match given.strip_prefix('!') {
                Some(pattern) => (false, pattern),
                None => (true, given),
            };
            ensure!(
                excludes || !pattern.is_empty(),
                "illegal exclusion pattern: \"!\""
            );
            // Nothing is above the folder that the patterns are for.
            if pattern.is_empty() || leaves(pattern) {
                continue;
            }
            let absolute = if pattern.starts_with('/') { "/" } else { "" };
            let clean = clean(Path::new(pattern));
            let pattern = format!("{absolute}{}", clean.to_string_lossy());
            list.push(Pattern {
                excludes,
                regex: compile(&pattern)?,
            });
        }
        Ok(Self(list))
    }

    /// Reads a `.dockerignore`. A line that starts with `#` is a comment, and
    /// a `/` at the start of a pattern makes no difference.
    pub fn read(content: &[u8]) -> Result<Self> {
        let content = content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(content);
        let content = String::from_utf8_lossy(content);
        let patterns: Vec<_> = content
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| {
                let line = line.trim();
                let (not, pattern) = match line.strip_prefix('!') {
                    Some(pattern) => ("!", pattern.trim()),
                    None => ("", line),
                };
                let relative = pattern.trim_start_matches('/');
                format!("{not}{relative}")
            })
            .collect();
        Self::new(patterns.iter().map(String::as_str))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn excludes(&self, path: &Path) -> bool {
        let paths: Vec<_> = path
            .ancestors()
            .filter(|path| !path.as_os_str().is_empty())
            .map(Path::to_string_lossy)
            .collect();
        let mut excluded = false;
        for pattern in &self.0 {
            if pattern.excludes != excluded {
                let matches = paths.iter().any(|path| pattern.regex.is_match(path));
                excluded = matches == pattern.excludes;
            }
        }
        excluded
    }

    /// Whether something in an excluded folder can be taken back.
    pub fn takes_back(&self) -> bool {
        self.0.iter().any(|pattern| !pattern.excludes)
    }
}

/// Whether a relative path leads out of the folder that it starts in.
fn leaves(pattern: &str) -> bool {
    let mut depth = 0i32;
    !pattern.starts_with('/')
        && Path::new(pattern).components().any(|component| {
            match component {
                Component::Normal(_) => depth += 1,
                Component::ParentDir => depth -= 1,
                _ => {}
            }
            depth < 0
        })
}

/// The path without `.`, `..` and a `/` at the start. It can't leave the
/// folder that it starts in.
pub fn clean(path: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::ParentDir => {
                clean.pop();
            }
            _ => {}
        }
    }
    clean
}

/// Whether `text` has a character that is special in a pattern.
pub fn is_pattern(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '*' | '?' | '[' => return true,
            _ => {}
        }
    }
    false
}

/// The regular expression for a whole path.
pub fn compile(pattern: &str) -> Result<Regex> {
    let mut regex = String::from("(?s)^");
    let mut chars = pattern.chars().peekable();
    let literal = |regex: &mut String, c: char| {
        regex.push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
    };
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.next_if_eq(&'*').is_some() => {
                // `**/` also matches no folder at all.
                let folder = chars.next_if_eq(&'/').is_some();
                regex.push_str(if chars.peek().is_none() {
                    ".*"
                } else if folder {
                    "(.*/)?"
                } else {
                    ".*"
                });
            }
            '*' => regex.push_str("[^/]*"),
            '?' => regex.push_str("[^/]"),
            '[' => {
                regex.push('[');
                if chars.next_if_eq(&'^').is_some() {
                    regex.push('^');
                }
                loop {
                    let mut c = chars.next().context("syntax error in pattern")?;
                    match c {
                        ']' => break,
                        '-' => {
                            regex.push('-');
                            continue;
                        }
                        '\\' => c = chars.next().context("syntax error in pattern")?,
                        _ => {}
                    }
                    literal(&mut regex, c);
                }
                regex.push(']');
            }
            '\\' => literal(&mut regex, chars.next().unwrap_or('\\')),
            c => literal(&mut regex, c),
        }
    }
    regex.push('$');
    Regex::new(&regex)
        .ok()
        .with_context(|| format!("syntax error in pattern {pattern:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From the tests of Docker's `patternmatcher`.
    #[test]
    fn matches_as_docker() {
        for (pattern, path, expected) in [
            ("**", "dir/file", true),
            ("**/", "dir/file", true),
            ("**/**", "dir/file", true),
            ("dir/**", "dir/dir2/file", true),
            ("**/dir", "dir", true),
            ("**/dir2/*", "dir/dir2/file", true),
            ("**/dir2/**", "dir/dir2/dir2/file", true),
            ("**file", "dir/file", true),
            ("**/file", "a/b/file", true),
            ("**/file", "a/bfile", false),
            ("**/*.txt", "file.txt", true),
            ("a**/*.txt", "a/dir/file.txt", true),
            ("a/*.txt", "a/b/file.txt", false),
            ("a/b/*", "a/b/c/d", true), // through its parent
            ("*.md", "a/b.md", false),
            ("a[b-d]e", "ace", true),
            ("a[^b-d]e", "aze", true),
            ("a[!b]e", "a!e", true),
            ("[[]x]", "[x]", true),
            ("a\\*b", "a*b", true),
            ("a\\*b", "axb", false),
            (".foo", "xfoo", false),
            ("abc.def", "abcZdef", false),
            ("a(b)|c$", "a(b)|c$", true),
            ("./a/../b/", "b/c", true),
            ("/b", "b", false),
        ] {
            let patterns = Patterns::new([pattern]).unwrap();
            assert_eq!(
                patterns.excludes(Path::new(path)),
                expected,
                "{pattern} {path}"
            );
        }
        assert!(Patterns::new(["a[b"]).is_err());
        assert!(Patterns::new(["!"]).is_err());
    }

    /// Each from a `docker build` that copies the whole context.
    #[test]
    fn reads_ignore_files_as_docker() {
        let files = [
            "a.md",
            "b.txt",
            "x/c.md",
            "x/y/e.md",
            "x/y/f.txt",
            "#odd",
            ".hidden",
        ];
        for (content, left_out) in [
            ("*.md\n", "a.md"),
            ("**/*.md\n", "a.md x/c.md x/y/e.md"),
            ("*\n!x/y\n", "a.md b.txt x/c.md #odd .hidden"),
            ("/x/\n", "x/c.md x/y/e.md x/y/f.txt"),
            ("# c\n #odd\n", "#odd"),
            ("#odd\n", ""),
            ("\\#odd\n", "#odd"),
            ("x\n!x/y/f.txt\n", "x/c.md x/y/e.md"),
            (" *.md  \r\n", "a.md"),
            ("\u{feff}*.md\n", "a.md"),
            ("./x/../a.md\n../b.txt\n", "a.md"),
            (
                "*\n! /a.md\n!*.txt",
                "x/c.md x/y/e.md x/y/f.txt #odd .hidden",
            ),
        ] {
            let patterns = Patterns::read(content.as_bytes()).unwrap();
            let found: Vec<_> = files
                .into_iter()
                .filter(|file| patterns.excludes(Path::new(file)))
                .collect();
            assert_eq!(found.join(" "), left_out, "{content:?}");
        }
        assert!(Patterns::read(b"!\n").is_err());
        assert!(Patterns::read(b"a[\n").is_err());
    }

    #[test]
    fn the_last_match_wins() {
        let patterns = Patterns::new(["*", "!a/b", "a/b/c", ""]).unwrap();
        for (path, excluded) in [
            ("x", true),
            ("a/x", true),
            ("a/b/x", false),
            ("a/b/c", true),
        ] {
            assert_eq!(patterns.excludes(Path::new(path)), excluded, "{path}");
        }
    }
}
