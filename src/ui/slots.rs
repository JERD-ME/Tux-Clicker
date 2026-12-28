//! What gets pressed again and again: one key or mouse button, or a sequence of them.

use serde_json::{Value, json};

use crate::clicks::{Step, Turns};
use crate::codes::{LEFT, MIDDLE, RIGHT};
use crate::hotkey::Press;
use crate::settings::Kept;

pub const OTHER: u16 = 0; // among the buttons: the key or button that the user chose
pub const LONGEST: usize = 20; // steps of a sequence
pub const LONGEST_WAIT: u32 = 3_600_000; // milliseconds, an hour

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

    /// Out of the settings, which have the two under these names. taken: the hotkeys.
    fn load(kept: &Kept, button: &str, own: &str, taken: &[u16]) -> Slot {
        let button = kept.number(button, LEFT as i64) as u16;
        let own = Press::load(kept.get(own)).filter(|press| !taken.contains(&press.code));
        Slot { button: if [LEFT, MIDDLE, RIGHT].contains(&button) || button == OTHER && own.is_some() { button } else { LEFT }, own }
    }
}

/// One step of a sequence.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub press: Press,
    /// Milliseconds until the next one. 0: as many as between all others.
    pub wait: u32,
}

impl Item {
    pub fn new(press: Press) -> Item {
        Item { press, wait: 0 }
    }
}

/// A place for a key or a button that the user chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// What is pressed alone.
    One,
    /// This step of the sequence.
    Step(u8),
    /// Another step at its end.
    New,
}

pub struct Slots {
    /// What is pressed without a sequence.
    pub one: Slot,
    /// The sequence. It is remembered while it isn't used.
    pub steps: Vec<Item>,
    pub in_turn: bool,
}

impl Default for Slots {
    fn default() -> Slots {
        Slots { one: Slot { button: LEFT, own: None }, steps: vec![], in_turn: false }
    }
}

fn read(text: &str) -> Option<Vec<Item>> {
    let all: Value = serde_json::from_str(text).ok()?;
    let one = |d: &Value| Some(Item { press: Press::of(d["code"].as_u64(), d["name"].as_str())?, wait: d["wait"].as_u64().unwrap_or(0).min(LONGEST_WAIT as u64) as u32 });
    Some(all.as_array()?.iter().filter_map(one).take(LONGEST).collect())
}

/// These two in turn. If they are the same, the second one is another mouse button.
fn two(first: Press, second: Press) -> Vec<Item> {
    let second = if second.code == first.code { Press::button(if first.code == RIGHT { LEFT } else { RIGHT }) } else { second };
    vec![Item::new(first), Item::new(second)]
}

impl Slots {
    /// taken: the keys that start, stop and switch. They can't be pressed as well, whatever the settings say.
    pub fn load(kept: &Kept, taken: &[u16]) -> Slots {
        let one = Slot::load(kept, "button", "press", taken);
        let wanted = kept.number("alternate", 0) == 1;
        let mut steps = read(kept.get("sequence")).unwrap_or_default();
        if kept.get("sequence").is_empty() && (wanted || !kept.get("second-button").is_empty()) {
            // settings that know of two in turn, and of no longer list
            steps = two(one.output(), Slot::load(kept, "second-button", "second-press", taken).output());
        }
        steps.retain(|step| !taken.contains(&step.press.code));
        let in_turn = wanted && !steps.is_empty();
        Slots { one, steps, in_turn }
    }

    pub fn save(&self, kept: &mut Kept) {
        kept.set("button", self.one.button);
        match &self.one.own {
            Some(own) => kept.set("press", own.dump()),
            None => kept.forget("press"),
        }
        let steps: Vec<Value> = self.steps.iter().map(|step| json!({"code": step.press.code, "name": step.press.name, "wait": step.wait})).collect();
        kept.set("sequence", Value::from(steps));
        kept.set("alternate", self.in_turn as u8);
        kept.forget("second-button");
        kept.forget("second-press");
    }

    /// A sequence instead of a single one, or the other way round. The first one is that single one and another mouse button.
    pub fn turn(&mut self) {
        self.in_turn = !self.in_turn;
        if self.steps.is_empty() {
            let first = self.one.output();
            self.steps = two(first.clone(), first);
        }
    }

    pub fn choose(&mut self, place: Target, press: Press) {
        match place {
            Target::One => self.one = Slot { button: OTHER, own: Some(press) },
            Target::Step(n) => {
                if let Some(step) = self.steps.get_mut(n as usize) {
                    step.press = press;
                }
            }
            Target::New if self.steps.len() < LONGEST => self.steps.push(Item::new(press)),
            Target::New => {}
        }
    }

    /// Before the one that it comes after.
    pub fn move_up(&mut self, n: usize) {
        if n > 0 && n < self.steps.len() {
            self.steps.swap(n - 1, n);
        }
    }

    /// The last one stays.
    pub fn remove(&mut self, n: usize) {
        if self.steps.len() > 1 && n < self.steps.len() {
            self.steps.remove(n);
        }
    }

    /// What gets pressed now, in this order.
    pub fn outputs(&self) -> Vec<Press> {
        if self.in_turn { self.steps.iter().map(|step| step.press.clone()).collect() } else { vec![self.one.output()] }
    }

