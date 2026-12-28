//! The look, which is that of the user's own desktop: its colors, light or dark, and its font. All colors and sizes live here.

use super::canvas::{Letters, Style};
use crate::base::hold;
use crate::desk::{Colors, Desk, Place, contrast, light_of};
use crate::settings::{Kept, SharedKept};

/// What a color is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    /// The window.
    Bg,
    /// Boxes to type in.
    Raised,
    /// Borders.
    Line,
    /// Hints.
    Dim,
    /// Text.
    Fg,
    /// What is chosen, and the text on it.
    Mark,
    On,
    /// The same with the pointer over it.
    HotMark,
    /// What the pointer is over.
    Hot,
    /// A button.
    Push,
    /// The border of what can be ticked or typed in.
    Edge,
    /// The border of what has the keyboard.
    Strong,
    /// Text of what can't be used now.
    Off,
    /// All is well.
    Good,
    /// Look here, and the text on it.
    Warn,
    OnWarn,
}
const INKS: usize = Ink::OnWarn as usize + 1;

/// The text sizes, of which 20 is the usual one.
pub const SIZES: [(i32, &str); 5] = [(16, later!("Small")), (20, later!("Normal")), (24, later!("Large")), (28, later!("Larger")), (32, later!("Largest"))];
const USUAL: i32 = 20;

/// What was chosen, and how large a pixel of the look is on this screen.
pub struct Theme {
    pub kept: SharedKept,
    /// The chosen text size.
    chosen: i32,
    /// The height of a line.
    pub size: i32,
    pub sounds: bool,
    /// They have seen the welcome screen.
    pub welcomed: bool,
    /// Real pixels for each of the look, such as 1.25.
    pub scale: f64,
    pub letters: Letters,
    /// What the desktop said last, and the colors made of that.
    desk: Desk,
    inks: [u32; INKS],
}

/// So much of the first color in the second.
fn mixed(one: u32, two: u32, share: f64) -> u32 {
    let part = |shift: u32| ((one >> shift & 0xff) as f64 * share + (two >> shift & 0xff) as f64 * (1.0 - share)).round() as u32;
    part(16) << 16 | part(8) << 8 | part(0)
}

/// The first mix of a color, with more and more of another, that is clear enough on all of these.
fn clear(one: u32, two: u32, from: i32, by: i32, grounds: &[u32], least: f64) -> u32 {
    (0..20).map(|n| from + n * by).take_while(|n| (0..=100).contains(n)).map(|n| mixed(one, two, n as f64 / 100.0)).find(|c| grounds.iter().all(|g| contrast(*c, *g) >= least)).unwrap_or(if by > 0 { one } else { two })
}

/// Black or white, whatever is easier to read on this.
fn ink_on(color: u32) -> u32 {
    if contrast(0xffffff, color) >= 3.0 { 0xffffff } else { 0 }
}

/// Everything that is drawn by this app, made of the few colors that a desktop has.
fn shades(desk: &Desk) -> [u32; INKS] {
    let neutral = if desk.dark { (0x2b2b2d, 0xf2f2f2, 0x1f1f21) } else { (0xf3f3f3, 0x1f1f1f, 0xffffff) };
    let Colors { window, words, base, text, accent } = desk.colors.unwrap_or(Colors { window: neutral.0, words: neutral.1, base: neutral.2, text: neutral.1, accent: None });
    let accent = desk.accent.or(accent).unwrap_or(0x3584e4);
    let dark = light_of(window) < light_of(words);
    let button = mixed(0xffffff, window, if dark { 0.08 } else { 0.7 });
    let edge = clear(words, window, 44, 4, &[window, base], 3.0);
    let (good, warn) = if dark { (0x6fd58a, 0xf0bf4c) } else { (0x1b6e2f, 0x8a5a00) };
    let warn = clear(warn, words, 100, -10, &[window, base], 4.5);
    let on = ink_on(accent);
    let mut all = [0; INKS];
    for (ink, color) in [
        (Ink::Bg, window),
        (Ink::Raised, base),
        (Ink::Line, mixed(words, window, 0.18)),
        (Ink::Dim, clear(words, window, 66, 4, &[window, base], 4.5)),
        (Ink::Fg, words),
        (Ink::Mark, accent),
        (Ink::On, on),
        (Ink::HotMark, mixed(if on == 0 { 0xffffff } else { 0 }, accent, 0.12)),
        (Ink::Hot, mixed(words, button, 0.1)),
        (Ink::Push, button),
        (Ink::Edge, edge),
        (Ink::Strong, clear(accent, text, 100, -10, &[window, base], 3.0)),
        (Ink::Off, mixed(words, window, 0.45)),
        (Ink::Good, clear(good, words, 100, -10, &[window, base], 4.5)),
        (Ink::Warn, warn),
        (Ink::OnWarn, if contrast(0xffffff, warn) >= 4.5 { 0xffffff } else { 0 }),
    ] {
        all[ink as usize] = color;
    }
    all
}

fn load(fonts: &[Place]) -> Option<Letters> {
    // the letters are read again and again until the app ends
    let bytes = |place: &Place| std::fs::read(&place.path).ok().map(|b| &*b.leak());
    let [usual, heavy] = fonts else { return None };
    let first = bytes(usual)?;
    let second = if heavy.path == usual.path { first } else { bytes(heavy)? };
    Letters::new([(first, usual.index), (second, heavy.index)])
}

