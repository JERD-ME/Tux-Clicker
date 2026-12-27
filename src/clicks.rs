//! The clicking itself: a plan of what to click, and the thread that does it.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::backlog::Backlog;
use crate::base::{Halt, Msg, Post, Res, failed, hold};
use crate::codes::is_key;
use crate::hotkey::button_name;
use crate::wlr::Wayland;
use crate::words::Words;

const SHORTEST: f64 = 0.001; // seconds between two clicks
const HOLD: f64 = 0.020; // how long a button stays down. Many games overlook a shorter press
const NAP: f64 = 0.02; // how often a paused run looks whether it can go on
const SHORT: f64 = 0.002; // as fast as possible: a burst of clicks should take about so many seconds,
const LONG: f64 = 0.005;
const MOST: u32 = 64; // and has so many clicks at most
const CALM: f64 = 0.003; // seconds that a desktop takes to answer when it could do with more clicks,
const BUSY: f64 = 0.008; // and with fewer
const LEAST: u32 = 16; // clicks at a time that even a desktop busy with drawing gets through at once
const PATIENCE: Duration = Duration::from_secs(3); // with a desktop that hangs, before the window goes on without it
const BLIND: f64 = 1000.0; // clicks a second at most where nothing says whether the programs keep up

/// One way to click. All of it is used from one thread only.
pub trait Mouse: Send {
    /// The shortest time between two clicks that arrives complete.
    fn fastest(&self) -> f64;
    /// 0: once a burst is made, the desktop is through with it. Otherwise the seconds after which that shows.
    fn beat(&self) -> f64;
    /// Gets ready to press these. Says whether it can do that here.
    fn prepare(&mut self, turns: Turns) -> bool;
    fn button(&mut self, code: u16, down: bool) -> Res<()>;
    /// One click with each of these, one after the other and as quickly as it goes. It says how many of them it made, when the desktop has them all.
    fn burst(&mut self, codes: &[u16], halt: &Halt) -> Res<u32>;
    fn move_to(&mut self, _x: i32, _y: i32) -> Res<()> {
        failed("A fixed spot only works on X11.")
    }
}

pub type SharedMouse = Arc<Mutex<Box<dyn Mouse>>>;

/// What gets pressed: one key or mouse button again and again, or two in turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turns {
    pub first: u16,
    pub second: Option<u16>,
}

impl Turns {
    /// The one whose turn it is after so many clicks.
    fn after(self, clicks: u64) -> u16 {
        self.second.filter(|_| clicks % 2 == 1).unwrap_or(self.first)
    }

    /// The next ones after so many clicks.
    fn next(self, clicks: u64, times: u32) -> Vec<u16> {
        (clicks..clicks + times as u64).map(|n| self.after(n)).collect()
    }

    pub fn all(self) -> impl Iterator<Item = u16> {
        std::iter::once(self.first).chain(self.second)
    }

    pub fn has_key(self) -> bool {
        self.all().any(is_key)
    }

    pub fn has_button(self) -> bool {
        !self.all().all(is_key)
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// Seconds from one click to the next. 0: as fast as possible.
    pub interval: f64,
    /// Up to so many seconds more or less, by chance.
    pub vary: f64,
    pub turns: Turns,
    /// Only for a single button.
    pub double: bool,
    /// 0: until it is stopped. A double click counts as one.
    pub count: u64,
    /// None: wherever the pointer is.
    pub spot: Option<(i32, i32)>,
    /// Seconds before the first click.
    pub delay: f64,
}

/// For the log.
impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let name = |code| if is_key(code) { format!("key {code}") } else { button_name(code) };
        f.write_str(&self.turns.all().map(name).collect::<Vec<_>>().join(" and "))?;
        f.write_str(if self.turns.second.is_some() { ", in turn" } else if self.double { ", double" } else { "" })?;
        match self.interval {
            0.0 => write!(f, ", as fast as possible")?,
            seconds => write!(f, ", every {seconds} s")?,
        }
        if self.vary > 0.0 {
            write!(f, " and up to {} s more or less", self.vary)?;
        }
        if self.spot.is_some() {
            write!(f, ", at a fixed spot")?;
        }
        if self.count > 0 { write!(f, ", {} times", self.count) } else { write!(f, ", until stopped") }
    }
}

/// Says whether something is so just now. It is asked from the thread that clicks.
pub type Ask = Arc<dyn Fn() -> bool + Send + Sync>;

/// What is known about a run while it goes on.
pub struct Progress {
    pub id: u64,
    pub plan: Plan,
    pub clicks: AtomicU64,
    first: Instant,
    pub paused: AtomicBool,
    /// A program can't keep up.
    pub held: AtomicBool,
    pub halt: Halt,
}