    pub fn turns(&self) -> Turns {
        if !self.in_turn {
            return Turns::new(vec![Step::of(self.one.output().code)]);
        }
        Turns::new(self.steps.iter().map(|step| Step { code: step.press.code, wait: (step.wait > 0).then_some(step.wait as f64 / 1000.0) }).collect())
    }

    /// Whether a time for all is needed, because one of them has none of its own.
    pub fn needs_time(&self) -> bool {
        !self.in_turn || self.steps.iter().any(|step| step.wait == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hold;

    fn key(code: u16, name: &str) -> Press {
        Press { code, name: name.into() }
    }

    fn codes(slots: &Slots) -> Vec<u16> {
        slots.outputs().iter().map(|press| press.code).collect()
    }

    fn kept(all: &[(&str, &str)]) -> crate::settings::SharedKept {
        let kept = Kept::open("no-such-file-for-the-tests");
        for (name, value) in all {
            hold(&kept).set(name, value);
        }
        kept
    }

    #[test]
    fn a_sequence_begins_with_what_was_pressed_alone() {
        let mut slots = Slots::default();
        assert_eq!(codes(&slots), [LEFT]);
        slots.turn();
        assert_eq!(codes(&slots), [LEFT, RIGHT]);
        slots = Slots { one: Slot { button: RIGHT, own: None }, ..Slots::default() };
        slots.turn();
        assert_eq!(codes(&slots), [RIGHT, LEFT]);
        slots.choose(Target::New, key(18, "E"));
        slots.choose(Target::New, Press::button(RIGHT)); // one can come more than once
        slots.choose(Target::Step(1), key(19, "R"));
        assert_eq!(codes(&slots), [RIGHT, 19, 18, RIGHT]);
        slots.move_up(2);
        slots.move_up(0);
        slots.remove(3);
        assert_eq!(codes(&slots), [RIGHT, 18, 19]);
        slots.turn();
        assert_eq!(codes(&slots), [RIGHT]);
        slots.turn();
        assert_eq!(codes(&slots), [RIGHT, 18, 19], "it is still there");
        for _ in 0..30 {
            slots.choose(Target::New, key(18, "E"));
        }
        assert_eq!(slots.steps.len(), LONGEST);
        for _ in 0..30 {
            slots.remove(0);
        }
        assert_eq!(slots.steps.len(), 1);
    }

    #[test]
    fn each_step_can_have_its_own_time() {
        let steps = vec![Item { press: key(18, "E"), wait: 1500 }, Item::new(Press::button(LEFT))];
        let mut slots = Slots { steps, in_turn: true, ..Slots::default() };
        assert_eq!(slots.turns(), Turns::new(vec![Step { code: 18, wait: Some(1.5) }, Step::of(LEFT)]));
        assert!(slots.needs_time());
        slots.steps[1].wait = 1;
        assert!(!slots.needs_time());
        slots.turn();
        assert!(slots.needs_time());
    }

    #[test]
    fn it_is_kept_without_the_hotkeys() {
        let kept = kept(&[("second-button", "273")]);
        let mut kept = hold(&kept);
        let steps = vec![Item { press: key(18, "E"), wait: 250 }, Item::new(key(19, "R"))];
        let slots = Slots { one: Slot { button: OTHER, own: Some(key(18, "E")) }, steps, in_turn: true };
        slots.save(&mut kept);
        let again = Slots::load(&kept, &[64]);
        assert_eq!((&again.one, &again.steps, again.in_turn), (&slots.one, &slots.steps, true));
        let other = Slots::load(&kept, &[64, 18]);
        assert_eq!((other.one.output().code, codes(&other)), (LEFT, vec![19]));
        let none = Slots::load(&kept, &[18, 19]);
        assert_eq!((none.in_turn, codes(&none)), (false, vec![LEFT]));
        assert!(kept.get("second-button").is_empty());
    }

    #[test]
    fn two_in_turn_become_a_sequence() {
        let two = [("button", "273"), ("alternate", "1"), ("second-button", "0"), ("second-press", r#"{"code": 18, "name": "E"}"#)];
        assert_eq!(codes(&Slots::load(&hold(&kept(&two)), &[64])), [RIGHT, 18]);
        assert_eq!(codes(&Slots::load(&hold(&kept(&two[..1])), &[64])), [RIGHT]);
        assert_eq!(codes(&Slots::load(&hold(&kept(&[("alternate", "1")])), &[64])), [LEFT, RIGHT]);
        let off = Slots::load(&hold(&kept(&[("alternate", "0"), ("second-button", "274")])), &[64]);
        assert_eq!((codes(&off), off.steps.len()), (vec![LEFT], 2));
    }

    #[test]
    fn nonsense_in_the_settings_does_no_harm() {
        for text in ["x", "{}", "[]", r#"[{"code": 9999, "name": "E"}, {"name": "E"}, 3]"#] {
            let slots = Slots::load(&hold(&kept(&[("alternate", "1"), ("sequence", text)])), &[]);
            assert_eq!((codes(&slots), slots.in_turn), (vec![LEFT], false), "{text}");
        }
        let long = format!("[{}]", vec![r#"{"code": 18, "name": "E", "wait": 99999999999}"#; 50].join(","));
        let slots = Slots::load(&hold(&kept(&[("alternate", "1"), ("sequence", &long)])), &[]);
        assert_eq!((slots.steps.len(), slots.steps[0].wait), (LONGEST, LONGEST_WAIT));
    }
}
