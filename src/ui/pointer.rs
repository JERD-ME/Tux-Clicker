//! The mouse pointer while it is over the app: coarse blocks in the color of the screen. As large as the desktop's own pointer.

use super::canvas::{Picture, rect};
use super::theme::{Ink, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Arrow,
    Text,
    Columns,
    Rows,
    Falling,
    Rising,
}

// "#" is a block in the color of the screen, "+" a lighter one. A dark edge is added all around
const ARROW: &str = "+\n++\n+#+\n+##+\n+###+\n+####+\n+#####+\n+######+\n+####+++\n+##+##\n++  +##\n+    ##";
const TEXT: &str = "++ ++\n  #\n  #\n  #\n  #\n  #\n +#+\n  #\n  #\n  #\n  #\n  #\n++ ++";
const COLUMNS: &str = "    # #\n    # #\n  + # # +\n ++ # # ++\n+++ # # +++\n ++ # # ++\n  + # # +\n    # #\n    # #";
const FALLING: &str = "+++++\n++++\n+++\n++#\n+  #\n    #\n     #  +\n      #++\n      +++\n     ++++\n    +++++";
const TALL: i32 = 14; // blocks, with the edge

impl Shape {
    /// The blocks, and the one that is hit.
    fn blocks(self) -> (Vec<(i32, i32, char)>, (i32, i32)) {
        let read = |art: &str| -> Vec<(i32, i32, char)> { art.lines().enumerate().flat_map(|(y, line)| line.chars().enumerate().filter(|(_, c)| *c != ' ').map(move |(x, c)| (x as i32, y as i32, c))).collect() };
        match self {
            Shape::Arrow => (read(ARROW), (0, 0)),
            Shape::Text => (read(TEXT), (2, 6)),
            Shape::Columns => (read(COLUMNS), (6, 4)),
            Shape::Rows => (read(COLUMNS).into_iter().map(|(x, y, c)| (y, x, c)).collect(), (4, 6)),
            Shape::Falling => (read(FALLING), (4, 4)),
            Shape::Rising => (read(FALLING).into_iter().map(|(x, y, c)| (8 - x, y, c)).collect(), (4, 4)),
        }
    }
}

/// The picture, and the pixel of it that is hit. size: how high a pointer is on this screen.
pub fn draw(shape: Shape, theme: &Theme, size: i32) -> (Picture, i32, i32) {
    let (blocks, hit) = shape.blocks();
    let block = (size as f64 / TALL as f64).round().max(1.0) as i32;
    let (left, top) = (blocks.iter().map(|b| b.0).min().unwrap_or(0) - 1, blocks.iter().map(|b| b.1).min().unwrap_or(0) - 1);
    let side = blocks.iter().map(|b| (b.0 - left).max(b.1 - top)).max().unwrap_or(0) + 2;
    let mut picture = Picture::new(side * block, side * block);
    for (x, y, _) in &blocks {
        picture.fill(rect((x - left - 1) * block, (y - top - 1) * block, 3 * block, 3 * block), 0xff00_0000 | theme.ink(Ink::Bg));
    }
    for (x, y, c) in &blocks {
        picture.fill(rect((x - left) * block, (y - top) * block, block, block), 0xff00_0000 | theme.ink(if *c == '+' { Ink::Hi } else { Ink::Fg }));
    }
    let middle = |n: i32, from: i32| (n - from) * block + block / 2;
    (picture, middle(hit.0, left), middle(hit.1, top))
}

/// As high as the desktop's own, in pixels of the look.
pub fn size() -> i32 {
    std::env::var("XCURSOR_SIZE").ok().and_then(|n| n.parse().ok()).unwrap_or(24).clamp(24, 96)
}
