//! The mouse pointer over the window, which is one of the user's desktop.

use xcursor::CursorTheme;
use xcursor::parser::parse_xcursor;

use super::canvas::Picture;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Arrow,
    Text,
    Columns,
    Rows,
    Falling,
    Rising,
}

impl Shape {
    /// What it is called in the pointer themes.
    pub fn names(self) -> &'static [&'static str] {
        match self {
            Shape::Arrow => &["default", "left_ptr"],
            Shape::Text => &["text", "xterm"],
            Shape::Columns => &["ew-resize", "sb_h_double_arrow"],
            Shape::Rows => &["ns-resize", "sb_v_double_arrow"],
            Shape::Falling => &["nwse-resize", "bottom_right_corner"],
            Shape::Rising => &["nesw-resize", "bottom_left_corner"],
        }
    }
}

/// The picture out of the user's theme, and the pixel of it that is hit. It is for Wayland desktops that leave this to the apps. scale: real pixels for each of the look.
pub fn load(shape: Shape, scale: i32) -> Option<(Picture, i32, i32)> {
    let said = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let size = said("XCURSOR_SIZE").and_then(|n| n.parse().ok()).unwrap_or(24).clamp(16, 96) * scale as u32;
    let themes = [said("XCURSOR_THEME").unwrap_or_else(|| "default".into()), "Adwaita".into()];
    let file = themes.iter().map(|name| CursorTheme::load(name)).find_map(|theme| shape.names().iter().find_map(|name| theme.load_icon(name)))?;
    let one = parse_xcursor(&std::fs::read(file).ok()?)?.into_iter().min_by_key(|one| one.size.abs_diff(size))?;
    let pixels = one.pixels_rgba.as_chunks::<4>().0.iter().map(|pixel| u32::from_le_bytes(*pixel)).collect();
    Some((Picture { w: one.width as i32, h: one.height as i32, pixels }, one.xhot as i32, one.yhot as i32))
}
