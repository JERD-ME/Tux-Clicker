//! Tux at his mouse, next to the name. While the app clicks, so does he. Drawn for this app, in the one color of the old screen.

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Resolvers, Tree};

use super::canvas::Picture;
use super::theme::{Ink, Theme};
use crate::desk::light_of;

const FILE: &str = include_str!("../../assets/tux.svg");
const SHAPE: (i32, i32) = (296, 208);
const COLORS: [&str; 3] = ["#5df08c", "#1f7a3f", "#07110a"]; // those in the file: his belly and all that is bright, his back, and the lines

/// A drawing as large as this.
pub fn render(svg: &str, w: i32, h: i32) -> Option<Picture> {
    let tree = Tree::from_str(svg, &Options::default(), &Resolvers::default()).ok()?;
    let mut map = Pixmap::new(w as u32, h as u32)?;
    let size = tree.size();
    resvg::render(&tree, Transform::from_scale(w as f32 / size.width(), h as f32 / size.height()), &mut map.as_mut());
    let pixels = map.pixels().iter().map(|p| (p.alpha() as u32) << 24 | (p.red() as u32) << 16 | (p.green() as u32) << 8 | p.blue() as u32).collect();
    Some(Picture { w, h, pixels })
}

/// The file has both places of his flipper, each between two marks.
fn without(which: &str) -> String {
    let (start, end) = (format!("<!--{which}-->"), format!("<!--/{which}-->"));
    let mut out = String::new();
    let mut rest = FILE;
    while let Some(from) = rest.find(&start) {
        let to = rest.find(&end).map_or(rest.len(), |n| n + end.len());
        out += &rest[..from];
        rest = &rest[to..];
    }
    out + rest
}

#[derive(Default)]
pub struct Logo {
    drawn: Option<([u32; 3], i32, i32)>,
    /// His flipper down, and up.
    pictures: [Option<Picture>; 2],
}

impl Logo {
    pub fn width(high: i32) -> i32 {
        high * SHAPE.0 / SHAPE.1
    }

    pub fn picture(&mut self, theme: &Theme, w: i32, h: i32, pose: usize) -> &Picture {
        // on a bright screen the lines are the dark part, and his belly is white
        let inks = if light_of(theme.ink(Ink::Bg)) < light_of(theme.ink(Ink::Fg)) { [Ink::Fg, Ink::Dim, Ink::Bg] } else { [Ink::Raised, Ink::Dim, Ink::Fg] };
        let colors = inks.map(|ink| theme.ink(ink));
        if self.drawn != Some((colors, w, h)) {
            self.drawn = Some((colors, w, h));
            self.pictures = ["up", "down"].map(|other| {
                let svg = COLORS.iter().zip(colors).fold(without(other), |text, (old, new)| text.replace(old, &format!("#{new:06X}")));
                render(&svg, w, h)
            });
        }
        self.pictures[pose & 1].get_or_insert_with(|| Picture::new(w, h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_drawings_are_whole_and_differ() {
        let [down, up] = ["up", "down"].map(|other| render(&without(other), 148, 104).unwrap());
        assert!(down.pixels != up.pixels && down.pixels.iter().filter(|p| **p >> 24 == 255).count() > 3000);
        assert!(render(std::str::from_utf8(crate::menu_entry::ICON).unwrap(), 64, 64).is_some());
    }
}
