//! The look: an old green-screen (or amber) computer, the same as in Tux Crew, or that of the user's own desktop.
//! All colors, sizes and screen effects live here.

use super::canvas::{Letters, Style};
use crate::base::hold;
use crate::desk::{Colors, Desk, Place, contrast, light_of};
use crate::settings::{Kept, SharedKept};

/// What a color is for. An old screen has one color, brighter or darker, and so only the first six.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    /// The screen.
    Bg,
    /// Boxes.
    Raised,
    /// Borders.
    Line,
    /// Hints.
    Dim,
    /// Text.
    Fg,
    /// Titles.
    Hi,
    // In the look of the desktop these are other colors than those above
    /// What is chosen, and the text on it.
    Mark,
    On,
    /// What the pointer is over, and the text on it.
    Hot,
    OnHot,
    /// A button.
    Push,
    /// Its border.
    Side,
    /// The border of what can be ticked, and of what can be typed in.
    Edge,
    Rim,
    /// The border of what has the keyboard.
    Strong,
    /// Text of what can't be used now.
    Off,
    /// All is well.
    Good,
    /// Look here, and the text on it, and a border that says so.
    Warn,
    OnWarn,
    Alarm,
}
const INKS: usize = Ink::Alarm as usize + 1;

impl Ink {
    /// What it is on the old screen.
    fn retro(self) -> Ink {
        match self {
            Ink::Mark | Ink::Hot | Ink::Side | Ink::Edge | Ink::Good | Ink::Warn => Ink::Fg,
            Ink::On | Ink::OnHot | Ink::OnWarn => Ink::Bg,
            Ink::Push => Ink::Raised,
            Ink::Rim | Ink::Off => Ink::Line,
            Ink::Strong | Ink::Alarm => Ink::Hi,
            one => one,
        }
    }
}

pub struct Palette {
    id: &'static str,
    pub name: &'static str,
    inks: [u32; 6],
}

const fn palette(id: &'static str, name: &'static str, inks: [u32; 6]) -> Palette {
    Palette { id, name, inks }
}

pub const PALETTES: [Palette; 8] = [
    palette("red", later!("Red"), [0x140605, 0x1f0b09, 0xa03c34, 0xdf6258, 0xff8278, 0xffa199]),
    palette("orange", later!("Orange"), [0x140b03, 0x1f1106, 0x96511a, 0xd0762f, 0xff9a4a, 0xffac6b]),
    palette("amber", later!("Amber"), [0x130d03, 0x1d1405, 0x8a5d12, 0xc98e2b, 0xffb63d, 0xffc25e]),
    palette("yellow", later!("Yellow"), [0x100f04, 0x1a1806, 0x7c7418, 0xb5aa35, 0xf6e84f, 0xfff267]),
    palette("green", later!("Green"), [0x07110a, 0x0b1a10, 0x1f7a3c, 0x3fae62, 0x5df08c, 0x6fff9d]),
    palette("blue", later!("Blue"), [0x040d15, 0x081622, 0x2c6ca3, 0x4d96d6, 0x6fbcff, 0x90cbff]),
    palette("indigo", later!("Indigo"), [0x08081a, 0x0e0f27, 0x4d50c0, 0x8183e6, 0xa3a5ff, 0xbdbeff]),
    palette("violet", later!("Violet"), [0x13061a, 0x1e0c28, 0x8645a8, 0xb96fe0, 0xdb96ff, 0xe6b7ff]),
];
const GREEN: usize = 4;

/// Pixels. The font is drawn on a grid, so it looks best at whole steps of 4.
pub const SIZES: [(i32, &str); 5] = [(16, later!("Small")), (20, later!("Normal")), (24, later!("Large")), (28, later!("Larger")), (32, later!("Largest"))];

/// How strong: light of a row, dark of the next, dark of the corners.
pub type Strength = (f32, f32, f32);
pub const EFFECTS: [(&str, &str, Option<Strength>); 3] = [("off", later!("Off"), None), ("light", later!("Light"), Some((14.0, 42.0, 80.0))), ("strong", later!("Strong"), Some((30.0, 74.0, 135.0)))];

