//! The boxes in front of the window: questions for a key or a name, errors and the licenses.

use std::path::PathBuf;

use kbvm::Keysym;

use super::Id;
use super::app::App;
use super::profiles::{self, LONGEST_NAME};
use super::scene::Field;
use super::slots::Target;
use super::window::Key;
use crate::carry::{self, Chosen};
use crate::codes::{LAST_BUTTON, LAST_KEY, LEFT, Mods};
use crate::hotkey::{Hotkey, Press, key_names, shown};
use crate::words::Words;

const LICENSES: &str = include_str!("../../assets/licenses.txt");
pub const TOUR: usize = 3; // pages of the welcome screen

/// The license of this app, or those of its parts. The file has both, with a line of these before every title.
pub fn licenses(own: bool) -> &'static str {
    const LINE: &str = "==============================================================================";
    let next = LICENSES.match_indices(LINE).nth(2).map_or(0, |(at, _)| at);
    let (first, rest) = LICENSES.split_at(next);
    if own { first } else { rest }
}

/// A question that waits for a key. Every key of the keyboard will do, Esc and Enter as well.
pub struct Question {
    pub said: Words,
    /// Ctrl, Shift, Alt or Super, while it is down and nothing else was pressed.
    lone: u16,
}

/// What is done when the user says yes.
pub enum Wish {
    /// To save the settings over this file.
    Replace(PathBuf),
    /// To take over these settings from this file.
    Load(PathBuf, Chosen),
    /// To delete the profile with this number.
    Forget(u32),
}

pub enum Dialog {
    /// Which key starts and stops.
    Hotkey(Question),
    /// Which key switches to the profile with this number.
    Switch(u32, Question),
    /// Which key or button is pressed again and again, and where it belongs.
    Press(Target, Question),
    /// A name for the profile with this number, or for a new one.
    Name(Option<u32>, Words),
    Message(Words),
    Sure(Wish),
    /// That of this app or those of its parts, and how far it is scrolled, in lines.
    Licenses(bool, i32),
    /// The page, and how far it is scrolled.
    Welcome(usize, i32),
}

const HINT: &str = later!("If a key does nothing here, your desktop keeps it for itself.");

impl Dialog {
    pub fn hotkey() -> Dialog {
        Dialog::Hotkey(Question { said: HINT.into(), lone: 0 })
    }

    pub fn switch(number: u32) -> Dialog {
        Dialog::Switch(number, Question { said: HINT.into(), lone: 0 })
    }

    pub fn press(place: Target) -> Dialog {
        Dialog::Press(place, Question { said: HINT.into(), lone: 0 })
    }

    pub fn licenses() -> Dialog {
        Dialog::Licenses(true, 0)
    }

    /// The question, if this waits for a key.
    fn question(&mut self) -> Option<&mut Question> {
        match self {
            Dialog::Hotkey(question) | Dialog::Switch(_, question) | Dialog::Press(_, question) => Some(question),
            _ => None,
        }
    }

    /// Whether this waits for a key.
    pub fn is_question(&self) -> bool {
        matches!(self, Dialog::Hotkey(_) | Dialog::Switch(..) | Dialog::Press(..))
    }

    pub fn title(&self) -> &'static str {
        match self {
            Dialog::Hotkey(_) | Dialog::Switch(..) => tr!("Hotkey"),
            Dialog::Name(..) => tr!("Profile"),
            Dialog::Press(..) => tr!("Key or button"),
            Dialog::Message(_) | Dialog::Sure(_) => "Tux Clicker",
            Dialog::Licenses(..) => tr!("Licenses"),
            Dialog::Welcome(..) => tr!("Welcome"),
        }
    }
}

impl App {
    pub fn say_in_dialog(&mut self, words: Words) {
        if let Some(question) = self.dialog.as_mut().and_then(Dialog::question) {
            question.said = words;
        }
        self.dirty = true;
    }

    /// A key, while a question waits for one. Says whether one does.
    pub fn answer(&mut self, key: &Key) -> bool {
        let Some(question) = self.dialog.as_mut().and_then(Dialog::question) else { return false };
        if key.again {
            return true;
        }
        let is_mod = Mods::of_key(key.code).is_some();
        let lone = if !key.down {
            if question.lone != key.code {
                return true;
            }
            true
        } else {
            question.lone = if is_mod && question.lone == 0 { key.code } else { 0 };
            if question.lone != 0 || is_mod {
                return true; // it may be on the way to another key
            }
            false
        };
        if !(1..=LAST_KEY).contains(&key.code) {
            self.say_in_dialog(later!("This key can't be used. Take another one.").into());
            return true;
        }
        let (name, sign) = key_names(key.code, key.sign, |c| self.has_letter(c));
        self.chosen(Hotkey { code: key.code, key: name, mods: if lone { Mods(0) } else { key.mods }, sign });
        true
    }

    /// The hotkey was pressed as the answer to what should be pressed again and again.
    pub fn say_that_it_stops(&mut self) {
        self.say_in_dialog(say!("{key} starts and stops, so it can't be pressed again and again as well. Take another key.", key = self.control.shown_key()));
    }

    /// Opens a box in front. first: what has the keyboard there.
    pub fn put_in_front(&mut self, dialog: Dialog, first: Option<Id>) {
        if self.dialog.replace(dialog).is_none() {
            self.before = self.hands.focus;
        }
        self.focus(first);
    }

