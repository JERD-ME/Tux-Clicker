//! One button of the mouse, read straight from the mouse, for clicks that go on only while it is held down. No Wayland desktop tells a program about that.
//! The system lets only the administrator read a mouse, see access.rs. Only the chosen button is looked at, and nothing is kept.
//!
//! Where the app clicks with the same button, it takes the mouse for itself while the user holds it, after the desktop was told that it is let go. A
//! double of the mouse, made for this, hands on everything else meanwhile, such as each move. When the button is let go, or this app ends for whatever
//! reason, the desktop hears the mouse itself again.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustix::fs::Access;
use rustix::time::{ClockId, clock_gettime};

use crate::base::{Bell, Res, failed, hold, wait_for};
use crate::codes::LEFT;
use crate::devices::{self, Has};
use crate::finger::{Finger, Watch};
use crate::keyboards;
use crate::uinput::{self, EV_ABS, EV_KEY, EV_REL, EV_SYN};

const EVENT: usize = 24;
const DROPPED: u16 = 3; // what the kernel says when more came than it could keep for us
const PAD: u16 = 0x145; // a finger on a touchpad
const PEN: u16 = 0x140;
const TRIES: usize = 20; // some mice say with every move which buttons are down, which can come in between
const GRAB: u32 = 0x4004_4590;
const SET_CLOCK: u32 = 0x4004_45a0;
const SET_MASK: u32 = 0x4010_4593;
const IDS: u32 = 0x8008_4502;
const NAME: u32 = 0x8050_4506; // 80 letters
const PROPS: u32 = 0x8008_4509; // 8 bytes
const DOWN: u32 = 0x8060_4518; // 96 bytes: a bit for each of 768 keys and buttons
const BITS: u32 = 0x8060_4520; // the same, plus the kind of event
const PLACE: u32 = 0x8018_4540; // plus the axis

fn is_mouse(has: &dyn Fn(Has, usize) -> bool) -> bool {
    let moves = [Has::Rel, Has::Abs].into_iter().any(|kind| has(kind, 0) && has(kind, 1));
    has(Has::Key, LEFT.into()) && moves && !has(Has::Key, PEN.into())
}

/// The device files of all mice.
pub fn find() -> Vec<String> {
    devices::find(is_mouse).into_iter().map(|one| one.path).collect()
}

/// How many mice there are, and how many of them the user may read and write. Of those that a program has made, only the open ones count: nobody
/// holds a finger on them.
pub fn count() -> (usize, usize) {
    let found: Vec<bool> = devices::find(is_mouse).iter().map(|one| (one.made, devices::open_for(&one.path, Access::READ_OK | Access::WRITE_OK))).filter(|(made, open)| *open || !made).map(|(_, open)| open).collect();
    (found.len(), found.iter().filter(|open| **open).count())
}

/// Whether the user may read all of them, and make doubles of them.
pub fn allowed() -> bool {
    let (there, open) = count();
    there > 0 && open == there && uinput::allowed()
}

/// Asks the kernel something about a device that it answers with bytes.
fn ask<const N: usize>(file: &File, what: u32) -> std::io::Result<[u8; N]> {
    debug_assert_eq!(what >> 16 & 0x3fff, N as u32);
    let mut answer = [0u8; N];
    // SAFETY: the size of the answer is a part of the request, and it is the size of this.
    let done = unsafe { libc::ioctl(file.as_raw_fd(), what as libc::Ioctl, answer.as_mut_ptr()) };
    if done < 0 { Err(std::io::Error::last_os_error()) } else { Ok(answer) }
}

