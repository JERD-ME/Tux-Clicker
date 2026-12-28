//! A picture in memory, and what can be drawn on it. All lengths are real pixels, so lines and letters are sharp on every screen.

use std::cell::RefCell;
use std::collections::HashMap;

use resvg::tiny_skia::{FillRule, Mask, PathBuilder, Transform};
use ttf_parser::{Face, OutlineBuilder};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub fn empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn has(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    /// What both have.
    pub fn and(self, other: Rect) -> Rect {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        rect(x, y, (self.right().min(other.right()) - x).max(0), (self.bottom().min(other.bottom()) - y).max(0))
    }

    /// The smallest one that holds both.
    pub fn or(self, other: Rect) -> Rect {
        if self.empty() {
            return other;
        }
        if other.empty() {
            return self;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        rect(x, y, self.right().max(other.right()) - x, self.bottom().max(other.bottom()) - y)
    }

    pub fn inset(self, n: i32) -> Rect {
        rect(self.x + n, self.y + n, self.w - 2 * n, self.h - 2 * n)
    }
}

/// A picture with see-through parts. Its colors are multiplied by how solid they are already.
#[derive(Clone)]
pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub pixels: Vec<u32>,
}

impl Picture {
    pub fn new(w: i32, h: i32) -> Picture {
        Picture { w, h, pixels: vec![0; (w.max(0) * h.max(0)) as usize] }
    }
}

/// c over the color below: 0xAARRGGBB, multiplied already.
fn over(below: u32, c: u32) -> u32 {
    let rest = 255 - (c >> 24);
    let two = |n: u32| {
        // two colors at once, with room between them
        let t = n * rest + 0x0080_0080;
        (t + (t >> 8 & 0x00ff_00ff)) >> 8 & 0x00ff_00ff
    };
    let sum = two(below & 0x00ff_00ff) + (two(below >> 8 & 0x00ff_00ff) << 8);
    sum.wrapping_add(c) | 0xff00_0000
}

