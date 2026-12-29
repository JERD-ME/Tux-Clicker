//! Which keys start and stop and switch, what keys are called, and what gets pressed.

use std::fmt;

use kbvm::Keysym;
use serde_json::{Value, json};

use crate::codes::{ALT, CTRL, EXTRA, F6, LAST_BUTTON, LAST_KEY, LEFT, MIDDLE, MODIFIERS, Mods, RIGHT, SHIFT, SIDE, SUPER, is_key};
use crate::words::tr;

const LONE: [(u16, &str); 8] = [(29, later!("Left Ctrl")), (97, later!("Right Ctrl")), (42, later!("Left Shift")), (54, later!("Right Shift")), (56, later!("Left Alt")), (100, later!("Right Alt")), (125, later!("Left Super")), (126, later!("Right Super"))];

/// The keys of the number pad: what is on them, and what X11 and the desktop portal call that, after "KP_".
pub const KEYPAD: [(u16, &str, &str); 16] = [
    (71, "7", "7"),
    (72, "8", "8"),
    (73, "9", "9"),
    (74, "-", "Subtract"),
    (75, "4", "4"),
    (76, "5", "5"),
    (77, "6", "6"),
    (78, "+", "Add"),
    (79, "1", "1"),
    (80, "2", "2"),
    (81, "3", "3"),
    (82, "0", "0"),
    (83, ".", "Decimal"),
    (96, "Enter", "Enter"),
    (98, "/", "Divide"),
    (55, "*", "Multiply"),
];

/// Keys with a name of their own: the number of what is on them, what they are called here, and what X11 and the desktop portal call them.
pub const XKB: [(u32, &str, &str); 23] = [
    (0x20, later!("Space"), "space"),
    (0xff0d, later!("Return"), "Return"),
    (0xff8d, later!("Enter"), "KP_Enter"),
    (0xff08, later!("Backspace"), "BackSpace"),
    (0xff09, "Tab", "Tab"),
    (0xffff, later!("Del"), "Delete"),
    (0xff63, later!("Ins"), "Insert"),
    (0xff55, later!("PgUp"), "Page_Up"),
    (0xff56, later!("PgDown"), "Page_Down"),
    (0xff51, "Left", "Left"),
    (0xff52, "Up", "Up"),
    (0xff53, "Right", "Right"),
    (0xff54, "Down", "Down"),
    (0xff50, later!("Home"), "Home"),
    (0xff57, later!("End"), "End"),
    (0xff13, later!("Pause"), "Pause"),
    (0xff14, later!("ScrollLock"), "Scroll_Lock"),
    (0xff61, later!("Print"), "Print"),
    (0xff15, "SysReq", "Sys_Req"),
    (0xff67, later!("Menu"), "Menu"),
    (0xff1b, later!("Esc"), "Escape"),
    (0xffe5, later!("CapsLock"), "Caps_Lock"),
    (0xff7f, "NumLock", "Num_Lock"),
];

const TYPING: [&str; 15] = ["Space", "Return", "Enter", "Backspace", "Tab", "Del", "Left", "Right", "Up", "Down", "Home", "End", "PgUp", "PgDown", "Esc"];

pub fn button_name(code: u16) -> String {
    match code {
        LEFT => later!("Left button").into(),
        RIGHT => later!("Right button").into(),
        MIDDLE => later!("Middle button").into(),
        SIDE => later!("Back button").into(),
        EXTRA => later!("Forward button").into(),
        _ => format!("Mouse button {}", code - LEFT + 1),
    }
}

/// What a key or a button is called in the language of the user, such as Strg+Leertaste. The settings and the desktops only know the English names.
pub fn shown(name: &str) -> String {
    for (_, one, _) in MODIFIERS {
        if let Some(rest) = name.strip_prefix(one).and_then(|rest| rest.strip_prefix('+')).filter(|rest| !rest.is_empty()) {
            return format!("{}+{}", tr(one), shown(rest));
        }
    }
    match name {
        "Left" => tr!("Left arrow").into(),
        "Right" => tr!("Right arrow").into(),
        "Up" => tr!("Up arrow").into(),
        "Down" => tr!("Down arrow").into(),
        _ => match (name.strip_prefix("Key "), name.strip_prefix("Mouse button ")) {
            (Some(n), _) => tr!("Key {n}", n = n),
            (_, Some(n)) => tr!("Mouse button {n}", n = n),
            _ => tr(name).into(),
        },
    }
}