const RETRO: usize = 1;

/// What was chosen, and how large a pixel of the look is on this screen.
pub struct Theme {
    pub kept: SharedKept,
    /// The old computer, or else the look of the desktop.
    pub retro: bool,
    /// That of the desktop was chosen, and shows as soon as the desktop has said what it is.
    pub wants_plain: bool,
    pub palette: usize,
    /// The chosen text size for the look of the desktop, and for the old screen: "normal" is another size in another font.
    sizes: [i32; 2],
    /// The height of a line.
    pub size: i32,
    pub effect: usize,
    pub pointer: bool,
    pub frame: bool,
    pub startup: bool,
    pub sounds: bool,
    /// They have seen the welcome screen.
    pub welcomed: bool,
    /// Real pixels for each of the look, such as 1.25.
    pub scale: f64,
    pub letters: Letters,
    /// What the desktop said last, and the colors made of that.
    desk: Option<Desk>,
    plain: [u32; INKS],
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
    let line = mixed(words, window, 0.32);
    let button = mixed(0xffffff, window, if dark { 0.07 } else { 0.6 });
    let edge = clear(words, window, 44, 4, &[window, base], 3.0);
    let (good, warn) = if dark { (0x6fd58a, 0xf0bf4c) } else { (0x1b6e2f, 0x8a5a00) };
    let warn = clear(warn, words, 100, -10, &[window, base], 4.5);
    let mut all = [0; INKS];
    for (ink, color) in [
        (Ink::Bg, window),
        (Ink::Raised, base),
        (Ink::Line, line),
        (Ink::Dim, clear(words, window, 66, 4, &[window, base], 4.5)),
        (Ink::Fg, words),
        (Ink::Hi, words),
        (Ink::Mark, accent),
        (Ink::On, ink_on(accent)),
        (Ink::Hot, mixed(accent, button, 0.2)),
        (Ink::OnHot, words),
        (Ink::Push, button),
        (Ink::Side, line),
        (Ink::Edge, edge),
        (Ink::Rim, edge),
        (Ink::Strong, clear(accent, text, 100, -10, &[base], 3.0)),
        (Ink::Off, mixed(words, window, 0.45)),
        (Ink::Good, clear(good, words, 100, -10, &[window, base], 4.5)),
        (Ink::Warn, warn),
        (Ink::OnWarn, if contrast(0xffffff, warn) >= 4.5 { 0xffffff } else { 0 }),
        (Ink::Alarm, warn),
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
    Letters::plain([(first, usual.index), (second, heavy.index)])
}

impl Theme {
    pub fn open() -> Theme {
        Theme::of(Kept::open("look"))
    }

    /// The look of the desktop has to be asked for, so until then it's the old screen.
    fn of(kept: SharedKept) -> Theme {
        let look = hold(&kept);
        let palette = PALETTES.iter().position(|p| p.id == look.get("colour")).unwrap_or(GREEN);
        let sizes = ["text-size-plain", "text-size"].map(|name| look.number(name, 20) as i32).map(|size| if SIZES.iter().any(|s| s.0 == size) { size } else { 20 });
        let effect = EFFECTS.iter().position(|e| e.0 == look.get("screen-effects")).unwrap_or(1);
        let on = |name: &str| look.get(name) != "no";
        let (retro, pointer, frame, startup, sounds) = (on("retro-look"), on("retro-pointer"), on("retro-frame"), on("startup-screen"), on("terminal-sounds"));
        let welcomed = look.get("welcomed") == "yes";
        drop(look);
        let size = sizes[RETRO];
        Theme { kept, retro: true, wants_plain: !retro, palette, sizes, size, effect, pointer, frame, startup, sounds, welcomed, scale: 1.0, letters: Letters::retro(), desk: None, plain: [0; INKS] }
    }

