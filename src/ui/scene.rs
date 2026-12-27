//! What stands in the window: parts that hold each other, how they are arranged, and how they are drawn.
//!
//! The window is described anew after every change. From that comes a flat list of what is where, and only what differs from the list before is drawn.

use std::collections::HashMap;
use std::rc::Rc;

use super::Id;
use super::canvas::{Canvas, Rect, Style, rect};
use super::logo::Logo;
use super::theme::{Ink, Theme};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Push,
    Tool,
    Go,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Ok,
    Warn,
    Info,
}

pub enum Kind {
    Text { text: String, ink: Ink, style: Style, wrap: bool },
    Button { text: String, shape: Shape },
    /// A box to tick. round: only one of its group can be chosen.
    Check { text: String, on: bool, round: bool },
    Field { digits: i32 },
    /// A boxed word.
    Tag { text: String, mark: Mark },
    /// Text with a thick line around, for what matters now.
    Notice(String),
    /// A command to copy.
    Command(String),
    Row(i32, Vec<Node>),
    Column(i32, Vec<Node>),
    /// So many next to each other, and the rest below.
    Grid(usize, Vec<Node>),
    /// Below the text of a round button, not below the button itself.
    Indented(Box<Node>),
    Gap(i32),
    /// more: how much higher it is than it has to be.
    Pad { count: String, words: String, down: bool, more: i32 },
    Logo { room: i32, pose: usize },
    Block(bool),
    Meter(f32),
}

pub struct Node {
    kind: Kind,
    id: Option<Id>,
    enabled: bool,
    /// For screen readers, where the text doesn't say it.
    name: String,
}

fn node(kind: Kind) -> Node {
    Node { kind, id: None, enabled: true, name: String::new() }
}

pub fn text(text: impl Into<String>) -> Node {
    node(Kind::Text { text: text.into(), ink: Ink::Fg, style: Style::Text, wrap: true })
}

/// Text that stays in one line.
pub fn word(text: impl Into<String>) -> Node {
    node(Kind::Text { text: text.into(), ink: Ink::Fg, style: Style::Text, wrap: false })
}

pub fn title(title: &str) -> Node {
    node(Kind::Text { text: title.into(), ink: Ink::Hi, style: Style::Title, wrap: true })
}

pub fn hint(words: impl Into<String>) -> Node {
    text(words).ink(Ink::Dim)
}

pub fn banner(text: &str) -> Node {
    node(Kind::Text { text: text.into(), ink: Ink::Hi, style: Style::Big, wrap: false })
}

pub fn button(id: Id, text: &str, shape: Shape) -> Node {
    node(Kind::Button { text: text.into(), shape }).id(id)
}

pub fn check(id: Id, text: &str, on: bool) -> Node {
    node(Kind::Check { text: text.into(), on, round: false }).id(id)
}

pub fn radio(id: Id, text: &str, on: bool) -> Node {
    node(Kind::Check { text: text.into(), on, round: true }).id(id)
}

pub fn field(id: Id, digits: i32) -> Node {
    node(Kind::Field { digits }).id(id)
}

pub fn tag(text: impl Into<String>, mark: Mark) -> Node {
    node(Kind::Tag { text: text.into(), mark })
}

pub fn row(gap: i32, inside: Vec<Node>) -> Node {
    node(Kind::Row(gap, inside))
}

pub fn column(gap: i32, inside: Vec<Node>) -> Node {
    node(Kind::Column(gap, inside))
}

pub fn part(kind: Kind) -> Node {
    node(kind)
}

pub fn indented(inside: Node) -> Node {
    node(Kind::Indented(Box::new(inside)))
}

pub fn gap(n: i32) -> Node {
    node(Kind::Gap(n))
}

impl Node {
    pub fn id(mut self, id: Id) -> Node {
        self.id = Some(id);
        self
    }

    pub fn on(mut self, enabled: bool) -> Node {
        self.enabled = enabled;
        self
    }

    pub fn named(mut self, name: impl Into<String>) -> Node {
        self.name = name.into();
        self
    }

    pub fn ink(mut self, new: Ink) -> Node {
        if let Kind::Text { ink, .. } = &mut self.kind {
            *ink = new;
        }
        self
    }