impl Progress {
    /// Seconds until the first click.
    pub fn waiting(&self) -> f64 {
        self.first.saturating_duration_since(Instant::now()).as_secs_f64()
    }

    /// Seconds since the first click.
    pub fn lasted(&self) -> f64 {
        self.first.elapsed().as_secs_f64()
    }

    pub fn made(&self) -> u64 {
        self.clicks.load(Ordering::Relaxed)
    }

    fn add(&self, clicks: u64) -> bool {
        self.clicks.fetch_add(clicks, Ordering::Relaxed) + clicks == self.plan.count
    }
}

/// Carries out one plan with one mouse. It never leaves a button down.
pub struct Run {
    pub at: Arc<Progress>,
    thread: Option<JoinHandle<()>>,
}

impl Run {
    /// blocked: asked before every click, and says yes while none may be made. behind: says yes while our own window hasn't worked through the clicks so far.
    pub fn start(id: u64, plan: Plan, mouse: SharedMouse, blocked: Ask, behind: Ask, post: Post) -> Run {
        let first = Instant::now() + Duration::from_secs_f64(plan.delay);
        let at = Arc::new(Progress { id, plan, clicks: AtomicU64::new(0), first, paused: AtomicBool::new(false), held: AtomicBool::new(false), halt: Halt::default() });
        let work = Work { at: at.clone(), blocked, behind, luck: Luck::new() };
        let thread = std::thread::Builder::new().name("clicks".into()).spawn(move || {
            // The kernel may let a thread sleep 0.05 ms longer than asked, to save power. Here that would show
            // SAFETY: it only changes a number of this thread.
            unsafe { libc::prctl(libc::PR_SET_TIMERSLACK, 1 as libc::c_ulong) };
            let id = work.at.id;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let mut mouse = hold(&mouse);
                work.run(mouse.as_mut())
            }));
            let error: Words = match result {
                Ok(Ok(())) => Words::default(),
                Ok(Err(e)) => e.words(),
                Err(_) => later!("The clicking broke down.").into(),
            };
            post.send(Msg::Over(id, error));
        });
        Run { at, thread: thread.ok() }
    }

    /// Ends it, and waits until the last button is let go. No: the desktop hangs, and the thread still has the mouse.
    pub fn stop(&mut self) -> bool {
        self.at.halt.set();
        let Some(thread) = self.thread.take() else { return true };
        let end = Instant::now() + PATIENCE;
        while !thread.is_finished() && Instant::now() < end {
            std::thread::sleep(Duration::from_micros(200));
        }
        thread.is_finished()
    }
}

struct Work {
    at: Arc<Progress>,
    blocked: Ask,
    behind: Ask,
    luck: Luck,
}

impl Work {
    fn run(mut self, mouse: &mut dyn Mouse) -> Res<()> {
        if self.at.plan.interval > 0.0 { self.work(mouse) } else { self.flood(mouse) }
    }

    fn work(&mut self, mouse: &mut dyn Mouse) -> Res<()> {
        let at = self.at.clone();
        let start = at.first;
        let now = || start.elapsed().as_secs_f64() - start.saturating_duration_since(Instant::now()).as_secs_f64(); // seconds since the first click, or until then
        let mut due = 0.0f64;
        while !at.halt.wait(due - now()) {
            let paused = (self.blocked)();
            at.paused.store(paused, Ordering::Relaxed);
            if paused {
                due = now() + NAP;
                continue;
            }
            let vary = at.plan.vary;
            let gap = (at.plan.interval + if vary > 0.0 { self.luck.between(-vary, vary) } else { 0.0 }).max(SHORTEST);
            self.click(mouse, gap)?;
            if at.add(1) {
                break;
            }
            due = (due + gap).max(now()); // what is late is made up for by a moment at most, never by a burst
        }
        Ok(())
    }

    fn click(&self, mouse: &mut dyn Mouse, gap: f64) -> Res<()> {
        let plan = &self.at.plan;
        let code = plan.turns.after(self.at.made());
        let times = if plan.double { 2 } else { 1 };
        let hold = HOLD.min(gap / (2 * times) as f64);
        if let Some((x, y)) = plan.spot {
            mouse.move_to(x, y)?;
        }
        for n in 0..times {
            if n > 0 {
                sleep(hold);
            }
            mouse.button(code, true)?;
            sleep(hold);
            mouse.button(code, false)?;
        }
        Ok(())
    }

