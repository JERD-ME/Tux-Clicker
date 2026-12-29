//! The clicking itself: a plan of what to click, and the thread that does it.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::backlog::Backlog;
use crate::base::{Halt, Msg, Post, Res, failed, hold};
use crate::codes::{LEFT, Mods, is_key};
use crate::hotkey::button_name;
use crate::wlr::Wayland;
use crate::words::Words;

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
    fn prepare(&mut self, turns: &Turns) -> bool;
    fn button(&mut self, code: u16, down: bool) -> Res<()>;
    /// One click with each of these, one after the other and as quickly as it goes. It says how many of them it made, when the desktop has them all.
    fn burst(&mut self, codes: &[u16], halt: &Halt) -> Res<u32>;
    fn move_to(&mut self, _x: i32, _y: i32) -> Res<()> {
        failed("A fixed spot only works on X11.")
    }
}

pub type SharedMouse = Arc<Mutex<Box<dyn Mouse>>>;

/// One press of a sequence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub code: u16,
    /// Seconds from this press to the next one. None: as many as between all others.
    pub wait: Option<f64>,
}

impl Step {
    pub fn of(code: u16) -> Step {
        Step { code, wait: None }
    }
}

/// What gets pressed: one key or mouse button again and again, or several in turn. There is always at least one.
#[derive(Clone, Debug, PartialEq)]
pub struct Turns(Vec<Step>);

impl Turns {
    pub fn new(steps: Vec<Step>) -> Turns {
        Turns(if steps.is_empty() { vec![Step::of(LEFT)] } else { steps })
    }

    /// The one whose turn it is after so many clicks.
    fn after(&self, clicks: u64) -> Step {
        self.0[(clicks % self.0.len() as u64) as usize]
    }

    /// The next ones after so many clicks.
    fn next(&self, clicks: u64, times: u32) -> Vec<u16> {
        (clicks..clicks + times as u64).map(|n| self.after(n).code).collect()
    }

    pub fn all(&self) -> impl Iterator<Item = u16> {
        self.0.iter().map(|step| step.code)
    }

    /// Each of them once, in their order.
    fn each(&self) -> Vec<u16> {
        self.all().fold(vec![], |mut each, code| {
            if !each.contains(&code) {
                each.push(code);
            }
            each
        })
    }

    pub fn is_single(&self) -> bool {
        self.0.len() == 1
    }

    /// Whether one of them has a time of its own.
    pub fn has_waits(&self) -> bool {
        self.0.iter().any(|step| step.wait.is_some())
    }

    pub fn has_key(&self) -> bool {
        self.all().any(is_key)
    }

    pub fn has_button(&self) -> bool {
        !self.all().all(is_key)
    }

    /// Those of Ctrl, Shift, Alt and Super that are among them.
    pub fn mods(&self) -> Mods {
        self.all().filter_map(Mods::of_key).fold(Mods(0), |all, one| all.with(one, true))
    }
}

/// How each of them is pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum How {
    #[default]
    Once,
    /// A double click. Only for a single button.
    Twice,
    /// All of them are held down together until the end.
    Held,
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// Seconds from one click to the next. 0: as fast as possible.
    pub interval: f64,
    /// Up to so many seconds more or less, by chance.
    pub vary: f64,
    pub turns: Turns,
    pub how: How,
    /// 0: until it is stopped. A double click counts as one.
    pub count: u64,
    /// So many seconds after the first click it ends. 0: until it is stopped.
    pub time: f64,
    /// After so many clicks it rests for so many seconds, again and again.
    pub rest: Option<(u64, f64)>,
    /// None: wherever the pointer is.
    pub spot: Option<(i32, i32)>,
    /// Seconds before the first click.
    pub delay: f64,
}

impl Plan {
    /// How many clicks may come now, after so many, before it ends or rests.
    fn room(&self, made: u64) -> u64 {
        let end = if self.count > 0 { self.count.saturating_sub(made) } else { u64::MAX };
        self.rest.map_or(end, |(clicks, _)| end.min(clicks - made % clicks))
    }

    /// Seconds to rest after so many clicks, if it is time for that.
    fn rests(&self, made: u64) -> Option<f64> {
        self.rest.filter(|(clicks, _)| made > 0 && made.is_multiple_of(*clicks)).map(|(_, seconds)| seconds)
    }

    /// Whether the clicks come as quickly as they can be taken, without any time to keep between two of them.
    pub fn is_flood(&self) -> bool {
        self.interval == 0.0 && !self.turns.has_waits()
    }
}