    fn wraps(&self) -> bool {
        matches!(self.kind, Kind::Text { wrap: true, .. } | Kind::Notice(_) | Kind::Command(_) | Kind::Column(..) | Kind::Indented(_))
    }
}

/// A number that the user can type.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub text: String,
    /// Where typing goes on.
    pub caret: usize,
    /// The other end of what is selected, or the same place.
    pub anchor: usize,
    pub least: u32,
    pub most: u32,
}

impl Field {
    pub fn new(value: i64, least: u32, most: u32) -> Field {
        let text = value.clamp(least as i64, most as i64).to_string();
        Field { caret: text.len(), anchor: text.len(), text, least, most }
    }

    pub fn value(&self) -> u32 {
        self.text.parse().unwrap_or(0).clamp(self.least, self.most)
    }

    pub fn set(&mut self, value: u32) {
        *self = Field::new(value as i64, self.least, self.most);
    }

    pub fn selected(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    /// Puts something in the place of what is selected. A number that is too large isn't taken.
    pub fn insert(&mut self, new: &str) {
        let (from, to) = self.selected();
        let mut text = self.text.clone();
        text.replace_range(from..to, new);
        if new.bytes().all(|b| b.is_ascii_digit()) && text.len() <= self.most.to_string().len() && text.parse().unwrap_or(0) <= self.most {
            self.text = text;
            self.caret = from + new.len();
            self.anchor = self.caret;
        }
    }

    pub fn erase(&mut self, forward: bool) {
        if self.caret == self.anchor {
            self.anchor = if forward { (self.caret + 1).min(self.text.len()) } else { self.caret.saturating_sub(1) };
        }
        self.insert("");
    }

    pub fn move_to(&mut self, place: usize, select: bool) {
        self.caret = place.min(self.text.len());
        if !select {
            self.anchor = self.caret;
        }
    }
}

/// Something that is drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    Fill(Ink),
    Border(Ink, i32),
    Text { text: Rc<str>, ink: Ink, style: Style, underlined: bool },
    /// An inverted part, such as a chosen line of the menu, is a Fill with Text on it. This is a button.
    Button { fill: Ink, line: Ink, thick: i32 },
    Cross(Ink),
    Block(Ink),
    /// A box to tick in the look of the desktop. A round one is for one of a group.
    Tick { on: bool, round: bool, edge: Ink, fill: Ink },
    /// One of the small signs in the title bar.
    Sign(&'static [&'static str], Ink),
    /// The lines in the title bar, which say that the window has the keyboard.
    Stripes,
    Logo(usize),
    /// How much of it is full.
    Meter(i32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub at: Rect,
    pub clip: Rect,
    pub look: Look,
}

/// Something that can be used.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub id: Id,
    pub at: Rect,
    pub clip: Rect,
    pub enabled: bool,
    pub name: String,
    pub role: Role,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    Button,
    Check(bool),
    Radio(bool),
    Field,
    Tab(bool),
    Pad,
    /// Only for the mouse, such as a scroll bar.
    Mouse,
}

/// What the user is doing.
#[derive(Default)]
pub struct Hands {
    pub focus: Option<Id>,
    pub hover: Option<Id>,
    /// What the mouse button went down on.
    pub held: Option<Id>,
    /// Whether the window has the keyboard.
    pub active: bool,
}

#[derive(Default)]
pub struct Scene {
    pub items: Vec<Item>,
    pub spots: Vec<Spot>,
    /// What a screen reader reads out: the place, and the words.
    pub words: Vec<(Rect, String)>,
}

impl Scene {
    /// The part that has to be drawn again, compared with the scene before.
    pub fn changed(&self, before: &Scene) -> Rect {
        let (new, old) = (&self.items, &before.items);
        let first = new.iter().zip(old).take_while(|(a, b)| a == b).count();
        let last = new[first..].iter().rev().zip(old[first..].iter().rev()).take_while(|(a, b)| a == b).count();
        let all = |items: &[Item]| items.iter().fold(Rect::default(), |all, one| all.or(one.at.and(one.clip)));
        if new.len() == old.len() {
            let middle = first..new.len() - last;
            return new[middle.clone()].iter().zip(&old[middle]).filter(|(a, b)| a != b).fold(Rect::default(), |all, (a, b)| all.or(a.at.and(a.clip)).or(b.at.and(b.clip)));
        }
        all(&new[first..new.len() - last]).or(all(&old[first..old.len() - last]))
    }