fn thinned(color: u32, solid: u32) -> u32 {
    let part = |shift: u32| ((color >> shift & 0xff) * solid + 127) / 255;
    solid << 24 | part(16) << 16 | part(8) << 8 | part(0)
}

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub pixels: Vec<u32>,
    /// Nothing is drawn outside of it.
    pub clip: Rect,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        Canvas { w, h, pixels: vec![0xff00_0000; (w * h) as usize], clip: rect(0, 0, w, h) }
    }

    pub fn whole(&self) -> Rect {
        rect(0, 0, self.w, self.h)
    }

    fn row(&mut self, x: i32, y: i32, w: i32) -> &mut [u32] {
        let start = (y * self.w + x) as usize;
        &mut self.pixels[start..start + w as usize]
    }

    pub fn fill(&mut self, at: Rect, color: u32) {
        let at = at.and(self.clip);
        for y in at.y..at.bottom() {
            self.row(at.x, y, at.w).fill(color | 0xff00_0000);
        }
    }

    /// How solid each point of a round corner is, from the outside, which is at 0, 0. less: how much smaller the circle is, around the same middle.
    fn corner(round: i32, less: i32, x: i32, y: i32) -> u32 {
        let far = round as f32 - 0.5;
        (((round - less) as f32 - (far - x as f32).hypot(far - y as f32) + 0.5).clamp(0.0, 1.0) * 255.0) as u32
    }

    /// Makes everything darker. solid: how much, up to 255.
    pub fn shade(&mut self, at: Rect, solid: u32) {
        let at = at.and(self.clip);
        for y in at.y..at.bottom() {
            for pixel in self.row(at.x, y, at.w) {
                *pixel = over(*pixel, thinned(0, solid));
            }
        }
    }

    /// Only the line around a box with round corners.
    pub fn ring(&mut self, at: Rect, round: i32, thick: i32, color: u32) {
        let round = round.min(at.w / 2).min(at.h / 2).max(thick);
        for y in [at.y, at.bottom() - thick] {
            self.fill(rect(at.x + round, y, at.w - 2 * round, thick), color);
        }
        for x in [at.x, at.right() - thick] {
            self.fill(rect(x, at.y + round, thick, at.h - 2 * round), color);
        }
        for y in 0..round {
            for x in 0..round {
                let solid = Self::corner(round, 0, x, y) - Self::corner(round, thick, x, y);
                self.dots(at, x, y, color, solid);
            }
        }
    }

    /// A box with round corners.
    pub fn rounded(&mut self, at: Rect, round: i32, color: u32) {
        let round = round.min(at.w / 2).min(at.h / 2).max(0);
        self.fill(rect(at.x, at.y + round, at.w, at.h - 2 * round), color);
        self.fill(rect(at.x + round, at.y, at.w - 2 * round, round), color);
        self.fill(rect(at.x + round, at.bottom() - round, at.w - 2 * round, round), color);
        for y in 0..round {
            for x in 0..round {
                self.dots(at, x, y, color, Self::corner(round, 0, x, y));
            }
        }
    }

    /// Cuts the corners off the whole picture, so that what is behind the window shows there.
    pub fn cut(&mut self, round: i32) {
        let (w, h) = (self.w, self.h);
        for y in 0..round.min(h / 2) {
            for x in 0..round.min(w / 2) {
                let solid = Self::corner(round, 0, x, y);
                for (x, y) in [(x, y), (w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] {
                    if solid < 255 && self.clip.has(x, y) {
                        let pixel = &mut self.pixels[(y * w + x) as usize];
                        *pixel = thinned(*pixel, solid);
                    }
                }
            }
        }
    }

    /// The same dot in all four corners.
    fn dots(&mut self, at: Rect, x: i32, y: i32, color: u32, solid: u32) {
        for (x, y) in [(x, y), (at.w - 1 - x, y), (x, at.h - 1 - y), (at.w - 1 - x, at.h - 1 - y)] {
            self.dot(at.x + x, at.y + y, color, solid);
        }
    }

    fn dot(&mut self, x: i32, y: i32, color: u32, solid: u32) {
        if self.clip.has(x, y) {
            let below = &mut self.pixels[(y * self.w + x) as usize];
            *below = over(*below, thinned(color, solid));
        }
    }

    /// Lines from one point to the next, with round ends. The points are parts of the side of this square, and so is how thick the lines are.
    pub fn stroke(&mut self, at: Rect, lines: &[&[(f32, f32)]], thick: f32, color: u32) {
        let side = at.w as f32;
        let far = |(px, py): (f32, f32), (ax, ay): (f32, f32), (bx, by): (f32, f32)| {
            let along = (((px - ax) * (bx - ax) + (py - ay) * (by - ay)) / ((bx - ax).powi(2) + (by - ay).powi(2))).clamp(0.0, 1.0);
            (px - ax - along * (bx - ax)).hypot(py - ay - along * (by - ay))
        };
        for y in 0..at.h {
            for x in 0..at.w {
                let here = ((x as f32 + 0.5) / side, (y as f32 + 0.5) / side);
                let least = lines.iter().flat_map(|line| line.windows(2)).map(|ends| far(here, ends[0], ends[1])).fold(f32::MAX, f32::min);
                let solid = ((thick / 2.0 - least) * side + 0.5).clamp(0.0, 1.0);
                if solid > 0.0 {
                    self.dot(at.x + x, at.y + y, color, (solid * 255.0) as u32);
                }
            }
        }
    }

    pub fn picture(&mut self, picture: &Picture, x: i32, y: i32) {
        let at = rect(x, y, picture.w, picture.h).and(self.clip);
        if at.empty() {
            return; // it may be far beside the picture
        }
        for line in at.y..at.bottom() {
            let from = ((line - y) * picture.w + at.x - x) as usize;
            let source = &picture.pixels[from..from + at.w as usize];
            for (below, c) in self.row(at.x, line, at.w).iter_mut().zip(source) {
                if c >> 24 != 0 {
                    *below = over(*below, *c);
                }
            }
        }
    }

    /// A shape in one color.
    fn shape(&mut self, shape: &Glyph, x: i32, y: i32, color: u32) {
        let at = rect(x, y, shape.w, shape.h).and(self.clip);
        if at.empty() {
            return;
        }
        for line in at.y..at.bottom() {
            let from = ((line - y) * shape.w + at.x - x) as usize;
            let source = &shape.solid[from..from + at.w as usize];
            for (below, solid) in self.row(at.x, line, at.w).iter_mut().zip(source) {
                if *solid > 0 {
                    *below = over(*below, thinned(color, *solid as u32));
                }
            }
        }
    }
}

struct Glyph {
    /// Where it starts, seen from the place of the letter: some reach a little to the left of it.
    left: i32,
    w: i32,
    h: i32,
    solid: Vec<u8>,
}

/// How a text is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
    Text,
    /// Heavier, where the font has that.
    Title,
    /// Large and heavy.
    Big,
}

/// A font, or a heavier one of the same name.
struct Cut {
    face: Face<'static>,
    /// The widths of the usual letters, as parts of the height of a line.
    widths: Vec<f32>,
}

