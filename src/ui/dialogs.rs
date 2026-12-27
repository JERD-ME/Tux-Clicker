//! The boxes in front of the window: questions for a key, errors and the licenses.

use std::path::PathBuf;

use kbvm::Keysym;

use super::Id;
use super::app::App;
use super::slots::{OTHER, Slot};
use super::window::Key;
use crate::carry::{self, Chosen};
use crate::codes::{LAST_BUTTON, LAST_KEY, LEFT, Mods};
use crate::hotkey::{Hotkey, Press, key_names, shown};
use crate::words::Words;

const LICENSES: &str = include_str!("../../assets/licenses.txt");
pub const TOUR: usize = 4; // pages of the welcome screen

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
}

pub enum Dialog {
    /// Which key starts and stops.
    Hotkey(Question),
    /// Which key or button is pressed again and again, as the first or the second one (0 or 1).
    Press(u8, Question),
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

    pub fn press(which: u8) -> Dialog {
        Dialog::Press(which, Question { said: HINT.into(), lone: 0 })
    }

    pub fn licenses() -> Dialog {
        Dialog::Licenses(true, 0)
    }

    /// The hotkey so far was pressed. Whether this is a question for a key, which that has to do with.
    pub fn hotkey_pressed(&mut self) -> bool {
        matches!(self, Dialog::Hotkey(_) | Dialog::Press(..))
    }

    pub fn title(&self) -> &'static str {
        match self {
            Dialog::Hotkey(_) => tr!("HOTKEY"),
            Dialog::Press(..) => tr!("KEY OR BUTTON"),
            Dialog::Message(_) | Dialog::Sure(_) => "TUX CLICKER",
            Dialog::Licenses(..) => tr!("LICENSES"),
            Dialog::Welcome(..) => tr!("WELCOME"),
        }
    }
}

impl App {
    pub fn say_in_dialog(&mut self, words: Words) {
        if let Some(Dialog::Hotkey(question) | Dialog::Press(_, question)) = &mut self.dialog {
            question.said = words;
        }
        self.dirty = true;
    }

    /// A key, while a question waits for one. Says whether one does.
    pub fn answer(&mut self, key: &Key) -> bool {
        let Some(Dialog::Hotkey(question) | Dialog::Press(_, question)) = &mut self.dialog else { return false };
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
        let first = if matches!(wish, Wish::Replace(_)) { Id::Leave } else { Id::Yes };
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
        }
    }

    /// Opens the welcome screen.
    pub fn show_tour(&mut self) {
        self.put_in_front(Dialog::Welcome(0, 0), Some(Id::Turn(true)));
    }

    fn chosen(&mut self, key: Hotkey) {
        if let Some(Dialog::Press(which, _)) = self.dialog {
            if key.code == self.control.hotkey.code {
                self.say_that_it_stops();
                return;
            }
            self.take(which, Press { code: key.code, name: key.key });
        } else {
            if self.outputs().iter().any(|output| output.code == key.code) {
                self.say_in_dialog(say!("{key} is what gets pressed again and again. It can't stop that as well, so take another key.", key = shown(&key.key)));
                return;
            }
            if key != self.control.hotkey || self.control.key_way().is_none() {
                self.control.set_hotkey(key);
            }
        }
        self.leave();
    }

    /// A mouse button on the question. Says whether that was an answer.
    pub fn answer_button(&mut self, code: u16) -> bool {
        let Some(Dialog::Press(which, _)) = self.dialog else { return false };
        let wanted = (LEFT..=LAST_BUTTON).contains(&code);
        if wanted {
            self.take(which, Press::button(code));
            self.leave();
        }
        wanted
    }

    fn take(&mut self, which: u8, press: Press) {
        self.slots.choose(which, Slot { button: OTHER, own: Some(press) });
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
        assert!(parts.contains("VT323") && !parts.contains("Tux Clicker: GNU"));
    }
}