    pub fn spot(&self, id: Id) -> Option<&Spot> {
        self.spots.iter().find(|s| s.id == id)
    }
}

/// Arranges parts, and writes them into a scene.
pub struct Builder<'a> {
    pub theme: &'a Theme,
    pub hands: &'a Hands,
    pub fields: &'a HashMap<Id, Field>,
    pub scene: Scene,
    pub clip: Rect,
}

const SPACE: i32 = 6; // between two parts
const COLUMN: i32 = 24; // between two columns
const MARK: i32 = 14; // a tick box
const MARK_GAP: i32 = 10;

fn highest(sizes: &[(i32, i32)]) -> i32 {
    sizes.iter().map(|s| s.1).max().unwrap_or(0)
}

/// Lines that are no longer than the room. wide: how wide a letter is.
pub fn wrapped(text: &str, room: f32, wide: impl Fn(char) -> f32) -> Vec<String> {
    let (room, space) = (room + 0.01, wide(' '));
    let mut lines = vec![];
    for part in text.split('\n') {
        let mut line = String::new();
        let mut long = 0.0;
        for word in part.split(' ') {
            let own: f32 = word.chars().map(&wide).sum();
            if !line.is_empty() && long + space + own <= room {
                line.push(' ');
                line += word;
                long += space + own;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            long = own;
            if own <= room {
                line += word;
                continue;
            }
            long = 0.0;
            for letter in word.chars() {
                // such as a long path
                if long + wide(letter) > room && !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    long = 0.0;
                }
                line.push(letter);
                long += wide(letter);
            }
        }
        lines.push(line);
    }
    lines
}