/// What to call a key here, and in the desktop portal. sign: what is on it, without Shift. shown: whether our font has this letter.
pub fn key_names(code: u16, sign: Keysym, shown: impl Fn(char) -> bool) -> (String, String) {
    if let Some((_, name)) = LONE.iter().find(|(lone, _)| *lone == code) {
        return (name.to_string(), String::new());
    }
    if let Some((_, name, xkb)) = KEYPAD.iter().find(|(pad, ..)| *pad == code) {
        return (format!("Num {name}"), format!("KP_{xkb}"));
    }
    let sign = if sign.0 == 0xfe20 { Keysym(0xff09) } else { sign }; // Shift+Tab has a sign of its own
    if let Some((_, name, xkb)) = XKB.iter().find(|(number, ..)| *number == sign.0) {
        return (name.to_string(), xkb.to_string());
    }
    if sign.0 == 0 {
        return (format!("Key {code}"), String::new()); // there is nothing on it
    }
    let xkb = sign.to_lowercase().name().unwrap_or_default();
    if let Some(letter) = sign.char().filter(|c| !c.is_control() && !c.is_whitespace()) {
        let mut large = letter.to_uppercase();
        let large = if large.len() == 1 { large.next().unwrap_or(letter) } else { letter }; // the large ß has two letters
        if shown(large) {
            return (large.to_string(), xkb.into());
        }
    }
    let xkb = sign.name().unwrap_or(xkb);
    let name = xkb.trim_start_matches("XF86");
    (if name.is_empty() { format!("Key {code}") } else { name.into() }, xkb.into())
}

/// What happened to a key that is listened for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stroke {
    Down,
    Up,
    /// It is still down, although it seemed to be let go.
    Still,
}

/// What the user does to have the clicks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Hold {
    /// They press the hotkey to start them, and once more to stop them.
    #[default]
    Never,
    /// They hold the hotkey down.
    Key,
    /// They hold this mouse button down. The hotkey switches that on and off.
    Button(u16),
}

/// A key to listen for, and what it is for: 0 for the clicks, or the number of the profile that it switches to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wanted {
    pub what: u32,
    pub code: u16,
    pub mods: Mods,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hotkey {
    /// Its place on the keyboard, as the kernel counts.
    pub code: u16,
    /// What is on it.
    pub key: String,
    pub mods: Mods,
    /// What the desktop portal calls it.
    pub sign: String,
}

impl Default for Hotkey {
    fn default() -> Hotkey {
        Hotkey { code: F6, key: "F6".into(), mods: Mods(0), sign: String::new() }
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for name in self.mods.names() {
            write!(f, "{name}+")?;
        }
        f.write_str(&self.key)
    }
}

impl Hotkey {
    pub fn shown(&self) -> String {
        shown(&self.to_string())
    }

    /// Ctrl, Shift, Alt or Super with no other key. Desktops don't listen for that.
    pub fn lone(&self) -> bool {
        Mods::of_key(self.code).is_some()
    }

    /// As the desktop portal wants it, see the "shortcuts" specification of freedesktop.org.
    pub fn trigger(&self) -> String {
        let mods = [(CTRL, "CTRL+"), (SHIFT, "SHIFT+"), (ALT, "ALT+"), (SUPER, "LOGO+")];
        let sign = if !self.sign.is_empty() {
            self.sign.clone()
        } else if let Some((.., xkb)) = XKB.iter().find(|(_, name, _)| *name == self.key) {
            xkb.to_string()
        } else if self.key.chars().count() > 1 {
            self.key.clone()
        } else {
            self.key.to_lowercase()
        };
        mods.iter().filter(|(one, _)| self.mods.has(*one)).map(|(_, name)| *name).collect::<String>() + &sign
    }

    pub fn dump(&self) -> String {
        json!({"code": self.code, "key": self.key, "mods": self.mods.names().collect::<Vec<_>>(), "sign": self.sign}).to_string()
    }

    pub fn read(text: &str) -> Option<Hotkey> {
        let d: Value = serde_json::from_str(text).ok()?;
        let (code, key) = (u16::try_from(d["code"].as_u64()?).ok()?, d["key"].as_str()?);
        let mods = Mods::from_names(d["mods"].as_array()?.iter().filter_map(|m| m.as_str()));
        let fine = (1..=LAST_KEY).contains(&code) && !key.is_empty();
        fine.then(|| Hotkey { code, key: key.chars().take(40).collect(), mods, sign: d["sign"].as_str().unwrap_or("").into() })
    }

    /// The same, or the usual one.
    pub fn load(text: &str) -> Hotkey {
        Hotkey::read(text).unwrap_or_default()
    }

