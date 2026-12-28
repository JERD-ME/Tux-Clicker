//! The hotkeys, read straight from the keyboards, for Wayland desktops that have no other way, and for games that keep all keys for themselves. The
//! system lets only the administrator read them, see access.rs. Only the chosen keys and the modifiers are looked at. Nothing is kept.

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustix::fs::{Access, access, inotify};

use crate::base::{Bell, Res, failed, hold, wait_for};
use crate::codes::Mods;
use crate::hotkey::{Stroke, Wanted};

const LIST: &str = "/proc/bus/input/devices";
const USUAL: [usize; 4] = [30, 44, 28, 57]; // A, Z, Enter, Space: what has all of these is a keyboard to type on
const EVENT: usize = 24;
const DROPPED: u16 = 3; // what the kernel says when more came than it could keep for us
const FOLDER: &str = "/dev/input";
const SETTLE: Duration = Duration::from_secs(1); // after which the system has set who may read a new keyboard

fn find_in(list: &str) -> Vec<String> {
    let mut found = vec![];
    for block in list.split("\n\n") {
        let line = |start: &str| block.lines().find_map(|l| l.strip_prefix(start));
        let event = line("H: Handlers=").and_then(|all| all.split_whitespace().find(|h| h.strip_prefix("event").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))));
        // the last number holds the keys 0 to 63, the one before it 64 to 127, and so on
        let bits: Vec<u64> = line("B: KEY=").unwrap_or("").split_whitespace().rev().map(|n| u64::from_str_radix(n, 16).unwrap_or(0)).collect();
        let has = |key: usize| bits.get(key / 64).is_some_and(|part| part >> (key % 64) & 1 == 1);
        if let Some(event) = event
            && USUAL.into_iter().all(has)
            && !block.contains("Tux Clicker")
        {
            found.push(format!("/dev/input/{event}"));
        }
    }
    found
}

/// The device files of all keyboards.
pub fn find() -> Vec<String> {
    std::fs::read(LIST).map(|list| find_in(&String::from_utf8_lossy(&list))).unwrap_or_default()
}

/// How many keyboards there are, and how many of them the user may read. A gaming mouse counts as a keyboard as well, and some systems open that one alone.
pub fn count() -> (usize, usize) {
    let found = find();
    (found.len(), found.iter().filter(|path| access(path.as_str(), Access::READ_OK).is_ok()).count())
}

/// Whether the user may read all of them. With one missing, it could be the one that they type on.
pub fn allowed() -> bool {
    all(count())
}

fn all((there, open): (usize, usize)) -> bool {
    there > 0 && open == there
}

/// Listens for some keys until it is dropped.
pub struct KeyboardKey {
    keys: Arc<Mutex<Vec<Wanted>>>,
    /// How many keyboards there are, and how many of them it hears.
    heard: Arc<Mutex<(usize, usize)>>,
    bell: Arc<Bell>,
    thread: Option<JoinHandle<()>>,
}

struct Keyboard {
    path: String,
    file: File,
}

/// Opens the keyboards that aren't open yet, as far as that is allowed. Says how many there are, and how many are open.
fn open_more(open: &mut Vec<Keyboard>) -> (usize, usize) {
    let found = find();
    for path in &found {
        if open.iter().all(|k| k.path != *path)
            && let Ok(file) = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)
        {
            open.push(Keyboard { path: path.clone(), file });
        }
    }
    (found.len(), open.len())
}

/// Something to read as soon as a keyboard comes or goes.
fn watch() -> Res<OwnedFd> {
    let watch = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    inotify::add_watch(&watch, FOLDER, inotify::WatchFlags::CREATE | inotify::WatchFlags::DELETE | inotify::WatchFlags::ATTRIB)?;
    Ok(watch)
}

impl KeyboardKey {
    /// heard: what the key is for, and what happened to it.
    pub fn new(keys: Vec<Wanted>, heard: impl Fn(u32, Stroke) + Send + 'static, lost: impl Fn() + Send + 'static, changed: impl Fn() + Send + 'static) -> Res<KeyboardKey> {
        let mut open = vec![];
        let count = open_more(&mut open);
        if open.is_empty() {
            return failed("No keyboard could be read.");
        }
        let (keys, count, bell) = (Arc::new(Mutex::new(keys)), Arc::new(Mutex::new(count)), Arc::new(Bell::new()?));
        let (now, numbers, end) = (keys.clone(), count.clone(), bell.clone());
        let thread = std::thread::Builder::new().name("hotkey".into()).spawn(move || Self::listen(open, &now, &numbers, &end, heard, lost, changed))?;
        Ok(KeyboardKey { keys, heard: count, bell, thread: Some(thread) })
    }

    /// Other keys from now on. The files stay open, or the password would be needed again.
    pub fn change(&self, keys: Vec<Wanted>) {
        *hold(&self.keys) = keys;
    }

    /// How many keyboards there are, and how many of them it hears.
    pub fn heard(&self) -> (usize, usize) {
        *hold(&self.heard)
    }

