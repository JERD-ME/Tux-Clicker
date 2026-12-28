//! The settings in one file, for another PC or for later. The user chooses it in a window of the desktop. Where the desktop has none, it is a file in the
//! user's own folder.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::base::{Msg, Post, Res, Trouble, failed};
use crate::portal;
use crate::settings::{Kept, folder, home};
use crate::ui::{PLAN, tidy};
use crate::words::Words;

const APP: &str = "Tux Clicker";
const FORM: u64 = 1;
const LARGEST: u64 = 1 << 20;
const NAME: &str = "tux-clicker-settings.json";
/// Where the settings of before are kept when others are loaded, beside those of the app.
pub const BEFORE: &str = "settings-before.json";

/// What goes along. All others are about this PC, such as the ways to click and what the desktop allowed, or about today, such as what GitHub said.
const LOOK: [&str; 4] = ["text-size", "sounds", "language", "updates-daily"];
/// Beside the choices for the clicks, which are those of the profile in use.
const HOTKEYS: [&str; 3] = ["hotkey", "profiles", "profile"];

fn clicks() -> Vec<&'static str> {
    PLAN.into_iter().chain(HOTKEYS).collect()
}

/// How long the value of a setting can be: the lists have a line for each of their parts.
fn longest(name: &str) -> usize {
    match name {
        "profiles" => 200_000,
        "sequence" => 5_000,
        _ => 500,
    }
}

/// The names and values out of such a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Chosen {
    look: Vec<(&'static str, String)>,
    clicks: Vec<(&'static str, String)>,
}

/// What came of it.
pub enum News {
    /// The window of the desktop was closed without a choice.
    Nothing,
    Saved(PathBuf),
    /// There is a file already, and nobody was asked about it yet.
    Taken(PathBuf),
    /// This is in the file.
    Found(PathBuf, Chosen),
    NotSaved(Words),
    NotLoaded(Words),
}

pub fn before() -> PathBuf {
    folder("XDG_CONFIG_HOME", ".config").join("tux-clicker").join(BEFORE)
}

/// The settings as the text of a file.
pub fn written(look: &Kept, clicks: &Kept) -> String {
    let some = |kept: &Kept, names: &[&str]| -> Map<String, Value> { names.iter().filter(|name| !kept.get(name).is_empty()).map(|name| (name.to_string(), kept.get(name).into())).collect() };
    format!("{:#}\n", json!({"app": APP, "form": FORM, "look": some(look, &LOOK), "clicks": some(clicks, &self::clicks())}))
}

fn read(path: &Path) -> Res<Chosen> {
    let about = std::fs::metadata(path)?;
    if !about.is_file() || about.len() > LARGEST {
        return failed("This isn't a file with the settings of this app.");
    }
    understood(&String::from_utf8_lossy(&std::fs::read(path)?))
}

fn understood(text: &str) -> Res<Chosen> {
    let all: Value = serde_json::from_str(text).unwrap_or_default();
    let (Some(look), Some(clicks), true) = (all["look"].as_object(), all["clicks"].as_object(), all["app"] == APP) else {
        return failed("This isn't a file with the settings of this app.");
    };
    if all["form"].as_u64().is_none_or(|form| form > FORM) {
        return failed("It was saved by a newer version of the app.");
    }
    let kept = |all: &Map<String, Value>| Kept::of(&all.iter().filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string()))).collect::<Vec<_>>());
    let (mut look, clicks) = (kept(look), kept(clicks));
    tidy(&mut look);
    let some = |kept: &Kept, names: &[&'static str]| names.iter().map(|name| (*name, kept.get(name).to_string())).filter(|(name, value)| !value.is_empty() && value.len() < longest(name)).collect();
    Ok(Chosen { look: some(&look, &LOOK), clicks: some(&clicks, &self::clicks()) })
}

impl Chosen {
    /// Makes the settings the same as in the file. What isn't in it was never changed there. They still have to be saved.
    pub fn apply(&self, look: &mut Kept, clicks: &mut Kept) {
        for (kept, names, new) in [(look, &LOOK[..], &self.look), (clicks, &self::clicks()[..], &self.clicks)] {
            for name in names {
                match new.iter().find(|one| one.0 == *name) {
                    Some((_, value)) => kept.set(name, value),
                    None => kept.forget(name),
                }
            }
        }
    }
}

fn write(path: &Path, text: &str) -> News {
    match std::fs::write(path, text) {
        Ok(()) => News::Saved(path.into()),
        Err(e) => News::NotSaved(Trouble::from(e).words()),
    }
}

/// Runs in a thread of its own, because the user can take their time.
fn aside(post: &Post, work: impl FnOnce() -> News + Send + 'static) {
    let post = post.clone();
    std::thread::spawn(move || post.send(Msg::Carried(work())));
}

