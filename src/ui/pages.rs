//! How the window looks: its frame, the header, the pages and the boxes in front of them.

use std::sync::atomic::Ordering::Relaxed;

use super::Id;
use super::app::{App, NUMBERS};
use super::canvas::{Rect, Style, rect};
use super::dialogs::{Dialog, TOUR, Wish, licenses};
use super::scene::{Builder, Kind, Look, Mark, Node, Role, Scene, Shape, banner, button, check, column, field, gap, hint, indented, part, radio, row, tag, text, title, word, wrapped};
use super::slots::OTHER;
use super::theme::{EFFECTS, Ink, PALETTES, SIZES};
use super::window::is_tiling;
use crate::carry::before;
use crate::codes::{LEFT, MIDDLE, RIGHT};
use crate::hotkey::{Press, shown};
use crate::menu_entry::Entry;
use crate::system::{CLICK_WAYS, KEY_WAYS, Way};
use crate::words::{self, Words, decimal, thousands, tr};
use crate::{BUILD, VERSION, is_early, logs, updates};

pub const EDGE: i32 = 5; // pixels around the window
pub const CORNER: i32 = 14;
const MENU: i32 = 176;
const BAR: i32 = 14; // of the scroll bar
const SECTION: i32 = 6; // more room above the title of a section than between two lines
const PAGES: [&str; 4] = [later!("Clicker"), later!("Test pad"), later!("System"), later!("Settings")];

const LEAST: &[&str] = &["       ", "       ", "       ", "       ", "       ", "#######", "#######"];
const MOST: &[&str] = &["#######", "#######", "#     #", "#     #", "#     #", "#     #", "#######"];
const BACK: &[&str] = &["  #####", "  #   #", "##### #", "##### #", "#   ###", "#   #  ", "#####  "];
const CLOSE: &[&str] = &["##   ##", "### ###", " ##### ", "  ###  ", " ##### ", "### ###", "##   ##"];

type Sign = (Id, &'static [&'static str], &'static str);

/// Where the parts are that aren't in the scene.
#[derive(Default)]
pub struct Layout {
    /// Where the page shows.
    pub view: Rect,
    /// How far the page can be scrolled.
    pub most: i32,
    /// The way of the scroll bar, and the bar itself. Empty: there is nothing to scroll.
    pub track: Rect,
    pub handle: Rect,
    /// To move the window with. Empty: the desktop draws the frame.
    pub title: Rect,
    pub framed: bool,
    /// The box in front, or empty.
    pub dialog: Rect,
    pub dialog_most: i32,
}

