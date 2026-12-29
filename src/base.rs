//! What every part uses: errors, a sign to stop, and the letter box of the window.

use std::fmt;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::words::Words;

#[derive(Clone, Debug)]
pub enum Trouble {
    /// The user said no, or the desktop did. Nothing else is tried then.
    Refused(Words),
    Failed(Words),
}

impl Trouble {
    pub fn words(self) -> Words {
        match self {
            Trouble::Refused(words) | Trouble::Failed(words) => words,
        }
    }
}

pub type Res<T> = Result<T, Trouble>;

pub fn failed<T>(text: impl Into<Words>) -> Res<T> {
    Err(Trouble::Failed(text.into()))
}

pub fn refused<T>(text: impl Into<Words>) -> Res<T> {
    Err(Trouble::Refused(text.into()))
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Trouble::Refused(words) | Trouble::Failed(words) => words.fmt(f),
        }
    }
}

impl From<io::Error> for Trouble {
    fn from(e: io::Error) -> Trouble {
        Trouble::Failed(e.to_string().into())
    }
}

impl From<rustix::io::Errno> for Trouble {
    fn from(e: rustix::io::Errno) -> Trouble {
        io::Error::from(e).into()
    }
}

/// The window waits for the signals that end it in a way of its own, and programs that it starts would never hear them. This lets them.
pub fn unhindered(program: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    // SAFETY: both may be called between fork and exec, and the set is made before it is used.
    unsafe {
        program.pre_exec(|| {
            let mut none = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
            Ok(())
        })
    }
}

/// Like lock(), and a thread that broke down while it held the lock doesn't take the others with it.
pub fn hold<T: ?Sized>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Ends the clicks. Whoever waits for something in between waits with this, and is woken at once.
#[derive(Default)]
pub struct Halt {
    on: AtomicBool,
    lock: Mutex<()>,
    bell: Condvar,
}

impl Halt {
    pub fn set(&self) {
        let _held = hold(&self.lock);
        self.on.store(true, Ordering::SeqCst);
        self.bell.notify_all();
    }

    pub fn is_set(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    /// Waits so many seconds, or until the sign. Says whether that is there.
    pub fn wait(&self, seconds: f64) -> bool {
        let end = Instant::now() + Duration::from_secs_f64(seconds.clamp(0.0, 1e6));
        let mut held = hold(&self.lock);
        while !self.is_set() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            held = self.bell.wait_timeout(held, left).unwrap_or_else(|broken| broken.into_inner()).0;
        }
        self.is_set()
    }
}

/// A file that wakes a thread which waits for several files at once.
pub struct Bell(OwnedFd);

impl Bell {
    pub fn new() -> io::Result<Bell> {
        use rustix::event::{EventfdFlags, eventfd};
        Ok(Bell(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?))
    }

    pub fn ring(&self) {
        let _ = rustix::io::write(&self.0, &1u64.to_ne_bytes());
    }

    pub fn quiet(&self) {
        let _ = rustix::io::read(&self.0, &mut [0u8; 8]);
    }
}

impl AsFd for Bell {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// Waits until one of the files can be read, or so many seconds. Says which ones can, also those that are broken.
pub fn wait_for(files: &[BorrowedFd], seconds: Option<f64>) -> Vec<bool> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut all: Vec<PollFd> = files.iter().map(|f| PollFd::from_borrowed_fd(*f, PollFlags::IN)).collect();
    let time = seconds.map(|s| {
        let s = s.clamp(0.0, 1e6);
        Timespec { tv_sec: s as i64, tv_nsec: (s.fract() * 1e9) as _ }
    });
    match poll(&mut all, time.as_ref()) {
        Ok(_) => all.iter().map(|f| !f.revents().is_empty()).collect(),
        Err(_) => vec![false; files.len()], // a signal came in between
    }
}

/// What the other threads tell the window.
pub enum Msg {
    /// A job is done. What it found is put to use in the thread of the window.
    Done(Box<dyn FnOnce(&mut crate::control::Control) + Send>),
    /// The hotkey was heard on this way. true: as the first one, so this is a new press.
    Pressed(crate::system::Way, bool),
    /// For clicks that go on only while the hotkey or a mouse button is held down: it is down now, or it was let go.
    Held(bool),
    /// The mouse button that is held can't be used.
    ButtonFailed(Trouble),
    /// The hotkey of the profile with this number was pressed.
    Switch(u32),
    /// The way to listen with this number came to its end.
    KeyLost(u64),
    /// The keys, keyboards or mice that are listened to aren't the same any more.
    KeyChanged,
    /// The run with this number is over, with an error or nothing.
    Over(u64, Words),
    /// Another start of the app wants something: what, the permission to come to the front or the name of a profile, and where to say whether it's done.
    Call(String, String, Sender<bool>),
    /// From the thread that clicks, to find out whether the window keeps up.
    Beat,
    /// What GitHub said about new versions. true: the user has asked for it just now.
    News(crate::updates::Answer, bool),
    /// This version is in the place of our file now, or what went wrong.
    Renewed(String, Res<()>),
    /// What came of saving or loading the settings.
    Carried(crate::carry::News),
    /// The system wants the app to end.
    End,
    /// What the desktop looks like, or looks like now.
    Desk(Box<crate::desk::Desk>),
    /// A screen reader did something.
    Reader(crate::ui::reader::Wish),
}

#[derive(Clone)]
pub struct Post {
    box_: Sender<Msg>,
    bell: Arc<Bell>,
}

impl Post {
    pub fn new(box_: Sender<Msg>, bell: Arc<Bell>) -> Post {
        Post { box_, bell }
    }

    pub fn send(&self, message: Msg) {
        let _ = self.box_.send(message);
        self.bell.ring();
    }
}
