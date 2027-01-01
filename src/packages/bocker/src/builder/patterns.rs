//! File patterns as Docker reads them: `*`, `?`, `[a-z]` and `\` in one
//! name, and `**` for any number of folders.
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, ensure};
use regex::Regex;

/// The patterns of `--exclude`. A later one wins, and `!` takes files back.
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
            if pattern.is_empty() {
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
