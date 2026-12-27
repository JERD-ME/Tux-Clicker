//! The window, and what happens in it.

mod app;
mod canvas;
mod dialogs;
mod input;
mod logo;
mod pad;
mod pages;
mod pointer;
pub mod reader;
mod scene;
mod slots;
mod start;
mod theme;
mod wayland;
mod window;
mod x11;

use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use crate::base::{Bell, Msg, Post, Res, failed, wait_for};
use crate::desk::{self, Desk};
use crate::instance::Only;
use crate::logs;
use crate::menu_entry;
use crate::system::Way;
use app::App;
use canvas::Picture;
use theme::Theme;
use window::Window;

/// Whether the letters of the old screen have this one.
#[cfg(test)]
pub fn font_has(letter: char) -> bool {
    thread_local!(static RETRO: canvas::Letters = canvas::Letters::retro());
    RETRO.with(|letters| letters.has(letter))
}

/// Everything in the window that can be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    // the frame
    Minimize,
    Maximize,
    Close,
    // the menu, and what it opens
    Page(u8),
    Bar,
    // the page CLICKER
    Hours,
    Minutes,
    Seconds,
    Millis,
    Vary,
    FlatOut,
    /// For the first or the second one that gets pressed (0 or 1): a mouse button. 0: the key or button that the user chose.
    Button(u8, u16),
    ChoosePress(u8),
    /// Two in turn.
    Alternate,
    Double(bool),
    /// Whether it ends after some clicks.
    Ends(bool),
    Count,
    /// Whether it is always at one spot.
    Place(bool),
    SpotX,
    SpotY,
    Pick,
    ChangeKey,
    Games,
    // the page TEST PAD
    Pad,
    Reset,
    // the page SYSTEM
    /// For clicks, or for the hotkey. None: automatic.
    Way(bool, Option<Way>),
    CopyReport,
    CopyCommand,
    // the page SETTINGS
    Retro,
    Colour(u8),
    Size(u8),
    Effect(u8),
    Pointer,
    Frame,
    Startup,
    Sounds,
    /// Its place among all.
    Language(u8),
    Tour,
    Check,
    /// To put the newer version in the place of this file, and to go on with it.
    Renew,
    Restart,
    Download,
    Daily,
    AddMenu,
    RemoveMenu,
    Save,
    Load,
    Logs,
    Licenses,
    // everywhere
    News,
    Allow,
    OtherWay,
    Go,
    // the box in front of all that
    Leave,
    LeaveSign,
    DialogBar,
    /// To the next page of the welcome screen, or to the one before.
    Turn(bool),
    /// The license of this app, or those of its parts.
    Own(bool),
    /// Yes, to what a box asks.
    Yes,
}

impl Id {
    /// Things of which only one can be chosen, and which the arrow keys go through.
    fn group(self) -> Option<u8> {
        Some(match self {
            Id::Page(_) => 0,
            Id::Button(0, _) => 1,
            Id::Button(..) => 12,
            Id::Double(_) => 2,
            Id::Ends(_) => 3,
            Id::Place(_) => 4,
            Id::Way(true, _) => 5,
            Id::Way(false, _) => 6,
            Id::Colour(_) => 7,
            Id::Size(_) => 8,
            Id::Effect(_) => 9,
            Id::Language(_) => 10,
            Id::Own(_) => 11,
            _ => return None,
        })
    }
}

fn open(theme: &Theme) -> Res<Box<dyn Window>> {
    let icon = std::str::from_utf8(menu_entry::ICON).unwrap_or_default();
    let icons: Vec<Picture> = [48, 128].iter().filter_map(|size| logo::render(icon, *size, *size)).collect();
    let there = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let mut trouble = None;
    if there("WAYLAND_DISPLAY") || there("WAYLAND_SOCKET") {
        match wayland::Wayland::open("Tux Clicker", theme.size, theme.own_frame(), &icons) {
            Ok(window) => return Ok(Box::new(window)),
            Err(e) => trouble = Some(e),
        }
    }
    if there("DISPLAY") {
        return Ok(Box::new(x11::X11::open("Tux Clicker", theme.size, theme.own_frame(), &icons)?));
    }
    trouble.map_or_else(|| failed("No desktop was found. DISPLAY and WAYLAND_DISPLAY are both empty."), Err)
}

/// The system can end the app at any time, and a mouse button that is down has to be let go first. So one thread waits for that, and tells the window.
fn wait_for_the_end(post: Post) {
    // SAFETY: the set is made before it is read, and no other thread runs yet that could want these signals.
    let set = unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut set, signal);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    };
    std::thread::spawn(move || {
        let mut signal = 0;
        // SAFETY: both live as long as the call.
        while unsafe { libc::sigwait(&set, &mut signal) } == 0 {
            post.send(Msg::End);
        }
    });
}

pub fn main(only: &Only) -> Res<()> {
    let bell = Arc::new(Bell::new()?);
    let (to, from) = channel();
    let post = Post::new(to, bell.clone());
    wait_for_the_end(post.clone());
    let mut theme = Theme::open();
    if theme.wants_plain {
        // most answer in a few hundredths of a second. From one that hangs, the look comes later
        let (give, look) = channel();
        std::thread::spawn(move || give.send(Box::new(desk::ask())));
        theme.dress(look.recv_timeout(Duration::from_secs(2)).map_or_else(|_| Desk::default(), |desk| *desk));
    }
    let window = open(&theme)?;
    let mut app = App::new(window, theme, post.clone());
    if let Err(e) = only.listen(post) {
        logs::note(&format!("Other starts of the app can't reach this window: {e}")); // it does everything else all the same
    }
    let result = loop {
        // What happened in the window comes first, so that a Beat means: everything before it is done
        bell.quiet();
        let events = match app.window.events() {
            Ok(events) => events,
            Err(e) => break Err(e),
        };
        let mut idle = events.is_empty();
        for event in events {
            app.event(event);
        }
        while let Ok(message) = from.try_recv() {
            idle = false;
            app.message(message);
        }
        idle &= !app.clocks();
        if app.over {
            break Ok(());
        }
        match app.show() {
            Ok(drawn) => idle &= !drawn,
            Err(e) => break Err(e),
        }
        if idle {
            wait_for(&[app.window.file(), std::os::fd::AsFd::as_fd(&*bell)], Some(app.patience()));
        }
    };
    app.control.close();
    app.theme.save();
    result
}