/// For the log.
impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let name = |step: &Step| {
            let name = if is_key(step.code) { format!("key {}", step.code) } else { button_name(step.code) };
            step.wait.filter(|_| self.how != How::Held).map_or(name.clone(), |wait| format!("{name} ({wait} s)"))
        };
        f.write_str(&self.turns.0.iter().map(name).collect::<Vec<_>>().join(" and "))?;
        if self.how == How::Held {
            f.write_str(", held down")?;
        } else {
            f.write_str(if !self.turns.is_single() { ", in turn" } else if self.how == How::Twice { ", double" } else { "" })?;
            match self.interval {
                0.0 => write!(f, ", as fast as possible")?,
                seconds => write!(f, ", every {} s", (seconds * 1e6).round() / 1e6)?,
            }
            if self.vary > 0.0 {
                write!(f, " and up to {} s more or less", self.vary)?;
            }
            if let Some((clicks, seconds)) = self.rest {
                write!(f, ", a rest of {seconds} s after every {clicks}")?;
            }
        }
        if self.spot.is_some() {
            write!(f, ", at a fixed spot")?;
        }
        match (self.count, self.time) {
            (0, 0.0) => write!(f, ", until stopped"),
            (0, seconds) => write!(f, ", for {seconds} s"),
            (count, _) => write!(f, ", {count} times"),
        }
    }
}

/// Ctrl, Shift, Alt and Super, as far as the clicks that go on have them, as the bits of Mods.
static OURS: AtomicU8 = AtomicU8::new(0);

/// The modifiers that this app presses or holds down. Whoever listens for the hotkey has to look past them.
pub fn our_mods() -> Mods {
    Mods(OURS.load(Ordering::SeqCst))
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
    /// Milliseconds after the first click at which a rest ends. 0: it doesn't rest.
    rest: AtomicU64,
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

    /// Seconds until a rest is over, while it rests.
    pub fn rests(&self) -> Option<f64> {
        let end = self.rest.load(Ordering::Relaxed);
        (end > 0).then(|| (end as f64 / 1000.0 - self.lasted()).max(0.0))
    }

    /// Whether its time is over.
    fn is_late(&self) -> bool {
        self.plan.time > 0.0 && self.lasted() >= self.plan.time
    }

    /// Counts these. Says whether they were the last ones.
    fn add(&self, clicks: u64) -> bool {
        let made = self.clicks.fetch_add(clicks, Ordering::Relaxed) + clicks;
        self.plan.count > 0 && made >= self.plan.count
    }

    /// Waits so many seconds, but not beyond the end. Says whether that is there.
    fn wait(&self, seconds: f64) -> bool {
        let left = if self.plan.time > 0.0 { self.plan.time - (self.lasted() - self.waiting()) } else { f64::INFINITY };
        self.halt.wait(seconds.min(left)) || self.is_late()
    }

    /// The same, and says meanwhile that this is a rest.
    fn sleep(&self, seconds: f64) -> bool {
        self.rest.store(((self.lasted() + seconds) * 1000.0).max(1.0) as u64, Ordering::Relaxed);
        let over = self.wait(seconds);
        self.rest.store(0, Ordering::Relaxed);
        over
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
        let at = Arc::new(Progress { id, plan, clicks: AtomicU64::new(0), first, paused: AtomicBool::new(false), rest: AtomicU64::new(0), held: AtomicBool::new(false), halt: Halt::default() });
        let work = Work { at: at.clone(), blocked, behind, luck: Luck::new() };
        let thread = std::thread::Builder::new().name("clicks".into()).spawn(move || {
            // The kernel may let a thread sleep 0.05 ms longer than asked, to save power. Here that would show
            // SAFETY: it only changes a number of this thread.
            unsafe { libc::prctl(libc::PR_SET_TIMERSLACK, 1 as libc::c_ulong) };
            let id = work.at.id;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let mut mouse = hold(&mouse);
                OURS.store(work.at.plan.turns.mods().0, Ordering::SeqCst);
                work.run(mouse.as_mut())
            }));
            OURS.store(0, Ordering::SeqCst);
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

/// What is held down. It is let go in any case, also when something breaks down.
struct Down<'a> {
    mouse: &'a mut dyn Mouse,
    codes: Vec<u16>,
}

impl Down<'_> {
    fn press(&mut self, code: u16) -> Res<()> {
        self.codes.push(code); // first, because an error doesn't say that it isn't down
        self.mouse.button(code, true)
    }

    /// The last one first. An error with one of them doesn't leave the others down.
    fn let_go(&mut self) -> Res<()> {
        let mut result = Ok(());
        while let Some(code) = self.codes.pop() {
            result = result.and(self.mouse.button(code, false));
        }
        result
    }
}