    /// As fast as possible, which means as fast as the program that gets the clicks can take them.
    fn flood(&mut self, mouse: &mut dyn Mouse) -> Res<()> {
        let at = self.at.clone();
        let plan = &at.plan;
        if at.halt.wait(at.waiting()) {
            return Ok(());
        }
        let mut backlog = Backlog::new().ok();
        if mouse.beat() > 0.0 {
            return self.flood_in_beats(mouse, backlog);
        }
        let mut times = 1;
        while !at.halt.is_set() {
            if self.hold(&mut backlog) {
                times = (times / 2).max(1);
                continue;
            }
            if plan.count > 0 {
                times = times.min((plan.count - at.made()).min(MOST as u64) as u32);
            }
            let began = Instant::now();
            if let Some((x, y)) = plan.spot {
                mouse.move_to(x, y)?;
            }
            let made = mouse.burst(&plan.turns.next(at.made(), times), &at.halt)?;
            if at.add(made as u64) {
                break;
            }
            let took = began.elapsed().as_secs_f64();
            if backlog.is_none() {
                at.halt.wait(made as f64 / BLIND - took);
            }
            times = if took < SHORT {
                (times * 2).min(MOST)
            } else if took > LONG {
                (times / 2).max(1)
            } else {
                times
            };
        }
        Ok(())
    }

    /// Whether no clicks should be made just now. If so, this has waited a moment already.
    fn hold(&self, backlog: &mut Option<Backlog>) -> bool {
        let paused = (self.blocked)();
        let held = !paused && ((self.behind)() || backlog.as_mut().is_some_and(|b| b.full().unwrap_or(false)));
        self.at.paused.store(paused, Ordering::Relaxed);
        self.at.held.store(held, Ordering::Relaxed);
        if paused || held {
            self.at.halt.wait(if paused { NAP } else { 0.0005 });
        }
        paused || held
    }

    /// The same for desktops that put clicks aside, and hand them on later. How many they can take shows by how long they need for an answer.
    fn flood_in_beats(&self, mouse: &mut dyn Mouse, mut backlog: Option<Backlog>) -> Res<()> {
        let at = &self.at;
        let (plan, beat, mut quota) = (&at.plan, mouse.beat(), LEAST);
        let mut desk = Wayland::connect().ok(); // none: not on Wayland
        while !at.halt.is_set() {
            if self.hold(&mut backlog) {
                if at.held.load(Ordering::Relaxed) {
                    quota = (quota / 2).max(1);
                }
                at.halt.wait(beat / 4.0);
                continue;
            }
            let (began, mut made, mut slowest) = (Instant::now(), 0, 0.0f64);
            let goal = if plan.count > 0 { (quota as u64).min(plan.count - at.made()) as u32 } else { quota };
            while made < goal && !at.halt.is_set() {
                made += mouse.burst(&plan.turns.next(at.made() + made as u64, MOST.min(goal - made)), &at.halt)?;
            }
            if at.add(made as u64) {
                break;
            }
            loop {
                let left = beat - began.elapsed().as_secs_f64();
                if left <= 0.0 || at.halt.wait(left.min(beat / 8.0)) {
                    break;
                }
                if let Some(desk) = &mut desk {
                    let asked = Instant::now();
                    desk.settle()?;
                    slowest = slowest.max(asked.elapsed().as_secs_f64());
                }
            }
            if desk.is_none() || backlog.is_none() {
                at.halt.wait(made as f64 / BLIND - beat);
            }
            let spent = began.elapsed().as_secs_f64();
            if quota > LEAST && (slowest > BUSY || spent > 2.0 * beat) {
                quota = (quota / 2).max(LEAST);
            } else if quota < LEAST || slowest < CALM && made == quota {
                quota += quota / 2 + 1;
            }
        }
        Ok(())
    }
}

fn sleep(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds.max(0.0)));
}

/// Numbers by chance, good enough to make clicks uneven.
struct Luck(u64);

impl Luck {
    fn new() -> Luck {
        use std::hash::{BuildHasher, Hasher};
        Luck(std::collections::hash_map::RandomState::new().build_hasher().finish() | 1)
    }

