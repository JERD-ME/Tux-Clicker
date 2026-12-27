//! A place to click at. It counts what arrives, so everybody can see what works on their system.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::codes::{LAST_BUTTON, LEFT};
use crate::hotkey::{Press, button_name, shown};
use crate::words::thousands;

pub struct Pad {
    /// The keys that count here.
    pub awaited: Vec<Press>,
    /// When there were how many.
    before: VecDeque<(Instant, u64)>,
    total: u64,
    last: String,
    speed: u64,
    pub down: bool,
}

impl Pad {
    pub fn new() -> Pad {
        Pad { awaited: vec![], before: VecDeque::from([(Instant::now(), 0)]), total: 0, last: String::new(), speed: 0, down: false }
    }

    /// Says whether it looks different now.
    pub fn button(&mut self, code: u16, down: bool) -> bool {
        if down {
            self.total += 1;
            self.last = if (LEFT..=LAST_BUTTON).contains(&code) { button_name(code) } else { later!("another button").into() };
        }
        self.press(down)
    }

    pub fn awaits(&self, code: u16) -> bool {
        self.awaited.iter().any(|key| key.code == code)
    }

    pub fn key(&mut self, code: u16, down: bool) -> bool {
        if let Some(key) = self.awaited.iter().find(|key| down && key.code == code) {
            self.total += 1;
            self.last.clone_from(&key.name);
        }
        self.press(down)
    }

    fn press(&mut self, down: bool) -> bool {
        let down = down && self.speed < 15; // quicker than that, it would only flicker
        std::mem::replace(&mut self.down, down) != down
    }

    /// To be called ten times a second.
    pub fn count(&mut self) {
        let now = Instant::now();
        self.before.push_back((now, self.total));
        while self.before.len() > 2 && now.duration_since(self.before[1].0) >= Duration::from_secs(1) {
            self.before.pop_front();
        }
        self.speed = self.total - self.before[0].1;
    }

    pub fn reset(&mut self) {
        *self = Pad { awaited: std::mem::take(&mut self.awaited), ..Pad::new() };
    }

    pub fn numbers(&self) -> (String, String) {
        let words = if self.last.is_empty() { tr!("Nothing has arrived yet.").into() } else { tr!("{n} in the last second. The last one: {name}.", n = thousands(self.speed), name = shown(&self.last)) };
        (thousands(self.total), words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_counts() {
        let mut pad = Pad::new();
        assert_eq!(pad.numbers().1, "Nothing has arrived yet.");
        assert!(pad.button(LEFT, true) && pad.button(LEFT, false));
        for _ in 0..40 {
            pad.button(LEFT, true);
        }
        pad.count();
        assert_eq!(pad.numbers(), ("41".into(), "41 in the last second. The last one: Left button.".into()));
        assert!(pad.button(LEFT, false) && !pad.button(LEFT, true), "no flicker");
        pad.reset();
        assert_eq!(pad.numbers().0, "0");
    }
}