impl Drop for Down<'_> {
    fn drop(&mut self) {
        let _ = self.let_go();
    }
}

impl Work {
    fn run(mut self, mouse: &mut dyn Mouse) -> Res<()> {
        if self.at.plan.how == How::Held {
            self.keep_down(mouse)
        } else if self.at.plan.is_flood() {
            self.flood(mouse)
        } else {
            self.work(mouse)
        }
    }

    /// Asks whether a click or a key would hit our own window now.
    fn is_blocked(&self) -> bool {
        let paused = (self.blocked)();
        self.at.paused.store(paused, Ordering::Relaxed);
        paused
    }

    /// Holds everything down until the end. While our own window would get it, it is let go.
    fn keep_down(&mut self, mouse: &mut dyn Mouse) -> Res<()> {
        let at = self.at.clone();
        let mut down = Down { mouse, codes: vec![] };
        let mut over = at.wait(at.waiting());
        while !over {
            if self.is_blocked() {
                down.let_go()?;
            } else if down.codes.is_empty() {
                if let Some((x, y)) = at.plan.spot {
                    down.mouse.move_to(x, y)?;
                }
                for code in at.plan.turns.each() {
                    down.press(code)?;
                }
                at.add(1);
            }
            over = at.wait(NAP);
        }
        down.let_go()
    }

    fn work(&mut self, mouse: &mut dyn Mouse) -> Res<()> {
        let at = self.at.clone();
        let start = at.first;
        let now = || start.elapsed().as_secs_f64() - start.saturating_duration_since(Instant::now()).as_secs_f64(); // seconds since the first click, or until then
        let mut due = 0.0f64;
        while !at.wait(due - now()) {
            if self.is_blocked() {
                due = now() + NAP;
                continue;
            }
            let plan = &at.plan;
            let step = plan.turns.after(at.made());
            let vary = if plan.vary > 0.0 { self.luck.between(-plan.vary, plan.vary) } else { 0.0 };
            let least = mouse.fastest() * if plan.how == How::Twice { 2.0 } else { 1.0 };
            let gap = (step.wait.unwrap_or(plan.interval) + vary).max(least);
            self.click(mouse, step.code, gap)?;
            if at.add(1) {
                break;
            }
            due = (due + gap).max(now()); // what is late is made up for by a moment at most, never by a burst
            if let Some(seconds) = plan.rests(at.made()) {
                if at.sleep(seconds) {
                    break;
                }
                due = due.max(now());
            }
        }
        Ok(())
    }

