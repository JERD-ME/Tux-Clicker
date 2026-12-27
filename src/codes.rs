//! Numbers of the Linux input system. The desktop portal and Wayland use the same ones. Keys come first, and mouse buttons from 272 on.

pub const LEFT: u16 = 0x110;
pub const RIGHT: u16 = 0x111;
pub const MIDDLE: u16 = 0x112;
pub const SIDE: u16 = 0x113;
pub const EXTRA: u16 = 0x114;
pub const LAST_BUTTON: u16 = 0x117; // mice have at most five more buttons than the usual three
pub const LAST_KEY: u16 = 247; // X11 knows no keys beyond it
pub const F6: u16 = 64;
pub const X_OFFSET: u8 = 8; // X11 and Wayland's keyboard layouts count keys from 8

pub fn is_key(code: u16) -> bool {
    code < LEFT
}

/// X11 counts the buttons in another order.
pub fn x_button(code: u16) -> u8 {
    match code {
        LEFT => 1,
        MIDDLE => 2,
        RIGHT => 3,
        _ => 8 + (code - SIDE) as u8,
    }
}

/// The other way round. X11 has the wheel at 4 to 7.
pub fn from_x_button(button: u8) -> Option<u16> {
    match button {
        1 => Some(LEFT),
        2 => Some(MIDDLE),
        3 => Some(RIGHT),
        8..=12 => Some(SIDE + (button - 8) as u16),
        _ => None,
    }
}

/// Ctrl, Shift, Alt and Super, as bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods(pub u8);

pub const CTRL: Mods = Mods(1);
pub const SHIFT: Mods = Mods(2);
pub const ALT: Mods = Mods(4);
pub const SUPER: Mods = Mods(8);

/// Every modifier with its name and its keys, left and right.
pub const MODIFIERS: [(Mods, &str, [u16; 2]); 4] = [(CTRL, later!("Ctrl"), [29, 97]), (SHIFT, later!("Shift"), [42, 54]), (ALT, later!("Alt"), [56, 100]), (SUPER, later!("Super"), [125, 126])];

impl Mods {
    pub fn has(self, one: Mods) -> bool {
        self.0 & one.0 != 0
    }

    pub fn with(self, one: Mods, on: bool) -> Mods {
        Mods(if on { self.0 | one.0 } else { self.0 & !one.0 })
    }

    pub fn names(self) -> impl Iterator<Item = &'static str> {
        MODIFIERS.iter().filter(move |(one, _, _)| self.has(*one)).map(|(_, name, _)| *name)
    }

    pub fn from_names<'a>(names: impl Iterator<Item = &'a str>) -> Mods {
        names.fold(Mods(0), |all, name| MODIFIERS.iter().find(|m| m.1 == name).map_or(all, |m| all.with(m.0, true)))
    }

    /// The modifier that this key makes, if it makes one.
    pub fn of_key(code: u16) -> Option<Mods> {
        MODIFIERS.iter().find(|m| m.2.contains(&code)).map(|m| m.0)
    }
}