    fn between(&mut self, least: f64, most: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        least + (self.0 >> 11) as f64 / (1u64 << 53) as f64 * (most - least)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luck_stays_in_its_range_and_uses_it() {
        let mut luck = Luck::new();
        let all: Vec<f64> = (0..1000).map(|_| luck.between(-2.0, 3.0)).collect();
        assert!(all.iter().all(|n| (-2.0..3.0).contains(n)));
        assert!(all.iter().any(|n| *n < -1.0) && all.iter().any(|n| *n > 2.0));
    }

    /// Writes down what it is told to do. The desktop may take fewer clicks than it is given: here at most 5 of a burst.
    struct Notes {
        all: Arc<Mutex<Vec<(u16, bool)>>>,
        beat: f64,
    }

    impl Mouse for Notes {
        fn fastest(&self) -> f64 {
            0.001
        }

        fn beat(&self) -> f64 {
            self.beat
        }

        fn prepare(&mut self, _turns: Turns) -> bool {
            true
        }

        fn button(&mut self, code: u16, down: bool) -> Res<()> {
            hold(&self.all).push((code, down));
            Ok(())
        }

        fn burst(&mut self, codes: &[u16], _halt: &Halt) -> Res<u32> {
            let made = codes.len().min(5);
            hold(&self.all).extend(codes[..made].iter().flat_map(|code| [(*code, true), (*code, false)]));
            Ok(made as u32)
        }
    }

    /// Takes much longer for a press than anybody waits.
    struct Stuck;

    impl Mouse for Stuck {
        fn fastest(&self) -> f64 {
            0.001
        }

        fn beat(&self) -> f64 {
            0.0
        }

        fn prepare(&mut self, _turns: Turns) -> bool {
            true
        }

        fn button(&mut self, _code: u16, _down: bool) -> Res<()> {
            std::thread::sleep(PATIENCE * 3);
            Ok(())
        }

        fn burst(&mut self, _codes: &[u16], _halt: &Halt) -> Res<u32> {
            Ok(0)
        }
    }

    #[test]
    fn a_desktop_that_hangs_does_not_take_the_window_with_it() {
        let mouse: SharedMouse = Arc::new(Mutex::new(Box::new(Stuck)));
        let (to, _from) = std::sync::mpsc::channel();
        let plan = Plan { interval: 0.1, vary: 0.0, turns: Turns { first: 272, second: None }, double: false, count: 0, spot: None, delay: 0.0 };
        let mut run = Run::start(1, plan, mouse, Arc::new(|| false), Arc::new(|| false), Post::new(to, Arc::new(crate::base::Bell::new().unwrap())));
        std::thread::sleep(Duration::from_millis(50));
        let began = Instant::now();
        assert!(!run.stop());
        assert!(began.elapsed() < PATIENCE + Duration::from_secs(1));
    }

    /// What the mouse is told until the plan is done.
    fn carried_out(turns: Turns, interval: f64, count: u64, beat: f64) -> Vec<(u16, bool)> {
        let all = Arc::new(Mutex::new(vec![]));
        let mouse: SharedMouse = Arc::new(Mutex::new(Box::new(Notes { all: all.clone(), beat })));
        let (to, from) = std::sync::mpsc::channel();
        let plan = Plan { interval, vary: 0.0, turns, double: false, count, spot: None, delay: 0.0 };
        let mut run = Run::start(1, plan, mouse, Arc::new(|| false), Arc::new(|| false), Post::new(to, Arc::new(crate::base::Bell::new().unwrap())));
        let end = from.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(matches!(end, Msg::Over(1, error) if error.is_empty()));
        run.stop();
        assert_eq!(run.at.made(), count);
        std::mem::take(&mut *hold(&all))
    }

    #[test]
    fn two_buttons_take_turns_and_each_is_let_go_before_the_other() {
        use crate::codes::{LEFT, RIGHT};
        let click = |code| [(code, true), (code, false)];
        for (interval, beat) in [(0.001, 0.0), (0.0, 0.0), (0.0, 0.004)] {
            let both = carried_out(Turns { first: LEFT, second: Some(RIGHT) }, interval, 101, beat);
            let wanted: Vec<_> = (0..101).flat_map(|n| click(if n % 2 == 0 { LEFT } else { RIGHT })).collect();
            assert!(both == wanted, "every {interval} s, beat {beat}: {both:?}");
            let one = carried_out(Turns { first: LEFT, second: None }, interval, 101, beat);
            assert!(one == [click(LEFT); 101].concat(), "every {interval} s, beat {beat}: {one:?}");
        }
    }

    #[test]
    fn a_plan_says_what_it_presses() {
        use crate::codes::{LEFT, RIGHT};
        let plan = |second| Plan { interval: 0.0, vary: 0.0, turns: Turns { first: LEFT, second }, double: false, count: 0, spot: None, delay: 0.0 }.to_string();
        assert_eq!(plan(None), "Left button, as fast as possible, until stopped");
        assert_eq!(plan(Some(RIGHT)), "Left button and Right button, in turn, as fast as possible, until stopped");
        assert_eq!(plan(Some(18)), "Left button and key 18, in turn, as fast as possible, until stopped");
    }

    #[test]
    fn the_sign_to_stop_ends_a_wait() {
        let halt = Arc::new(Halt::default());
        assert!(!halt.wait(0.001));
        let other = halt.clone();
        let began = Instant::now();
        let thread = std::thread::spawn(move || other.wait(10.0));
        std::thread::sleep(Duration::from_millis(20));
        halt.set();
        assert!(thread.join().unwrap() && began.elapsed() < Duration::from_secs(2));
    }
}
