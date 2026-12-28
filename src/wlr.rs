//! Clicks and key presses on Wayland desktops that have the "virtual pointer" of wlroots: Sway, Hyprland, niri, labwc, river, Wayfire and others.
//! It needs no permission. This speaks just as much of the Wayland protocol as that takes.

use std::collections::HashMap;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::base::{Halt, Res, failed, wait_for};
use crate::clicks::{Mouse, Turns};
use crate::codes::{ALT, CTRL, Mods, SHIFT, SUPER, is_key};
use crate::wire::{receive, send_file, text_at, u32_at, unreadable, words};

const MANAGER: &str = "zwlr_virtual_pointer_manager_v1";
const SEAT: &str = "wl_seat";
const KEY_MANAGER: &str = "zwp_virtual_keyboard_manager_v1";

// Our numbers for the objects
const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;
const CALLBACK: u32 = 3;

fn now() -> u32 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    (t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000) as u32
}

fn message(target: u32, request: u32, body: &[u8]) -> Vec<u8> {
    let mut whole = words().u32(target).u32((body.len() as u32 + 8) << 16 | request).0;
    whole.extend(body);
    whole
}

/// A connection to the desktop that can do nothing but ask whether it has time.
pub struct Wayland {
    wire: UnixStream,
    rest: Vec<u8>,
    /// What the desktop has, and its numbers for that.
    found: HashMap<String, u32>,
    /// What came along with its words.
    files: Vec<OwnedFd>,
    /// What else it said: the object, the number of the event, and the words.
    news: Vec<(u32, u32, Vec<u8>)>,
    /// The first number that isn't taken. The desktop wants them without gaps.
    free: u32,
}

impl Wayland {
    pub fn connect() -> io::Result<Wayland> {
        let name = std::env::var_os("WAYLAND_DISPLAY").filter(|n| !n.is_empty()).unwrap_or_else(|| "wayland-0".into());
        let path = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(name);
        let wire = UnixStream::connect(path)?;
        wire.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut new = Wayland { wire, rest: vec![], found: HashMap::new(), files: vec![], news: vec![], free: CALLBACK };
        new.send(DISPLAY, 1, &words().u32(REGISTRY).0)?; // get_registry
        new.settle()?;
        new.free = CALLBACK + 1;
        Ok(new)
    }

    fn send(&mut self, target: u32, request: u32, body: &[u8]) -> io::Result<()> {
        use std::io::Write;
        self.wire.write_all(&message(target, request, body))
    }

    /// Takes the first version of it, which has all that is needed here.
    fn bind(&mut self, interface: &str, number: u32) -> io::Result<()> {
        let Some(name) = self.found.get(interface).copied() else {
            return Err(io::Error::other(format!("This desktop has no {interface}.")));
        };
        self.send(REGISTRY, 0, &words().u32(name).text(interface).u32(1).u32(number).0)
    }

    /// Waits until the desktop has worked through everything so far.
    pub fn settle(&mut self) -> io::Result<()> {
        self.settle_as(self.free)
    }

    /// The number is free again after the answer.
    fn settle_as(&mut self, number: u32) -> io::Result<()> {
        self.send(DISPLAY, 0, &words().u32(number).0)?; // sync
        while !self.read(number)? {}
        Ok(())
    }

    fn read(&mut self, until: u32) -> io::Result<bool> {
        match receive(&self.wire, &mut self.rest, &mut self.files) {
            Ok(0) => return Err(io::Error::other("The desktop closed the connection.")),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Err(io::Error::other("The desktop doesn't answer.")),
            other => other?,
        };
        let (mut at, mut done) = (0, false);
        while self.rest.len() >= at + 8 {
            let (source, head) = (u32_at(&self.rest, at)?, u32_at(&self.rest, at + 4)?);
            let (size, event) = ((head >> 16) as usize, head & 0xffff);
            if size < 8 {
                return Err(unreadable());
            }
            if self.rest.len() < at + size {
                break;
            }
            let body = self.rest[at + 8..at + size].to_vec();
            at += size;
            match (source, event) {
                (DISPLAY, 0) => return Err(io::Error::other(format!("The desktop refused it: {}", text_at(&body, 8)?))),
                (REGISTRY, 0) => {
                    self.found.insert(text_at(&body, 4)?, u32_at(&body, 0)?);
                }
                (DISPLAY | REGISTRY, _) => {}
                _ => self.news.push((source, event, body)),
            }
            done |= source == until;
        }
        self.rest.drain(..at);
        Ok(done)
    }

    /// Takes what the desktop said meanwhile, so that it doesn't pile up.
    fn catch_up(&mut self) -> io::Result<()> {
        if wait_for(&[self.wire.as_fd()], Some(0.0))[0] {
            self.read(0)?;
        }
        self.news.clear();
        self.files.clear();
        Ok(())
    }
}

const POINTERS: u32 = 4;
const POINTER: u32 = 5;

pub struct VirtualPointer {
    desk: Wayland,
    keyboard: Option<VirtualKeyboard>,
    /// Whether a key and a button take turns. Keys go through a connection of their own, so the desktop has to be through with one before the other comes.
    mixed: bool,
}

impl VirtualPointer {
    pub fn new() -> Res<VirtualPointer> {
        let mut desk = Wayland::connect()?;
        desk.bind(MANAGER, POINTERS)?;
        desk.send(POINTERS, 0, &words().u32(0).u32(POINTER).0)?; // create_virtual_pointer, for the usual seat
        desk.free = POINTER + 1;
        desk.settle()?;
        Ok(VirtualPointer { desk, keyboard: None, mixed: false })
    }