fn numbers(bits: &[u8]) -> Vec<u16> {
    (0..bits.len() * 8).filter(|n| bits[n / 8] >> (n % 8) & 1 == 1).map(|n| n as u16).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Event {
    /// Since the PC was started.
    time: Duration,
    kind: u16,
    code: u16,
    value: i32,
}

impl Event {
    fn read(data: &[u8; EVENT]) -> Event {
        let long = |at: usize| i64::from_ne_bytes(data[at..at + 8].try_into().unwrap_or_default()).max(0) as u64;
        let short = |at: usize| u16::from_ne_bytes([data[at], data[at + 1]]);
        Event { time: Duration::from_secs(long(0)) + Duration::from_micros(long(8)), kind: short(16), code: short(18), value: i32::from_ne_bytes([data[20], data[21], data[22], data[23]]) }
    }
}

/// By the clock of the events, which says whole microseconds.
fn now() -> Duration {
    let now = clock_gettime(ClockId::Monotonic);
    Duration::from_secs(now.tv_sec.max(0) as u64) + Duration::from_micros(now.tv_nsec as u64 / 1000)
}

/// What has to be done about an event while the mouse is ours.
#[derive(Debug, PartialEq)]
enum Act {
    /// The double does the same.
    Pass(u16, u16, i32),
    /// The desktop has to hear from the mouse itself that this button is let go.
    Lift(u16),
}

/// What is down while the mouse is ours.
#[derive(Debug, Default)]
struct Taken {
    /// These were already. The desktop has them for down on the mouse itself.
    before: Vec<u16>,
    /// This one was lifted, which comes back to us.
    echo: Option<u16>,
    /// These went down since then, so they are down on the double.
    since: Vec<u16>,
}

impl Taken {
    /// down: what was down at first. came: what has happened since then. The desktop has heard what was until this time.
    fn new(mut down: Vec<u16>, came: &[Event], time: Duration) -> Taken {
        for event in came.iter().filter(|event| event.kind == EV_KEY && event.time <= time) {
            down.retain(|one| *one != event.code);
            if event.value > 0 {
                down.push(event.code);
            }
        }
        Taken { before: down, ..Taken::default() }
    }

    /// held: the button that the app clicks with meanwhile, so that the desktop hears nothing of it.
    fn act(&mut self, event: Event, held: Option<u16>) -> Option<Act> {
        let (kind, code, value) = (event.kind, event.code, event.value);
        match kind {
            EV_REL | EV_ABS => return Some(Act::Pass(kind, code, value)),
            EV_KEY if value < 2 && held != Some(code) => {}
            _ => return None,
        }
        if self.echo == Some(code) {
            if value == 0 {
                self.echo = None;
            }
            return None;
        }
        if value == 1 {
            let new = !self.before.contains(&code) && !self.since.contains(&code);
            return new.then(|| {
                self.since.push(code);
                Act::Pass(kind, code, 1)
            });
        }
        if self.since.extract_if(.., |one| *one == code).count() > 0 {
            return Some(Act::Pass(kind, code, 0));
        }
        (self.before.extract_if(.., |one| *one == code).count() > 0).then(|| {
            self.echo = Some(code);
            Act::Lift(code)
        })
    }

    /// Whether the desktop can have the mouse back without missing that something is let go.
    fn is_over(&self) -> bool {
        self.since.is_empty() && self.echo.is_none()
    }
}

/// What hands on the rest while the mouse is ours.
enum Double {
    /// Nothing.
    None,
    /// It can be made with this, which was opened together with the mouse, because that needs the same permission.
    Maker(File),
    /// It is there since then.
    There(uinput::Device, Instant),
}

struct Mouse {
    path: String,
    file: File,
    /// It is a touchpad. The finger that presses stays where it is, so there is hardly anything to hand on, and nothing does that.
    pad: bool,
    double: Double,
    /// The axes that say a place, such as on a tablet or in a virtual machine.
    places: Vec<u16>,
    taken: Option<Taken>,
    /// What the double is to do as soon as the event is complete.
    part: Vec<u8>,
    /// Some events are missing, so what comes until the next complete one makes no sense.
    lost: bool,
}

impl Mouse {
    fn open(path: &str) -> std::io::Result<Mouse> {
        let file = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(path)?;
        Self::set(&file, SET_CLOCK, libc::CLOCK_MONOTONIC as u32)?;
        let pad = numbers(&ask::<96>(&file, BITS + u32::from(EV_KEY))?).contains(&PAD);
        let double = if pad { Double::None } else { uinput::maker().map_or(Double::None, Double::Maker) };
        let places = numbers(&ask::<96>(&file, BITS + u32::from(EV_ABS))?).into_iter().filter(|axis| *axis < 64).collect();
        Ok(Mouse { path: path.into(), file, pad, double, places, taken: None, part: vec![], lost: false })
    }

    fn set(file: &File, what: u32, to: u32) -> std::io::Result<()> {
        // SAFETY: this request reads one number, which is there. The one for GRAB is the number itself.
        let done = unsafe { if what == GRAB { libc::ioctl(file.as_raw_fd(), what as libc::Ioctl, to as usize) } else { libc::ioctl(file.as_raw_fd(), what as libc::Ioctl, &raw const to) } };
        if done < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    }

    fn grab(&self, on: bool) -> std::io::Result<()> {
        Self::set(&self.file, GRAB, on.into())
    }

    /// Which kinds of events come to us. A mouse tells of its moves up to 8000 times a second, which nobody wants to know as long as nothing is held.
    fn listen(&self, all: bool) {
        #[repr(C)]
        struct Mask {
            kind: u32,
            size: u32,
            bits: u64,
        }
        let bits: u32 = if all { u32::MAX } else { 1 << EV_SYN | 1 << EV_KEY };
        let mask = Mask { kind: 0, size: 4, bits: &raw const bits as u64 };
        // SAFETY: the kernel reads the mask and the four bytes that it points to. Older kernels don't know this, and we get everything then.
        unsafe { libc::ioctl(self.file.as_raw_fd(), SET_MASK as libc::Ioctl, &raw const mask) };
    }

    /// The buttons that are down. The kernel then takes back what it has told of buttons and what wasn't read yet, as this says it already.
    fn down(&self) -> Vec<u16> {
        ask::<96>(&self.file, DOWN).map(|bits| numbers(&bits)).unwrap_or_default()
    }

    /// Does as if the mouse itself had said this. Whoever may hear the mouse hears it.
    fn say(&self, code: u16, down: bool) -> std::io::Result<()> {
        (&self.file).write_all(&[uinput::event(EV_KEY, code, down.into()), uinput::event(EV_SYN, 0, 0)].concat())
    }

    /// Whether it is still plugged in.
    fn is_there(&self) -> bool {
        ask::<8>(&self.file, IDS).is_ok()
    }

    /// What has come since the last time. Nothing: the mouse is gone.
    fn read(&mut self) -> Option<Vec<Event>> {
        let mut data = [0u8; EVENT * 64];
        match self.file.read(&mut data) {
            Ok(got) if got > 0 => Some(data[..got].as_chunks::<EVENT>().0.iter().map(Event::read).collect()),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Some(vec![]),
            _ => None,
        }
    }

    fn read_all(&mut self) -> Vec<Event> {
        std::iter::from_fn(|| self.read().filter(|events| !events.is_empty())).flatten().collect()
    }

    /// Gets ready to hear a button. Whatever came before doesn't matter.
    fn begin(&mut self, watch: Watch) {
        self.listen(false);
        self.read_all();
        self.lost = false;
        self.double = match std::mem::replace(&mut self.double, Double::None) {
            Double::Maker(maker) if watch.hide => self.like(maker).map_or(Double::None, |double| Double::There(double, Instant::now())),
            other => other,
        };
    }

    /// A device that can do the same, with the same name and numbers, so that the desktop treats it with the settings for this mouse.
    fn like(&self, maker: File) -> std::io::Result<uinput::Device> {
        let bits = |kind: u16| ask::<96>(&self.file, BITS + u32::from(kind)).map(|bits| numbers(&bits));
        let name = ask::<80>(&self.file, NAME)?;
        let ids = ask::<8>(&self.file, IDS)?;
        let place = |axis: &u16| self.place(*axis).map(|[_, least, most, fuzz, flat, _]| (*axis, [most, least, fuzz, flat]));
        let kind = uinput::Kind {
            name: String::from_utf8_lossy(name.split(|b| *b == 0).next().unwrap_or_default()).into_owned(),
            ids: [0, 1, 2, 3].map(|n| u16::from_ne_bytes([ids[2 * n], ids[2 * n + 1]])),
            keys: bits(EV_KEY)?,
            axes: bits(EV_REL)?,
            places: self.places.iter().map(place).collect::<Result<_, _>>()?,
            props: numbers(&ask::<8>(&self.file, PROPS)?),
        };
        uinput::Device::make(maker, &kind)
    }

    /// Where the mouse is on this axis, the least and the most, by how much it may be wrong or rest, and the points per millimeter.
    fn place(&self, axis: u16) -> std::io::Result<[i32; 6]> {
        let about = ask::<24>(&self.file, PLACE + u32::from(axis))?;
        Ok([0, 1, 2, 3, 4, 5].map(|n| i32::from_ne_bytes([about[4 * n], about[4 * n + 1], about[4 * n + 2], about[4 * n + 3]])))
    }

    /// When the desktop knows the double, as far as there is one.
    fn ready(&self) -> Option<Instant> {
        if let Double::There(_, since) = &self.double { Some(*since + uinput::SETTLE) } else { None }
    }

    /// Lets go of the button as far as the desktop can tell, although the user holds it. No: they have let go of it in this very moment.
    fn hide(&mut self, button: u16) -> std::io::Result<bool> {
        if let Some(taken) = &mut self.taken {
            // it is ours since the button was held the last time, because another one is still down
            taken.since.retain(|one| *one != button);
            self.part.extend(uinput::event(EV_KEY, button, 0));
            self.pass();
            return Ok(true);
        }
        if !self.pad && !matches!(self.double, Double::There(..)) {
            return Err(std::io::Error::other(tr!("What would move the pointer meanwhile couldn't be made.")));
        }
        self.listen(true);
        for _ in 0..TRIES {
            self.read_all();
            let mut down = self.down();
            if !down.contains(&button) {
                self.listen(false);
                return Ok(false);
            }
            down.retain(|one| *one != button);
            // The kernel leaves out what it knows already, so it has to have the button for down again at once, or it would never tell that the user lets go.
            // It keeps that to itself until the event is complete, and by then the mouse is ours
            let began = now();
            (&self.file).write_all(&[uinput::event(EV_KEY, button, 0), uinput::event(EV_SYN, 0, 0), uinput::event(EV_KEY, button, 1)].concat())?;
            self.grab(true)?;
            let time = now();
            let came = self.read().unwrap_or_default();
            let of_button: Vec<&Event> = came.iter().filter(|event| event.kind == EV_KEY && event.code == button).collect();
            if of_button.iter().enumerate().any(|(n, event)| event.value == 0 && (n > 0 || event.time < began)) {
                self.say(button, false)?;
                self.grab(false)?;
                self.listen(false);
                return Ok(false);
            }
            if of_button.iter().all(|event| event.value == 0 || event.time > time) {
                (&self.file).write_all(&uinput::event(EV_SYN, 0, 0))?;
                self.taken = Some(Taken::new(down, &came, time));
                came.into_iter().filter(|event| event.time > time).for_each(|event| self.hand_on(event, Some(button)));
                // the mouse only tells of the axis that changes, and the double doesn't know where the other one is
                for axis in &self.places {
                    self.part.extend(uinput::event(EV_ABS, *axis, self.place(*axis)?[0]));
                }
                self.pass();
                return Ok(true);
            }
            self.grab(false)?;
        }
        self.listen(false);
        Err(std::io::Error::other(tr!("It says all the time that the button is down.")))
    }

    /// The desktop has the mouse again.
    fn give_back(&mut self) {
        let Some(taken) = self.taken.take() else { return };
        for code in taken.since {
            self.part.extend(uinput::event(EV_KEY, code, 0));
        }
        self.pass();
        let _ = self.grab(false);
        self.listen(false);
    }

    /// The double does what has come together.
    fn pass(&mut self) {
        if let Double::There(double, _) = &self.double
            && !self.part.is_empty()
        {
            self.part.extend(uinput::event(EV_SYN, 0, 0));
            let _ = double.write(&self.part); // the next one may arrive
        }
        self.part.clear();
    }

    /// While the mouse is ours: sees to it that the desktop learns what it has to know.
    fn hand_on(&mut self, event: Event, held: Option<u16>) {
        let Some(taken) = &mut self.taken else { return };
        match taken.act(event, held) {
            Some(Act::Pass(kind, code, value)) => self.part.extend(uinput::event(kind, code, value)),
            Some(Act::Lift(code)) => {
                // The kernel has it for let go already, and the desktop doesn't
                let _ = self.grab(false).and_then(|()| self.say(code, true)).and_then(|()| self.say(code, false));
                let _ = self.grab(true);
            }
            None => {}
        }
    }

    /// Everything that has happened to the mouse.
    fn hear(&mut self, events: Vec<Event>, watch: &Watch, finger: &mut Finger) {
        for event in events {
            if event.kind == EV_SYN {
                if event.code == DROPPED {
                    self.lost = true;
                    self.part.clear();
                } else if std::mem::take(&mut self.lost) {
                    self.look_again(watch, finger);
                    self.pass();
                    break; // what else has come is older than that
                }
                self.pass();
            } else if !self.lost {
                self.one(event, watch, finger);
            }
        }
        if self.taken.as_ref().is_some_and(Taken::is_over) && finger.is_up() {
            self.give_back();
        }
    }

    fn one(&mut self, event: Event, watch: &Watch, finger: &mut Finger) {
        self.hand_on(event, finger.is_held().then_some(watch.button));
        if (event.kind, event.code) == (EV_KEY, watch.button) {
            match event.value {
                0 => finger.let_go(),
                1 => finger.press(Instant::now(), watch),
                _ => {}
            }
        }
    }

    /// Some events are missing. Whatever was let go meanwhile has to be known.
    fn look_again(&mut self, watch: &Watch, finger: &mut Finger) {
        let down = self.down();
        let mut ours = vec![watch.button];
        if let Some(taken) = &mut self.taken {
            taken.echo = None;
            ours.extend(taken.before.iter().chain(&taken.since));
        }
        for code in ours.into_iter().filter(|code| !down.contains(code)) {
            self.one(Event { time: Duration::ZERO, kind: EV_KEY, code, value: 0 }, watch, finger);
        }
    }
}

/// Hears a button of all mice for as long as one is asked for. The mice stay open meanwhile, or the password would be needed each time.
pub struct Mice {
    wanted: Arc<Mutex<Option<Watch>>>,
    /// How many mice there are, and how many of them it hears.
    heard: Arc<Mutex<(usize, usize)>>,
    bell: Arc<Bell>,
    over: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

struct Work {
    open: Vec<Mouse>,
    /// The mouse on which the finger is.
    on: Option<String>,
    finger: Finger,
    watch: Option<Watch>,
}

impl Mice {
    /// failed_with: why a button that is held can't be used. changed: a mouse has come or gone.
    pub fn open(finger: Finger, failed_with: impl Fn(std::io::Error) + Send + 'static, changed: impl Fn() + Send + 'static) -> Res<Mice> {
        let mut work = Work { open: vec![], on: None, finger, watch: None };
        let count = work.open_more();
        if work.open.is_empty() {
            return failed("No mouse could be read.");
        }
        let (wanted, heard, bell, over) = (Arc::default(), Arc::new(Mutex::new(count)), Arc::new(Bell::new()?), Arc::new(AtomicBool::new(false)));
        let (now, numbers, ring, end) = (Arc::clone(&wanted), Arc::clone(&heard), Arc::clone(&bell), Arc::clone(&over));
        let thread = std::thread::Builder::new().name("mouse".into()).spawn(move || work.go(&now, &numbers, &ring, &end, failed_with, changed))?;
        Ok(Mice { wanted, heard, bell, over, thread: Some(thread) })
    }

    /// Listens for this button from now on, or for none.
    pub fn watch(&self, what: Option<Watch>) {
        *hold(&self.wanted) = what;
        self.bell.ring();
    }

    /// How many mice there are, and how many of them it hears.
    pub fn heard(&self) -> (usize, usize) {
        *hold(&self.heard)
    }
}

impl Drop for Mice {
    fn drop(&mut self) {
        self.over.store(true, SeqCst);
        self.bell.ring();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Work {
    /// Opens the mice that aren't open yet, as far as that is allowed. Says how many there are, and how many are open.
    fn open_more(&mut self) -> (usize, usize) {
        // while nothing is listened for, nobody notices that one was unplugged, and another one may have its place by now
        self.open.retain(Mouse::is_there);
        if self.on.is_some() && self.on().is_none() {
            self.forget();
        }
        let mut there = 0;
        for one in devices::find(is_mouse) {
            if self.open.iter().any(|mouse| mouse.path == one.path) {
                there += 1;
                continue;
            }
            match Mouse::open(&one.path) {
                Ok(mut mouse) => {
                    if let Some(watch) = self.watch {
                        mouse.begin(watch);
                    }
                    self.open.push(mouse);
                    there += 1;
                }
                Err(_) => there += usize::from(!one.made),
            }
        }
        (there, self.open.len())
    }

    /// The finger is on no mouse any more, as far as that is known.
    fn forget(&mut self) {
        self.on = None;
        self.finger.let_go();
    }

    fn change(&mut self, to: Option<Watch>) {
        if self.watch == to {
            return;
        }
        self.forget();
        self.open.iter_mut().for_each(Mouse::give_back); // the doubles stay, or the desktop would need a moment to notice them each time
        if let Some(watch) = to {
            self.open.iter_mut().for_each(|mouse| mouse.begin(watch));
        }
        self.watch = to;
    }

    fn go(mut self, wanted: &Mutex<Option<Watch>>, heard: &Mutex<(usize, usize)>, bell: &Bell, over: &AtomicBool, failed_with: impl Fn(std::io::Error), changed: impl Fn()) {
        let watch = keyboards::watch().ok(); // without it, a mouse that is plugged in later isn't heard
        let mut look: Option<Instant> = None; // when to look for new mice
        loop {
            let due = self.due();
            let next = due.into_iter().chain(look).min().map(|then| then.saturating_duration_since(Instant::now()).as_secs_f64());
            let mut all: Vec<BorrowedFd> = vec![bell.as_fd()];
            all.extend(watch.iter().map(|w| w.as_fd()));
            let first = all.len();
            if self.watch.is_some() {
                all.extend(self.open.iter().map(|mouse| mouse.file.as_fd()));
            }
            let ready = wait_for(&all, next);
            if over.load(SeqCst) {
                self.forget();
                return;
            }
            if ready[0] {
                bell.quiet();
                let new = *hold(wanted);
                self.change(new);
                continue;
            }
            if let Some(watch) = watch.as_ref().filter(|_| ready[1]) {
                while rustix::io::read(watch, &mut [0u8; 4096]).is_ok_and(|n| n > 0) {}
                look = look.or(Some(Instant::now() + keyboards::SETTLE));
            }
            for n in (0..self.open.len()).filter(|n| ready.get(first + n) == Some(&true)) {
                self.hear(n);
            }
            let before = self.open.len();
            self.open.retain(|mouse| !mouse.path.is_empty());
            if due.is_some_and(|due| due <= Instant::now()) && self.due() == due {
                self.hold(&failed_with);
            }
            if self.open.len() < before {
                look = look.or(Some(Instant::now() + keyboards::SETTLE));
            }
            if look.is_some_and(|then| then <= Instant::now()) {
                look = None;
                *hold(heard) = self.open_more();
                changed();
            }
        }
    }

    fn on(&mut self) -> Option<&mut Mouse> {
        self.open.iter_mut().find(|mouse| self.on.as_ref() == Some(&mouse.path))
    }

    /// When the press becomes one that is held.
    fn due(&self) -> Option<Instant> {
        let due = self.finger.due()?;
        let ready = self.open.iter().find(|mouse| self.on.as_ref() == Some(&mouse.path)).and_then(Mouse::ready);
        Some(ready.map_or(due, |ready| ready.max(due)))
    }

    fn hear(&mut self, n: usize) {
        let Some(watch) = self.watch else { return };
        let mouse = &mut self.open[n];
        let its = self.on.as_ref() == Some(&mouse.path);
        let Some(events) = mouse.read() else {
            mouse.path.clear(); // unplugged
            if its {
                self.forget();
            }
            return;
        };
        if self.on.is_some() && !its {
            return; // the same button of another mouse changes nothing, and that one isn't ours
        }
        mouse.hear(events, &watch, &mut self.finger);
        self.on = (!self.finger.is_up() || mouse.taken.is_some()).then(|| mouse.path.clone());
    }

    /// The button is down for so long that it counts as held.
    fn hold(&mut self, failed_with: &impl Fn(std::io::Error)) {
        let Some(watch) = self.watch else { return };
        if self.finger.is_ours() {
            return self.finger.leave();
        }
        let hidden = self.on().filter(|_| watch.hide).map(|mouse| mouse.hide(watch.button));
        match hidden {
            None | Some(Ok(true)) => self.finger.hold(),
            Some(Ok(false)) => self.forget(),
            Some(Err(e)) => {
                self.finger.leave();
                failed_with(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::{MIDDLE, RIGHT};

    fn event(kind: u16, code: u16, value: i32) -> Event {
        Event { time: Duration::ZERO, kind, code, value }
    }

    #[test]
    fn mice_and_touchpads_are_found() {
        let found = devices::example(is_mouse);
        assert_eq!(found.iter().map(|one| (one.path.as_str(), one.made)).collect::<Vec<_>>(), [("/dev/input/event4", false), ("/dev/input/event5", false), ("/dev/input/event7", true)]);
    }

    #[test]
    fn the_desktop_hears_all_but_the_held_button() {
        let mut taken = Taken { before: vec![RIGHT], ..Taken::default() };
        let mut act = |kind, code, value| taken.act(event(kind, code, value), Some(LEFT));
        assert_eq!(act(EV_REL, 0, -3), Some(Act::Pass(EV_REL, 0, -3)));
        assert_eq!([act(EV_KEY, LEFT, 1), act(EV_KEY, LEFT, 0), act(4, 4, 0x90001)], [None, None, None]);
        assert_eq!([act(EV_KEY, MIDDLE, 1), act(EV_KEY, MIDDLE, 0), act(EV_KEY, MIDDLE, 0)], [Some(Act::Pass(EV_KEY, MIDDLE, 1)), Some(Act::Pass(EV_KEY, MIDDLE, 0)), None]);
        // the right one was down before, so the desktop has to hear of its end from the mouse. What we say there comes back to us
        assert_eq!([act(EV_KEY, RIGHT, 0), act(EV_KEY, RIGHT, 1), act(EV_KEY, RIGHT, 0)], [Some(Act::Lift(RIGHT)), None, None]);
        assert_eq!([act(EV_KEY, RIGHT, 1), act(EV_KEY, RIGHT, 2)], [Some(Act::Pass(EV_KEY, RIGHT, 1)), None]);
        assert!(!taken.is_over());
        // the user has let go of the left one and presses it again, while the right one still is down
        assert_eq!(taken.act(event(EV_KEY, LEFT, 1), None), Some(Act::Pass(EV_KEY, LEFT, 1)));
        assert_eq!(taken.act(event(EV_KEY, LEFT, 0), None), Some(Act::Pass(EV_KEY, LEFT, 0)));
        taken.act(event(EV_KEY, RIGHT, 0), None);
        assert!(taken.is_over());
    }

    #[test]
    fn what_happens_while_the_mouse_becomes_ours_is_not_missed() {
        let at = |time, code, value| Event { time: Duration::from_micros(time), kind: EV_KEY, code, value };
        // the desktop has heard the first three. Then the mouse is ours
        let came = [at(1, LEFT, 0), at(2, RIGHT, 0), at(3, MIDDLE, 1), at(5, RIGHT, 1), at(6, MIDDLE, 0)];
        let mut taken = Taken::new(vec![RIGHT], &came, Duration::from_micros(3));
        assert_eq!(taken.before, [MIDDLE]);
        assert_eq!(came[3..].iter().map(|event| taken.act(*event, Some(LEFT))).collect::<Vec<_>>(), [Some(Act::Pass(EV_KEY, RIGHT, 1)), Some(Act::Lift(MIDDLE))]);
        assert_eq!(now().subsec_nanos() % 1000, 0);
    }

    #[test]
    fn a_mouse_that_was_unplugged_is_forgotten() {
        let (mut finger, said, _) = crate::finger::tests::finger();
        finger.hold();
        let gone = Mouse { path: "gone".into(), file: File::open("/dev/null").unwrap(), pad: true, double: Double::None, places: vec![], taken: None, part: vec![], lost: false };
        let mut work = Work { open: vec![gone], on: Some("gone".into()), finger, watch: None };
        let (there, open) = work.open_more();
        assert!(open <= there && work.on.is_none() && work.open.iter().all(|mouse| mouse.path != "gone"));
        assert_eq!(said.try_iter().collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn an_event_is_read_as_the_kernel_writes_it() {
        let mut data = uinput::event(EV_KEY, LEFT, -1);
        data[..8].copy_from_slice(&5i64.to_ne_bytes());
        data[8..16].copy_from_slice(&7i64.to_ne_bytes());
        assert_eq!(Event::read(&data), Event { time: Duration::new(5, 7000), kind: EV_KEY, code: LEFT, value: -1 });
        assert_eq!(numbers(&[1, 0b1000_0010]), [0, 9, 15]);
    }
}