/// Four digits that count, without zeros at the end.
fn general(n: f64) -> String {
    let digits = (3 - n.log10().floor() as i32).clamp(0, 9) as usize;
    let text = format!("{n:.digits$}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').into() } else { text }
}

fn per_second(seconds: f64) -> String {
    let rate = 1.0 / seconds;
    if rate >= 20.0 {
        tr!("{rate} per second", rate = decimal(format!("{rate:.0}")))
    } else if rate >= 1.0 {
        tr!("{rate} per second", rate = decimal(format!("{rate:.1}")))
    } else if seconds < 120.0 {
        tr!("one every {time} seconds", time = decimal(general(seconds)))
    } else {
        tr!("one every {time} minutes", time = decimal(general(seconds / 60.0)))
    }
}

/// Parts next to each other, with the usual space.
fn side_by_side(inside: Vec<Node>) -> Node {
    row(24, inside)
}

fn spin(id: Id) -> Node {
    let (.., most, _, words) = NUMBERS.iter().find(|n| n.0 == id).copied().unwrap_or(NUMBERS[0]);
    field(id, most.to_string().len() as i32).named(tr(words))
}

/// Leaves out what is empty.
fn some_words(words: &[&str]) -> String {
    words.iter().map(|w| w.trim()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

impl App {
    pub fn compose(&self) -> (Scene, Layout) {
        let (w, h) = self.window.size();
        let whole = rect(0, 0, w, h);
        let t = &self.theme;
        let mut layout = Layout { framed: self.window.wants_frame(), ..Layout::default() };
        let mut b = Builder { theme: t, hands: &self.hands, fields: &self.fields, scene: Scene::default(), clip: whole };
        let mut inner = whole;
        if layout.framed {
            let edge = if self.window.filled() { 0 } else { t.u(EDGE) };
            layout.title = rect(edge, edge, w - 2 * edge, t.font(false) + t.u(8));
            let full: Sign = if self.window.filled() { (Id::Maximize, BACK, tr!("Restore")) } else { (Id::Maximize, MOST, tr!("Maximize")) };
            self.title_bar(&mut b, layout.title, if t.retro { "" } else { "Tux Clicker" }, &[(Id::Close, CLOSE, tr!("Close")), full, (Id::Minimize, LEAST, tr!("Minimize"))]);
            if edge > 0 {
                b.draw(whole, Look::Border(if self.hands.active { Ink::Side } else { Ink::Line }, t.line(if t.retro { 2 } else { 1 })));
            }
            inner = rect(edge, layout.title.bottom(), w - 2 * edge, h - edge - layout.title.bottom());
        }
        if let Some(start) = &self.start {
            self.start_screen(&mut b, inner, start);
            return (b.scene, layout);
        }
        let (x, right, bottom) = (inner.x + t.u(12), inner.right() - t.u(12), inner.bottom() - t.u(8));
        let mut y = inner.y + t.u(8);
        for node in [Some(self.header(h)), self.notice()].into_iter().flatten() {
            let is_header = y == inner.y + t.u(8);
            let side = if is_header { t.u(2) } else { 0 };
            y += b.place(&node, rect(x + side, y, right - x - 2 * side, bottom - y));
            if is_header {
                b.draw(rect(x, y + t.u(4), right - x, t.line(2)), Look::Fill(Ink::Line));
                y += t.u(4) + t.line(2);
            }
            y += t.u(6);
        }
        self.menu(&mut b, rect(x, y, t.px(MENU), bottom - y));
        let left = x + t.px(MENU) + t.u(10);
        let high = self.bottom_row(&mut b, rect(left + t.u(8), y, right - left - t.u(8), bottom - y));
        self.page(&mut b, &mut layout, rect(left, y, right - left, bottom - high - t.u(10) - y));
        b.clip = whole;
        if let Some(dialog) = &self.dialog {
            b.scene.spots.retain(|s| matches!(s.id, Id::Minimize | Id::Maximize | Id::Close));
            b.scene.words.clear();
            self.dialog_box(&mut b, &mut layout, inner, dialog);
        }
        (b.scene, layout)
    }

    /// signs: from the right to the left.
    fn title_bar(&self, b: &mut Builder, at: Rect, title: &str, signs: &[Sign]) {
        let (t, active) = (&self.theme, self.hands.active);
        b.draw(at, Look::Fill(Ink::Raised));
        b.draw(rect(at.x, at.bottom() - t.line(1), at.w, t.line(1)), Look::Fill(Ink::Line));
        let (wide, high) = (at.h + t.u(6), at.h - t.u(6));
        let mut x = at.right() - t.u(3);
        for (id, art, name) in signs {
            x -= wide;
            let own = rect(x, at.y + t.u(3), wide, high);
            let hot = self.hands.hover == Some(*id) && self.hands.held.is_none_or(|held| held == *id);
            let (fill, ink) = if hot { (Ink::Hot, Ink::OnHot) } else { (if t.retro { Ink::Bg } else { Ink::Raised }, if active { Ink::Fg } else { Ink::Dim }) };
            b.draw(own, Look::Fill(fill));
            if t.retro {
                b.draw(own.inset(t.line(1)), Look::Border(if active { Ink::Fg } else { Ink::Line }, t.line(1)));
            }
            b.draw(own, Look::Sign(art, ink));
            b.add_spot(*id, own, name, Role::Button);
            x -= t.u(3);
        }
        let mut start = at.x + t.u(10);
        if !title.is_empty() {
            b.text(title, start, at.y + (at.h - t.font(false)) / 2, if active { Ink::Hi } else { Ink::Dim }, Style::Text);
            start += b.width(title) + t.u(12);
        }
        if active && t.retro {
            b.draw(rect(start, at.y + t.u(7), x - t.u(7) - start, at.h - t.u(14)), Look::Stripes);
        }
    }

    // ---- what is always there ----

    fn header(&self, room: i32) -> Node {
        let c = &self.control;
        let about = match &c.system {
            None => tr!("Looking at this system").to_uppercase(),
            Some(s) => {
                let desktop = if s.desktop.is_empty() { String::new() } else { format!(", {}", s.desktop) };
                let clicks = match c.mouse_way() {
                    Some(way) => tr!("clicks: {way}", way = tr(way.name())),
                    None if s.clicks.is_empty() => tr!("no way to click").into(),
                    None => tr!("clicks: not set up").into(),
                };
                format!("{}  /  {}{desktop}  /  {clicks}", s.name, s.session()).to_uppercase()
            }
        };
        let state = match &c.run {
            Some(run) if run.at.waiting() > 0.5 => tr!("STARTING IN {n}", n = format!("{:.0}", run.at.waiting())),
            Some(run) if run.at.paused.load(Relaxed) => tr!("PAUSED").into(),
            Some(run) => if run.at.plan.turns.has_key() { tr!("PRESSING") } else { tr!("CLICKING") }.into(),
            None if c.system.is_none() => tr!("LOOKING").into(),
            None if c.job => tr!("WAITING FOR YOUR ANSWER").into(),
            None => tr!("READY").into(),
        };
        let name = banner("TUX CLICKER");
        let mut state_row = if self.theme.retro { vec![word(format!("> {state}")), part(Kind::Block(self.block))] } else { vec![word(state)] };
        if let Some(new) = &self.news.placed {
            state_row.push(button(Id::News, &tr!("Restart into version {new}", new = new), Shape::Tool).on(!self.control.running()));
        } else if self.news.newer.is_some() && self.news.coming.is_none() {
            state_row.push(button(Id::News, tr!("New version of Tux Clicker"), Shape::Tool));
        }
        let lines = column(0, vec![name, hint(about), row(6, state_row)]);
        row(12, vec![part(Kind::Logo { room, pose: self.pose }), lines])
    }

    /// Whether the hotkey works in every window, or it isn't known yet.
    fn key_works(&self) -> bool {
        self.control.system.is_none() || self.control.listens()
    }

    /// Why the hotkey doesn't work in other windows, and what helps.
    fn why(&self) -> String {
        let c = &self.control;
        let Some(s) = c.system.as_ref().filter(|_| !self.key_works()) else { return String::new() };
        let help = if c.deaf {
            let way = tr(c.key_way().map_or("", Way::name));
            tr!("It came to this window, but not through \"{way}\", which should hear it everywhere. Reading the keyboard does, with your password.", way = way)
        } else if c.no_key_yet() {
            tr!("Your desktop has no key for it. Press \"Set up\", or choose one in its keyboard shortcuts, under Tux Clicker.").into()
        } else if s.keys.is_empty() {
            tr!("No way to listen for a key was found here. The page SYSTEM shows another way.").into()
        } else if c.hotkey.lone() && s.keys.iter().any(|way| matches!(way, Way::Portal | Way::Kde)) {
            tr!("Your desktop can't listen for {key} alone. Reading the keyboard can, with the administrator's password.", key = c.hotkey.shown())
        } else if c.key_way() == Some(Way::Keyboard) {
            tr!("A keyboard was plugged in that the app can't read yet. Press \"Set up\".").into()
        } else {
            String::new()
        };
        let some = if c.hears_some() { tr!("It does work while a program made for X11 is in front, such as many games.") } else { "" };
        some_words(&[&c.key_error.to_string(), &help, some])
    }

    /// What the user has to do or to know before the app works as it should.
    fn notice(&self) -> Option<Node> {
        let c = &self.control;
        let missing = c.needs_setup();
        let broken = c.system.as_ref().is_some_and(|s| !c.job && !self.key_works() && (c.key_way().is_some() || !s.keys.is_empty()));
        let mut state = if c.asking {
            some_words(&[tr!("Your answer is needed in another window."), &c.advice()])
        } else if !missing.is_empty() && c.mouse_way().is_none() {
            some_words(&[&tr!("Not set up yet: {what}. Your system asks you before a program may do this.", what = tr(missing)), &c.click_error.to_string()])
        } else if broken {
            some_words(&[&tr!("{key} doesn't start and stop the clicks in other windows yet.", key = c.shown_key()), &self.why()])
        } else {
            return None;
        };
        if broken && c.running() {
            let how = if c.output.has_key() { tr!("To stop, go to this window and press STOP.") } else { tr!("To stop, move the pointer over this window and press STOP.") };
            state = some_words(&[&state, how]);
        }
        let mut inside = vec![part(Kind::Notice(state))];
        if c.can_use_password() && !c.running() {
            inside.push(button(Id::OtherWay, tr!("Use my password instead"), Shape::Push).on(!c.job));
        }
        inside.push(button(Id::Allow, tr!("Set up"), Shape::Push).on(!c.job && !c.running()));
        Some(row(6, inside))
    }

    /// In capitals on the old screen.
    fn page_name(&self, name: &str) -> String {
        if self.theme.retro { name.to_uppercase() } else { name.into() }
    }

    fn menu(&self, b: &mut Builder, at: Rect) {
        let t = &self.theme;
        let line = t.line(1);
        let focus = matches!(self.hands.focus, Some(Id::Page(_)));
        b.draw(at, Look::Border(if focus { Ink::Edge } else { Ink::Line }, line));
        let before = b.clip;
        b.clip = at.inset(line).and(before);
        let mut y = at.y + line;
        for (n, name) in PAGES.map(tr).into_iter().enumerate() {
            if n % 2 == 0 {
                b.text([tr!("CLICK"), tr!("THIS APP")][n / 2], at.x + line + t.u(7), y + t.u(6), Ink::Dim, Style::Text);
                y += t.font(false) + t.u(8);
            }
            let id = Id::Page(n as u8);
            let own = rect(at.x + line, y, at.w - 2 * line, t.font(false) + t.u(4));
            let chosen = n as u8 == self.page;
            if chosen {
                b.draw(own, Look::Fill(Ink::Mark));
            }
            let ink = if chosen {
                Ink::On
            } else if self.hands.hover == Some(id) {
                Ink::Hi
            } else {
                Ink::Fg
            };
            let words = if t.retro { format!("{} {}", if chosen { ">" } else { " " }, self.page_name(name)) } else { format!("  {name}") };
            if !t.retro && !chosen && self.hands.hover == Some(id) {
                b.draw(own, Look::Fill(Ink::Hot));
            }
            b.text(&words, own.x + t.u(7), y + t.u(2), ink, Style::Text);
            b.add_spot(id, own, name, Role::Tab(chosen));
            y += own.h;
        }
        b.clip = before;
    }

    /// Says how high it is.
    fn bottom_row(&self, b: &mut Builder, room: Rect) -> i32 {
        let (t, c) = (&self.theme, &self.control);
        let running = c.running();
        let go = button(Id::Go, if running { tr!("STOP") } else { tr!("START") }, Shape::Go).on(running || self.ready() && !c.job);
        let high = b.height(&go, room.w);
        let wide = b.wide(&go, room.w);
        let at = rect(room.x, room.bottom() - high, room.w, high);
        b.place(&go, rect(at.right() - wide, at.y, wide, high));
        let mut end = at.right() - wide - t.u(6);
        if let Some(run) = &c.run {
            let (made, count) = (run.at.made(), run.at.plan.count);
            let full = if count > 0 { made as f32 / count as f32 } else { self.meter_on as u8 as f32 };
            let meter = part(Kind::Meter(full.min(1.0)));
            let (wide, tall) = (b.wide(&meter, room.w), b.height(&meter, room.w));
            b.place(&meter, rect(end - wide, at.y + (high - tall) / 2, wide, tall));
            end -= wide + t.u(6);
        }
        let status = self.status();
        let before = b.clip;
        b.clip = rect(at.x, at.y, end - at.x, high).and(before);
        b.place(&word(status), rect(at.x, at.y + (high - t.font(false)) / 2, end - at.x, high));
        b.clip = before;
        high
    }

    fn status(&self) -> String {
        let c = &self.control;
        let Some(run) = &c.run else {
            return if self.picking > 0 {
                tr!("Point at the spot. It is taken in {n} s.", n = format!("{:.0}", self.picking as f64 / 10.0))
            } else if c.last > 0 {
                if c.output.has_key() { trn!("{n} press made.", "{n} presses made.", c.last) } else { trn!("{n} click made.", "{n} clicks made.", c.last) }
            } else {
                String::new()
            };
        };
        let (turns, wait) = (run.at.plan.turns, format!("{:.0}", run.at.waiting()));
        let key = turns.has_key();
        let made = if key { trn!("{n} press", "{n} presses", run.at.made()) } else { trn!("{n} click", "{n} clicks", run.at.made()) };
        if run.at.waiting() > 0.5 {
            if key && turns.has_button() {
                tr!("Go to the target window, and point at the target. It begins in {n} s.", n = wait)
            } else if key {
                tr!("Go to the target window. The first key press comes in {n} s.", n = wait)
            } else {
                tr!("Point at the target. The first click comes in {n} s.", n = wait)
            }
        } else if run.at.paused.load(Relaxed) {
            let front = key && (self.hands.active || !turns.has_button());
            if front { tr!("{made}. Paused while this window is in front.", made = made) } else { tr!("{made}. Paused while the pointer is over this window.", made = made) }
        } else if run.at.held.load(Relaxed) && self.speed == 0.0 {
            tr!("{made}. Waiting for a program that can't keep up.", made = made)
        } else {
            tr!("{made}, {n} per second", made = made, n = thousands(self.speed.round() as u64))
        }
    }

    // ---- the pages ----

    fn page(&self, b: &mut Builder, layout: &mut Layout, at: Rect) {
        let t = &self.theme;
        let line = t.line(1);
        b.draw(at, Look::Border(Ink::Line, line));
        let view = at.inset(line);
        let margin = t.u(9);
        let build = |more: i32| match self.page {
            0 => self.clicker(),
            1 => self.test(more),
            2 => self.system(),
            _ => self.settings(),
        };
        // with big letters on a small screen, a page can be higher than its room
        let mut width = view.w - 2 * margin;
        let mut page = build(0);
        let mut high = b.height(&page, width) + 2 * margin;
        if high > view.h {
            width -= t.u(BAR);
            high = b.height(&page, width) + 2 * margin;
        } else if self.page == 1 {
            page = build(view.h - high);
            high = view.h;
        }
        layout.view = view;
        layout.most = (high - view.h).max(0);
        let scroll = self.scroll[self.page as usize].clamp(0, layout.most);
        b.clip = view.and(b.clip);
        b.place(&page, rect(view.x + margin, view.y + margin - scroll, width, high - 2 * margin));
        (layout.track, layout.handle) = self.scroll_bar(b, view, high, scroll, Id::Bar);
    }

    /// Draws a bar at the right side, if there is something to scroll.
    fn scroll_bar(&self, b: &mut Builder, view: Rect, high: i32, scroll: i32, id: Id) -> (Rect, Rect) {
        if high <= view.h {
            return (Rect::default(), Rect::default());
        }
        let t = &self.theme;
        let track = rect(view.right() - t.u(BAR), view.y, t.u(BAR), view.h);
        let size = (view.h as i64 * view.h as i64 / high as i64).max(t.u(28) as i64) as i32;
        let handle = rect(track.x, track.y + ((track.h - size) as i64 * scroll as i64 / (high - view.h) as i64) as i32, track.w, size);
        let hot = self.hands.held == Some(id) || self.hands.held.is_none() && self.hands.hover == Some(id);
        b.draw(handle.inset(t.u(2)), Look::Fill(if hot { Ink::Edge } else { Ink::Line }));
        b.add_spot(id, track, "", Role::Mouse);
        (track, handle)
    }

    fn clicker(&self) -> Node {
        let c = &self.control;
        let (free, fast) = (!c.running(), self.flat_out);
        let outputs = self.outputs();
        let x11 = c.there(true).contains(&Way::X11);
        let seconds = self.interval();
        let mut body = vec![title(tr!("Time between two clicks or key presses"))];

        let mut time = vec![];
        for (id, unit) in [(Id::Hours, tr!("h")), (Id::Minutes, tr!("min")), (Id::Seconds, tr!("s")), (Id::Millis, tr!("ms"))] {
            time.extend([spin(id).on(free && !fast), word(unit), gap(0)]);
        }
        if !fast {
            time.push(word(if seconds > 0.0 { format!("= {}", per_second(seconds)) } else { tr!("Too short: at least 1 ms.").into() }).ink(Ink::Dim));
        }
        body.push(row(6, time));
        body.push(row(6, vec![word(tr!("Vary it by up to")), spin(Id::Vary).on(free && !fast), word(tr!("ms, at random"))]));
        body.push(check(Id::FlatOut, tr!("As fast as possible"), fast).on(free));
        if fast {
            body.push(indented(hint(tr!("As many as the program can take. Many games count only one or two per frame."))));
        }

        body.extend([gap(SECTION), title(tr!("What to press"))]);
        body.extend(self.press_choices(0));
        body.push(check(Id::Alternate, tr!("Alternate with a second button or key"), self.slots.alternate).on(free));
        if let [first, second] = &outputs[..] {
            let turns = tr!("In turn: {first}, {second}. Each press counts as one.", first = shown(&first.name), second = shown(&second.name));
            let time = if fast { "" } else { tr!("The time above is from one press to the next.") };
            let mut inside = self.press_choices(1);
            inside.push(hint(some_words(&[&turns, time])));
            body.push(indented(column(6, inside)));
        }
        if outputs.iter().any(Press::is_key) {
            body.push(indented(hint(tr!("Keys go to the window that is in front, not to the one below the pointer."))));
        }
        let twice = free && self.can_double();
        body.push(side_by_side(vec![radio(Id::Double(false), tr!("Single click"), !self.double).on(twice), radio(Id::Double(true), tr!("Double click"), self.double).on(twice)]));

        body.extend([gap(SECTION), title(tr!("How long"))]);
        body.push(radio(Id::Ends(false), tr!("Until I stop it"), !self.ends).on(free));
        body.push(row(6, vec![radio(Id::Ends(true), tr!("Stop after"), self.ends).on(free), spin(Id::Count).on(free && self.ends), word(tr!("times"))]));

        body.extend([gap(SECTION), title(tr!("Where"))]);
        body.push(radio(Id::Place(false), tr!("Wherever the pointer is"), !self.place).on(free));
        let spot = free && self.fixed();
        body.push(row(
            6,
            vec![
                radio(Id::Place(true), tr!("Always at"), self.place).on(free && x11),
                word("X"),
                spin(Id::SpotX).on(spot),
                word("Y"),
                spin(Id::SpotY).on(spot),
                button(Id::Pick, tr!("Pick"), Shape::Tool).on(free && x11 && self.picking == 0),
            ],
        ));
        if c.system.is_some() && !x11 {
            body.push(indented(hint(tr!("A fixed spot only works on X11. Wayland tells no program where the pointer is."))));
        }

        body.extend([gap(SECTION), title(tr!("Hotkey"))]);
        let works = self.key_works();
        let state = if works { tr!("starts and stops, whichever window is in front.") } else { tr!("ONLY WORKS IN THIS WINDOW SO FAR") };
        body.push(row(8, vec![tag(c.shown_key(), if works { Mark::Ok } else { Mark::Warn }), button(Id::ChangeKey, tr!("Change"), Shape::Tool).on(free), word(state)]));
        let note = some_words(&[&self.why(), &c.hotkey.price()]);
        if !note.is_empty() {
            body.push(hint(note));
        }
        if c.system.is_some() && works {
            let times: String = match c.heard_by {
                Some(way) => tr!("Heard last: {way}.", way = tr(way.name())),
                None => tr!("Not heard so far. To try it, press {key} in another window.", key = c.shown_key()),
            };
            let ways = c.listeners().iter().map(Words::to_string).collect::<Vec<_>>().join(", ");
            body.push(hint(some_words(&[&tr!("Listening: {ways}.", ways = ways), &times])));
        }
        if c.can_do_games() {
            body.push(row(8, vec![button(Id::Games, tr!("Read the keyboard too"), Shape::Tool).on(free && !c.job), hint(tr!("Some windows keep every key for themselves. This hears the hotkey even there, and asks for your password."))]));
        } else if c.does_games() && works {
            body.push(hint(tr!("It also works in windows that keep every key for themselves.")));
        }
        column(6, body)
    }

    /// To choose the first or the second one that gets pressed (0 or 1).
    fn press_choices(&self, which: u8) -> Vec<Node> {
        let (free, slot) = (!self.control.running(), &self.slots.both[which as usize]);
        let choice = |code: u16, name: &str| {
            let one = radio(Id::Button(which, code), name, slot.button == code).on(free);
            if which == 0 { one } else { one.named(format!("{}: {name}", tr!("Second one"))) }
        };
        let own = slot.own.as_ref().map_or_else(|| tr!("none yet").into(), |p| shown(&p.name));
        vec![
            side_by_side(vec![choice(LEFT, tr!("Left")), choice(MIDDLE, tr!("Middle")), choice(RIGHT, tr!("Right"))]),
            row(8, vec![choice(OTHER, tr!("Another button or key:")), tag(own, if slot.own.is_some() { Mark::Ok } else { Mark::Info }).on(free), button(Id::ChoosePress(which), tr!("Choose"), Shape::Tool).on(free)]),
        ]
    }

    fn test(&self, more: i32) -> Node {
        let (count, words) = self.pad.numbers();
        column(
            6,
            vec![
                text(tr!("Everything that clicks on this box is counted. Start the clicks, and keep the pointer here to see what arrives. For a key, click here once first.")),
                part(Kind::Pad { count, words, down: self.pad.down, more }).id(Id::Pad),
                button(Id::Reset, tr!("Back to 0"), Shape::Push),
            ],
        )
    }

    fn system(&self) -> Node {
        let c = &self.control;
        let mut body = vec![];
        if let Some(s) = &c.system {
            body.push(text(if s.desktop.is_empty() { format!("{}, {}.", s.name, s.session()) } else { tr!("{system}, {session} with {desktop}.", system = s.name, session = s.session(), desktop = s.desktop) }));
        }
        for (clicks, name, ways, used, error) in [(true, tr!("How to click"), &CLICK_WAYS[..], c.mouse_way(), &c.click_error), (false, tr!("How to listen for the hotkey"), &KEY_WAYS, c.key_way(), &c.key_error)] {
            let there = c.there(clicks);
            body.extend([gap(SECTION), title(name)]);
            if !error.is_empty() {
                body.push(part(Kind::Notice(error.to_string())));
            } else if c.system.is_some() && there.is_empty() {
                body.push(part(Kind::Notice(tr!("Nothing of this works here, see README, \"What works where\".").into())));
            }
            let chosen = c.chosen(clicks);
            let one = |way: Option<Way>, title: &str, words: &str, mark: Option<(Mark, &str)>| {
                let mut line = vec![radio(Id::Way(clicks, way), title, chosen == way).on(!c.job && way.is_none_or(|w| there.contains(&w))).named(format!("{name}: {title}"))];
                line.extend(mark.map(|(m, text)| tag(text, m)));
                column(0, vec![row(8, line), indented(hint(words))])
            };
            let automatic = if clicks { tr!("Takes the first one below that works here.") } else { tr!("Takes the first one below that works here, and another one if the hotkey doesn't arrive.") };
            body.push(one(None, tr!("Automatic"), automatic, None));
            if !clicks {
                body.push(indented(hint(tr!("Whatever you choose, ways that need no permission listen as well. Each press counts once."))));
            }
            for &way in ways {
                let mark = if used == Some(way) {
                    Some((Mark::Ok, tr!(" OK ")))
                } else if let Some(whole) = c.also(way).filter(|_| !clicks) {
                    Some(if whole { (Mark::Ok, tr!("AS WELL")) } else { (Mark::Info, tr!("PARTLY")) })
                } else if c.system.is_some() && !there.contains(&way) {
                    Some((Mark::Info, tr!("NOT HERE")))
                } else {
                    None
                };
                body.push(one(Some(way), tr(way.name()), tr(way.words(clicks)), mark));
            }
        }
        body.extend([gap(SECTION), title(tr!("If something doesn't work"))]);
        body.push(button(Id::CopyReport, self.copy_words(Id::CopyReport, tr!("Copy a report")), Shape::Push));
        body.push(hint(tr!("It says what this system offers, what heard the hotkey, and what failed. The app keeps the newest one in ~/.config/tux-clicker/report.txt. It holds nothing personal, and is sent nowhere.")));
        body.extend([gap(SECTION), title(tr!("Without a hotkey"))]);
        body.push(text(tr!("Every desktop can start a command with a key of its own keyboard settings. This one starts and stops the clicks while the window is open:")));
        body.push(part(Kind::Command(self.command())));
        body.push(button(Id::CopyCommand, self.copy_words(Id::CopyCommand, tr!("Copy the command")), Shape::Push));
        column(6, body)
    }

    /// What a button says that copies something: for a moment, that it did.
    fn copy_words(&self, id: Id, words: &'static str) -> &'static str {
        if self.copied.is_some_and(|(copied, _)| copied == id) { tr!("Copied") } else { words }
    }

    fn settings(&self) -> Node {
        let t = &self.theme;
        let mut body = vec![title(tr!("Screen"))];
        body.extend(self.look_choices());
        if t.retro {
            body.push(check(Id::Pointer, tr!("Retro mouse pointer in the color of the screen"), t.pointer));
            if !is_tiling() {
                body.push(check(Id::Frame, tr!("Retro window frame, instead of the one of your desktop"), t.frame));
            }
        }
        body.extend([gap(SECTION), title(tr!("Language"))]);
        body.extend(self.language_choices());

        body.extend([gap(SECTION), title(tr!("Start and sounds"))]);
        body.extend(self.first_moments());
        body.push(button(Id::Tour, tr!("Show the welcome screen again"), Shape::Push));

        body.extend([gap(SECTION), title(tr!("New versions"))]);
        let mut line = vec![button(Id::Check, tr!("Check for updates"), Shape::Push).on(!self.news.asking && self.news.coming.is_none())];
        if self.news.placed.is_some() {
            line.push(button(Id::Restart, tr!("Restart now"), Shape::Push).on(!self.control.running()));
        }
        if self.news.newer.is_some() {
            if !self.program.is_empty() {
                line.push(button(Id::Renew, tr!("Update now"), Shape::Push).on(!self.news.asking && self.news.coming.is_none()));
            }
            line.push(button(Id::Download, tr!("Open the download page"), Shape::Push));
        }
        body.push(row(8, line));
        body.push(hint(self.state_of_news()));
        body.extend(self.daily_check());

        body.extend([gap(SECTION), title(tr!("App menu"))]);
        body.extend(self.app_menu());

        body.extend([gap(SECTION), title(tr!("Save and load the settings"))]);
        let free = !self.carrying && !self.control.running();
        body.push(row(8, vec![button(Id::Save, tr!("Save the settings to a file"), Shape::Push).on(free), button(Id::Load, tr!("Load settings from a file"), Shape::Push).on(free)]));
        body.push(hint(if self.carried.is_empty() {
            tr!("For another PC, or before you install the system again: the choices on this page, the hotkey, and those of the page CLICKER.").into()
        } else {
            self.carried.to_string()
        }));

        body.extend([gap(SECTION), title(tr!("Logs"))]);
        body.push(button(Id::Logs, tr!("Open the logs folder"), Shape::Push));
        body.push(hint(tr!("Each time the app is open, a file in {folder} keeps what it did and when: which clicks it made, and what failed. The newest 60 stay.", folder = logs::folder().display())));

        body.extend([gap(SECTION), title(tr!("License"))]);
        body.push(button(Id::Licenses, tr!("Licenses and bundled components"), Shape::Push));
        body.push(hint(tr!("Copyright (C) 2026 JERD-ME. Tux Clicker is free software: you may use, share and change it under the GNU General Public License, version 3 or any later version (GPL-3.0-or-later). It comes without any warranty.")));
        let version = if is_early() { tr!("Tux Clicker {version}, a pre-release.", version = VERSION) } else { format!("Tux Clicker {VERSION}.") };
        let version = BUILD.parse().map_or(version.clone(), |time| format!("{version} {}", tr!("Built on {day}.", day = logs::time_of(time, c"%Y-%m-%d"))));
        body.extend([gap(SECTION), hint(self.control.system.as_ref().map_or_else(|| version.clone(), |s| format!("{version} {}.", s.name)))]);
        column(6, body)
    }

    // ---- choices that the welcome screen has as well ----

    fn grid(columns: usize, name: &str, all: Vec<(Id, &str, bool)>) -> Node {
        part(Kind::Grid(columns, all.into_iter().map(|(id, text, on)| radio(id, text, on).named(format!("{name}: {text}"))).collect()))
    }

    /// The old screen or the desktop, the color, the size of the text and the effects.
    fn look_choices(&self) -> Vec<Node> {
        let t = &self.theme;
        let mut body = vec![
            check(Id::Retro, tr!("Retro look, like an old computer"), !t.wants_plain),
            indented(hint(tr!("Turned off, the app takes the colors, light or dark, the font and the window frame from your desktop."))),
        ];
        if t.retro {
            body.push(Self::grid(4, tr!("Screen color"), PALETTES.iter().enumerate().map(|(n, p)| (Id::Colour(n as u8), tr(p.name), n == t.palette)).collect()));
        }
        body.push(hint(tr!("Text size")));
        body.push(Self::grid(5, tr!("Text size"), SIZES.iter().enumerate().map(|(n, s)| (Id::Size(n as u8), tr(s.1), s.0 == t.chosen_size())).collect()));
        if t.retro {
            body.push(hint(tr!("Old-screen effects: scan lines, a glow in the middle, dark corners, and what moves in the header.")));
            body.push(Self::grid(3, tr!("Old-screen effects"), EFFECTS.iter().enumerate().map(|(n, e)| (Id::Effect(n as u8), tr(e.1), n == t.effect)).collect()));
        }
        body
    }

    /// Each language by its own name.
    fn language_choices(&self) -> Vec<Node> {
        let all = words::languages();
        let mut body = vec![Self::grid(3, tr!("Language"), all.iter().enumerate().map(|(n, one)| (Id::Language(n as u8), one.name.as_str(), n == words::now())).collect())];
        if !all[words::now()].reviewed {
            body.push(hint(tr!("Translated by a program, and not checked by a person yet. If a text is unclear, switch to English. The logs and the reports stay in English.")));
        }
        body
    }

    /// The startup screen and the sounds.
    fn first_moments(&self) -> Vec<Node> {
        let t = &self.theme;
        let mut body = vec![];
        if t.retro {
            body.push(check(Id::Startup, tr!("Startup screen"), t.startup));
            body.push(indented(hint(tr!("Two seconds like on an old computer. Any key skips it."))));
        }
        if self.can_sound {
            body.push(check(Id::Sounds, tr!("Terminal sounds"), t.sounds));
            body.push(indented(hint(tr!("At the start, and when the clicks begin, end or fail."))));
        }
        body
    }

    /// The box for the updates, and what it does.
    fn daily_check(&self) -> Vec<Node> {
        vec![
            check(Id::Daily, tr!("Update by itself"), self.news.daily),
            indented(hint(tr!("Once a day while this window is open, the app asks GitHub for a new version, checks the file, and replaces its own with it. The next start uses it. Turned off, it only looks when you press the button."))),
        ]
    }

    /// What is known about new versions, in words.
    fn state_of_news(&self) -> String {
        let news = &self.news;
        if let Some(release) = &news.coming {
            tr!("Version {new} is being downloaded: {part} %", new = release.version, part = release.file.as_ref().map_or(0, updates::progress))
        } else if news.asking && news.by_hand {
            tr!("Asking GitHub...").into()
        } else if let Some(new) = &news.placed {
            tr!("Version {new} is installed. It is used from the next start.", new = new)
        } else if news.said.is_empty() {
            tr!("Asks GitHub for the newest release of Tux Clicker.").into()
        } else if news.trouble.is_empty() || news.newer.is_none() {
            news.said.to_string()
        } else {
            format!("{} {}", news.said, tr!("It couldn't be installed: {e}", e = news.trouble))
        }
    }

    fn app_menu(&self) -> Vec<Node> {
        let (entry, own) = (self.entry, !self.program.is_empty());
        let out = tr!("It isn't in the menu, and doesn't come back by itself.");
        let says = if !self.menu_error.is_empty() {
            self.menu_error.to_string()
        } else if entry == Entry::Ours {
            tr!("It is there, and starts {file}. If you move that file, open it from its new place and update the entry.", file = self.program)
        } else if !own {
            tr!("Only the AppImage can do this.").into()
        } else if entry == Entry::Other {
            tr!("It is there, but is for another file. Updated, it starts {file}.", file = self.program)
        } else if entry == Entry::Hidden {
            some_words(&[out, tr!("An entry that no menu shows stays, because your desktop knows the app by it when it gives a hotkey or a permission.")])
        } else if self.control.out_of_menu() {
            out.into()
        } else {
            tr!("GNOME only gives a hotkey to apps that have an entry, so the set-up adds it by itself.").into()
        };
        let shown = matches!(entry, Entry::Ours | Entry::Other);
        let add = button(Id::AddMenu, if shown { tr!("Update the app menu entry") } else { tr!("Add Tux Clicker to the app menu") }, Shape::Push).on(own && entry != Entry::Ours);
        let remove = button(Id::RemoveMenu, tr!("Remove Tux Clicker from the app menu"), Shape::Push).on(shown);
        vec![row(8, vec![add, remove]), hint(says)]
    }

    // ---- the welcome screen ----

    /// One of its pages, with its title. It opens at the first start, and from the settings.
    fn welcome(&self, page: usize) -> Node {
        let part = |name: &str, words: String| column(0, vec![title(name), hint(words)]);
        let key = self.control.shown_key();
        let (name, mut inside) = match page {
            0 => {
                let mut inside = self.language_choices();
                inside.extend([
                    gap(2),
                    part(tr!("It clicks for you"), tr!("Choose how fast it clicks and what it presses. Then point at the target and press {key}. It starts and stops the clicks, whichever window is in front.", key = key)),
                    part(tr!("Your desktop may ask first"), tr!("On Wayland, a program needs your permission to click and to hear the hotkey. If a window asks for that, say yes. The app tells you when something is missing.").into()),
                    part(tr!("You can always stop it"), tr!("Press {key} again, or move the pointer over this window: the clicks pause there, and you can press STOP.", key = key)),
                    part(tr!("It stays on your PC"), tr!("Nothing about you or your PC is sent anywhere.").into()),
                ]);
                (tr!("Welcome to Tux Clicker"), inside)
            }
            1 => {
                let mut inside = self.look_choices();
                inside.extend(self.first_moments());
                inside.push(hint(tr!("All of this is in Settings as well.")));
                (tr!("How should the screen look?"), inside)
            }
            2 => {
                let about = [
                    tr!("How fast, what to press, how long and where. Here you also choose the hotkey."),
                    tr!("A box that counts what arrives. Try your clicks there first."),
                    tr!("Which ways to click and to hear the hotkey your PC has, and a report for when something doesn't work."),
                    tr!("The look, the language, new versions, the logs and the licenses."),
                ];
                (tr!("Where things are"), PAGES.map(tr).into_iter().zip(about).map(|(name, words)| part(&self.page_name(name), words.into())).collect())
            }
            _ => {
                let mut inside = self.daily_check();
                inside.push(gap(4));
                inside.extend(self.app_menu());
                inside.extend([gap(4), part(tr!("Before you use it in a game"), tr!("Many online games and websites forbid auto clickers. Whether you may use one there is for you to check.").into())]);
                (tr!("Updates and the app menu"), inside)
            }
        };
        inside.insert(0, title(&tr!("{title}  ({n} of {count})", title = name, n = page + 1, count = TOUR)));
        column(8, inside)
    }

    // ---- the boxes in front ----

    fn dialog_box(&self, b: &mut Builder, layout: &mut Layout, room: Rect, dialog: &Dialog) {
        let t = &self.theme;
        let (edge, margin, bar) = (t.u(EDGE), t.u(11), t.font(false) + t.u(8));
        let (wide, tall) = match dialog {
            Dialog::Licenses(..) => (860, Some(620)),
            Dialog::Welcome(..) => (760, Some(600)),
            _ => (480, None),
        };
        let width = t.px(wide).min(room.w - t.u(24));
        let inside = width - 2 * (edge + margin);
        let leave = |text: &str| button(Id::Leave, text, Shape::Push);
        let body = column(6, match dialog {
            Dialog::Hotkey(question) => vec![title(tr!("Press the key that should start and stop the clicks. Any key will do, alone or with Ctrl, Shift, Alt or Super.")), hint(question.said.to_string()), leave(tr!("Cancel"))],
            Dialog::Press(_, question) => vec![title(tr!("Press the key that should be pressed again and again, or click here with the mouse button that should.")), hint(question.said.to_string()), leave(tr!("Cancel"))],
            Dialog::Message(message) => vec![text(message.to_string()), leave(tr!("OK"))],
            Dialog::Sure(Wish::Replace(path)) => {
                let words = tr!("There is already a file {file}. Replace it?", file = path.display());
                vec![text(words), row(8, vec![button(Id::Yes, tr!("Replace it"), Shape::Push), leave(tr!("Cancel"))])]
            }
            Dialog::Sure(Wish::Load(path, _)) => vec![
                title(tr!("Load these settings?")),
                text(path.display().to_string()),
                hint(tr!("They replace the choices on this page, the hotkey, and those of the page CLICKER. The settings of now are saved first, in {path}", path = before().display())),
                row(8, vec![button(Id::Yes, tr!("Load them"), Shape::Push), leave(tr!("Cancel"))]),
            ],
            Dialog::Licenses(..) => vec![leave(tr!("Close"))],
            Dialog::Welcome(..) => vec![leave(tr!("Skip"))],
        });
        let high = b.height(&body, inside);
        let frame = 2 * (edge + margin) + bar;
        let total = tall.map_or(high + frame, |tall| t.px(tall).min(room.h - t.u(24)));
        let at = rect(room.x + (room.w - width) / 2, room.y + ((room.h - total) / 2).max(0), width, total);
        layout.dialog = at;
        b.draw(at, Look::Button { fill: Ink::Bg, line: if self.hands.active { Ink::Side } else { Ink::Line }, thick: t.line(if t.retro { 2 } else { 1 }) });
        self.title_bar(b, rect(at.x + edge, at.y + edge, at.w - 2 * edge, bar), dialog.title(), &[(Id::LeaveSign, CLOSE, tr!("Close"))]);
        let place = rect(at.x + edge + margin, at.y + edge + bar + margin, inside, total - frame);
        match dialog {
            Dialog::Licenses(own, first) => {
                let choice = Self::grid(2, tr!("Licenses"), vec![(Id::Own(true), "Tux Clicker (GPL-3.0-or-later)", *own), (Id::Own(false), tr!("Bundled components"), !*own)]);
                let top = b.place(&choice, place) + t.u(6);
                self.long_text(b, layout, rect(place.x, place.y + top, place.w, place.h - top - high - t.u(6)), licenses(*own), *first);
            }
            Dialog::Welcome(page, scroll) => {
                let next = button(Id::Turn(true), if page + 1 == TOUR { tr!("Done") } else { tr!("Next") }, Shape::Push);
                let ways = row(8, vec![button(Id::Turn(false), tr!("Back"), Shape::Push).on(*page > 0), next]);
                let wide = b.wide(&ways, inside);
                self.tour_page(b, layout, rect(place.x, place.y, place.w, place.h - high - t.u(8)), &self.welcome(*page), *scroll);
                b.place(&ways, rect(place.right() - wide, place.bottom() - high, wide, high));
            }
            _ => {
                b.place(&body, place);
                return;
            }
        }
        b.place(&body, rect(place.x, place.bottom() - high, place.w, high));
    }

    /// A page of the welcome screen, which can be higher than its room.
    fn tour_page(&self, b: &mut Builder, layout: &mut Layout, view: Rect, page: &Node, scroll: i32) {
        let mut width = view.w;
        let mut high = b.height(page, width);
        if high > view.h {
            width -= self.theme.u(BAR + 6);
            high = b.height(page, width);
        }
        layout.view = view;
        layout.dialog_most = (high - view.h).max(0);
        let scroll = scroll.clamp(0, layout.dialog_most);
        let before = b.clip;
        b.clip = view.and(before);
        b.place(page, rect(view.x, view.y - scroll, width, high));
        (layout.track, layout.handle) = self.scroll_bar(b, view, high, scroll, Id::DialogBar);
        b.clip = before;
    }

    /// Of a long text, only the lines that show are looked at closely. first: the line at the top.
    fn long_text(&self, b: &mut Builder, layout: &mut Layout, paper: Rect, words: &str, first: i32) {
        let t = &self.theme;
        b.draw(paper, Look::Button { fill: Ink::Raised, line: Ink::Line, thick: t.line(1) });
        let view = paper.inset(t.line(1));
        let font = t.font(false);
        let mut lines = wrapped(words, (view.w - t.u(8) - t.u(BAR)) as f32, |c| t.letters.letter(c, font, Style::Text));
        let is_rule = |line: &str| !line.is_empty() && line.bytes().all(|c| c == b'=');
        lines.dedup_by(|next, line| is_rule(next) && is_rule(line)); // a wide one takes a single line too
        let fit = (view.h - t.u(4)) / font;
        layout.dialog_most = (lines.len() as i32 - fit).max(0);
        let first = first.clamp(0, layout.dialog_most);
        let before = b.clip;
        b.clip = view.and(before);
        for (n, line) in lines.iter().skip(first as usize).take(fit as usize + 1).enumerate() {
            b.text(line, view.x + t.u(4), view.y + t.u(2) + n as i32 * font, Ink::Fg, Style::Text);
            b.say(rect(view.x, view.y + t.u(2) + n as i32 * font, view.w, font), line);
        }
        (layout.track, layout.handle) = self.scroll_bar(b, view, view.h + layout.dialog_most * font, first * font, Id::DialogBar);
        b.clip = before;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_are_said_in_words_that_fit() {
        assert_eq!([0.001, 0.1, 0.4, 1.0, 1.5, 100.25, 130.0, 356400.0].map(per_second), [
            "1000 per second",
            "10.0 per second",
            "2.5 per second",
            "1.0 per second",
            "one every 1.5 seconds",
            "one every 100.2 seconds",
            "one every 2.167 minutes",
            "one every 5940 minutes"
        ]);
    }
}