impl Builder<'_> {
    /// Something to use that isn't one of the parts below.
    pub fn add_spot(&mut self, id: Id, at: Rect, name: &str, role: Role) {
        self.scene.spots.push(Spot { id, at, clip: self.clip, enabled: true, name: name.into(), role });
    }

    fn letters(&self, text: &str, style: Style) -> i32 {
        self.theme.width(text, style)
    }

    fn lines(&self, text: &str, style: Style, width: i32) -> Vec<String> {
        let (letters, size) = (&self.theme.letters, self.theme.font(false));
        wrapped(text, width as f32, |c| letters.letter(c, size, style))
    }

    /// How wide the widest of these lines is.
    fn widest(&self, lines: &[String], style: Style) -> i32 {
        lines.iter().map(|l| self.letters(l, style)).max().unwrap_or(0)
    }

    /// The size of a part that has so much room. As wide as it needs, not as it could be.
    fn measure(&self, node: &Node, width: i32) -> (i32, i32) {
        let t = self.theme;
        let line = t.font(false);
        match &node.kind {
            Kind::Text { text, style, wrap: false, .. } => (self.letters(text, *style), t.font(*style == Style::Big)),
            Kind::Text { text, style, .. } => {
                let lines = self.lines(text, *style, width);
                (self.widest(&lines, *style), lines.len() as i32 * line)
            }
            Kind::Button { text, shape } => {
                let (x, y) = match shape {
                    Shape::Push => (13, 4),
                    Shape::Tool => (9, 2),
                    Shape::Go => (26, 8),
                };
                let big = *shape == Shape::Go;
                (self.letters(text, if big { Style::Big } else { Style::Text }) + 2 * t.u(x), t.font(big) + 2 * t.u(y))
            }
            Kind::Check { text, .. } => {
                let side = self.mark() + t.px(MARK_GAP);
                let lines = self.lines(text, Style::Text, width - side);
                (side + self.widest(&lines, Style::Text), (lines.len() as i32 * line).max(self.mark()))
            }
            Kind::Field { digits } => ((digits + 1) * self.letters("0", Style::Text) + t.u(16), line + 2 * t.u(4)),
            Kind::Tag { text, .. } => (self.letters(text, Style::Text) + 2 * t.u(5), line + 2 * t.line(1)),
            Kind::Notice(text) => {
                let lines = self.lines(text, Style::Text, width - 2 * t.u(10));
                (width, lines.len() as i32 * line + 2 * t.u(6))
            }
            Kind::Command(text) => (width, self.lines(text, Style::Text, width - 2 * t.u(8)).len() as i32 * line + 2 * t.u(5)),
            Kind::Row(gap, inside) => {
                let rows = self.rows(*gap, inside, width);
                let wide = |sizes: &[(i32, i32)]| sizes.iter().map(|s| s.0).sum::<i32>() + t.u(*gap) * (sizes.len() as i32 - 1);
                (rows.iter().map(|r| wide(&r.1)).max().unwrap_or(0), rows.iter().map(|r| highest(&r.1)).sum::<i32>() + (rows.len() as i32 - 1).max(0) * t.u(SPACE))
            }
            Kind::Column(gap, inside) => {
                let sizes: Vec<_> = inside.iter().map(|n| self.measure(n, width)).collect();
                (sizes.iter().map(|s| s.0).max().unwrap_or(0), sizes.iter().map(|s| s.1).sum::<i32>() + t.u(*gap) * (inside.len() as i32 - 1).max(0))
            }
            Kind::Grid(columns, inside) => {
                let high = highest(&inside.iter().map(|n| self.measure(n, width)).collect::<Vec<_>>());
                let rows = inside.len().div_ceil(self.columns(*columns, inside, width)) as i32;
                (width, rows * high + (rows - 1).max(0) * t.u(SPACE))
            }
            Kind::Indented(inside) => {
                let (w, h) = self.measure(inside, width - t.px(26));
                (w + t.px(26), h + t.px(4))
            }
            Kind::Gap(n) => (0, t.u(*n)),
            Kind::Pad { more, .. } => (width, t.px(240) + more),
            Kind::Logo { room, .. } => {
                let high = (room / 8).clamp(t.px(72), t.px(100));
                (Logo::width(high), high)
            }
            Kind::Block(_) => (line / 2, line - t.u(4)),
            Kind::Meter(_) => (t.px(120), t.u(18)),
        }
    }

    fn mark(&self) -> i32 {
        self.theme.px(MARK).max(self.theme.u(MARK)) + 2 * self.theme.line(1)
    }

    /// The parts of a row with their sizes: all next to each other, or in more rows, if there isn't enough room. A text that can wrap gets what the others leave.
    fn rows<'n>(&self, gap: i32, inside: &'n [Node], width: i32) -> Vec<(&'n [Node], Vec<(i32, i32)>)> {
        let (gap, least) = (self.theme.u(gap), 16 * self.letters("n", Style::Text));
        let needs = |n: &Node| if n.wraps() { self.measure(n, width).0.min(least) } else { self.measure(n, width).0 };
        let mut rows = vec![];
        let mut from = 0;
        while from < inside.len() {
            let (mut to, mut used) = (from + 1, needs(&inside[from]));
            while to < inside.len() && used + gap + needs(&inside[to]) <= width {
                used += gap + needs(&inside[to]);
                to += 1;
            }
            let row = &inside[from..to];
            let fixed: i32 = row.iter().filter(|n| !n.wraps()).map(|n| self.measure(n, width).0).sum();
            let left = width - fixed - gap * (row.len() as i32 - 1);
            rows.push((row, row.iter().map(|n| self.measure(n, if n.wraps() { left } else { width })).collect()));
            from = to;
        }
        rows
    }

    /// The widths of so many columns.
    fn column_widths(&self, columns: usize, inside: &[Node], width: i32) -> Vec<i32> {
        (0..columns).map(|c| inside.iter().skip(c).step_by(columns).map(|n| self.measure(n, width).0).max().unwrap_or(0)).collect()
    }

    /// As many columns as fit, up to these.
    fn columns(&self, most: usize, inside: &[Node], width: i32) -> usize {
        (1..=most).rev().find(|n| self.column_widths(*n, inside, width).iter().sum::<i32>() + self.theme.u(COLUMN) * (*n as i32 - 1) <= width).unwrap_or(1)
    }

    /// Puts a part somewhere. The room has at least the size that measure said. Says how high it is.
    pub fn place(&mut self, node: &Node, at: Rect) -> i32 {
        let t = self.theme;
        let (width, height) = self.measure(node, at.w);
        let own = rect(at.x, at.y, width, height);
        let (font, line) = (t.font(false), t.line(1));
        let hot = node.enabled && node.id.is_some() && (self.hands.hover == node.id && self.hands.held.is_none_or(|h| Some(h) == node.id) || self.hands.held == node.id && self.hands.hover == node.id);
        let focus = node.enabled && node.id.is_some() && self.hands.focus == node.id;
        match &node.kind {
            Kind::Text { text, ink, style, wrap } => {
                let lines = if *wrap { self.lines(text, *style, at.w) } else { vec![text.clone()] };
                for (n, one) in lines.iter().enumerate() {
                    let high = t.font(*style == Style::Big);
                    self.text(one, own.x, own.y + n as i32 * high, *ink, *style);
                }
                self.say(own, text);
            }
            Kind::Button { text, shape } => {
                let go = *shape == Shape::Go;
                let (fill, ink, edge, thick) = match (node.enabled, hot, focus || go) {
                    (false, ..) => (Ink::Bg, Ink::Off, Ink::Line, if go && t.retro { 2 } else { 1 }),
                    (_, false, true) if go && !t.retro => (Ink::Mark, Ink::On, if focus { Ink::Fg } else { Ink::Mark }, if focus { 2 } else { 1 }),
                    (_, true, strong) => (Ink::Hot, Ink::OnHot, if strong { Ink::Strong } else { Ink::Side }, if strong { 2 } else { 1 }),
                    (.., true) => (Ink::Push, Ink::Fg, Ink::Strong, 2),
                    _ => (Ink::Push, Ink::Fg, if *shape == Shape::Tool { Ink::Line } else { Ink::Side }, 1),
                };
                self.draw(own, Look::Button { fill, line: edge, thick: t.line(thick) });
                let style = if go { Style::Big } else { Style::Text };
                let (w, h) = (self.letters(text, style), t.font(go));
                self.text(text, own.x + (own.w - w) / 2, own.y + (own.h - h) / 2, ink, style);
                self.spot(node, own, text, Role::Button);
            }
            Kind::Check { text, on, round } => {
                let mark = self.mark();
                let ink = match (node.enabled, hot || focus) {
                    (false, _) => Ink::Dim,
                    (_, true) => Ink::Hi,
                    _ => Ink::Fg,
                };
                let edge = if node.enabled { Ink::Edge } else { Ink::Line };
                let sign = rect(own.x, own.y + (own.h - mark) / 2, mark, mark);
                if !t.retro {
                    let edge = if hot || focus { Ink::Strong } else { edge };
                    self.draw(sign, Look::Tick { on: *on, round: *round, edge, fill: if node.enabled { Ink::Strong } else { Ink::Line } });
                } else {
                    self.draw(sign, Look::Button { fill: Ink::Raised, line: edge, thick: line });
                }
                if *on && t.retro {
                    let ink = if node.enabled { Ink::Hi } else { Ink::Dim };
                    self.draw(sign.inset(line), if *round { Look::Block(ink) } else { Look::Cross(ink) });
                }
                let side = mark + t.px(MARK_GAP);
                let lines = self.lines(text, Style::Text, at.w - side);
                for (n, one) in lines.iter().enumerate() {
                    let words = rect(own.x + side, own.y + (own.h - lines.len() as i32 * font) / 2 + n as i32 * font, self.letters(one, Style::Text), font);
                    self.draw(words, Look::Text { text: one.as_str().into(), ink, style: Style::Text, underlined: focus || hot && t.retro });
                }
                self.spot(node, own, text, if *round { Role::Radio(*on) } else { Role::Check(*on) });
            }
            Kind::Field { .. } => {
                let (fill, ink, edge) = match (node.enabled, focus) {
                    (false, _) => (Ink::Bg, Ink::Off, Ink::Line),
                    (_, true) => (Ink::Raised, Ink::Fg, Ink::Strong),
                    _ => (Ink::Raised, Ink::Fg, Ink::Rim),
                };
                self.draw(own, Look::Button { fill, line: edge, thick: line });
                if let Some(field) = node.id.and_then(|id| self.fields.get(&id)) {
                    let start = own.right() - t.u(7) - self.letters(&field.text, Style::Text);
                    let y = own.y + (own.h - font) / 2;
                    let (from, to) = field.selected();
                    let place = |n: usize| start + self.letters(&field.text[..n], Style::Text);
                    let (left, right, caret) = (place(from), place(to), place(field.caret));
                    self.text(&field.text, start, y, ink, Style::Text);
                    if focus && from < to {
                        self.draw(rect(left, y, right - left, font), Look::Fill(Ink::Mark));
                        self.text(&field.text[from..to], left, y, Ink::On, Style::Text);
                    } else if focus {
                        self.draw(rect(caret, y, t.line(if t.retro { 2 } else { 1 }), font), Look::Fill(Ink::Hi));
                    }
                }
                self.spot(node, own, "", Role::Field);
            }
            Kind::Tag { text, mark } => {
                let (fill, ink, edge) = match mark {
                    Mark::Ok => (Ink::Bg, Ink::Good, Ink::Line),
                    Mark::Warn => (Ink::Warn, Ink::OnWarn, Ink::Warn),
                    Mark::Info => (Ink::Bg, Ink::Dim, Ink::Line),
                };
                self.draw(own, Look::Button { fill, line: edge, thick: line });
                self.text(text, own.x + t.u(5), own.y + line, if node.enabled { ink } else { Ink::Off }, Style::Text);
                self.say(own, text);
            }
            Kind::Notice(text) | Kind::Command(text) => {
                let notice = matches!(node.kind, Kind::Notice(_));
                let (x, y) = if notice { (10, 6) } else { (8, 5) };
                let look = if notice { Look::Border(Ink::Alarm, t.line(2)) } else { Look::Button { fill: Ink::Raised, line: Ink::Line, thick: line } };
                self.draw(own, look);
                for (n, one) in self.lines(text, Style::Text, own.w - 2 * t.u(x)).iter().enumerate() {
                    self.text(one, own.x + t.u(x), own.y + t.u(y) + n as i32 * font, Ink::Fg, Style::Text);
                }
                self.say(own, text);
            }
            Kind::Row(gap, inside) => {
                let mut y = at.y;
                for (parts, sizes) in self.rows(*gap, inside, at.w) {
                    let (mut x, high) = (at.x, highest(&sizes));
                    for (one, (width, own_high)) in parts.iter().zip(sizes) {
                        self.place(one, rect(x, y + (high - own_high) / 2, width, own_high));
                        x += width + t.u(*gap);
                    }
                    y += high + t.u(SPACE);
                }
            }
            Kind::Column(gap, inside) => {
                let mut y = at.y;
                for one in inside {
                    y += self.place(one, rect(at.x, y, at.w, at.bottom() - y)) + t.u(*gap);
                }
            }
            Kind::Grid(columns, inside) => {
                let columns = self.columns(*columns, inside, at.w);
                let high = highest(&inside.iter().map(|n| self.measure(n, at.w)).collect::<Vec<_>>());
                let widths = self.column_widths(columns, inside, at.w);
                for (n, line) in inside.chunks(columns).enumerate() {
                    // line after line, as the arrow keys go through them
                    let mut x = at.x;
                    for (one, wide) in line.iter().zip(&widths) {
                        self.place(one, rect(x, at.y + n as i32 * (high + t.u(SPACE)), *wide, high));
                        x += wide + t.u(COLUMN);
                    }
                }
            }
            Kind::Indented(inside) => {
                self.place(inside, rect(at.x + t.px(26), at.y, at.w - t.px(26), height));
            }
            Kind::Gap(_) => {}
            Kind::Pad { count, words, down, .. } => {
                let (fill, ink, dim) = if *down { (Ink::Mark, Ink::On, Ink::On) } else { (Ink::Raised, Ink::Hi, Ink::Dim) };
                self.draw(own, Look::Button { fill, line: if focus { Ink::Strong } else { Ink::Side }, thick: t.line(if focus { 2 } else { 1 }) });
                let (big, lines) = (t.font(true), self.lines(words, Style::Text, own.w - 2 * t.u(12)));
                let mut y = own.y + (own.h - big - t.u(SPACE) - lines.len() as i32 * font) / 2;
                self.text(count, own.x + (own.w - self.letters(count, Style::Big)) / 2, y, ink, Style::Big);
                y += big + t.u(SPACE);
                for one in lines {
                    self.text(&one, own.x + (own.w - self.letters(&one, Style::Text)) / 2, y, dim, Style::Text);
                    y += font;
                }
                self.say(own, &format!("{count}. {words}"));
                self.spot(node, own, tr!("Test pad"), Role::Pad);
            }
            Kind::Logo { pose, .. } => self.draw(own, Look::Logo(*pose)),
            Kind::Block(on) => {
                if *on {
                    self.draw(own, Look::Fill(Ink::Fg));
                }
            }
            Kind::Meter(part) => {
                self.draw(own, Look::Button { fill: Ink::Raised, line: Ink::Side, thick: line });
                self.draw(own.inset(line), Look::Meter((part * 1000.0) as i32));
            }
        }
        height
    }

    pub fn draw(&mut self, at: Rect, look: Look) {
        if !at.and(self.clip).empty() {
            self.scene.items.push(Item { at, clip: self.clip, look });
        }
    }

    pub fn text(&mut self, text: &str, x: i32, y: i32, ink: Ink, style: Style) {
        // some letters reach a little over their place
        let more = if self.theme.retro { 0 } else { self.theme.u(3) };
        let at = rect(x, y, self.letters(text, style) + more, self.theme.font(style == Style::Big));
        self.draw(at, Look::Text { text: text.into(), ink, style, underlined: false });
    }

    pub fn say(&mut self, at: Rect, text: &str) {
        if !text.is_empty() {
            self.scene.words.push((at, text.into()));
        }
    }

    fn spot(&mut self, node: &Node, at: Rect, text: &str, role: Role) {
        if let Some(id) = node.id {
            let name = if node.name.is_empty() { text.into() } else { node.name.clone() };
            self.scene.spots.push(Spot { id, at, clip: self.clip, enabled: node.enabled, name, role });
        }
    }

    pub fn width(&self, text: &str) -> i32 {
        self.letters(text, Style::Text)
    }

    /// How high a part is that has so much room.
    pub fn height(&self, node: &Node, width: i32) -> i32 {
        self.measure(node, width).1
    }

    pub fn wide(&self, node: &Node, room: i32) -> i32 {
        self.measure(node, room).0
    }
}

