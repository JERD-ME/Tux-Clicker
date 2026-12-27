//! Clicks and key presses through a direct line to the desktop, which GNOME and KDE Plasma hand out once the user has allowed the clicks (see portal.rs).
//! It is much faster than sending every click through the portal. This speaks just as much of its protocol, the one of libei, as that takes.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use crate::base::{Res, failed};
use crate::codes::is_key;
use crate::wire::{text_at, u32_at, u64_at, words};

const HANDSHAKE: u64 = 0; // the number of the first object
const SENDER: u32 = 2;
const SPOKEN: [&str; 8] = ["ei_connection", "ei_callback", "ei_pingpong", "ei_seat", "ei_device", "ei_pointer", "ei_button", "ei_keyboard"];
const PATIENCE: Duration = Duration::from_secs(5);
const BUTTONS: &str = "ei_button";
const KEYS: &str = "ei_keyboard";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Handshake,
    Connection,
    Callback,
    Seat,
    Device,
}

fn message(target: u64, request: u32, body: &[u8]) -> Vec<u8> {
    let mut whole = words().u64(target).u32(body.len() as u32 + 16).u32(request).0;
    whole.extend(body);
    whole
}

/// Finds the mouse and the keyboard that the desktop offers, and presses their buttons and keys.
pub struct Line {
    wire: UnixStream,
    rest: Vec<u8>,
    kinds: HashMap<u64, Kind>,
    /// What every seat can do.
    abilities: HashMap<u64, HashMap<String, u64>>,
    /// What every device can do, and the object for it.
    devices: BTreeMap<u64, HashMap<String, u64>>,
    /// Those that may be used just now.
    ready: HashSet<u64>,
    connection: u64,
    serial: u32,
    last_id: u64,
    waiting: HashSet<u64>,
}

impl Line {
    pub fn new(wire: UnixStream) -> Res<Line> {
        wire.set_nonblocking(false)?;
        wire.set_read_timeout(Some(PATIENCE))?;
        let kinds = HashMap::from([(HANDSHAKE, Kind::Handshake)]);
        let mut new = Line {
            wire,
            rest: vec![],
            kinds,
            abilities: HashMap::new(),
            devices: BTreeMap::new(),
            ready: HashSet::new(),
            connection: 0,
            serial: 0,
            last_id: 0,
            waiting: HashSet::new(),
        };
        new.until(|line| line.find(BUTTONS).is_some())?;
        Ok(new)
    }

    /// A device that can do this, and the object for it.
    fn find(&self, kind: &str) -> Option<(u64, u64)> {
        self.devices.iter().filter(|(device, _)| self.ready.contains(device)).find_map(|(device, able)| Some((*device, *able.get(kind)?)))
    }

    pub fn has_keys(&mut self) -> bool {
        self.abilities.values().any(|able| able.contains_key(KEYS)) && self.until(|line| line.find(KEYS).is_some()).is_ok()
    }

    fn until(&mut self, fine: impl Fn(&Line) -> bool) -> Res<()> {
        let end = Instant::now() + PATIENCE;
        while !fine(self) {
            if Instant::now() > end {
                return failed("The desktop doesn't let the mouse or the keyboard be used just now.");
            }
            self.read()?;
        }
        Ok(())
    }

    fn read(&mut self) -> Res<()> {
        let mut data = [0u8; 65536];
        let got = match self.wire.read(&mut data) {
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return failed("The desktop doesn't answer."),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(()),
            Ok(0) => return failed("The desktop ended the permission to click."),
            other => other?,
        };
        self.rest.extend(&data[..got]);
        let mut at = 0;
        while self.rest.len() >= at + 16 {
            let (source, size, event) = (u64_at(&self.rest, at)?, u32_at(&self.rest, at + 8)? as usize, u32_at(&self.rest, at + 12)?);
            if size < 16 {
                return failed("The desktop sent something unreadable.");
            }
            if self.rest.len() < at + size {
                break;
            }
            let body = self.rest[at + 16..at + size].to_vec();
            at += size;
            self.heard(source, event, &body)?;
        }
        self.rest.drain(..at);
        Ok(())
    }

    fn send(&mut self, target: u64, request: u32, body: &[u8]) -> io::Result<()> {
        self.wire.write_all(&message(target, request, body))
    }

