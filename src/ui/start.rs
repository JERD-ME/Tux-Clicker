//! The startup screen: for about two seconds the window starts like an old computer, as in Tux Crew. What it shows is true: this PC's own memory,
//! system and kernel. It lies over the finished window, which is at work already, so it costs no time. Any key or click ends it. The picture was
//! drawn for this app.

use std::time::{Duration, Instant};

use super::app::App;
use super::canvas::{Rect, Style, rect};
use super::scene::{Builder, Look};
use super::theme::{Ink, PALETTES};
use crate::system;
use crate::words::{decimal, tr};

pub const STEP: Duration = Duration::from_millis(25); // one picture
const LINE: i32 = 130; // milliseconds: one line of text, the clicks, and the end
const CLICKS: i32 = 900;
const REST: i32 = 250;
const WIDTH: usize = 46; // letters in a line
const BOXES: i32 = 9;

// a mouse pointer that clicks in an old screen, 32 x 22 points
const PICTURE: [&str; 22] = [
    "..############################..",
    ".#............................#.",
    "#...########################...#",
    "#..#........................#..#",
    "#.#...........#..............#.#",
    "#.#......#....#....#.........#.#",
    "#.#.......#.......#..........#.#",
    "#.#..........................#.#",
    "#.#...........#..............#.#",
    "#.#.....###...##.............#.#",
    "#.#...........###............#.#",
    "#.#...........####...........#.#",
    "#.#.......#...#####..........#.#",
    "#.#......#....######.........#.#",
    "#.#...........####...........#.#",
    "#.#...........#..##..........#.#",
    "#..#.............##.........#..#",
    "#...########################...#",
    ".#............................#.",
    "..############################..",
    ".........##............##.......",
    ".......##################.......",
];

// the same pointer, smaller
const HAND: [&str; 8] = ["#", "##", "###", "####", "#####", "###", "#.##", "...#"];

pub struct Start {
    /// When the first picture of it was there to see.
    pub began: Option<Instant>,
    lines: Vec<String>,
}

/// 31.3 GB
fn human(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1024.0 {
            return if matches!(unit, "B" | "KB") { format!("{n:.0} {unit}") } else { decimal(format!("{n:.1} {unit}")) };
        }
        n /= 1024.0;
    }
    decimal(format!("{n:.1} TB"))
}

/// MEMORY ........... 31.3 GB
fn row(name: &str, value: &str) -> String {
    let value = value.to_uppercase();
    let room = WIDTH.saturating_sub(name.chars().count() + value.chars().count() + 2).max(3);
    format!("{} {} {value}", name.to_uppercase(), ".".repeat(room)).chars().take(WIDTH + 14).collect()
}

fn facts(hotkey: &str, color: &str) -> Vec<(&'static str, String)> {
    // SAFETY: it only reads numbers of the system.
    let ask = |what| u64::try_from(unsafe { libc::sysconf(what) }).unwrap_or(0);
    let session = if system::wayland() { "Wayland" } else { "X11" };
    let desktop = system::desktop();
    vec![
        (tr!("Memory"), human(ask(libc::_SC_PAGESIZE) * ask(libc::_SC_PHYS_PAGES))),
        (tr!("Processors"), ask(libc::_SC_NPROCESSORS_ONLN).max(1).to_string()),
        (tr!("System"), system::name()),
        (tr!("Kernel"), rustix::system::uname().release().to_string_lossy().into_owned()),
        (tr!("Desktop"), if desktop.is_empty() { session.into() } else { tr!("{desktop} on {session}", desktop = desktop, session = session) }),
        (tr!("Screen"), color.into()),
        (tr!("Hotkey"), hotkey.into()),
    ]
}

impl Start {
    /// has: whether the font has this letter.
    pub fn new(hotkey: &str, palette: usize, has: impl Fn(char) -> bool) -> Start {
        let readable = |text: String| text.chars().map(|c| if has(c) { c } else { '?' }).collect();
        Start { began: None, lines: facts(hotkey, tr(PALETTES[palette].name)).iter().map(|(name, value)| readable(row(name, value))).collect() }
    }

    fn time(&self) -> i32 {
        self.began.map_or(0, |then| then.elapsed().as_millis().min(60_000) as i32)
    }

    fn whole(&self) -> i32 {
        LINE * (self.lines.len() as i32 + 1) + CLICKS + REST
    }

    pub fn is_over(&self) -> bool {
        self.time() >= self.whole()
    }
}

