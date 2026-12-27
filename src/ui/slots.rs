//! What gets pressed again and again: one key or mouse button, or two in turn. The two are never the same, or there would be nothing to alternate.

use crate::clicks::Turns;
use crate::codes::{LEFT, MIDDLE, RIGHT};
use crate::hotkey::Press;
use crate::settings::Kept;

pub const OTHER: u16 = 0; // among the buttons: the key or button that the user chose
const NAMES: [(&str, &str); 2] = [("button", "press"), ("second-button", "second-press")]; // in the settings

#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    /// One of the usual three, or OTHER.
    pub button: u16,
    /// The key or button of their own. It is remembered while one of the usual three is chosen.
    pub own: Option<Press>,
}

impl Slot {
    pub fn output(&self) -> Press {
        match (self.button, &self.own) {
            (OTHER, Some(press)) => press.clone(),
            (OTHER, None) => Press::button(LEFT),
            (code, _) => Press::button(code),
        }
    }
}

pub struct Slots {
    pub both: [Slot; 2],
    /// Without it, only the first one is pressed.
    pub alternate: bool,
}

impl Default for Slots {
    fn default() -> Slots {
        Slots { both: [LEFT, RIGHT].map(|button| Slot { button, own: None }), alternate: false }
    }
}

impl Slots {
    /// hotkey: the key that starts and stops. It can't be one of them, whatever the settings say.
    pub fn load(kept: &Kept, hotkey: u16) -> Slots {
        let both = NAMES.map(|(button, press)| {
            let button = kept.number(button, LEFT as i64) as u16;
            let own = Press::load(kept.get(press)).filter(|press| press.code != hotkey);
            Slot { button: if [LEFT, MIDDLE, RIGHT].contains(&button) || button == OTHER && own.is_some() { button } else { LEFT }, own }
        });
        let mut slots = Slots { both, alternate: kept.number("alternate", 0) == 1 };
        if slots.are_same() {
            slots.free_second(); // such as at the first start
        }
        slots
    }

    pub fn save(&self, kept: &mut Kept) {
        for ((button, press), slot) in NAMES.iter().zip(&self.both) {
            kept.set(button, slot.button);
            match &slot.own {
                Some(own) => kept.set(press, own.dump()),
                None => kept.forget(press), // it went to the other one
            }
        }
        kept.set("alternate", self.alternate as u8);
    }

    fn are_same(&self) -> bool {
        self.both[0].output().code == self.both[1].output().code
    }

    /// Makes the second one a mouse button that the first one isn't.
    pub fn free_second(&mut self) {
        self.both[1].button = if self.both[0].output().code == RIGHT { LEFT } else { RIGHT };
    }

    /// which: 0 or 1. If the other one is that already, they change places.
    pub fn choose(&mut self, which: u8, new: Slot) {
        let which = which as usize;
        if self.both[1 - which].output().code == new.output().code {
            self.both.swap(0, 1);
        } else {
            self.both[which] = new;
        }
    }

    /// What gets pressed now, one or two.
    pub fn outputs(&self) -> Vec<Press> {
        self.both[..if self.alternate { 2 } else { 1 }].iter().map(Slot::output).collect()
    }

    pub fn turns(&self) -> Turns {
        Turns { first: self.both[0].output().code, second: self.alternate.then(|| self.both[1].output().code) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hold;

    fn slot(button: u16) -> Slot {
        Slot { button, own: None }
    }

    fn own(code: u16, name: &str) -> Slot {
        Slot { button: OTHER, own: Some(Press { code, name: name.into() }) }
    }

    fn codes(slots: &Slots) -> [u16; 2] {
        [slots.both[0].output().code, slots.both[1].output().code]
    }

    #[test]
    fn the_two_are_never_the_same() {
        let mut slots = Slots { both: [slot(LEFT), slot(RIGHT)], alternate: true };
        slots.choose(1, slot(LEFT));
        assert_eq!(codes(&slots), [RIGHT, LEFT]);
        slots.choose(0, own(18, "E"));
        assert_eq!(codes(&slots), [18, LEFT]);
        slots.choose(1, own(18, "E"));
        assert_eq!(codes(&slots), [LEFT, 18]);
        slots.choose(1, Slot { button: OTHER, own: Some(Press::button(LEFT)) }); // the same button in another way
        assert_eq!(codes(&slots), [18, LEFT]);
        slots.choose(0, slot(MIDDLE));
        assert_eq!((codes(&slots), slots.turns()), ([MIDDLE, LEFT], Turns { first: MIDDLE, second: Some(LEFT) }));
    }

    #[test]
    fn the_hotkey_in_the_settings_is_none_of_them() {
        let kept = Kept::open("no-such-file-for-the-tests");
        let mut kept = hold(&kept);
        Slots { both: [own(18, "E"), own(19, "R")], alternate: true }.save(&mut kept);
        assert_eq!(codes(&Slots::load(&kept, 64)), [18, 19]);
        assert_eq!(codes(&Slots::load(&kept, 18)), [LEFT, 19]);
        assert_eq!(codes(&Slots::load(&kept, 19)), [18, LEFT]);
    }

    #[test]
    fn only_the_first_one_counts_without_alternating() {
        let slots = Slots { both: [slot(LEFT), slot(RIGHT)], alternate: false };
        assert_eq!((slots.outputs(), slots.turns()), (vec![Press::button(LEFT)], Turns { first: LEFT, second: None }));
    }

    #[test]
    fn the_second_one_is_another_mouse_button_at_first() {
        for (first, second) in [(slot(LEFT), RIGHT), (slot(RIGHT), LEFT), (slot(MIDDLE), RIGHT), (own(18, "E"), RIGHT), (Slot { button: OTHER, own: Some(Press::button(RIGHT)) }, LEFT)] {
            let mut slots = Slots { both: [first.clone(), first], alternate: true };
            slots.free_second();
            assert_eq!(slots.both[1].output().code, second);
        }
    }
}