/// Asks where to save this, and does it. window: ours, as the portal calls it.
pub fn save(post: &Post, window: String, text: String) {
    let title = tr!("Save the settings to a file");
    aside(post, move || match portal::choose_file(&window, title, Some(NAME), &home()) {
        Ok(Some(path)) => write(&path, &text), // the desktop has asked about a file that is there already
        Ok(None) => News::Nothing,
        Err(_) => {
            let path = home().join(NAME);
            if path.symlink_metadata().is_ok() { News::Taken(path) } else { write(&path, &text) }
        }
    });
}

/// Saves it there, whatever is there now.
pub fn save_to(post: &Post, path: PathBuf, text: String) {
    aside(post, move || write(&path, &text));
}

/// Asks for a file, and reads it. Nothing is changed yet.
pub fn load(post: &Post, window: String) {
    let title = tr!("Load settings from a file");
    aside(post, move || {
        let path = match portal::choose_file(&window, title, None, &home()) {
            Ok(Some(path)) => path,
            Ok(None) => return News::Nothing,
            Err(_) => home().join(NAME),
        };
        if !path.exists() {
            return News::NotLoaded(say!("There is no file {file}.", file = path.display()));
        }
        match read(&path) {
            Ok(chosen) => News::Found(path, chosen),
            Err(e) => News::NotLoaded(e.words()),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hold;

    #[test]
    fn to_another_pc_and_back() {
        let [look, clicks, other_look, other_clicks] = [(); 4].map(|()| Kept::open("no-such-file-for-the-tests"));
        let (mut look, mut clicks, mut other_look, mut other_clicks) = (hold(&look), hold(&clicks), hold(&other_look), hold(&other_clicks));
        for (name, value) in [("text-size", "24"), ("language", "de"), ("updates-asked", "17")] {
            look.set(name, value);
        }
        for (name, value) in [("milliseconds", "25"), ("hotkey", r#"{"code": 66, "key": "F8", "mods": ["Ctrl"]}"#), ("portal-token", "secret"), ("click-way", "x11")] {
            clicks.set(name, value);
        }
        let text = written(&look, &clicks);
        assert!(!text.contains("secret") && !text.contains("x11") && !text.contains("17"), "{text}");
        let chosen = understood(&text).unwrap();
        for (name, value) in [("sounds", "no"), ("welcomed", "yes")] {
            other_look.set(name, value);
        }
        other_clicks.set("portal-token", "mine");
        for name in LOOK.iter().filter(|name| **name != "sounds") {
            other_look.set(name, "x");
        }
        chosen.apply(&mut other_look, &mut other_clicks);
        assert_eq!((other_look.get("text-size"), other_look.get("language"), other_look.get("sounds"), other_look.get("welcomed")), ("24", "de", "", "yes"));
        assert_eq!((other_clicks.get("milliseconds"), other_clicks.get("hotkey"), other_clicks.get("portal-token")), ("25", clicks.get("hotkey"), "mine"));
    }

    #[test]
    fn something_else_changes_nothing() {
        let why = |text: &str| understood(text).unwrap_err().words().english();
        for text in ["", "{", "[]", r#"{"app": "Tux Crew", "form": 1, "look": {}, "clicks": {}}"#, r#"{"app": "Tux Clicker", "form": 1, "look": 3, "clicks": {}}"#] {
            assert!(why(text).starts_with("This isn't a file"), "{text}");
        }
        assert!(why(r#"{"app": "Tux Clicker", "form": 2, "look": {}, "clicks": {}}"#).contains("newer version"));
        let odd = understood(r#"{"app": "Tux Clicker", "form": 1, "look": {"text-size": 3, "language": "fr", "welcomed": "no"}, "clicks": {"portal-token": "x"}}"#).unwrap();
        assert_eq!((odd.look, odd.clicks), (vec![("language", "fr".to_string())], vec![]));
    }

    #[test]
    fn a_file_of_another_version_is_understood() {
        let file = |look: Value| understood(&json!({"app": APP, "form": 1, "look": look, "clicks": {"milliseconds": "40"}}).to_string()).unwrap();
        let one = file(json!({"retro-look": "yes", "colour": "amber", "text-size": "28", "text-size-plain": "16", "screen-effects": "strong", "terminal-sounds": "no"}));
        assert_eq!(one.look, [("text-size", "28".to_string()), ("sounds", "no".to_string())]);
        let other = file(json!({"retro-look": "no", "text-size": "28", "text-size-plain": "16", "startup-screen": "no", "language": "es"}));
        assert_eq!(other.look, [("text-size", "16".to_string()), ("language", "es".to_string())]);
        assert_eq!(other.clicks, [("milliseconds", "40".to_string())]);
    }
}