/// Rows of points. Each "#" is one, as large as this.
fn points(b: &mut Builder, art: &[&str], (x, y): (i32, i32), dot: i32, ink: Ink) {
    for (n, line) in art.iter().enumerate() {
        let bytes = line.as_bytes();
        let mut from = 0;
        while let Some(start) = bytes[from..].iter().position(|c| *c == b'#').map(|n| n + from) {
            let end = bytes[start..].iter().position(|c| *c != b'#').map_or(bytes.len(), |n| n + start);
            b.draw(rect(x + start as i32 * dot, y + n as i32 * dot, (end - start) as i32 * dot, dot), Look::Fill(ink));
            from = end;
        }
    }
}

impl App {
    /// at: the window without its frame.
    pub fn start_screen(&self, b: &mut Builder, at: Rect, start: &Start) {
        let t = &self.theme;
        let time = start.time();
        let high = t.font(false);
        let wide = t.width(&"M".repeat(WIDTH), Style::Text);
        let dot = t.u((t.size / 4).max(2));
        let shown = start.lines.len().min((time / LINE) as usize);
        let total = PICTURE.len() as i32 * dot + high * (start.lines.len() as i32 + 8);
        let middle = |wide: i32| at.x + (at.w - wide) / 2;
        let x = (at.x + 8).max(middle(wide));
        let mut y = (at.y + 8).max(at.y + (at.h - total) / 2);
        if at.h > total {
            // a small window with big letters has no room for it
            points(b, &PICTURE, (middle(PICTURE[0].len() as i32 * dot), y), dot, Ink::Fg);
            y += PICTURE.len() as i32 * dot + high;
        }
        let name = "TUX CLICKER";
        b.text(name, middle(t.width(name, Style::Big)), y, Ink::Fg, Style::Big);
        y += 3 * high;
        for line in &start.lines[..shown] {
            b.text(line, x, y, Ink::Fg, Style::Text);
            y += high;
        }
        if shown == start.lines.len() {
            let far = (time - LINE * (shown as i32 + 1)) as f64 / CLICKS as f64;
            self.click_along(b, rect(x, y + high * 3 / 4, wide, high), far.clamp(0.0, 1.0));
        } else if time / 100 % 2 == 1 {
            b.draw(rect(x, y + 2, high * 2 / 5, high - 4), Look::Fill(Ink::Fg));
        }
        let hint = tr!("Any key skips this");
        b.text(hint, middle(t.width(hint, Style::Text)), at.bottom() - 2 * high, Ink::Dim, Style::Text);
        b.say(at, tr!("Tux Clicker is starting. Any key skips this."));
    }

    /// A row of boxes, and a pointer that goes along and clicks each of them. far: from 0 to 1.
    fn click_along(&self, b: &mut Builder, at: Rect, far: f64) {
        if far >= 1.0 {
            let ready = tr!("READY TO CLICK");
            b.text(ready, at.x + (at.w - self.theme.width(ready, Style::Text)) / 2, at.y, Ink::Fg, Style::Text);
            return;
        }
        let size = (at.h / 7).max(2);
        let (side, step) = (6 * size, at.w / BOXES);
        let first = at.x + (step - side) / 2;
        let place = far * BOXES as f64;
        for n in 0..BOXES {
            let own = rect(first + n * step, at.y, side, side);
            b.draw(own, Look::Border(Ink::Fg, size));
            // hit when the pointer is over its middle
            if place >= n as f64 + 0.5 {
                b.draw(own.inset(size * 2), Look::Fill(Ink::Fg));
            }
        }
        // it goes to a box, and stays there for a moment to click
        let (n, part) = (place.floor(), place.fract());
        let along = n + (part / 0.4).min(1.0) - 1.0;
        let x = first + (along * step as f64) as i32 + side / 2;
        let down = if (0.5..0.75).contains(&part) { 0 } else { size };
        points(b, &HAND, (x.max(at.x), at.y + side / 2 + down), size, Ink::Hi);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_is_whole_and_the_lines_are_even() {
        assert!(PICTURE.iter().all(|line| line.len() == 32));
        assert_eq!(row("Memory", "31.3 GB").len(), WIDTH);
        assert_eq!(row("Hotkey", "F6"), format!("HOTKEY {} F6", ".".repeat(36)));
        assert!(row("System", &"x".repeat(90)).len() <= WIDTH + 14);
        assert_eq!([500, 2048, 5 << 20, 33_600_000_000].map(human), ["500 B", "2 KB", "5.0 MB", "31.3 GB"]);
    }

    #[test]
    fn it_takes_about_two_seconds() {
        let start = Start::new("F6", 4, |c| c.is_ascii());
        assert!((1900..2500).contains(&start.whole()) && !start.is_over());
        assert!(start.lines.iter().any(|l| l.starts_with("KERNEL ...")), "{:?}", start.lines);
    }
}