    fn listen(mut open: Vec<Keyboard>, keys: &Mutex<Vec<Wanted>>, count_heard: &Mutex<(usize, usize)>, end: &Bell, heard: impl Fn(u32, Stroke), lost: impl Fn(), changed: impl Fn()) {
        let mut held: Vec<u16> = vec![];
        let mut down: Vec<(u32, u16)> = vec![]; // those of our keys that are pressed
        // when it isn't known any more what is down, nothing is: clicks that go on only while a key is held have to end then
        let forget = |held: &mut Vec<u16>, down: &mut Vec<(u32, u16)>| {
            held.clear();
            down.drain(..).for_each(|(what, _)| heard(what, Stroke::Up));
        };
        let watch = watch().ok(); // without it, a keyboard that is plugged in later isn't heard
        let mut look: Option<Instant> = None; // when to look for new keyboards
        let mut gone = 0; // how many went away, and didn't come back so far
        loop {
            let mut all: Vec<BorrowedFd> = open.iter().map(|k| k.file.as_fd()).collect();
            all.push(end.as_fd());
            all.extend(watch.iter().map(|w| w.as_fd()));
            let ready = wait_for(&all, look.map(|then| then.saturating_duration_since(Instant::now()).as_secs_f64()));
            let count = open.len();
            if ready[count] {
                return;
            }
            if let Some(watch) = watch.as_ref().filter(|_| ready[count + 1]) {
                while rustix::io::read(watch, &mut [0u8; 4096]).is_ok_and(|n| n > 0) {}
                look = look.or(Some(Instant::now() + SETTLE));
            }
            for (_, keyboard) in open.iter_mut().enumerate().filter(|(n, _)| ready[*n]) {
                let mut data = [0u8; EVENT * 64];
                let got = match keyboard.file.read(&mut data) {
                    Ok(got) if got > 0 => got,
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => continue,
                    _ => {
                        keyboard.path.clear(); // unplugged
                        forget(&mut held, &mut down);
                        continue;
                    }
                };
                for event in data[..got].as_chunks::<EVENT>().0 {
                    let kind = u16::from_ne_bytes([event[16], event[17]]);
                    let code = u16::from_ne_bytes([event[18], event[19]]);
                    let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
                    if kind == 0 && code == DROPPED {
                        forget(&mut held, &mut down); // or a Ctrl that was let go meanwhile would seem to be down for ever
                    }
                    if kind != 1 || value == 2 {
                        continue;
                    }
                    let mods = held.iter().filter_map(|k| Mods::of_key(*k)).fold(Mods(0), |all, one| all.with(one, true));
                    if value == 0 {
                        down.extract_if(.., |(_, one)| *one == code).for_each(|(what, _)| heard(what, Stroke::Up));
                    }
                    let ours = if value == 1 { hold(keys).iter().find(|key| (key.code, key.mods) == (code, mods)).map(|key| key.what) } else { None };
                    if let Some(what) = ours {
                        down.push((what, code));
                        heard(what, Stroke::Down);
                    }
                    if Mods::of_key(code).is_some() {
                        held.retain(|k| *k != code);
                        if value == 1 {
                            held.push(code);
                        }
                    }
                }
            }
            open.retain(|k| !k.path.is_empty());
            if open.len() < count {
                gone += count - open.len();
                look = look.or(Some(Instant::now() + SETTLE));
            }
            if look.is_some_and(|then| then <= Instant::now()) {
                look = None;
                let before = open.len();
                let (there, now) = open_more(&mut open);
                gone = if now == there { 0 } else { gone.saturating_sub(now - before) };
                if open.is_empty() && watch.is_none() {
                    return lost();
                }
                // Programs such as Steam make keyboards of their own. When one of those comes that can't be read, nothing is missing
                let old = *hold(count_heard);
                let new = if now == 0 { (there.max(1), 0) } else if old.0 > old.1 || gone > 0 { (there, now) } else { (now, now) };
                if new != old {
                    *hold(count_heard) = new;
                    changed();
                }
            }
        }
    }
}

impl Drop for KeyboardKey {
    fn drop(&mut self) {
        self.bell.ring();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keyboards_to_type_on_are_found() {
        let list = "I: Bus=0019\nN: Name=\"Power Button\"\nH: Handlers=kbd event0 \nB: EV=3\nB: KEY=10000000000000 0\n\n\
                    I: Bus=0011\nN: Name=\"AT Translated Set 2 keyboard\"\nH: Handlers=sysrq kbd event3 leds \nB: EV=120013\nB: KEY=402000000 3803078f800d001 feffffdfffefffff fffffffffffffffe\n\n\
                    I: Bus=0006\nN: Name=\"Tux Clicker keyboard\"\nH: Handlers=sysrq kbd event9 \nB: EV=3\nB: KEY=ffffffffffffff ffffffffffffffff ffffffffffffffff fffffffffffffffe\n\n\
                    N: Name=\"Mouse\"\nH: Handlers=mouse0 event4 \nB: EV=17\nB: KEY=1f0000 0 0 0 0\n";
        assert_eq!(find_in(list), ["/dev/input/event3"]);
    }

    #[test]
    fn a_mouse_that_counts_as_a_keyboard_is_not_enough() {
        assert!(all((1, 1)) && all((2, 2)));
        assert!(!all((2, 1)) && !all((2, 0)) && !all((0, 0)));
    }
}