    /// Ends the box in front, and gives the keyboard back to what had it before.
    pub fn leave(&mut self) {
        let Some(dialog) = self.dialog.take() else { return };
        if let Dialog::Welcome(..) = dialog {
            self.theme.welcomed = true;
            self.theme.save();
        }
        let before = self.before.take();
        self.focus(before);
    }

    /// Asks whether to do this.
    pub fn ask(&mut self, wish: Wish) {
        let first = if matches!(wish, Wish::Load(..)) { Id::Yes } else { Id::Leave };
        self.put_in_front(Dialog::Sure(wish), Some(first));
    }

    /// The answer was yes.
    pub fn agree(&mut self) {
        let Some(Dialog::Sure(wish)) = self.dialog.take_if(|dialog| matches!(dialog, Dialog::Sure(_))) else { return };
        let before = self.before.take();
        self.focus(before);
        match wish {
            Wish::Replace(path) => {
                self.carrying = true;
                carry::save_to(&self.post, path, self.settings_as_text());
            }
            Wish::Load(_, chosen) => self.take_over(&chosen),
            Wish::Forget(number) => self.forget_profile(number),
        }
    }

    /// Opens the welcome screen.
    pub fn show_tour(&mut self) {
        self.put_in_front(Dialog::Welcome(0, 0), Some(Id::Turn(true)));
    }

    /// Asks for the name of a profile, or for that of a new one.
    pub fn ask_for_name(&mut self, number: Option<u32>) {
        let name = number.and_then(|number| self.profiles.get(number)).map_or_else(|| self.profiles.free_name(), |one| one.name.clone());
        self.fields.insert(Id::Name, Field::name(&name, LONGEST_NAME));
        self.put_in_front(Dialog::Name(number, Words::default()), Some(Id::Name));
    }

    /// The name was typed.
    pub fn take_name(&mut self) {
        let Some(Dialog::Name(number, said)) = &mut self.dialog else { return };
        let (number, name) = (*number, profiles::fitting(self.fields.get(&Id::Name).map_or("", |field| &field.text)));
        self.dirty = true;
        if name.is_empty() {
            *said = later!("It needs a name.").into();
            return;
        }
        if self.profiles.find(&name).is_some_and(|other| Some(other) != number) {
            *said = say!("There is already a profile {name}.", name = name);
            return;
        }
        self.leave();
        self.name_profile(number, name);
    }

    /// Why this key can't be a hotkey, if it can't. mine: the profile that it is for, or 0 for the clicks.
    fn taken(&self, key: &Hotkey, mine: u32) -> Option<Words> {
        if mine > 0 && key.same(&self.control.hotkey) {
            return Some(say!("{key} starts and stops the clicks. Take another key.", key = key.shown()));
        }
        if let Some(other) = self.profiles.all.iter().find(|one| one.number != mine && one.key.as_ref().is_some_and(|other| other.same(key))) {
            return Some(say!("{key} switches to the profile {name}. Take another key.", key = key.shown(), name = other.name));
        }
        if self.outputs().iter().any(|output| output.code == key.code) {
            return Some(say!("{key} is what gets pressed again and again. It can't stop that as well, so take another key.", key = shown(&key.key)));
        }
        let other = self.profiles.presses(key.code, &self.hotkeys())?;
        Some(say!("The profile {name} presses {key} again and again. Take another key.", key = shown(&key.key), name = other))
    }

    fn chosen(&mut self, key: Hotkey) {
        let mine = match self.dialog {
            Some(Dialog::Press(place, _)) => {
                if key.code == self.control.hotkey.code {
                    self.say_that_it_stops();
                } else if let Some(other) = self.profiles.all.iter().find(|one| one.key.as_ref().is_some_and(|other| other.code == key.code)) {
                    self.say_in_dialog(say!("{key} switches to the profile {name}. Take another key.", key = shown(&key.key), name = other.name));
                } else {
                    self.take(place, Press { code: key.code, name: key.key });
                    self.leave();
                }
                return;
            }
            Some(Dialog::Switch(number, _)) => number,
            _ => 0,
        };
        if let Some(why) = self.taken(&key, mine) {
            self.say_in_dialog(why);
            return;
        }
        if mine > 0 {
            self.set_switch(mine, Some(key));
        } else if key != self.control.hotkey || self.control.key_way().is_none() {
            self.control.set_hotkey(key);
        }
        self.leave();
    }

    /// A mouse button on the question. Says whether that was an answer.
    pub fn answer_button(&mut self, code: u16) -> bool {
        let Some(Dialog::Press(place, _)) = self.dialog else { return false };
        let wanted = (LEFT..=LAST_BUTTON).contains(&code);
        if wanted {
            self.take(place, Press::button(code));
            self.leave();
        }
        wanted
    }

    fn take(&mut self, place: Target, press: Press) {
        self.slots.choose(place, press);
        self.read_waits();
        self.recount();
    }
}

/// Keys that end a message.
pub fn leaves(sign: Keysym) -> bool {
    matches!(sign.0, 0xff1b | 0xff0d | 0xff8d | 0x20) // Esc, Return, Enter and Space
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_licenses_are_split_after_our_own() {
        let (own, parts) = (licenses(true), licenses(false));
        assert!(own.contains("Tux Clicker: GNU General Public License") && own.trim_end().ends_with("<https://www.gnu.org/licenses/why-not-lgpl.html>."), "{}", &own[own.len() - 200..]);
        assert!(parts.contains("Inter") && !parts.contains("Tux Clicker: GNU"));
    }
}