    fn press(code: u16, down: bool) -> Vec<u8> {
        let mut both = message(POINTER, 2, &words().u32(now()).u32(code as u32).u32(down as u32).0);
        both.extend(message(POINTER, 4, &[])); // frame
        both
    }
}

impl Mouse for VirtualPointer {
    fn fastest(&self) -> f64 {
        0.001
    }

    fn beat(&self) -> f64 {
        0.0
    }

    fn prepare(&mut self, turns: &Turns) -> bool {
        self.mixed = turns.has_key() && turns.has_button();
        if turns.has_key() && self.keyboard.is_none() {
            self.keyboard = VirtualKeyboard::new().ok();
        }
        !turns.has_key() || self.keyboard.is_some()
    }

    fn button(&mut self, code: u16, down: bool) -> Res<()> {
        use std::io::Write;
        let desk = if is_key(code) {
            let Some(keyboard) = &mut self.keyboard else { return failed("There is no virtual keyboard.") };
            keyboard.press(code, down)?;
            &mut keyboard.desk
        } else {
            self.desk.catch_up()?;
            self.desk.wire.write_all(&Self::press(code, down))?;
            &mut self.desk
        };
        if self.mixed && !down {
            desk.settle()?;
        }
        Ok(())
    }

    fn burst(&mut self, codes: &[u16], halt: &Halt) -> Res<u32> {
        use std::io::Write;
        let mut made = 0;
        for same in codes.chunk_by(|a, b| is_key(*a) == is_key(*b)) {
            if halt.is_set() {
                break;
            }
            if is_key(same[0]) {
                self.keyboard.as_mut().map_or(failed("There is no virtual keyboard."), |k| k.burst(same))?;
            } else {
                let clicks: Vec<u8> = same.iter().flat_map(|code| [Self::press(*code, true), Self::press(*code, false)].concat()).collect();
                self.desk.wire.write_all(&clicks)?;
                self.desk.settle()?;
                self.desk.news.clear();
            }
            made += same.len() as u32;
        }
        Ok(made)
    }
}

const SEATS: u32 = 4;
const KEYBOARD: u32 = 5;
const NEXT: u32 = 6;

/// It uses the layout of the user's keyboard, so that the key with the A on it makes an A.
struct VirtualKeyboard {
    desk: Wayland,
    mine: u32,
    /// Those that it holds down. The desktop wants to be told of them in addition to their keys.
    mods: Mods,
}

impl VirtualKeyboard {
    fn new() -> Res<VirtualKeyboard> {
        let mut desk = Wayland::connect()?;
        desk.bind(SEAT, SEATS)?;
        desk.settle_as(KEYBOARD)?;
        let has_keyboard = desk.news.iter().any(|(source, event, body)| (*source, *event) == (SEATS, 0) && u32_at(body, 0).is_ok_and(|can| can & 2 != 0));
        let mut layout = None;
        if has_keyboard {
            desk.send(SEATS, 1, &words().u32(KEYBOARD).0)?; // get_keyboard
            desk.settle_as(NEXT)?;
            let size = desk.news.iter().rev().find(|(source, event, body)| (*source, *event) == (KEYBOARD, 0) && body.len() == 8).and_then(|(.., body)| u32_at(body, 4).ok());
            layout = size.and_then(|size| Some((desk.files.pop()?, size)));
        }
        let (file, size) = layout.map_or_else(usual_layout, Ok)?;
        let first = if has_keyboard { NEXT } else { KEYBOARD };
        let mine = first + 1;
        desk.free = first + 2;
        desk.bind(KEY_MANAGER, first)?;
        desk.send(first, 0, &words().u32(SEATS).u32(mine).0)?; // create_virtual_keyboard
        send_file(&desk.wire, &message(mine, 0, &words().u32(1).u32(size).0), file.as_fd())?; // keymap. The file goes beside the words
        desk.settle()?;
        Ok(VirtualKeyboard { desk, mine, mods: Mods(0) })
    }

    fn press(&mut self, code: u16, down: bool) -> Res<()> {
        self.desk.catch_up()?;
        self.desk.send(self.mine, 1, &words().u32(now()).u32(code as u32).u32(down as u32).0)?;
        if let Some(one) = Mods::of_key(code) {
            self.mods = self.mods.with(one, down);
            // the bits that all keyboard layouts of X11 and Wayland have for them
            let bits = [(SHIFT, 1u32), (CTRL, 4), (ALT, 8), (SUPER, 64)].iter().filter(|(one, _)| self.mods.has(*one)).map(|(_, bit)| bit).sum();
            self.desk.send(self.mine, 2, &words().u32(bits).u32(0).u32(0).u32(0).0)?; // modifiers
        }
        Ok(())
    }

    fn burst(&mut self, codes: &[u16]) -> Res<()> {
        use std::io::Write;
        let press = |code: u16, down: bool| message(self.mine, 1, &words().u32(now()).u32(code as u32).u32(down as u32).0);
        let presses: Vec<u8> = codes.iter().flat_map(|code| [press(*code, true), press(*code, false)].concat()).collect();
        self.desk.wire.write_all(&presses)?;
        self.desk.settle()?;
        self.desk.news.clear();
        self.desk.files.clear();
        Ok(())
    }
}

/// For a desktop that has no keyboard yet: the layout of the settings of this system. It says how long that is, too.
fn usual_layout() -> Res<(OwnedFd, u32)> {
    let map = kbvm::xkb::Context::default().keymap_from_names(&mut Vec::new(), None, None, None, None);
    if map.keys().next().is_none() {
        return failed("This system has no keyboard layouts.");
    }
    let text = format!("{}\0", map.format());
    let file = rustix::fs::memfd_create("layout", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
        let done = rustix::io::write(&file, rest)?;
        rest = &rest[done..];
    }
    Ok((file, text.len() as u32))
}
