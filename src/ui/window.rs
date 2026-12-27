//! What a window is to the app, whether it's one of Wayland or of X11.

use std::os::fd::BorrowedFd;

use kbvm::Keysym;

use super::canvas::{Canvas, Picture, Rect};
use super::pointer::Shape;
use crate::base::Res;
use crate::codes::Mods;

#[derive(Clone, Debug)]
pub struct Key {
    /// Its place on the keyboard, as the kernel counts.
    pub code: u16,
    /// What is on it, without Shift.
    pub sign: Keysym,
    /// What it types.
    pub letter: Option<char>,
    pub mods: Mods,
    pub down: bool,
    /// It is held, and comes again.
    pub again: bool,
}

/// Places are in real pixels of the window.
#[derive(Clone, Debug)]
pub enum Event {
    /// The size or the scale is another, or the window is as large as the screen now.
    Size,
    /// Whether the window has the keyboard.
    Active(bool),
    Move(f64, f64),
    Leave,
    /// The number of the button, as the kernel counts.
    Button(u16, bool),
    /// So many steps of the wheel down.
    Wheel(f64),
    Key(Key),
    /// What the user has copied somewhere.
    Pasted(String),
    Close,
}

/// Which edges of the window are pulled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

pub enum Cursor {
    /// Our own, with the pixel that is hit.
    Drawn(Picture, i32, i32),
    /// The one of the desktop.
    Usual(Shape),
}

pub trait Window {
    fn file(&self) -> BorrowedFd<'_>;
    /// What happened meanwhile. It doesn't wait.
    fn events(&mut self) -> Res<Vec<Event>>;
    /// Seconds until something has to happen here, such as a held key that comes again.
    fn patience(&self) -> Option<f64>;
    /// In real pixels.
    fn size(&self) -> (i32, i32);
    fn scale(&self) -> f64;
    /// Whether it is as large as the screen, without edges to pull.
    fn filled(&self) -> bool;
    /// Whether we have to draw the frame of the window.
    fn wants_frame(&self) -> bool;
    /// Whether the desktop wants another picture already.
    fn ready(&self) -> bool;
    fn show(&mut self, canvas: &Canvas, part: Rect) -> Res<()>;
    fn cursor(&mut self, cursor: Cursor);
    /// The desktop moves it from here on, so snapping and several screens work as with every other window.
    fn drag(&mut self);
    fn pull(&mut self, edges: Edges);
    /// The desktop's own menu for windows, at this place.
    fn menu(&mut self, x: i32, y: i32);
    fn minimize(&mut self);
    fn maximize(&mut self, on: bool);
    /// Comes to the front. token: the permission of the desktop, on Wayland.
    fn raise(&mut self, token: &str);
    fn copy(&mut self, text: &str);
    fn paste(&mut self);
    /// What the portal calls this window, so that a window of the desktop can belong to it. Empty: it has no name.
    fn name(&mut self) -> String;
    /// Our own frame, or the desktop's.
    fn frame(&mut self, own: bool);
}

/// The size a window opens with. Smaller on a small screen, where a title bar and the desktop's own panel need room as well.
pub fn first_size(text_size: i32, room: Option<(i32, i32)>) -> (i32, i32) {
    let (w, h) = (940 * text_size / 20, 860 * text_size / 20);
    room.filter(|(rw, rh)| *rw > 300 && *rh > 300).map_or((w, h), |(rw, rh)| (w.min(rw), h.min(rh - 90)))
}

pub fn least_size(text_size: i32) -> (i32, i32) {
    (640 * text_size / 20, 420 * text_size / 20)
}

/// Desktops that arrange the windows themselves draw next to no frame, and there theirs stays.
pub fn is_tiling() -> bool {
    const TILING: [&str; 16] =
        ["sway", "i3", "hyprland", "niri", "river", "qtile", "bspwm", "dwm", "dwl", "awesome", "xmonad", "herbstluftwm", "leftwm", "spectrwm", "gamescope", "mango"];
    let names = ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP"].map(|n| std::env::var(n).unwrap_or_default()).join(":").to_lowercase();
    names.split([':', ';']).any(|n| TILING.contains(&n.trim()))
}