    /// What the desktop says.
    fn heard(&mut self, source: u64, event: u32, body: &[u8]) -> Res<()> {
        let Some(kind) = self.kinds.get(&source).copied() else { return Ok(()) };
        match (kind, event) {
            (Kind::Handshake, 0) => {
                // its version, so it is our turn
                self.send(HANDSHAKE, 0, &words().u32(1).0)?;
                self.send(HANDSHAKE, 2, &words().u32(SENDER).0)?;
                self.send(HANDSHAKE, 3, &words().text("Tux Clicker").0)?;
                for name in SPOKEN {
                    self.send(HANDSHAKE, 4, &words().text(name).u32(1).0)?;
                }
                self.send(HANDSHAKE, 1, &[])?;
            }
            (Kind::Handshake, 2) => {
                self.serial = u32_at(body, 0)?;
                self.connection = u64_at(body, 4)?;
                self.kinds.insert(self.connection, Kind::Connection);
            }
            (Kind::Connection, 0) => return failed(say!("The desktop ended the permission to click: {e}", e = text_at(body, 8).unwrap_or_default())),
            (Kind::Connection, 1) => {
                // a seat: a pointer and a keyboard that belong together
                let seat = u64_at(body, 0)?;
                self.kinds.insert(seat, Kind::Seat);
                self.abilities.insert(seat, HashMap::new());
            }
            (Kind::Connection, 3) => self.send(u64_at(body, 0)?, 0, &[0; 8])?, // it asks whether we are still there
            (Kind::Callback, 0) => {
                self.waiting.remove(&source);
                self.kinds.remove(&source);
            }
            (Kind::Seat, 0) => _ = self.abilities.remove(&source),
            (Kind::Seat, 2) => {
                self.abilities.entry(source).or_default().insert(text_at(body, 8)?, u64_at(body, 0)?);
            }
            (Kind::Seat, 3) => {
                let able = self.abilities.entry(source).or_default();
                let of = |name| able.get(name).copied().unwrap_or(0);
                if of(BUTTONS) != 0 {
                    let all = of(BUTTONS) | of("ei_pointer") | of(KEYS);
                    self.send(source, 1, &words().u64(all).0)?;
                }
            }
            (Kind::Seat, 4) => {
                let device = u64_at(body, 0)?;
                self.kinds.insert(device, Kind::Device);
                self.devices.insert(device, HashMap::new());
            }
            (Kind::Device, 0) => {
                self.devices.remove(&source);
                self.ready.remove(&source);
            }
            (Kind::Device, 5) => {
                self.devices.entry(source).or_default().insert(text_at(body, 8)?, u64_at(body, 0)?);
            }
            (Kind::Device, 7) => {
                // it may be used from now on
                self.serial = u32_at(body, 0)?;
                if self.devices.get(&source).is_some_and(|able| able.contains_key(BUTTONS) || able.contains_key(KEYS)) {
                    self.send(source, 1, &words().u32(self.serial).u32(1).0)?;
                    self.ready.insert(source);
                }
            }
            (Kind::Device, 8) => {
                // not for the time being, such as while the screen is locked
                self.serial = u32_at(body, 0)?;
                self.ready.remove(&source);
            }
            _ => {}
        }
        Ok(())
    }

    fn press(&mut self, code: u16, down: bool) -> Res<Vec<u8>> {
        let kind = if is_key(code) { KEYS } else { BUTTONS };
        self.until(|line| line.find(kind).is_some())?;
        let Some((device, thing)) = self.find(kind) else { return failed("The desktop has no such device.") };
        let time = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        let mut both = message(thing, 1, &words().u32(code as u32).u32(down as u32).0);
        both.extend(message(device, 3, &words().u32(self.serial).u64(time.tv_sec as u64 * 1_000_000 + time.tv_nsec as u64 / 1000).0));
        Ok(both)
    }

    /// Waits until the desktop has read everything so far.
    fn settle(&mut self) -> Res<()> {
        self.last_id += 1;
        let number = self.last_id;
        self.kinds.insert(number, Kind::Callback);
        self.waiting.insert(number);
        self.send(self.connection, 0, &words().u64(number).u32(1).0)?;
        self.until(|line| !line.waiting.contains(&number))
    }

    pub fn button(&mut self, code: u16, down: bool) -> Res<()> {
        let press = self.press(code, down)?;
        self.wire.write_all(&press)?;
        self.settle()
    }

    pub fn burst(&mut self, codes: &[u16]) -> Res<u32> {
        let mut all = vec![];
        for &code in codes {
            all.extend(self.press(code, true)?);
            all.extend(self.press(code, false)?);
        }
        self.wire.write_all(&all)?;
        self.settle()?;
        Ok(codes.len() as u32)
    }
}