    pub fn wanted(&self, what: u32) -> Wanted {
        Wanted { what, code: self.code, mods: self.mods }
    }

    /// Whether it is the same key with the same modifiers, whatever is on it.
    pub fn same(&self, other: &Hotkey) -> bool {
        self.code == other.code && self.mods == other.mods
    }

    /// What the user has to know about this one, or nothing.
    pub fn price(&self) -> String {
        if self.lone() {
            return tr!("{key} then also starts and stops the clicks when you use it together with another key.", key = self.shown());
        }
        let types = self.key.chars().count() == 1 || TYPING.contains(&self.key.as_str()) || self.key.starts_with("Num ");
        if types && !(self.mods.has(CTRL) || self.mods.has(ALT) || self.mods.has(SUPER)) { tr!("While Tux Clicker is open, you can't type {key} in other programs.", key = self.shown()) } else { String::new() }
    }
}

/// A key or a mouse button that is to be pressed again and again.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub code: u16,
    pub name: String,
}

impl Press {
    pub fn button(code: u16) -> Press {
        Press { code, name: button_name(code) }
    }

    /// Nothing, where there is no such key or button.
    pub fn of(code: Option<u64>, name: Option<&str>) -> Option<Press> {
        let (code, name) = (u16::try_from(code?).ok()?, name?);
        let fine = !name.is_empty() && ((1..=LAST_KEY).contains(&code) || (LEFT..=LAST_BUTTON).contains(&code));
        fine.then(|| Press { code, name: name.chars().take(40).collect() })
    }

    pub fn is_key(&self) -> bool {
        is_key(self.code)
    }

    pub fn dump(&self) -> String {
        json!({"code": self.code, "name": self.name}).to_string()
    }

    pub fn load(text: &str) -> Option<Press> {
        let d: Value = serde_json::from_str(text).ok()?;
        Press::of(d["code"].as_u64(), d["name"].as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(code: u16, sign: u32) -> (String, String) {
        key_names(code, Keysym(sign), |c| c.is_ascii() || c == 'Ü')
    }

    #[test]
    fn keys_are_called_by_what_is_on_them() {
        let both = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(names(64, 0xffc3), both("F6", "F6"));
        assert_eq!(names(16, 0x71), both("Q", "q"));
        assert_eq!(names(57, 0x20), both("Space", "space"));
        assert_eq!(names(104, 0xff55), both("PgUp", "Page_Up"));
        assert_eq!(names(97, 0xffe4), both("Right Ctrl", ""));
        assert_eq!(names(76, 0xffb5), both("Num 5", "KP_5"));
        assert_eq!(names(51, 0x2c), both(",", "comma"));
        assert_eq!(names(26, 0xfc), both("Ü", "udiaeresis"));
        assert_eq!(names(30, 0x6c6), both("Cyrillic_ef", "Cyrillic_ef"));
        assert_eq!(names(115, 0x1008ff13), both("AudioRaiseVolume", "XF86AudioRaiseVolume"));
        assert_eq!(names(200, 0), both("Key 200", ""));
    }

    #[test]
    fn keys_are_shown_by_names_that_can_be_translated() {
        let all = ["Ctrl+Shift+Space", "Left", "Num +", "+", "Ctrl++", "Key 200", "Mouse button 6", "Left button", "F6"];
        assert_eq!(all.map(shown), ["Ctrl+Shift+Space", "Left arrow", "Num +", "+", "Ctrl++", "Key 200", "Mouse button 6", "Left button", "F6"]);
    }

    #[test]
    fn a_hotkey_is_kept_and_the_portal_gets_its_name() {
        let key = Hotkey { code: 16, key: "Q".into(), mods: Mods(CTRL.0 | ALT.0), sign: "q".into() };
        assert_eq!(Hotkey::load(&key.dump()), key);
        assert_eq!((key.to_string().as_str(), key.trigger().as_str()), ("Ctrl+Alt+Q", "CTRL+ALT+q"));
        assert_eq!(Hotkey::load("nonsense"), Hotkey::default());
        assert_eq!(Hotkey::load(r#"{"code": 119, "key": "Pause", "mods": []}"#).trigger(), "Pause");
        assert!(key.price().is_empty() && Hotkey { mods: SHIFT, ..key }.price().contains("Shift+Q"));
        assert_eq!(Press::load(r#"{"code": 275, "name": "Back button"}"#), Some(Press::button(SIDE)));
        assert_eq!(Press::load(r#"{"code": 260, "name": "x"}"#), None);
    }
}