/// Files of other versions have more names for the text size and the sounds, and names for what this one doesn't have.
pub fn tidy(look: &mut Kept) {
    if look.get("retro-look") == "no" && !look.get("text-size-plain").is_empty() {
        let size = look.get("text-size-plain").to_string();
        look.set("text-size", size);
    }
    if !look.get("terminal-sounds").is_empty() {
        let sounds = look.get("terminal-sounds").to_string();
        look.set("sounds", sounds);
    }
    for name in ["retro-look", "colour", "text-size-plain", "screen-effects", "retro-pointer", "retro-frame", "startup-screen", "terminal-sounds"] {
        look.forget(name);
    }
}

impl Theme {
    pub fn open() -> Theme {
        Theme::of(Kept::open("look"))
    }

    /// Until the desktop has said how it looks, this has neutral colors and a font of its own.
    fn of(kept: SharedKept) -> Theme {
        let mut look = hold(&kept);
        tidy(&mut look);
        let size = look.number("text-size", USUAL as i64) as i32;
        let chosen = if SIZES.iter().any(|one| one.0 == size) { size } else { USUAL };
        let (sounds, welcomed) = (look.get("sounds") != "no", look.get("welcomed") == "yes");
        drop(look);
        let desk = Desk::default();
        let mut theme = Theme { kept, chosen, size: chosen, sounds, welcomed, scale: 1.0, letters: Letters::own(), inks: shades(&desk), desk };
        theme.measure();
        theme
    }

    /// Keeps what was chosen.
    pub fn save(&self) {
        let yes = |on: bool| if on { "yes" } else { "no" };
        let mut look = hold(&self.kept);
        look.set("text-size", self.chosen);
        look.set("sounds", yes(self.sounds));
        look.set("welcomed", yes(self.welcomed));
        look.save();
    }

    /// Takes what is in the settings now, which others than the parts of the window have changed.
    pub fn read_again(&mut self) {
        let (desk, scale, welcomed) = (std::mem::take(&mut self.desk), self.scale, self.welcomed);
        *self = Theme { scale, welcomed, ..Theme::of(self.kept.clone()) };
        self.dress(desk);
    }

    /// Takes the look of the desktop. Says whether something is different now.
    pub fn dress(&mut self, desk: Desk) -> bool {
        if self.desk == desk {
            return false;
        }
        if self.desk.fonts != desk.fonts {
            self.letters = load(&desk.fonts).unwrap_or_else(Letters::own);
        }
        self.inks = shades(&desk);
        self.desk = desk;
        self.measure();
        true
    }

    pub fn chosen_size(&self) -> i32 {
        self.chosen
    }

    pub fn resize(&mut self, size: i32) {
        self.chosen = size;
        self.measure();
    }

    fn measure(&mut self) {
        let points = if self.desk.points > 0.0 { self.desk.points } else { 10.0 };
        // 96 pixels are 72 points, before the scale of the screen
        let letters = points * 96.0 / 72.0 * self.chosen as f64 / USUAL as f64;
        self.size = (self.letters.line(letters.max(8.0)).round() as i32).clamp(10, 200);
    }

    pub fn ink(&self, ink: Ink) -> u32 {
        self.inks[ink as usize]
    }

    /// Whether things may move, such as Tux while he clicks.
    pub fn moves(&self) -> bool {
        !self.desk.still
    }

    /// A length in real pixels, whatever the text size is.
    pub fn u(&self, n: i32) -> i32 {
        (n as f64 * self.scale).round() as i32
    }

    /// The width of a line.
    pub fn line(&self, n: i32) -> i32 {
        self.u(n).max(1)
    }

    /// A length that was chosen for a line of 20 pixels, at the one in use.
    pub fn px(&self, n: i32) -> i32 {
        (n as f64 * self.size as f64 / 20.0 * self.scale).round() as i32
    }

    /// The height of a line. big: that of the name of the app.
    pub fn font(&self, big: bool) -> i32 {
        let size = if big { self.size * 8 / 5 } else { self.size };
        (size as f64 * self.scale).round() as i32
    }

    pub fn width(&self, text: &str, style: Style) -> i32 {
        self.letters.width(text, self.font(style == Style::Big), style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_desktop_can_be_read() {
        let colors = |window, words, base, text| Some(Colors { window, words, base, text, accent: Some(0x3daee9) });
        for (name, desk) in [
            ("nothing known", Desk::default()),
            ("dark", Desk { dark: true, ..Desk::default() }),
            ("Breeze", Desk { colors: colors(0xeff0f1, 0x232629, 0xffffff, 0x232629), ..Desk::default() }),
            ("Breeze Dark", Desk { colors: colors(0x202326, 0xfcfcfc, 0x141618, 0xfcfcfc), dark: true, ..Desk::default() }),
            ("a yellow accent", Desk { accent: Some(0xffe000), ..Desk::default() }),
        ] {
            let all = shades(&desk);
            let ink = |ink: Ink| all[ink as usize];
            for (text, ground, least) in [
                (Ink::Fg, Ink::Bg, 4.5),
                (Ink::Fg, Ink::Raised, 4.5),
                (Ink::Dim, Ink::Bg, 4.5),
                (Ink::Fg, Ink::Push, 4.5),
                (Ink::Fg, Ink::Hot, 4.5),
                (Ink::On, Ink::Mark, 3.0),
                (Ink::On, Ink::HotMark, 3.0),
                (Ink::Good, Ink::Bg, 4.5),
                (Ink::OnWarn, Ink::Warn, 4.5),
                (Ink::Edge, Ink::Bg, 3.0),
                (Ink::Strong, Ink::Raised, 3.0),
            ] {
                assert!(contrast(ink(text), ink(ground)) >= least, "{name}: {text:?} on {ground:?} is {:.1}", contrast(ink(text), ink(ground)));
            }
        }
    }
}