impl Cut {
    fn new(bytes: &'static [u8], index: u32, weight: f32) -> Option<Cut> {
        let mut face = Face::parse(bytes, index).ok()?;
        face.set_variation(ttf_parser::Tag::from_bytes(b"wght"), weight); // for a font that has all weights in one file
        if face.ascender() as i32 - face.descender() as i32 <= 0 || face.glyph_index('a').is_none() {
            return None;
        }
        let mut cut = Cut { face, widths: vec![] };
        cut.widths = (0..0x180).map(|n| char::from_u32(n).map_or(0.0, |c| cut.measure(c))).collect();
        Some(cut)
    }

    fn high(&self) -> f32 {
        self.face.ascender() as f32 - self.face.descender() as f32
    }

    fn measure(&self, letter: char) -> f32 {
        let glyph = self.face.glyph_index(letter).or_else(|| self.face.glyph_index('?'));
        glyph.and_then(|g| self.face.glyph_hor_advance(g)).unwrap_or(0) as f32 / self.high()
    }

    fn width(&self, letter: char) -> f32 {
        self.widths.get(letter as usize).copied().unwrap_or_else(|| self.measure(letter))
    }
}

/// The font of the look.
pub struct Letters {
    /// The usual one, and the heavier one.
    cuts: [Cut; 2],
    drawn: RefCell<HashMap<(char, i32, usize, i32), Glyph>>,
}

struct Outline {
    path: PathBuilder,
    scale: f32,
    left: f32,
    base: f32,
}

impl Outline {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.left + x * self.scale, self.base - y * self.scale)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.path.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

static OWN: [(&[u8], u32); 2] = [(include_bytes!("../../assets/fonts/Inter-Regular.otf"), 0), (include_bytes!("../../assets/fonts/Inter-SemiBold.otf"), 0)];

impl Letters {
    /// The font in the program, for a system that has none.
    pub fn own() -> Letters {
        Letters::new(OWN).expect("the font in the program is whole")
    }

