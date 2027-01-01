//! How the terminal on the page looks: the themes that come with Bocker, and
//! the user's own file, `terminal.json` in Bocker's data folder or the one
//! that `BOCKER_UI_TERMINAL_PATH` names. The user edits that file by hand, and
//! the page changes single settings in it, so an unknown name is an error
//! rather than something that the next change drops.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::server::Reply;

const PRESETS: &str = include_str!("terminal-themes.json");
/// The themes that take their colours from the page, which `match` tells apart.
const MATCH: [(&str, &str); 2] = [("Match the app", "app"), ("Always dark", "dark")];
/// Gives the colours that a user's theme leaves out.
const BASE: &str = "Bocker";
const NAME: &str = "terminal.json";

/// `#rrggbb`, the form that a browser's colour picker reads and gives.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String")]
struct Colour(String);

impl TryFrom<String> for Colour {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let digits = text.strip_prefix('#').unwrap_or_default();
        if digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            Ok(Self(text.to_ascii_lowercase()))
        } else {
            Err(format!("{text:?} isn't a color such as \"#1e90ff\""))
        }
    }
}

/// Names of fonts. The terminal writes them into a style sheet, so nothing
/// that could end the rule gets through.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String")]
struct Fonts(String);

impl TryFrom<String> for Fonts {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let plain = |c: char| c.is_alphanumeric() || " ,-_.'\"".contains(c);
        let closed = |quote| text.matches(quote).count() % 2 == 0;
        if !text.trim().is_empty() && text.chars().all(plain) && closed('"') && closed('\'') {
            Ok(Self(text))
        } else {
            Err(format!("{text:?} isn't a list of font names"))
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Cursor {
    Block,
    Bar,
    Underline,
}

/// The names are those of xterm.js.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Theme {
    /// The built-in theme that gives the colours left out here.
    #[serde(skip_serializing_if = "Option::is_none")]
    extends: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    foreground: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor_accent: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection_background: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection_foreground: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    black: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    red: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    green: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    yellow: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    blue: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    magenta: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cyan: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    white: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bright_black: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bright_red: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bright_green: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bright_yellow: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bright_blue: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bright_magenta: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bright_cyan: Option<Colour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bright_white: Option<Colour>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_size: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_family: Option<Fonts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor_style: Option<Cursor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor_blink: Option<bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    themes: BTreeMap<String, Theme>,
}

fn built_in(name: &str, presets: &Value) -> bool {
    presets.get(name).is_some() || MATCH.iter().any(|(own, _)| *own == name)
}

impl Settings {
    fn parse(text: &str, presets: &Value) -> Result<Self> {
        // Windows editors may start a file with a byte order mark.
        let settings: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
        ensure!(
            settings
                .font_size
                .is_none_or(|size| (8..=40).contains(&size)),
            "fontSize is a number from 8 to 40"
        );
        for (name, theme) in &settings.themes {
            ensure!(
                !name.trim().is_empty() && name.chars().count() <= 40,
                "a theme's name has 1 to 40 characters"
            );
            ensure!(
                !built_in(name, presets),
                "{name:?} is a built-in theme; choose another name"
            );
            if let Some(base) = &theme.extends {
                ensure!(
                    presets.get(base).is_some(),
                    "the theme {name:?} extends {base:?}, which isn't a built-in theme with colors of its own"
                );
            }
        }
        if let Some(name) = &settings.theme {
            ensure!(
                built_in(name, presets) || settings.themes.contains_key(name),
                "there is no theme {name:?}"
            );
        }
        Ok(settings)
    }

