//! How far the programs of this desktop lag behind, for clicks as fast as possible.
//!
//! A desktop writes down every click for the program that it goes to. A program that takes them more slowly than they come goes on clicking long after
//! the stop, and Wayland desktops close it when too much is waiting for it (Sway did so after 17,000 clicks). So this looks how much is waiting. The
//! kernel tells everybody that, without a password, but not what it is.

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use crate::base::wait_for;
use crate::wire::{u32_at, words};

const SOCK_DIAG: i32 = 4;
const BY_FAMILY: u32 = 20;
const DUMP: u32 = 0x301;
const DONE: u32 = 3;
const ERROR: u32 = 2;
const NAME: u32 = 1; // what to say about every connection
const LENGTHS: u32 = 16;
const ESTABLISHED: u32 = 1 << 1;
const ROOM: u32 = 4096; // bytes of kernel memory that may wait for one program: about five clicks, or one burst of them
const AGAIN: Duration = Duration::from_millis(500); // until programs opened meanwhile are noticed
const FROZEN: Duration = Duration::from_secs(1); // after which a program that takes nothing isn't waited for
const MOST: u32 = 8 * ROOM; // that a program which takes nothing may still be given
const MARKS: [&[u8]; 2] = [b"/wayland-", b"/.X11-unix/X"];

/// A program with too much waiting.
#[derive(Clone, Copy)]
struct Slow {
    waiting: u32,
    since: Instant,
    /// What came on top without anything being taken.
    more: u32,
}

pub struct Backlog {
    wire: OwnedFd,
    programs: HashSet<u32>,
    looked: Option<Instant>,
    slow: HashMap<u32, Slow>,
    /// Of the last question. Every part of an answer has it, so one that came too late isn't taken for that to the next question.
    number: u32,
}

impl Backlog {
    /// An error means that this kernel doesn't tell.
    pub fn new() -> io::Result<Backlog> {
        // SAFETY: a plain call. The number that comes back is a file of ours, and nobody else has it.
        let wire = unsafe {
            let file = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, SOCK_DIAG);
            if file < 0 {
                return Err(io::Error::last_os_error());
            }
            OwnedFd::from_raw_fd(file)
        };
        let mut new = Backlog { wire, programs: HashSet::new(), looked: None, slow: HashMap::new(), number: 0 };
        new.full()?;
        Ok(new)
    }

    /// The kernel's answers about all local connections, one after the other.
    fn dump(&mut self, show: u32, mut each: impl FnMut(&[u8])) -> io::Result<()> {
        self.number = self.number.wrapping_add(1);
        let mut ask = words().u32(40).u32(DUMP << 16 | BY_FAMILY).u32(self.number).u32(0).u32(libc::AF_UNIX as u32).u32(ESTABLISHED).u32(0).u32(show).0;
        ask.resize(40, 0);
        // SAFETY: the kernel only reads the bytes of ask.
        if unsafe { libc::send(self.wire.as_raw_fd(), ask.as_ptr().cast(), ask.len(), 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut data = vec![0u8; 262_144];
        loop {
            if !wait_for(&[self.wire.as_fd()], Some(2.0))[0] {
                return Err(io::ErrorKind::TimedOut.into());
            }
            // SAFETY: the kernel writes at most data.len() bytes into data.
            let got = unsafe { libc::recv(self.wire.as_raw_fd(), data.as_mut_ptr().cast(), data.len(), 0) };
            if got < 0 {
                return Err(io::Error::last_os_error());
            }
            if got == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let (got, mut at) = (got as usize, 0);
            while at + 16 <= got {
                let (size, kind, ours) = (u32_at(&data, at)? as usize, u32_at(&data, at + 4)? & 0xffff, u32_at(&data, at + 8)? == self.number);
                if kind == DONE && ours {
                    return Ok(());
                }
                if kind == ERROR && ours || size < 16 || at + size > got {
                    return Err(io::Error::other("The kernel doesn't say how far the programs are."));
                }
                if ours {
                    each(&data[at + 16..at + size]);
                }
                at += (size + 3) & !3;
            }
        }
    }

    /// Whether a program has so much waiting that no more clicks should be made just now. One that is frozen may have nothing to do with the clicks, and
    /// would hold them back for ever. So it no longer counts when nothing has changed for a while. If the clicks do go there, each burst changes that, and
    /// after a few of them there are no more.
    pub fn full(&mut self) -> io::Result<bool> {
        if self.looked.is_none_or(|then| then.elapsed() > AGAIN) {
            let mut programs = HashSet::new();
            self.dump(NAME, |part| {
                if MARKS.iter().any(|mark| part.windows(mark.len()).any(|w| w == *mark)) {
                    programs.extend(u32_at(part, 4).ok());
                }
            })?;
            self.programs = programs;
            self.looked = Some(Instant::now());
        }
        let mut slow = HashMap::new();
        let programs = std::mem::take(&mut self.programs);
        let before = std::mem::take(&mut self.slow);
        let done = self.dump(LENGTHS, |part| {
            if let (Ok(number), Ok(waiting)) = (u32_at(part, 4), u32_at(part, 24))
                && waiting > ROOM
                && programs.contains(&number)
            {
                let new = Slow { waiting, since: Instant::now(), more: 0 };
                let one = match before.get(&number) {
                    Some(old) if old.waiting == waiting => *old,
                    Some(old) if old.waiting < waiting => Slow { more: old.more + waiting - old.waiting, ..new },
                    _ => new,
                };
                slow.insert(number, one);
            }
        });
        (self.programs, self.slow) = (programs, slow);
        done.map(|()| self.slow.values().any(|one| one.since.elapsed() < FROZEN || one.more > MOST))
    }
}

/// For tests that measure clicks as fast as possible: the program that is frozen in the test below would hold them back.
#[cfg(test)]
pub static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::{UnixListener, UnixStream};

    #[test]
    fn a_program_that_is_frozen_holds_the_clicks_back_for_a_moment_only() {
        let _alone = crate::base::hold(&ALONE);
        let folder = std::env::temp_dir().join(format!("tux-clicker-backlog-{}/.X11-unix", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let door = UnixListener::bind(folder.join("X9")).unwrap();
        let _frozen = UnixStream::connect(folder.join("X9")).unwrap(); // it never reads
        let (mut desktop, _) = door.accept().unwrap();
        std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
        let Ok(mut backlog) = Backlog::new() else { return }; // emulators of other processors lack this part of the kernel
        desktop.write_all(&[0; 2 * ROOM as usize]).unwrap();
        assert!(backlog.full().unwrap());
        std::thread::sleep(FROZEN);
        assert!(!backlog.full().unwrap());
        desktop.write_all(&[0; 32]).unwrap();
        assert!(backlog.full().unwrap(), "it gets clicks after all");
        desktop.write_all(&[0; 2 * MOST as usize]).unwrap();
        assert!(backlog.full().unwrap());
        std::thread::sleep(FROZEN);
        assert!(backlog.full().unwrap(), "it has got enough of them");
    }
}