    fn click(&self, mouse: &mut dyn Mouse, code: u16, gap: f64) -> Res<()> {
        let plan = &self.at.plan;
        let times = if plan.how == How::Twice { 2 } else { 1 };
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
        if at.wait(at.waiting()) {
            return Ok(());
        }
        let mut backlog = Backlog::new().ok();
        if mouse.beat() > 0.0 {
            return self.flood_in_beats(mouse, backlog);
        }
        let mut times = 1;
        while !at.halt.is_set() && !at.is_late() {
            if self.hold(&mut backlog) {
                times = (times / 2).max(1);
                continue;
            }
            let now = plan.room(at.made()).min(times as u64) as u32;
            let began = Instant::now();
            if let Some((x, y)) = plan.spot {
                mouse.move_to(x, y)?;
            }
            let made = mouse.burst(&plan.turns.next(at.made(), now), &at.halt)?;
            if at.add(made as u64) {
                break;
            }
            let took = began.elapsed().as_secs_f64();
            if made > 0 && plan.rests(at.made()).is_some_and(|seconds| at.sleep(seconds)) {
                break;
            }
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
        let paused = self.is_blocked();
        let held = !paused && ((self.behind)() || backlog.as_mut().is_some_and(|b| b.full().unwrap_or(false)));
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
        while !at.halt.is_set() && !at.is_late() {
            if self.hold(&mut backlog) {
                if at.held.load(Ordering::Relaxed) {
                    quota = (quota / 2).max(1);
                }
                at.halt.wait(beat / 4.0);
                continue;
            }
            let (began, mut made, mut slowest) = (Instant::now(), 0, 0.0f64);
            let goal = plan.room(at.made()).min(quota as u64) as u32;
            while made < goal && !at.halt.is_set() {
                made += mouse.burst(&plan.turns.next(at.made() + made as u64, MOST.min(goal - made)), &at.halt)?;
            }
            if at.add(made as u64) {
                break;
            }
            if let Some(seconds) = plan.rests(at.made()).filter(|_| made > 0) {
                if at.sleep(seconds) {
                    break;
                }
                continue; // that says nothing about how busy the desktop is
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

        fn prepare(&mut self, _turns: &Turns) -> bool {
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

        fn prepare(&mut self, _turns: &Turns) -> bool {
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
        let plan = Plan { interval: 0.1, ..plan(&[LEFT]) };
        let mut run = Run::start(1, plan, mouse, Arc::new(|| false), Arc::new(|| false), Post::new(to, Arc::new(crate::base::Bell::new().unwrap())));
        std::thread::sleep(Duration::from_millis(50));
        let began = Instant::now();
        assert!(!run.stop());
        assert!(began.elapsed() < PATIENCE + Duration::from_secs(1));
    }

    /// These in turn, as fast as possible, until it is stopped.
    fn plan(codes: &[u16]) -> Plan {
        Plan { interval: 0.0, vary: 0.0, turns: Turns::new(codes.iter().map(|code| Step::of(*code)).collect()), how: How::Once, count: 0, time: 0.0, rest: None, spot: None, delay: 0.0 }
    }

    type Told = Arc<Mutex<Vec<(u16, bool)>>>;

    fn begin(plan: Plan, beat: f64, blocked: Ask) -> (Run, Told, std::sync::mpsc::Receiver<Msg>) {
        let all = Told::default();
        let mouse: SharedMouse = Arc::new(Mutex::new(Box::new(Notes { all: all.clone(), beat })));
        let (to, from) = std::sync::mpsc::channel();
        (Run::start(1, plan, mouse, blocked, Arc::new(|| false), Post::new(to, Arc::new(crate::base::Bell::new().unwrap()))), all, from)
    }

    /// What the mouse is told until the plan is done, the number of clicks, and how many seconds that took.
    fn carried_out(plan: Plan, beat: f64) -> (Vec<(u16, bool)>, u64, f64) {
        let began = Instant::now();
        let (mut run, all, from) = begin(plan, beat, Arc::new(|| false));
        let end = from.recv_timeout(Duration::from_secs(20)).unwrap();
        let took = began.elapsed().as_secs_f64();
        assert!(matches!(end, Msg::Over(1, error) if error.is_empty()));
        run.stop();
        (std::mem::take(&mut *hold(&all)), run.at.made(), took)
    }

    /// The ways to click: with a time between two clicks, and as fast as possible on both kinds of desktops.
    const PACES: [(f64, f64); 3] = [(0.001, 0.0), (0.0, 0.0), (0.0, 0.004)];

    fn click(code: u16) -> [(u16, bool); 2] {
        [(code, true), (code, false)]
    }

    #[test]
    fn all_take_turns_and_each_is_let_go_before_the_next() {
        use crate::codes::RIGHT;
        for (interval, beat) in PACES {
            for codes in [&[LEFT][..], &[LEFT, RIGHT], &[LEFT, 18, LEFT, RIGHT]] {
                let (told, made, _) = carried_out(Plan { interval, count: 101, ..plan(codes) }, beat);
                let wanted: Vec<_> = (0..101).flat_map(|n| click(codes[n % codes.len()])).collect();
                assert!(told == wanted && made == 101, "every {interval} s, beat {beat}: {told:?}");
            }
        }
    }

    #[test]
    fn a_step_can_have_a_time_of_its_own() {
        let turns = Turns::new(vec![Step::of(LEFT), Step { code: 18, wait: Some(0.15) }, Step { code: 19, wait: Some(0.05) }]);
        for interval in [0.0, 0.002] {
            let (told, _, took) = carried_out(Plan { interval, count: 6, turns: turns.clone(), ..plan(&[]) }, 0.0);
            assert_eq!(told, [LEFT, 18, 19, LEFT, 18, 19].map(click).concat());
            assert!((0.35..0.6).contains(&took), "every {interval} s: {took}"); // 0.15 + 0.05 + 0.15 and what lies between
        }
    }

    #[test]
    fn it_rests_after_every_burst() {
        let _alone = hold(&crate::backlog::ALONE);
        for (interval, beat) in PACES {
            let (told, made, took) = carried_out(Plan { interval, count: 30, rest: Some((10, 0.1)), ..plan(&[LEFT]) }, beat);
            assert!(told == [click(LEFT); 30].concat() && made == 30);
            assert!((0.2..0.45).contains(&took), "every {interval} s, beat {beat}: {took}");
        }
    }

    #[test]
    fn it_ends_when_its_time_is_over() {
        let _alone = hold(&crate::backlog::ALONE);
        for (interval, beat) in PACES {
            for rest in [None, Some((5, 30.0))] {
                let (told, made, took) = carried_out(Plan { interval, time: 0.2, rest, ..plan(&[LEFT]) }, beat);
                assert!(told.len() as u64 == 2 * made && (rest.is_none() && made > 10 || made == 5), "every {interval} s, beat {beat}: {made}");
                assert!((0.2..0.45).contains(&took), "every {interval} s, beat {beat}: {took}");
            }
        }
        // the time counts from the first click, not from the start
        let (_, made, took) = carried_out(Plan { interval: 0.01, time: 0.1, delay: 0.2, ..plan(&[LEFT]) }, 0.0);
        assert!(made > 5 && (0.3..0.45).contains(&took), "{made} in {took}");
    }

    #[test]
    fn what_is_held_down_is_let_go_at_the_end() {
        let shift = 42;
        let (told, made, took) = carried_out(Plan { how: How::Held, time: 0.1, ..plan(&[17, shift, 17, LEFT]) }, 0.0);
        assert_eq!((told, made), (vec![(17, true), (shift, true), (LEFT, true), (LEFT, false), (shift, false), (17, false)], 1));
        assert!((0.1..0.3).contains(&took), "{took}");
        // by the user
        let (mut run, all, _from) = begin(Plan { how: How::Held, ..plan(&[shift]) }, 0.0, Arc::new(|| false));
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!((hold(&all).clone(), our_mods()), (vec![(shift, true)], crate::codes::SHIFT));
        assert!(run.stop());
        assert_eq!((hold(&all).clone(), our_mods()), (click(shift).to_vec(), Mods(0)));
    }

    #[test]
    fn what_is_held_down_is_let_go_while_our_own_window_would_get_it() {
        let over = Arc::new(AtomicBool::new(false));
        let seen = over.clone();
        let (mut run, all, _from) = begin(Plan { how: How::Held, ..plan(&[LEFT]) }, 0.0, Arc::new(move || seen.load(Ordering::SeqCst)));
        let after = |on| {
            over.store(on, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(80));
            hold(&all).clone()
        };
        assert_eq!(after(false), [(LEFT, true)]);
        assert_eq!(after(true), click(LEFT));
        assert_eq!(after(false), [(LEFT, true), (LEFT, false), (LEFT, true)]);
        run.stop();
        assert_eq!(*hold(&all), [click(LEFT); 2].concat());
    }

    /// Breaks down at the second press.
    struct Broken(Told);

    impl Mouse for Broken {
        fn fastest(&self) -> f64 {
            0.001
        }

        fn beat(&self) -> f64 {
            0.0
        }

        fn prepare(&mut self, _turns: &Turns) -> bool {
            true
        }

        fn button(&mut self, code: u16, down: bool) -> Res<()> {
            hold(&self.0).push((code, down));
            if (code, down) == (18, true) { failed("It is broken.") } else { Ok(()) }
        }

        fn burst(&mut self, _codes: &[u16], _halt: &Halt) -> Res<u32> {
            panic!("It is broken, too.")
        }
    }

    #[test]
    fn nothing_stays_down_when_something_breaks_down() {
        for how in [How::Held, How::Once] {
            let all = Told::default();
            let (to, from) = std::sync::mpsc::channel();
            let post = Post::new(to, Arc::new(crate::base::Bell::new().unwrap()));
            let mut run = Run::start(1, Plan { how, ..plan(&[17, 18]) }, Arc::new(Mutex::new(Box::new(Broken(all.clone())))), Arc::new(|| false), Arc::new(|| false), post);
            let Msg::Over(1, error) = from.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!() };
            run.stop();
            match how {
                How::Held => assert_eq!((error.english().as_str(), hold(&all).clone()), ("It is broken.", vec![(17, true), (18, true), (18, false), (17, false)])),
                _ => assert_eq!(error.english(), "The clicking broke down."),
            }
        }
    }

    #[test]
    fn a_plan_says_what_it_presses() {
        use crate::codes::RIGHT;
        assert_eq!(plan(&[LEFT]).to_string(), "Left button, as fast as possible, until stopped");
        assert_eq!(plan(&[LEFT, RIGHT]).to_string(), "Left button and Right button, in turn, as fast as possible, until stopped");
        let turns = Turns::new(vec![Step { code: LEFT, wait: Some(0.5) }, Step::of(18)]);
        let some = Plan { interval: 0.1, turns: turns.clone(), rest: Some((10, 5.0)), time: 60.0, ..plan(&[]) };
        assert_eq!(some.to_string(), "Left button (0.5 s) and key 18, in turn, every 0.1 s, a rest of 5 s after every 10, for 60 s");
        assert_eq!(Plan { how: How::Held, turns, ..plan(&[]) }.to_string(), "Left button and key 18, held down, until stopped");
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
