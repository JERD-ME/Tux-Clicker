//! A picture in memory, and what can be drawn on it. All lengths are real pixels, so lines and letters are sharp on every screen.

use std::cell::RefCell;
use std::collections::HashMap;

use resvg::tiny_skia::{FillRule, Mask, PathBuilder, Transform};
use ttf_parser::{Face, OutlineBuilder};

use super::theme::Strength;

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

    pub fn fill(&mut self, at: Rect, color: u32) {
        let at = at.and(rect(0, 0, self.w, self.h));
        for y in at.y..at.bottom() {
            self.pixels[(y * self.w + at.x) as usize..(y * self.w + at.right()) as usize].fill(color);
        }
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

    /// Lines along the inside of the edges.
    pub fn border(&mut self, at: Rect, thick: i32, color: u32) {
        self.fill(rect(at.x, at.y, at.w, thick), color);
        self.fill(rect(at.x, at.bottom() - thick, at.w, thick), color);
        self.fill(rect(at.x, at.y + thick, thick, at.h - 2 * thick), color);
        self.fill(rect(at.right() - thick, at.y + thick, thick, at.h - 2 * thick), color);
    }

    /// A box with round corners, for the look of the desktop.
    pub fn rounded(&mut self, at: Rect, round: i32, color: u32) {
        let round = round.min(at.w / 2).min(at.h / 2).max(0);
        self.fill(rect(at.x, at.y + round, at.w, at.h - 2 * round), color);
        self.fill(rect(at.x + round, at.y, at.w - 2 * round, round), color);
        self.fill(rect(at.x + round, at.bottom() - round, at.w - 2 * round, round), color);
        let far = round as f32 - 0.5;
        let solid = |x: i32, y: i32| ((round as f32 - (far - x as f32).hypot(far - y as f32) + 0.5).clamp(0.0, 1.0) * 255.0) as u32;
        for y in 0..round {
            for x in 0..round {
                for (x, y, solid) in [(x, y, solid(x, y)), (at.w - 1 - x, y, solid(x, y)), (x, at.h - 1 - y, solid(x, y)), (at.w - 1 - x, at.h - 1 - y, solid(x, y))] {
                    self.dot(at.x + x, at.y + y, color, solid);
                }
            }
        }
    }

    fn dot(&mut self, x: i32, y: i32, color: u32, solid: u32) {
        if self.clip.has(x, y) {
            let below = &mut self.pixels[(y * self.w + x) as usize];
            *below = over(*below, thinned(color, solid));
        }
    }

    /// The sign in a box that is ticked.
    pub fn tick(&mut self, at: Rect, color: u32) {
        let side = at.w as f32;
        let [a, b, c] = [(0.22, 0.52), (0.42, 0.72), (0.78, 0.30)].map(|(x, y)| (x * side, y * side));
        let far = |(px, py): (f32, f32), (ax, ay): (f32, f32), (bx, by): (f32, f32)| {
            let along = (((px - ax) * (bx - ax) + (py - ay) * (by - ay)) / ((bx - ax).powi(2) + (by - ay).powi(2))).clamp(0.0, 1.0);
            (px - ax - along * (bx - ax)).hypot(py - ay - along * (by - ay))
        };
        for y in 0..at.h {
            for x in 0..at.w {
                let here = (x as f32 + 0.5, y as f32 + 0.5);
                let solid = (side * 0.065 + 0.5 - far(here, a, b).min(far(here, b, c))).clamp(0.0, 1.0);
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
    /// Heavier, where the font has that. In the retro font it's the same, only brighter.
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

/// The font of the look. That of the old screen has letters that are all as wide, and whole pixels for each of them.
pub struct Letters {
    /// The usual one, and the heavier one.
    cuts: [Cut; 2],
    grid: bool,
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

static FONT: &[u8] = include_bytes!("../../assets/fonts/VT323-Regular.ttf");

impl Letters {
    pub fn retro() -> Letters {
        let cut = || Cut::new(FONT, 0, 400.0).expect("the font in the program is whole");
        Letters { cuts: [cut(), cut()], grid: true, drawn: RefCell::default() }
    }

    /// The font of the desktop: the bytes of the files, and which font in each. None: they can't be used.
    pub fn plain(files: [(&'static [u8], u32); 2]) -> Option<Letters> {
        let [(usual, n), (heavy, m)] = files;
        Some(Letters { cuts: [Cut::new(usual, n, 400.0)?, Cut::new(heavy, m, 600.0)?], grid: false, drawn: RefCell::default() })
    }

    /// Whether it's the font of the old screen.
    pub fn is_retro(&self) -> bool {
        self.grid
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

    /// How wide every letter of the retro font is.
    fn step(size: i32) -> i32 {
        (size * 2 + 2) / 5
    }

    /// size: the height of a line, here and below.
    pub fn letter(&self, letter: char, size: i32, style: Style) -> f32 {
        if self.grid { Self::step(size) as f32 } else { self.cuts[(style != Style::Text) as usize].width(letter) * size as f32 }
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
        let left = if self.grid { 0 } else { size / 6 + 1 };
        let (w, h) = (if self.grid { Self::step(size) } else { own.ceil() as i32 + 1 + 2 * left }, size);
        let empty = Glyph { left: -left, w, h, solid: vec![0; (w * h) as usize] };
        let mut outline = Outline { path: PathBuilder::new(), scale, left: left as f32 + part as f32 / 4.0, base: (face.ascender() as f32 * scale).round() };
        let Some(glyph) = face.glyph_index(letter).or_else(|| face.glyph_index('?')) else { return empty };
        if face.outline_glyph(glyph, &mut outline).is_none() {
            return empty;
        }
        // Stretched a little, so that every letter of the retro font fills the whole pixels it has
        let wide = if self.grid && own > 0.0 { w as f32 / own } else { 1.0 };
        let (Some(path), Some(mut mask)) = (outline.path.finish(), Mask::new(w as u32, h as u32)) else { return empty };
        mask.fill_path(&path, FillRule::Winding, true, Transform::from_scale(wide, 1.0));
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
            let (whole, part) = if self.grid { (start as i32, 0) } else { (quarters.div_euclid(4), quarters.rem_euclid(4)) };
            let glyph = drawn.entry((letter, size, cut, part)).or_insert_with(|| self.draw(letter, size, cut, part));
            canvas.shape(glyph, whole + glyph.left, y, color);
        }
    }
}

/// Scan lines, a glow in the middle and dark corners over the whole window. It is drawn once, in real pixels, so the lines stay even at every scale.
/// The screen is almost black, so dark lines alone would only show on text: the rows between them get a little light as well.
#[derive(Default)]
pub struct Glass {
    made_for: Option<(i32, i32, i32, u32, Strength)>,
    pixels: Vec<u32>,
}

impl Glass {
    /// thick: the height of a scan line. light: the color of the text.
    pub fn lay_over(&mut self, canvas: &mut Canvas, strength: Strength, thick: i32, light: u32) {
        let key = Some((canvas.w, canvas.h, thick, light, strength));
        if self.made_for != key {
            self.made_for = key;
            self.pixels = Self::draw(canvas.w, canvas.h, strength, thick, light);
        }
        let at = canvas.clip;
        for y in at.y..at.bottom() {
            let from = (y * canvas.w + at.x) as usize;
            let source = &self.pixels[from..from + at.w as usize];
            for (below, c) in canvas.pixels[from..from + at.w as usize].iter_mut().zip(source) {
                *below = over(*below, *c);
            }
        }
    }

    fn draw(w: i32, h: i32, (glow, dark, corner): Strength, thick: i32, light: u32) -> Vec<u32> {
        let mut pixels = Vec::with_capacity((w * h) as usize);
        let (cx, cy) = ((w - 1) as f32 / 2.0, (h - 1) as f32 / 2.0);
        let reach = ((w * w + h * h) as f32).sqrt() / 2.0;
        let color = [light >> 16 & 0xff, light >> 8 & 0xff, light & 0xff].map(|c| c as f32);
        for y in 0..h {
            let lit = (y / thick) % 2 == 0;
            let dy = (y as f32 - cy) / reach;
            for x in 0..w {
                let dx = (x as f32 - cx) / reach;
                let far = (dx * dx + dy * dy).sqrt();
                // one after the other: how much light, and how much of what is below is left
                let (mut shine, mut left) = if lit { (glow / 255.0, 1.0 - glow / 255.0) } else { (0.0, 1.0 - dark / 255.0) };
                let bulge = glow / 255.0 * (1.0 - far / 0.75).max(0.0);
                shine = shine * (1.0 - bulge) + bulge;
                left *= 1.0 - bulge;
                let shade = corner / 255.0 * ((far - 0.72) / 0.28).clamp(0.0, 1.0);
                shine *= 1.0 - shade;
                left *= 1.0 - shade;
                let solid = ((1.0 - left) * 255.0).round() as u32;
                let part = |n: usize| ((color[n] * shine).round() as u32).min(solid);
                pixels.push(solid << 24 | part(0) << 16 | part(1) << 8 | part(2));
            }
        }
        pixels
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
    fn what_is_beside_the_part_to_draw_is_left_out() {
        let (font, mut canvas) = (Letters::retro(), Canvas::new(300, 40));
        for clip in [rect(100, 0, 1, 40), rect(100, 39, 200, 1), rect(0, 0, 3, 3), rect(299, 0, 1, 40)] {
            canvas.clip = clip;
            for x in -60..360 {
                font.write(&mut canvas, "Wide", (x, 10), 20, Style::Text, 0xffffff);
                canvas.picture(&Picture::new(9, 9), x, 35);
                canvas.rounded(rect(x, 5, 30, 30), 6, 0xffffff);
                canvas.tick(rect(x, 5, 30, 30), 0xffffff);
            }
        }
        if let Some(font) = desktop_font() {
            canvas.clip = rect(100, 0, 1, 40);
            for (n, style) in (-60..360).flat_map(|x| [(x, Style::Text), (x, Style::Title), (x, Style::Big)]) {
                font.write(&mut canvas, "Wide fjÅ", (n, 3), 20, style, 0xffffff);
            }
        }
    }

    /// The retro font, used as if it were one of the desktop, whose letters have widths of their own.
    fn desktop_font() -> Option<Letters> {
        Letters::plain([(FONT, 0), (FONT, 0)])
    }

    #[test]
    fn letters_are_drawn_inside_of_the_canvas_only() {
        let (font, mut canvas) = (Letters::retro(), Canvas::new(40, 30));
        font.write(&mut canvas, "Ag|█", (-3, 20), 20, Style::Text, 0xffffff);
        assert_eq!(font.width("Ag|█", 20, Style::Text), 32);
        assert!(canvas.pixels.contains(&0xffff_ffff) && canvas.pixels.iter().all(|p| p >> 24 == 0xff));
    }
}