    /// The bytes of the files, and which font in each. None: they can't be used.
    pub fn new(files: [(&'static [u8], u32); 2]) -> Option<Letters> {
        let [(usual, n), (heavy, m)] = files;
        Some(Letters { cuts: [Cut::new(usual, n, 400.0)?, Cut::new(heavy, m, 600.0)?], drawn: RefCell::default() })
    }

    /// Whether the font has this letter.
    pub fn has(&self, letter: char) -> bool {
        self.cuts[0].face.glyph_index(letter).is_some()
    }

    /// The height of a line, for letters of this size.
    pub fn line(&self, size: f64) -> f64 {
        let cut = &self.cuts[0];
        size * (cut.high() / cut.face.units_per_em() as f32) as f64
    }

    /// size: the height of a line, here and below.
    pub fn letter(&self, letter: char, size: i32, style: Style) -> f32 {
        self.cuts[(style != Style::Text) as usize].width(letter) * size as f32
    }

    fn sum(&self, text: &str, size: i32, style: Style) -> f32 {
        text.chars().map(|c| self.letter(c, size, style)).sum()
    }

    pub fn width(&self, text: &str, size: i32, style: Style) -> i32 {
        (self.sum(text, size, style) - 0.01).ceil() as i32
    }

    /// part: how many quarters of a pixel it is moved to the right.
    fn draw(&self, letter: char, size: i32, cut: usize, part: i32) -> Glyph {
        let face = &self.cuts[cut].face;
        let scale = size as f32 / self.cuts[cut].high();
        let own = self.cuts[cut].width(letter) * size as f32;
        let left = size / 6 + 1;
        let (w, h) = (own.ceil() as i32 + 1 + 2 * left, size);
        let empty = Glyph { left: -left, w, h, solid: vec![0; (w * h) as usize] };
        let mut outline = Outline { path: PathBuilder::new(), scale, left: left as f32 + part as f32 / 4.0, base: (face.ascender() as f32 * scale).round() };
        let Some(glyph) = face.glyph_index(letter).or_else(|| face.glyph_index('?')) else { return empty };
        if face.outline_glyph(glyph, &mut outline).is_none() {
            return empty;
        }
        let (Some(path), Some(mut mask)) = (outline.path.finish(), Mask::new(w as u32, h as u32)) else { return empty };
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        Glyph { solid: mask.data().to_vec(), ..empty }
    }

    pub fn write(&self, canvas: &mut Canvas, text: &str, (x, y): (i32, i32), size: i32, style: Style, color: u32) {
        let cut = (style != Style::Text) as usize;
        let mut drawn = self.drawn.borrow_mut();
        let mut at = x as f32;
        for letter in text.chars() {
            let (start, wide) = (at, self.letter(letter, size, style));
            at += wide;
            if letter == ' ' || start > (canvas.clip.right() + size) as f32 || at < (canvas.clip.x - size) as f32 {
                continue;
            }
            let quarters = (start * 4.0).round() as i32;
            let (whole, part) = (quarters.div_euclid(4), quarters.rem_euclid(4));
            let glyph = drawn.entry((letter, size, cut, part)).or_insert_with(|| self.draw(letter, size, cut, part));
            canvas.shape(glyph, whole + glyph.left, y, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_mixed_right() {
        assert_eq!(over(0xff10_2030, 0), 0xff10_2030);
        assert_eq!(over(0xff10_2030, 0xffaa_bbcc), 0xffaa_bbcc);
        let half = over(0xff00_00ff, thinned(0xff_0000, 128));
        assert!((half >> 16 & 0xff).abs_diff(128) < 2 && (half & 0xff).abs_diff(127) < 2, "{half:x}");
    }

    #[test]
    fn rectangles() {
        let a = rect(0, 0, 10, 10);
        assert_eq!(a.and(rect(5, 6, 10, 10)), rect(5, 6, 5, 4));
        assert!(a.and(rect(20, 0, 5, 5)).empty());
        assert_eq!(a.or(rect(20, 0, 5, 5)), rect(0, 0, 25, 10));
        assert_eq!(Rect::default().or(a), a);
    }

    #[test]
    fn round_corners_stay_inside_and_are_even() {
        let mut canvas = Canvas::new(20, 20);
        canvas.rounded(rect(2, 2, 16, 16), 5, 0xffffff);
        let at = |x: i32, y: i32| canvas.pixels[(y * 20 + x) as usize] & 0xff;
        assert_eq!((at(1, 10), at(2, 2), at(10, 2), at(10, 10), at(17, 17)), (0, 0, 255, 255, 0));
        assert!((0..20).all(|n| at(n, 4) == at(19 - n, 4) && at(n, 4) == at(4, n) && at(n, 4) == at(n, 15)));
    }

    #[test]
    fn cut_corners_are_empty_and_everything_else_stays() {
        let mut canvas = Canvas::new(20, 20);
        canvas.fill(canvas.whole(), 0xffffff);
        canvas.cut(6);
        let at = |x: i32, y: i32| canvas.pixels[(y * 20 + x) as usize];
        assert_eq!([at(0, 0), at(19, 0), at(0, 19), at(19, 19)], [0; 4]);
        assert_eq!((at(10, 0), at(0, 10), at(5, 5)), (0xffff_ffff, 0xffff_ffff, 0xffff_ffff));
        assert!(canvas.pixels.iter().all(|p| (p & 0xff) <= p >> 24), "a color is brighter than it can be");
    }

    #[test]
    fn what_is_beside_the_part_to_draw_is_left_out() {
        let (font, mut canvas) = (Letters::own(), Canvas::new(300, 40));
        for clip in [rect(100, 0, 1, 40), rect(100, 39, 200, 1), rect(0, 0, 3, 3), rect(299, 0, 1, 40)] {
            canvas.clip = clip;
            for x in -60..360 {
                for style in [Style::Text, Style::Title, Style::Big] {
                    font.write(&mut canvas, "Wide fjÅ", (x, 10), 20, style, 0xffffff);
                }
                canvas.picture(&Picture::new(9, 9), x, 35);
                canvas.rounded(rect(x, 5, 30, 30), 6, 0xffffff);
                canvas.stroke(rect(x, 5, 30, 30), &[&[(0.2, 0.2), (0.8, 0.8)]], 0.1, 0xffffff);
            }
        }
    }

    #[test]
    fn letters_are_drawn_inside_of_the_canvas_only() {
        let (font, mut canvas) = (Letters::own(), Canvas::new(40, 30));
        font.write(&mut canvas, "Ag|M", (-3, 20), 20, Style::Text, 0xffffff);
        let wide = ["Ag|M", "A", "g|M"].map(|text| font.width(text, 20, Style::Text));
        assert!((30..50).contains(&wide[0]) && (0..2).contains(&(wide[1] + wide[2] - wide[0])), "{wide:?}");
        assert!(canvas.pixels.contains(&0xffff_ffff) && canvas.pixels.iter().all(|p| p >> 24 == 0xff));
    }
}
