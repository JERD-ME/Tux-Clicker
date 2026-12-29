//! The finger of the user on the mouse button that the clicks go with. How that is heard is in mice.rs and x11_mice.rs.
//!
//! Desktops count a button that is held on one mouse and clicked on another as one button that stays down, so none of the clicks would arrive. Where
//! the user holds the same button that the app clicks, the desktop therefore doesn't get to know that it is still held.

use std::time::{Duration, Instant};

use crate::clicks::Ask;

/// What is listened for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Watch {
    pub button: u16,
    /// The app clicks with this button too.
    pub hide: bool,
    /// How long the button has to be down before the clicks begin. A press that is let go sooner stays an ordinary click.
    pub delay: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Up,
    /// It is down. At this time that becomes a press that is held.
    Down(Instant),
    /// It is held down, and the app clicks.
    Held,
    /// It went down in our own window, or couldn't be hidden. Nothing comes of that until it is let go.
    Aside,
}

pub struct Finger {
    phase: Phase,
    /// Whether the pointer is where a press is meant for our own window.
    ours: Ask,
    tell: Box<dyn Fn(bool) + Send>,
}

impl Finger {
    /// tell: that the button is held down (true), or let go after that.
    pub fn new(ours: Ask, tell: impl Fn(bool) + Send + 'static) -> Finger {
        Finger { phase: Phase::Up, ours, tell: Box::new(tell) }
    }

    pub fn press(&mut self, now: Instant, watch: &Watch) {
        if self.phase == Phase::Up {
            self.phase = if (self.ours)() { Phase::Aside } else { Phase::Down(now + watch.delay) };
        }
    }

    /// Whether the pointer is over our own window now. A press right after it came there may be known sooner than that.
    pub fn is_ours(&self) -> bool {
        (self.ours)()
    }

    pub fn let_go(&mut self) {
        if std::mem::replace(&mut self.phase, Phase::Up) == Phase::Held {
            (self.tell)(false);
        }
    }

    /// When a press becomes one that is held.
    pub fn due(&self) -> Option<Instant> {
        if let Phase::Down(due) = self.phase { Some(due) } else { None }
    }

    /// It is held down from now on.
    pub fn hold(&mut self) {
        self.phase = Phase::Held;
        (self.tell)(true);
    }

    pub fn is_held(&self) -> bool {
        self.phase == Phase::Held
    }

    pub fn is_up(&self) -> bool {
        self.phase == Phase::Up
    }

    pub fn leave(&mut self) {
        self.phase = Phase::Aside;
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    /// A finger, what it tells, and whether the pointer is over our own window.
    pub fn finger() -> (Finger, Receiver<bool>, Arc<AtomicBool>) {
        let ((say, said), ours) = (channel(), Arc::new(AtomicBool::new(false)));
        let there = ours.clone();
        (Finger::new(Arc::new(move || there.load(SeqCst)), move |down| say.send(down).unwrap()), said, ours)
    }

    #[test]
    fn only_a_long_press_in_another_window_counts() {
        let ((mut finger, said, ours), now) = (finger(), Instant::now());
        let watch = Watch { button: 0x110, hide: true, delay: Duration::from_millis(50) };
        finger.press(now, &watch);
        assert_eq!(finger.due(), Some(now + watch.delay));
        finger.let_go();
        assert!(finger.due().is_none() && said.try_recv().is_err());
        finger.press(now, &watch);
        finger.hold();
        assert!(finger.due().is_none() && finger.is_held());
        finger.press(now, &watch); // the same button of another mouse
        assert!(finger.is_held());
        finger.let_go();
        finger.let_go();
        assert_eq!(said.try_iter().collect::<Vec<_>>(), [true, false]);
        ours.store(true, SeqCst);
        finger.press(now, &watch);
        assert!(finger.due().is_none() && !finger.is_up());
        finger.let_go();
        assert!(finger.is_up() && said.try_recv().is_err());
    }
}