/// Draws one item. The canvas is clipped to the part that is drawn anew.
pub fn draw(canvas: &mut Canvas, logo: &mut Logo, theme: &Theme, item: &Item) {
    let (at, part) = (item.at, canvas.clip);
    canvas.clip = part.and(item.clip);
    if !at.and(canvas.clip).empty() {
        match &item.look {
            Look::Fill(ink) => canvas.fill(at, theme.ink(*ink)),
            Look::Border(ink, thick) => canvas.border(at, *thick, theme.ink(*ink)),
            Look::Button { fill, line, thick } if !theme.retro => {
                canvas.rounded(at, theme.round(), theme.ink(*line));
                canvas.rounded(at.inset(*thick), theme.round() - thick, theme.ink(*fill));
            }
            Look::Button { fill, line, thick } => {
                canvas.fill(at, theme.ink(*fill));
                canvas.border(at, *thick, theme.ink(*line));
            }
            Look::Text { text, ink, style, underlined } => {
                theme.letters.write(canvas, text, (at.x, at.y), theme.font(*style == Style::Big), *style, theme.ink(*ink));
                if *underlined {
                    canvas.fill(rect(at.x, at.bottom() - theme.line(2), at.w, theme.line(1)), theme.ink(*ink));
                }
            }
            Look::Cross(ink) => {
                // blocks from one corner to the other, twice
                let step = (at.w / 14).max(1);
                let (from, steps) = (at.w * 2 / 14, (at.w - 2 * (at.w * 2 / 14)) / step);
                for n in 0..steps {
                    let thick = (3 * step).min(at.w - 2 * from - n * step + step);
                    for x in [from + n * step, at.w - from - n * step - thick] {
                        canvas.fill(rect(at.x + x.max(from), at.y + from + n * step, thick, step), theme.ink(*ink));
                    }
                }
            }
            Look::Tick { on, round, edge, fill } => {
                let corner = |r: Rect| if *round { r.w / 2 } else { theme.u(3) };
                canvas.rounded(at, corner(at), theme.ink(if *on { *fill } else { *edge }));
                let inner = at.inset(theme.line(1));
                if !on {
                    canvas.rounded(inner, corner(inner) - if *round { 0 } else { theme.line(1) }, theme.ink(Ink::Raised));
                } else if *round {
                    let dot = at.inset(at.w * 5 / 16);
                    canvas.rounded(dot, dot.w / 2, theme.ink(Ink::Raised));
                } else {
                    canvas.tick(at, theme.ink(Ink::Raised));
                }
            }
            Look::Block(ink) => canvas.fill(at.inset((at.w * 3 + 7) / 14), theme.ink(*ink)),
            Look::Sign(lines, ink) => {
                let step = theme.line(2);
                let (left, top) = (at.x + (at.w - 7 * step) / 2, at.y + (at.h - 7 * step) / 2);
                for (y, line) in lines.iter().enumerate() {
                    for (x, _) in line.bytes().enumerate().filter(|(_, c)| *c == b'#') {
                        canvas.fill(rect(left + x as i32 * step, top + y as i32 * step, step, step), theme.ink(*ink));
                    }
                }
            }
            Look::Stripes => {
                let (thick, step) = (theme.line(2), theme.line(2) * 2);
                for y in (at.y..=at.bottom() - thick).step_by(step as usize) {
                    canvas.fill(rect(at.x, y, at.w, thick), theme.ink(Ink::Line));
                }
            }
            Look::Logo(pose) => {
                let picture = logo.picture(theme, at.w, at.h, *pose);
                canvas.picture(picture, at.x, at.y);
            }
            Look::Meter(part) => {
                let (wide, gap) = (theme.u(6).max(2), theme.line(2));
                let full = at.w as i64 * *part as i64 / 1000;
                let mut x = gap / 2;
                while ((x + wide) as i64) <= full {
                    canvas.fill(rect(at.x + x, at.y + gap, wide, at.h - 2 * gap), theme.ink(Ink::Mark));
                    x += wide + gap;
                }
            }
        }
    }
    canvas.clip = part;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_wrapped_at_words() {
        let wrapped = |text: &str, room: usize| wrapped(text, room as f32, |_| 1.0);
        assert_eq!(wrapped("one two three", 7), ["one two", "three"]);
        assert_eq!(wrapped("a\n\nb", 7), ["a", "", "b"]);
        assert_eq!(wrapped("x /a/very/long/path y", 6), ["x", "/a/ver", "y/long", "/path", "y"]);
        assert_eq!(wrapped("", 5), [""]);
        assert_eq!(super::wrapped("il wl", 3.0, |c| if c == 'w' { 2.5 } else { 0.5 }), ["il", "wl"]);
    }

    #[test]
    fn a_field_takes_only_numbers_in_its_range() {
        let mut f = Field::new(100, 0, 999);
        f.select_all();
        f.insert("5");
        f.insert("0");
        f.insert("x");
        assert_eq!((f.text.as_str(), f.value()), ("50", 50));
        f.insert("00");
        assert_eq!(f.text, "50");
        f.erase(false);
        f.erase(false);
        f.erase(false);
        assert_eq!((f.text.as_str(), f.value()), ("", 0));
        assert_eq!(Field { least: 1, ..f }.value(), 1);
    }

    #[test]
    fn only_what_changed_is_drawn_again() {
        let item = |x: i32, ink| Item { at: rect(x, 0, 10, 10), clip: rect(0, 0, 100, 100), look: Look::Fill(ink) };
        let before = Scene { items: vec![item(0, Ink::Fg), item(20, Ink::Fg), item(40, Ink::Fg)], ..Scene::default() };
        let same = Scene { items: before.items.clone(), ..Scene::default() };
        assert!(same.changed(&before).empty());
        let other = Scene { items: vec![item(0, Ink::Fg), item(20, Ink::Hi), item(40, Ink::Fg)], ..Scene::default() };
        assert_eq!(other.changed(&before), rect(20, 0, 10, 10));
        let fewer = Scene { items: vec![item(0, Ink::Fg), item(40, Ink::Fg)], ..Scene::default() };
        assert_eq!(fewer.changed(&before), rect(20, 0, 10, 10));
    }
}