    /// Keeps what was chosen.
    pub fn save(&self) {
        let yes = |on: bool| if on { "yes" } else { "no" };
        let mut look = hold(&self.kept);
        look.set("retro-look", yes(!self.wants_plain));
        look.set("colour", PALETTES[self.palette].id);
        look.set("text-size", self.sizes[RETRO]);
        look.set("text-size-plain", self.sizes[0]);
        look.set("screen-effects", EFFECTS[self.effect].0);
        look.set("retro-pointer", yes(self.pointer));
        look.set("retro-frame", yes(self.frame));
        look.set("startup-screen", yes(self.startup));
        look.set("terminal-sounds", yes(self.sounds));
        look.set("welcomed", yes(self.welcomed));
        look.forget("sounds"); // only "terminal-sounds" says what was chosen
        look.save();
    }

    /// Takes what is in the settings now, which others than the parts of the window have changed.
    pub fn read_again(&mut self) {
        let (desk, scale, welcomed) = (self.desk.take(), self.scale, self.welcomed);
        *self = Theme { scale, welcomed, ..Theme::of(self.kept.clone()) };
        if let Some(desk) = desk {
            self.dress(desk);
        }
        self.measure();
    }

    /// Back to the old screen.
    pub fn undress(&mut self) {
        (self.wants_plain, self.retro) = (false, true);
        self.letters = Letters::retro();
        self.desk = None;
        self.measure();
    }

    /// Takes the look of the desktop. Says whether something is different now.
    pub fn dress(&mut self, desk: Desk) -> bool {
        if !self.wants_plain || !self.retro && self.desk.as_ref() == Some(&desk) {
            return false;
        }
        if self.retro || self.desk.as_ref().is_none_or(|before| before.fonts != desk.fonts) {
            self.letters = load(&desk.fonts).unwrap_or_else(Letters::retro);
        }
        self.plain = shades(&desk);
        self.desk = Some(desk);
        self.retro = false;
        self.measure();
        true
    }

    /// The text size that was chosen for the look in use.
    pub fn chosen_size(&self) -> i32 {
        self.sizes[self.retro as usize]
    }

    pub fn resize(&mut self, size: i32) {
        self.sizes[self.retro as usize] = size;
        self.measure();
    }

    fn measure(&mut self) {
        let chosen = self.chosen_size();
        self.size = if self.letters.is_retro() {
            chosen
        } else {
            let points = self.desk.as_ref().map_or(0.0, |d| d.points);
            // 96 pixels are 72 points, before the scale of the screen
            let letters = (if points > 0.0 { points } else { 10.0 }) * 96.0 / 72.0 * chosen as f64 / 20.0;
            (self.letters.line(letters.max(8.0)).round() as i32).clamp(10, 200)
        };
    }

    /// Whether the window has our own frame, where there is a choice.
    pub fn own_frame(&self) -> bool {
        self.retro && self.frame
    }

    pub fn own_pointer(&self) -> bool {
        self.retro && self.pointer
    }

    pub fn ink(&self, ink: Ink) -> u32 {
        if self.retro { PALETTES[self.palette].inks[ink.retro() as usize] } else { self.plain[ink as usize] }
    }

    pub fn strength(&self) -> Option<Strength> {
        EFFECTS[self.effect].2.filter(|_| self.retro)
    }

    /// Whether things may move, such as Tux while he clicks.
    pub fn moves(&self) -> bool {
        self.effect != 0
    }

    /// A length in real pixels, whatever the text size is.
    pub fn u(&self, n: i32) -> i32 {
        (n as f64 * self.scale).round() as i32
    }

    /// The width of a line.
    pub fn line(&self, n: i32) -> i32 {
        self.u(n).max(1)
    }

    /// How round the corners are.
    pub fn round(&self) -> i32 {
        if self.retro { 0 } else { self.u(4) }
    }

    /// A length that was chosen for the normal text size, at the one in use.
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
                (Ink::OnHot, Ink::Hot, 4.5),
                (Ink::On, Ink::Mark, 3.0),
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