    /// What the page needs: every theme, with all its colours unless it
    /// takes those of the page.
    fn answer(&self, presets: &Value) -> Result<Value> {
        let mut themes: Vec<Value> = MATCH
            .iter()
            .map(|(name, kind)| json!({ "name": name, "builtIn": true, "match": kind }))
            .collect();
        for (name, colours) in presets.as_object().context("the built-in themes")? {
            themes.push(json!({ "name": name, "builtIn": true, "colors": colours }));
        }
        for (name, theme) in &self.themes {
            let mut colours = presets[theme.extends.as_deref().unwrap_or(BASE)].clone();
            let mut own = serde_json::to_value(theme)?;
            own.as_object_mut().map(|own| own.remove("extends"));
            merge(&mut colours, own);
            themes.push(json!({ "name": name, "builtIn": false, "colors": colours }));
        }
        let mut answer = serde_json::to_value(self)?;
        answer["theme"] = json!(self.theme.as_deref().unwrap_or(MATCH[0].0));
        answer["themes"] = json!(themes);
        Ok(answer)
    }
}

/// A JSON merge patch (RFC 7396): null takes a setting away.
fn merge(target: &mut Value, patch: Value) {
    let Value::Object(patch) = patch else {
        *target = patch;
        return;
    };
    if !target.is_object() {
        *target = json!({});
    }
    for (name, value) in patch {
        if value.is_null() {
            target.as_object_mut().map(|target| target.remove(&name));
        } else {
            merge(&mut target[name], value);
        }
    }
}

pub struct Terminal {
    path: PathBuf,
    presets: Value,
    changing: Mutex<()>,
}

impl Terminal {
    pub fn new(home: &std::path::Path) -> Result<Self> {
        Ok(Self {
            path: std::env::var_os("BOCKER_UI_TERMINAL_PATH")
                .filter(|path| !path.is_empty())
                .map_or_else(|| home.join(NAME), PathBuf::from),
            presets: serde_json::from_str(PRESETS)?,
            changing: Mutex::new(()),
        })
    }

