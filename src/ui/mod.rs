//! The window, and what happens in it.

mod app;
mod canvas;
mod dialogs;
mod input;
mod logo;
mod pad;
mod pages;
mod pointer;
mod profiles;
pub mod reader;
mod scene;
mod slots;
mod theme;
mod wayland;
mod window;
mod x11;

use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use crate::base::{Bell, Msg, Post, Res, failed, wait_for};
use crate::clicks::How;
use crate::desk;
use crate::instance::Only;
use crate::logs;
use crate::menu_entry;
use crate::system::Way;
use app::App;
use canvas::Picture;
pub use profiles::PLAN;
pub use theme::tidy;
use slots::Target;
use theme::Theme;
use window::Window;

/// Whether the font in the program has this letter.
#[cfg(test)]
pub fn font_has(letter: char) -> bool {
    thread_local!(static OWN: canvas::Letters = canvas::Letters::own());
    OWN.with(|letters| letters.has(letter))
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
    // the page Clicker
    /// By its number.
    Profile(u32),
    NewProfile,
    Rename,
    Delete,
    /// The key that switches to a profile, and to have none.
    SwitchKey,
    NoSwitchKey,
    Hours,
    Minutes,
    Seconds,
    Millis,
    Rate,
    Vary,
    Pace(Pace),
    /// A mouse button to press. 0: the key or button that the user chose.
    Button(u16),
    Choose(Target),
    /// Several in turn, and what belongs to one of them.
    Sequence,
    Wait(u8),
    StepUp(u8),
    StepOut(u8),
    How(How),
    Ends(Ends),
    Count,
    EndHours,
    EndMinutes,
    EndSeconds,
    /// To rest again and again, after how many clicks, and how long.
    Rests,
    RestAfter,
    RestSeconds,
    RestMillis,
    /// Whether it is always at one spot.
    Place(bool),
    SpotX,
    SpotY,
    Pick,
    ChangeKey,
    /// How long the clicks go on: until they are stopped, or only while the hotkey (1) or a mouse button (2) is held down.
    When(u8),
    /// That mouse button.
    HoldButton(u16),
    /// How long that is down before the clicks begin.
    HoldDelay,
    Games,
    // the page Test pad
    Pad,
    Reset,
    // the page System
    /// For clicks, or for the hotkey. None: automatic.
    Way(bool, Option<Way>),
    CopyReport,
    CopyCommand,
    // the page Settings
    Size(u8),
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
    /// To type the name of a profile.
    Name,
}

/// How it is said how fast the clicks come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Pace {
    /// By the time from one to the next.
    #[default]
    Time,
    /// By how many come in a second.
    Rate,
    /// As fast as possible.
    Flood,
}

/// When the clicks end by themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Ends {
    #[default]
    Never,
    /// After so many.
    Count,
    /// After so much time.
    Time,
}

impl Id {
    /// Things of which only one can be chosen, and which the arrow keys go through.
    fn group(self) -> Option<u8> {
        Some(match self {
            Id::Page(_) => 0,
            Id::Button(_) => 1,
            Id::How(_) => 2,
            Id::Ends(_) => 3,
            Id::Place(_) => 4,
            Id::Way(true, _) => 5,
            Id::Way(false, _) => 6,
            Id::Size(_) => 7,
            Id::Language(_) => 8,
            Id::Own(_) => 9,
            Id::Profile(_) => 10,
            Id::When(_) => 11,
            Id::HoldButton(_) => 12,
            Id::Pace(_) => 13,
            _ => return None,
        })
    }
}

const DESK: Duration = Duration::from_secs(2); // so long the first picture waits for the desktop to say how it looks

fn open(theme: &Theme) -> Res<Box<dyn Window>> {
    let icon = std::str::from_utf8(menu_entry::ICON).unwrap_or_default();
    let icons: Vec<Picture> = [48, 128].iter().filter_map(|size| logo::render(icon, *size, *size)).collect();
    let there = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let mut trouble = None;
    if there("WAYLAND_DISPLAY") || there("WAYLAND_SOCKET") {
        match wayland::Wayland::open("Tux Clicker", theme.size, &icons) {
            Ok(window) => return Ok(Box::new(window)),
            Err(e) => trouble = Some(e),
        }
    }
    if there("DISPLAY") {
        return Ok(Box::new(x11::X11::open("Tux Clicker", theme.size, &icons)?));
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
    // Most desktops answer in a few hundredths of a second. From one that hangs, the look comes later
    let (give, look) = channel();
    let teller = post.clone();
    std::thread::spawn(move || {
        if let Err(late) = give.send(Box::new(desk::ask())) {
            teller.send(Msg::Desk(late.0));
        }
    });
    if let Ok(desk) = look.recv_timeout(DESK) {
        theme.dress(*desk);
    }
    drop(look);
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