    fn read(&self) -> Result<Settings> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "{}".into(),
            Err(error) => {
                return Err(error).with_context(|| format!("read {}", self.path.display()));
            }
        };
        Settings::parse(&text, &self.presets)
            .with_context(|| format!("{} has a mistake", self.path.display()))
    }

    /// The settings. A mistake in the file comes with the default look, so
    /// the terminal still works.
    pub fn get(&self) -> Reply {
        let (settings, error) = match self.read() {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(format!("{error:#}"))),
        };
        match settings.answer(&self.presets) {
            Ok(mut answer) => {
                answer["path"] = json!(self.path.display().to_string());
                answer["error"] = json!(error);
                Reply::json(200, &answer)
            }
            Err(error) => Reply::error(500, format!("{error:#}")),
        }
    }

    /// Merges the page's change into the file.
    pub fn change(&self, body: &[u8]) -> Reply {
        let Ok(patch @ Value::Object(_)) = serde_json::from_slice(body) else {
            return Reply::error(400, "the request needs a JSON object");
        };
        let _one = self.changing.lock().unwrap();
        // Never write over a file that the user is still mending.
        let before = match self.read() {
            Ok(settings) => settings,
            Err(error) => return Reply::error(409, format!("{error:#}")),
        };
        let changed = serde_json::to_value(before).map_err(anyhow::Error::from);
        let changed = changed.and_then(|mut value| {
            merge(&mut value, patch);
            Settings::parse(&value.to_string(), &self.presets)
        });
        let settings = match changed {
            Ok(settings) => settings,
            Err(error) => return Reply::error(400, format!("{error:#}")),
        };
        match self.write(&settings) {
            Ok(()) => self.get(),
            Err(error) => Reply::error(500, format!("{error:#}")),
        }
    }

    fn write(&self, settings: &Settings) -> Result<()> {
        // A link, as from a folder of dotfiles, stays a link.
        let path = std::fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            anyhow::bail!("{} isn't a file", path.display());
        };
        let mut text = serde_json::to_string_pretty(settings)?;
        text.push('\n');
        super::write_private(folder, &name.to_string_lossy(), text.as_bytes())
            .with_context(|| format!("write {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presets() -> Value {
        serde_json::from_str(PRESETS).unwrap()
    }

    #[test]
    fn built_in_themes_have_every_color() {
        let presets = presets();
        for (name, colours) in presets.as_object().unwrap() {
            let theme: Theme = serde_json::from_value(colours.clone()).unwrap();
            let count = serde_json::to_value(theme).unwrap();
            assert_eq!(count.as_object().unwrap().len(), 21, "{name}");
        }
        assert!(presets.get(BASE).is_some());
    }

    #[test]
    fn the_first_themes_take_their_colors_from_the_page() {
        let answer = Settings::default().answer(&presets()).unwrap();
        assert_eq!(answer["theme"], "Match the app");
        let first = json!({ "name": "Match the app", "builtIn": true, "match": "app" });
        assert_eq!(answer["themes"][0], first);
        assert_eq!(answer["themes"][1]["name"], "Always dark");
        assert_eq!(answer["themes"][1]["match"], "dark");
        let text = r#"{"theme":"Always dark"}"#;
        let settings = Settings::parse(text, &presets()).unwrap();
        assert_eq!(
            settings.answer(&presets()).unwrap()["theme"],
            answer["themes"][1]["name"]
        );
    }

    /// WCAG AA asks for a contrast of 4.5 between text and its background.
    #[test]
    fn the_bocker_theme_is_easy_to_read() {
        let light = |color: &Value| {
            let number = u32::from_str_radix(&color.as_str().unwrap()[1..], 16).unwrap();
            [(16, 0.2126), (8, 0.7152), (0, 0.0722)]
                .iter()
                .map(|(shift, share)| {
                    let part = f64::from(number >> shift & 255) / 255.0;
                    let even = if part <= 0.04045 {
                        part / 12.92
                    } else {
                        ((part + 0.055) / 1.055).powf(2.4)
                    };
                    even * share
                })
                .sum::<f64>()
        };
        let presets = presets();
        let theme = presets[BASE].as_object().unwrap();
        for (name, color) in theme {
            if name.contains("ackground") || name == "cursorAccent" || name == "black" {
                continue;
            }
            let ratio = (light(color) + 0.05) / (light(&theme["background"]) + 0.05);
            assert!(ratio >= 4.5, "{name}: {ratio:.1}");
        }
    }

    #[test]
    fn a_theme_fills_in_from_the_one_it_extends() {
        let text = r##"{"theme":"Mine","themes":{"Mine":{"extends":"Nord","red":"#FF0000"}}}"##;
        let answer = Settings::parse(text, &presets())
            .unwrap()
            .answer(&presets())
            .unwrap();
        let mine = answer["themes"].as_array().unwrap().last().unwrap();
        assert_eq!(answer["theme"], "Mine");
        assert_eq!(mine["builtIn"], false);
        assert_eq!(mine["colors"]["red"], "#ff0000");
        assert_eq!(
            mine["colors"]["background"],
            presets()["Nord"]["background"]
        );
        assert!(mine["colors"].get("extends").is_none());
    }

    #[test]
    fn refuses_mistakes_with_a_reason() {
        for (text, reason) in [
            ("{", "line 1"),
            (r#"{"colour":1}"#, "unknown field"),
            (r#"{"theme":"None"}"#, "no theme"),
            (r#"{"fontSize":4}"#, "8 to 40"),
            (r#"{"fontFamily":"x;} * { color: red"}"#, "font names"),
            (r#"{"cursorStyle":"round"}"#, "underline"),
            (r#"{"themes":{"Nord":{}}}"#, "built-in"),
            (r#"{"themes":{"Match the app":{}}}"#, "built-in"),
            (r#"{"themes":{"A":{"extends":"Match the app"}}}"#, "extends"),
            (r#"{"themes":{"A":{"extends":"B"}}}"#, "extends"),
            (r#"{"themes":{"A":{"red":"red"}}}"#, "#1e90ff"),
        ] {
            let error = Settings::parse(text, &presets()).err().expect(text);
            assert!(error.to_string().contains(reason), "{text}: {error}");
        }
        assert!(Settings::parse("\u{feff}{}", &presets()).is_ok());
    }
}
