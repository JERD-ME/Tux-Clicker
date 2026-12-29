//! How the window looks: its frame, the header, the pages and the boxes in front of them.

use std::sync::atomic::Ordering::Relaxed;

use super::{Ends, Id, Pace};
use super::app::{App, HOLD, NUMBERS};
use super::canvas::{Rect, Style, rect};
use super::dialogs::{Dialog, TOUR, Wish, licenses};
use super::scene::{Builder, CURVE, Kind, Lines, Look, Mark, Node, Role, Scene, Shape, banner, button, check, column, field, gap, hint, indented, part, radio, row, tag, text, title, word, wrapped};
use super::profiles::{self, LONGEST_NAME};
use super::slots::{LONGEST, LONGEST_WAIT, OTHER, Target};
use super::theme::{Ink, SIZES};
use crate::carry::before;
use crate::clicks::How;
use crate::codes::{LEFT, MIDDLE, RIGHT};
use crate::control::Hitch;
use crate::hotkey::{Hold, Hotkey, Press, button_name, shown};
use crate::menu_entry::{Entry, quoted};
use crate::system::{CLICK_WAYS, KEY_WAYS, Way};
use crate::words::{self, Words, decimal, thousands, tr};
use crate::{BUILD, VERSION, access, is_early, logs, updates};

pub const EDGE: i32 = 5; // so many pixels at the edges of the window can be pulled
pub const CORNER: i32 = 14;
pub const ROUND: i32 = 11; // the corners of the window and of its large parts
const AROUND: i32 = 12; // room around the large parts
const MENU: i32 = 176;
const BAR: i32 = 14; // of the scroll bar
const SECTION: i32 = 10; // more room above the title of a section than between two lines
const PAGES: [&str; 4] = [later!("Clicker"), later!("Test pad"), later!("System"), later!("Settings")];

const LEAST: Lines = &[&[(0.1, 0.5), (0.9, 0.5)]];
const MOST: Lines = &[&[(0.12, 0.12), (0.88, 0.12), (0.88, 0.88), (0.12, 0.88), (0.12, 0.12)]];
const BACK: Lines = &[&[(0.1, 0.32), (0.68, 0.32), (0.68, 0.9), (0.1, 0.9), (0.1, 0.32)], &[(0.32, 0.32), (0.32, 0.1), (0.9, 0.1), (0.9, 0.68), (0.68, 0.68)]];
const CLOSE: Lines = &[&[(0.12, 0.12), (0.88, 0.88)], &[(0.88, 0.12), (0.12, 0.88)]];
/// A pointer, a target, a screen and three sliders: one for each page.
const SIGNS: [Lines; 4] = [
    &[&[(0.2, 0.08), (0.2, 0.8), (0.38, 0.63), (0.52, 0.92), (0.66, 0.85), (0.53, 0.58), (0.78, 0.55), (0.2, 0.08)]],
    &[&[(0.08, 0.3), (0.08, 0.08), (0.3, 0.08)], &[(0.7, 0.08), (0.92, 0.08), (0.92, 0.3)], &[(0.92, 0.7), (0.92, 0.92), (0.7, 0.92)], &[(0.3, 0.92), (0.08, 0.92), (0.08, 0.7)], &[(0.5, 0.32), (0.5, 0.68)], &[(0.32, 0.5), (0.68, 0.5)]],
    &[&[(0.06, 0.14), (0.94, 0.14), (0.94, 0.7), (0.06, 0.7), (0.06, 0.14)], &[(0.5, 0.7), (0.5, 0.9)], &[(0.28, 0.9), (0.72, 0.9)]],
    &[&[(0.06, 0.2), (0.94, 0.2)], &[(0.68, 0.08), (0.68, 0.32)], &[(0.06, 0.5), (0.94, 0.5)], &[(0.3, 0.38), (0.3, 0.62)], &[(0.06, 0.8), (0.94, 0.8)], &[(0.56, 0.68), (0.56, 0.92)]],
];

type Sign = (Id, Lines, &'static str);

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
            let edge = if self.window.filled() { 0 } else { t.line(1) };
            layout.title = rect(edge, edge, w - 2 * edge, t.font(false) + t.u(16));
            let full: Sign = if self.window.filled() { (Id::Maximize, BACK, tr!("Restore")) } else { (Id::Maximize, MOST, tr!("Maximize")) };
            b.draw(layout.title, Look::Fill(Ink::Raised));
            b.draw(rect(edge, layout.title.bottom() - t.line(1), w - 2 * edge, t.line(1)), Look::Fill(Ink::Line));
            let wide = b.width("Tux Clicker");
            b.text("Tux Clicker", (w - wide) / 2, layout.title.y + t.u(8), if self.hands.active { Ink::Fg } else { Ink::Dim }, Style::Title);
            self.signs(&mut b, layout.title, &[(Id::Close, CLOSE, tr!("Close")), full, (Id::Minimize, LEAST, tr!("Minimize"))]);
            if edge > 0 {
                b.draw(whole, Look::Box { fill: None, line: if self.hands.active { Ink::Edge } else { Ink::Line }, thick: edge, round: t.u(ROUND) });
            }
            inner = rect(edge, layout.title.bottom(), w - 2 * edge, h - edge - layout.title.bottom());
        }
        let (x, right, bottom) = (inner.x + t.u(AROUND), inner.right() - t.u(AROUND), inner.bottom() - t.u(AROUND));
        let mut y = inner.y + t.u(AROUND);
        for node in [Some(self.header(h)), self.notice()].into_iter().flatten() {
            y += b.place(&node, rect(x, y, right - x, bottom - y)) + t.u(AROUND);
        }
        self.menu(&mut b, rect(x, y, t.px(MENU), bottom - y));
        let left = x + t.px(MENU) + t.u(AROUND);
        let high = self.bottom_row(&mut b, rect(left, y, right - left, bottom - y));
        self.page(&mut b, &mut layout, rect(left, y, right - left, bottom - high - t.u(AROUND) - y));
        b.clip = whole;
        if let Some(dialog) = &self.dialog {
            b.scene.spots.retain(|s| matches!(s.id, Id::Minimize | Id::Maximize | Id::Close));
            b.scene.words.clear();
            b.draw(inner, Look::Shade);
            self.dialog_box(&mut b, &mut layout, inner, dialog);
        }
        (b.scene, layout)
    }

    /// Small signs to click on, from the right to the left. Says where the last one begins.
    fn signs(&self, b: &mut Builder, bar: Rect, signs: &[Sign]) {
        let t = &self.theme;
        let (side, gap) = (bar.h - t.u(10), t.u(5));
        let mut x = bar.right();
        for (id, lines, name) in signs {
            x -= side + gap;
            let own = rect(x, bar.y + gap, side, side);
            if self.hands.hover == Some(*id) && self.hands.held.is_none_or(|held| held == *id) {
                b.outlined(own, Ink::Hot, Ink::Hot, 0, CURVE);
            }
            if self.hands.focus == Some(*id) {
                b.draw(own, Look::Box { fill: None, line: Ink::Strong, thick: t.line(2), round: t.u(CURVE) });
            }
            b.draw(own.inset((side - t.u(11)) / 2), Look::Sign(lines, if self.hands.active { Ink::Fg } else { Ink::Dim }));
            b.add_spot(*id, own, name, Role::Button);
        }
    }

    // ---- what is always there ----

    fn header(&self, room: i32) -> Node {
        let c = &self.control;
        let about = match &c.system {
            None => tr!("Looking at this system").into(),
            Some(s) => {
                let desktop = if s.desktop.is_empty() { String::new() } else { format!(", {}", s.desktop) };
                let clicks = match c.mouse_way() {
                    Some(way) => tr!("clicks: {way}", way = tr(way.name())),
                    None if s.clicks.is_empty() => tr!("no way to click").into(),
                    None => tr!("clicks: not set up").into(),
                };
                format!("{}  ·  {}{desktop}  ·  {clicks}", s.name, s.session())
            }
        };
        let (state, mark): (String, Mark) = match &c.run {
            Some(run) if run.at.waiting() > 0.5 => (tr!("Starting in {n}", n = format!("{:.0}", run.at.waiting())), Mark::Busy),
            Some(run) if run.at.paused.load(Relaxed) => (tr!("Paused").into(), Mark::Warn),
            Some(run) if run.at.rests().is_some() => (tr!("Resting").into(), Mark::Busy),
            Some(run) if run.at.plan.how == How::Held => (tr!("Holding down").into(), Mark::Busy),
            Some(run) => (if run.at.plan.turns.has_key() { tr!("Pressing") } else { tr!("Clicking") }.into(), Mark::Busy),
            None if c.armed() => (tr!("Switched on").into(), Mark::Busy),
            None if c.system.is_none() => (tr!("Looking").into(), Mark::Info),
            None if c.job => (tr!("Waiting for your answer").into(), Mark::Warn),
            None if c.mouse_way().is_none() => (tr!("Not ready yet").into(), Mark::Info),
            None => (tr!("Ready").into(), Mark::Ok),
        };
        let mut line = vec![tag(state, mark)];
        if let Some(new) = &self.news.placed {
            line.push(button(Id::News, &tr!("Restart into version {new}", new = new), Shape::Tool).on(!c.is_on()));
        } else if self.news.newer.is_some() && self.news.coming.is_none() {
            line.push(button(Id::News, tr!("New version of Tux Clicker"), Shape::Tool));
        }
        // calm as long as nothing runs
        let pose = if c.is_on() { 1 + self.down as usize } else { 0 };
        row(16, vec![part(Kind::Logo { room, pose }), column(3, vec![banner("Tux Clicker"), hint(about), row(8, line)])])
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
            tr!("No way to listen for a key was found here. The page System shows another way.").into()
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
        } else if c.armed() && c.mice().is_some_and(|(there, heard)| heard < there) {
            return Some(row(6, vec![part(Kind::Notice(tr!("A mouse was plugged in that the app can't read yet. Press Stop and then Start, and the system asks for your password once more.").into()))]));
        } else if c.while_down() && c.can_do_games() && matches!(c.hitch(), Some(Hitch::Silent | Hitch::OwnKeys | Hitch::OtherKeys)) {
            let words = tr!("KDE Plasma doesn't tell reliably when {key} is let go: any other key that you let go ends the clicks as well. The app can read the keyboard itself, with your password.", key = c.shown_key());
            return Some(row(6, vec![part(Kind::Notice(words)), button(Id::Games, tr!("Set up"), Shape::Push).on(!c.job && !c.is_on())]));
        } else {
            return None;
        };
        if broken && c.is_on() {
            let how = if c.output.has_key() { tr!("To stop, go to this window and press Stop.") } else { tr!("To stop, move the pointer over this window and press Stop.") };
            state = some_words(&[&state, how]);
        }
        let mut inside = vec![part(Kind::Notice(state))];
        if c.can_use_password() && !c.is_on() {
            inside.push(button(Id::OtherWay, tr!("Use my password instead"), Shape::Push).on(!c.job));
        }
        inside.push(button(Id::Allow, tr!("Set up"), Shape::Push).on(!c.job && !c.is_on()));
        Some(row(6, inside))
    }

    fn menu(&self, b: &mut Builder, at: Rect) {
        let t = &self.theme;
        b.outlined(at, Ink::Raised, Ink::Line, 1, ROUND);
        let before = b.clip;
        b.clip = at.inset(t.line(1)).and(before);
        let (gap, high) = (t.u(6), t.font(false) + t.u(14));
        for (n, name) in PAGES.map(tr).into_iter().enumerate() {
            let id = Id::Page(n as u8);
            let own = rect(at.x + gap, at.y + gap + n as i32 * (high + t.u(3)), at.w - 2 * gap, high);
            let (chosen, focus) = (n as u8 == self.page, self.hands.focus == Some(id));
            let fill = if chosen {
                Some(Ink::Mark)
            } else if self.hands.hover == Some(id) {
                Some(Ink::Hot)
            } else {
                None
            };
            if fill.is_some() || focus {
                b.draw(own, Look::Box { fill, line: if focus { Ink::Fg } else { fill.unwrap_or(Ink::Raised) }, thick: t.line(if focus { 2 } else { 1 }), round: t.u(CURVE) });
            }
            let (ink, side) = (if chosen { Ink::On } else { Ink::Fg }, t.px(16));
            b.draw(rect(own.x + t.u(11), own.y + (high - side) / 2, side, side), Look::Sign(SIGNS[n], ink));
            b.text(name, own.x + t.u(11) + side + t.u(10), own.y + t.u(7), ink, Style::Text);
            b.add_spot(id, own, name, Role::Tab(chosen));
        }
        b.clip = before;
    }

    /// Says how high it is.
    fn bottom_row(&self, b: &mut Builder, room: Rect) -> i32 {
        let (t, c) = (&self.theme, &self.control);
        let running = c.is_on();
        let go = button(Id::Go, if running { tr!("Stop") } else { tr!("Start") }, Shape::Go).on(running || self.missing().is_none() && !c.job);
        let high = b.height(&go, room.w);
        let wide = b.wide(&go, room.w);
        let at = rect(room.x, room.bottom() - high, room.w, high);
        b.place(&go, rect(at.right() - wide, at.y, wide, high));
        let mut end = at.right() - wide - t.u(AROUND);
        let plan = c.run.as_ref().map(|run| (run, run.at.plan.count, run.at.plan.time));
        if let Some((run, count, time)) = plan.filter(|(_, count, time)| *count > 0 || *time > 0.0) {
            let done = if count > 0 { run.at.made() as f64 / count as f64 } else { run.at.lasted() / time };
            let meter = part(Kind::Meter(done.min(1.0) as f32));
            let (wide, tall) = (b.wide(&meter, room.w), b.height(&meter, room.w));
            b.place(&meter, rect(end - wide, at.y + (high - tall) / 2, wide, tall));
            end -= wide + t.u(AROUND);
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
            } else if c.armed() && c.last == 0 {
                tr!("{button}: hold it down in another window.", button = shown(&button_name(self.hold_button)))
            } else if c.last > 0 {
                if c.output.has_key() { trn!("{n} press made.", "{n} presses made.", c.last) } else { trn!("{n} click made.", "{n} clicks made.", c.last) }
            } else {
                String::new()
            };
        };
        let (turns, wait) = (&run.at.plan.turns, format!("{:.0}", run.at.waiting()));
        let held = run.at.plan.how == How::Held;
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
            if held {
                if front { tr!("Let go while this window is in front.") } else { tr!("Let go while the pointer is over this window.") }.into()
            } else if front { tr!("{made}. Paused while this window is in front.", made = made) } else { tr!("{made}. Paused while the pointer is over this window.", made = made) }
        } else if held {
            tr!("Held down for {n} s", n = thousands(run.at.lasted() as u64))
        } else if let Some(rest) = run.at.rests() {
            tr!("{made}. Goes on in {n} s.", made = made, n = decimal(format!("{rest:.1}")))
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
        b.outlined(at, Ink::Bg, Ink::Line, 1, ROUND);
        // the corners are round, so nothing shows in the first lines
        let view = rect(at.x + line, at.y + t.u(4), at.w - 2 * line, at.h - 2 * t.u(4));
        let margin = t.u(12);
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
        let ink = if hot { Ink::Edge } else { Ink::Off };
        b.draw(handle.inset(t.u(4)), Look::Box { fill: Some(ink), line: ink, thick: 0, round: handle.w });
        b.add_spot(id, track, "", Role::Mouse);
        (track, handle)
    }

    fn clicker(&self) -> Node {
        let c = &self.control;
        let free = !c.is_on();
        let held = self.how() == How::Held;
        let mut body = self.profile_choices();
        body.extend(self.time_choices(free, held));

        body.extend([gap(SECTION), title(tr!("What to press"))]);
        body.extend(self.press_choices(free, held));

        body.extend([gap(SECTION), title(tr!("When"))]);
        body.extend(self.when_choices(free));

        body.extend([gap(SECTION), title(tr!("How long"))]);
        body.extend(self.end_choices(free, held));

        body.extend([gap(SECTION), title(tr!("Where"))]);
        let x11 = c.there(true).contains(&Way::X11);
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
        body.extend(self.hotkey_choices(free));
        column(6, body)
    }

    /// Which one is in use, and what can be done with it.
    fn profile_choices(&self) -> Vec<Node> {
        let (all, free) = (&self.profiles, !self.control.is_on());
        let new = button(Id::NewProfile, tr!("New profile"), Shape::Tool).on(free && all.all.len() < profiles::MOST);
        if !all.are_used() {
            return vec![row(8, vec![new, hint(tr!("Keeps all of this page under a name, such as one for each game."))]), gap(SECTION)];
        }
        let now = all.current();
        let name = tr!("Profiles");
        let one = |p: &profiles::Profile| {
            let words = p.key.as_ref().map_or_else(|| p.name.clone(), |key| format!("{} ({})", p.name, key.shown()));
            radio(Id::Profile(p.number), &words, p.number == now.number).on(free).named(format!("{name}: {words}"))
        };
        let mut body = vec![title(name), part(Kind::Grid(3, all.all.iter().map(one).collect()))];
        body.push(row(8, vec![new, button(Id::Rename, tr!("Rename"), Shape::Tool).on(free), button(Id::Delete, tr!("Delete"), Shape::Tool).on(free && all.all.len() > 1)]));
        let own = now.key.as_ref().map_or_else(|| tr!("none yet").into(), Hotkey::shown);
        let (works, error) = self.control.switch_state(now.number);
        let mark = if now.key.is_none() {
            Mark::Info
        } else if works {
            Mark::Ok
        } else {
            Mark::Warn
        };
        let mut line = vec![word(tr!("Its own hotkey:")), tag(own, mark), button(Id::SwitchKey, tr!("Choose"), Shape::Tool).on(free).named(format!("{}: {}", tr!("Its own hotkey"), tr!("Choose")))];
        if now.key.is_some() {
            line.push(button(Id::NoSwitchKey, tr!("Remove"), Shape::Tool).on(free).named(format!("{}: {}", tr!("Its own hotkey"), tr!("Remove"))));
        }
        body.push(row(8, line));
        body.push(hint(if now.key.is_none() {
            tr!("It switches to this profile, whichever window is in front.").into()
        } else if works {
            tr!("Switches to this profile, whichever window is in front. The clicks end, if they are going on.").into()
        } else if self.control.system.is_none() {
            String::new()
        } else {
            let help = tr!("It only works in this window so far. \"Read the keyboard too\" below helps, or a key of your desktop's own keyboard settings with this command: {command}", command = self.command(&format!("--profile {}", quoted(&now.name))));
            some_words(&[&error.to_string(), &help])
        }));
        body.push(gap(SECTION));
        body
    }

    /// held: it is held down, so there is no time between two presses.
    fn time_choices(&self, free: bool, held: bool) -> Vec<Node> {
        let (pace, seconds, on) = (self.pace, self.interval(), free && !held);
        let choice = |one: Pace, name: &str| radio(Id::Pace(one), name, pace == one).on(on);
        let shortest = self.shortest();
        let limit = |one: Pace| (pace == one && !held && seconds > 0.0 && seconds < shortest * 0.999).then(|| {
            let most = tr!("No more than {n} per second arrive complete here, so it clicks that often.", n = thousands((1.0 / shortest).round() as u64));
            let more = if self.how() == How::Twice { "" } else { tr!("\"As fast as possible\" can do more.") };
            indented(hint(some_words(&[&most, more])))
        });
        let mut body = vec![title(tr!("How fast"))];
        let mut time = vec![choice(Pace::Time, tr!("One every"))];
        for (id, unit) in [(Id::Hours, tr!("h")), (Id::Minutes, tr!("min")), (Id::Seconds, tr!("s")), (Id::Millis, tr!("ms"))] {
            time.extend([spin(id).on(on && pace == Pace::Time), word(unit)]);
        }
        if pace == Pace::Time && !held {
            time.push(word(if seconds > 0.0 { format!("= {}", per_second(seconds)) } else { tr!("Too short: at least 1 ms.").into() }).ink(Ink::Dim));
        }
        body.push(row(6, time));
        body.extend(limit(Pace::Time));
        let name = if self.slots.turns().has_button() { tr!("Clicks per second:") } else { tr!("Key presses per second:") };
        let mut rate = vec![choice(Pace::Rate, name), spin(Id::Rate).on(on && pace == Pace::Rate)];
        if pace == Pace::Rate && !held {
            rate.push(word(format!("= {}", tr!("one every {time} ms", time = decimal(general(seconds * 1000.0))))).ink(Ink::Dim));
        }
        body.push(row(6, rate));
        body.extend(limit(Pace::Rate));
        body.push(choice(Pace::Flood, tr!("As fast as possible")));
        if held {
            body.push(indented(hint(tr!("What is held down has no time between two presses."))));
        } else if pace == Pace::Flood {
            body.push(indented(hint(tr!("As many as the program can take. Many games count only one or two per frame."))));
        }
        body.push(row(6, vec![word(tr!("Vary it by up to")), spin(Id::Vary).on(on && pace != Pace::Flood), word(tr!("ms, at random"))]));
        body
    }

    /// One key or button, or a sequence, and how it is pressed.
    fn press_choices(&self, free: bool, held: bool) -> Vec<Node> {
        let (slots, outputs) = (&self.slots, self.outputs());
        let mut body = vec![];
        if !slots.in_turn {
            let choice = |code: u16, name: &str| radio(Id::Button(code), name, slots.one.button == code).on(free);
            let own = slots.one.own.as_ref().map_or_else(|| tr!("none yet").into(), |p| shown(&p.name));
            let mark = if slots.one.own.is_some() { Mark::Ok } else { Mark::Info };
            body.push(side_by_side(vec![choice(LEFT, tr!("Left")), choice(MIDDLE, tr!("Middle")), choice(RIGHT, tr!("Right"))]));
            body.push(row(8, vec![choice(OTHER, tr!("Another button or key:")), tag(own, mark).on(free), button(Id::Choose(Target::One), tr!("Choose"), Shape::Tool).on(free)]));
        }
        body.push(check(Id::Sequence, tr!("Several in turn, as a sequence"), slots.in_turn).on(free));
        if slots.in_turn {
            let mut inside: Vec<Node> = slots.steps.iter().enumerate().map(|(n, step)| self.step_row(n, &step.press, free, held)).collect();
            inside.push(button(Id::Choose(Target::New), tr!("Add another"), Shape::Tool).on(free && slots.steps.len() < LONGEST));
            let time = if held {
                tr!("All of them are held down at the same time.")
            } else if self.flood() {
                tr!("The time is from one press to the next. 0 ms means as fast as possible.")
            } else {
                tr!("The time is from one press to the next. 0 ms means as set above.")
            };
            inside.push(hint(time));
            body.push(indented(column(6, inside)));
        }
        let keys = outputs.iter().any(Press::is_key);
        if keys {
            body.push(indented(hint(tr!("Keys go to the window that is in front, not to the one below the pointer."))));
        }
        let (how, once) = (self.how(), if keys || slots.in_turn { tr!("Again and again") } else { tr!("Single click") });
        let choice = |one: How, name: &str| radio(Id::How(one), name, how == one);
        body.push(side_by_side(vec![choice(How::Once, once).on(free), choice(How::Twice, tr!("Double click")).on(free && self.can_double()), choice(How::Held, tr!("Hold it down")).on(free)]));
        if held {
            body.push(indented(hint(tr!("Such as to mine, or to walk without holding the key yourself. It is let go when you stop, and while you use this window."))));
        }
        body
    }

    /// A step of the sequence, which begin with 0.
    fn step_row(&self, n: usize, press: &Press, free: bool, held: bool) -> Node {
        let (place, number) = (n as u8, n + 1);
        let named = |node: Node, words: &str| node.named(format!("{number}: {words}"));
        let mut line = vec![word(format!("{number:>2}")), tag(shown(&press.name), Mark::Ok).on(free), named(button(Id::Choose(Target::Step(place)), tr!("Change"), Shape::Tool).on(free), tr!("Change"))];
        line.extend([word(tr!("then wait")), named(field(Id::Wait(place), LONGEST_WAIT.to_string().len() as i32).on(free && !held), tr!("Milliseconds until the next one")), word(tr!("ms"))]);
        line.push(named(button(Id::StepUp(place), tr!("Move up"), Shape::Tool).on(free && n > 0), tr!("Move up")));
        line.push(named(button(Id::StepOut(place), tr!("Remove"), Shape::Tool).on(free && self.slots.steps.len() > 1), tr!("Remove")));
        row(6, line)
    }

    fn end_choices(&self, free: bool, held: bool) -> Vec<Node> {
        let ends = self.ends();
        let choice = |one: Ends, name: &str| radio(Id::Ends(one), name, ends == one);
        let mut body = vec![choice(Ends::Never, tr!("Until I stop it")).on(free)];
        body.push(row(6, vec![choice(Ends::Count, tr!("Stop after")).on(free && !held), spin(Id::Count).on(free && ends == Ends::Count), word(tr!("times"))]));
        let mut time = vec![choice(Ends::Time, tr!("Stop after")).on(free).named(tr!("Stop after some time"))];
        for (id, unit) in [(Id::EndHours, tr!("h")), (Id::EndMinutes, tr!("min")), (Id::EndSeconds, tr!("s"))] {
            time.extend([spin(id).on(free && ends == Ends::Time), word(unit)]);
        }
        if ends == Ends::Time && self.end_time() == 0.0 {
            time.push(word(tr!("Too short: at least 1 s.")).ink(Ink::Dim));
        }
        body.push(row(6, time));
        let rests = free && !held && self.rests;
        let pause = vec![
            check(Id::Rests, tr!("Pause after every"), self.rests && !held).on(free && !held),
            spin(Id::RestAfter).on(rests),
            word(tr!("times for")),
            spin(Id::RestSeconds).on(rests),
            word(tr!("s")),
            spin(Id::RestMillis).on(rests),
            word(tr!("ms")),
        ];
        body.push(row(6, pause));
        body
    }

    /// Until they are stopped, or only as long as something is held down.
    fn when_choices(&self, free: bool) -> Vec<Node> {
        let (c, now) = (&self.control, self.control.hold());
        let mut body = vec![radio(Id::When(0), tr!("From Start or the hotkey on, until I stop it"), now == Hold::Never).on(free)];
        body.push(radio(Id::When(1), tr!("Only while I hold down the hotkey"), now == Hold::Key).on(free));
        if now == Hold::Key {
            body.extend(self.hitch().map(|words| indented(hint(words))));
            if c.hitch().is_some() && c.can_do_games() {
                body.push(indented(self.read_keyboard(free)));
            }
        }
        body.push(radio(Id::When(2), tr!("Only while I hold down a mouse button"), matches!(now, Hold::Button(_))).on(free));
        if let Hold::Button(button) = now {
            let choice = |code: u16| radio(Id::HoldButton(code), &shown(&button_name(code)), code == button).on(free);
            body.push(indented(part(Kind::Grid(3, HOLD.into_iter().map(choice).collect()))));
            body.push(indented(row(6, vec![word(tr!("Start to click after")), spin(Id::HoldDelay).on(free), word(tr!("ms"))])));
            body.push(indented(hint(self.about_holding(button))));
        }
        body
    }

    /// What to know about holding this mouse button down.
    fn about_holding(&self, button: u16) -> String {
        let c = &self.control;
        let how = tr!("Start or {key} switches this on and off. While it is on, hold the button down in any window to click.", key = c.shown_key());
        let short = tr!("A press shorter than that time stays an ordinary click. The shorter the time, the sooner it starts, and the more easily an ordinary click turns into several.");
        let drag = if c.output.all().any(|code| code == button) { tr!("Nothing can be dragged with this button meanwhile, except in this window.") } else { tr!("The program below the pointer gets the press as well.") };
        let password = if !c.button_needs_password() {
            ""
        } else if access::possible() {
            tr!("The app has to read your mouse for this. With each start of the app, the system asks once for your password.")
        } else {
            tr!("It can't work here so far: the app has to read your mouse for this, and this system has no pkexec, the program that asks for the password.")
        };
        some_words(&[&how, short, drag, password])
    }

    fn read_keyboard(&self, free: bool) -> Node {
        row(8, vec![button(Id::Games, tr!("Read the keyboard too"), Shape::Tool).on(free && !self.control.job), hint(tr!("Some windows keep every key for themselves. This hears the hotkey even there, and asks for your password."))])
    }

    fn hotkey_choices(&self, free: bool) -> Vec<Node> {
        let c = &self.control;
        let works = self.key_works();
        let state = if !works {
            tr!("only works in this window so far.")
        } else if c.while_down() {
            tr!("clicks, whichever window is in front.")
        } else {
            tr!("starts and stops, whichever window is in front.")
        };
        let mut body = vec![row(8, vec![tag(c.shown_key(), if works { Mark::Ok } else { Mark::Warn }), button(Id::ChangeKey, tr!("Change"), Shape::Tool).on(free), word(state)])];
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
            if !(c.while_down() && c.hitch().is_some()) {
                body.push(self.read_keyboard(free)); // otherwise it is above already
            }
        } else if c.does_games() && works {
            body.push(hint(tr!("It also works in windows that keep every key for themselves.")));
        }
        body
    }

    /// What to know about holding the hotkey down on this desktop.
    fn hitch(&self) -> Option<String> {
        let c = &self.control;
        let key = c.shown_key();
        if !self.key_works() {
            return Some(tr!("This needs a hotkey that the app hears itself. With a shortcut of your desktop for --toggle, it starts and stops.").into());
        }
        Some(match c.hitch()? {
            Hitch::Silent => tr!("This version of KDE Plasma doesn't tell when {key} is let go. For this, press \"Read the keyboard too\" below.", key = key),
            Hitch::OwnKeys => tr!("KDE Plasma takes {key} for let go as soon as the app itself lets go of a key. To press keys this way, press \"Read the keyboard too\" below. Mouse buttons work without it.", key = key),
            Hitch::OtherKeys => tr!("KDE Plasma also takes {key} for let go when you let go of another key meanwhile, such as one to walk with. Then the clicks end. \"Read the keyboard too\" below prevents that.", key = key),
            Hitch::ModsFirst => tr!("Let go of the last key of {key} first. Otherwise your desktop doesn't tell that it was let go, and the clicks go on until you press it once more.", key = key),
        })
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
                    Some((Mark::Ok, tr!("In use")))
                } else if let Some(whole) = c.also(way).filter(|_| !clicks) {
                    Some(if whole { (Mark::Ok, tr!("As well")) } else { (Mark::Info, tr!("Partly")) })
                } else if c.system.is_some() && !there.contains(&way) {
                    Some((Mark::Info, tr!("Not here")))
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
        body.push(part(Kind::Command(self.command("--toggle"))));
        body.push(button(Id::CopyCommand, self.copy_words(Id::CopyCommand, tr!("Copy the command")), Shape::Push));
        column(6, body)
    }

    /// What a button says that copies something: for a moment, that it did.
    fn copy_words(&self, id: Id, words: &'static str) -> &'static str {
        if self.copied.is_some_and(|(copied, _)| copied == id) { tr!("Copied") } else { words }
    }

    fn settings(&self) -> Node {
        let mut body = vec![title(tr!("Text size"))];
        body.push(self.size_choices());
        body.push(hint(tr!("The colors, light or dark, the font and the window frame are those of your desktop.")));

        body.extend([gap(SECTION), title(tr!("Language"))]);
        body.extend(self.language_choices());

        if self.can_sound {
            body.extend([gap(SECTION), title(tr!("Sounds"))]);
            body.extend(self.sound_choice());
        }

        body.extend([gap(SECTION), title(tr!("New versions"))]);
        let mut line = vec![button(Id::Check, tr!("Check for updates"), Shape::Push).on(!self.news.asking && self.news.coming.is_none())];
        if self.news.placed.is_some() {
            line.push(button(Id::Restart, tr!("Restart now"), Shape::Push).on(!self.control.is_on()));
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
        let free = !self.carrying && !self.control.is_on();
        body.push(row(8, vec![button(Id::Save, tr!("Save the settings to a file"), Shape::Push).on(free), button(Id::Load, tr!("Load settings from a file"), Shape::Push).on(free)]));
        body.push(hint(if self.carried.is_empty() {
            tr!("For another PC, or before you install the system again: the choices on this page, the hotkey, and those of the page Clicker, with all profiles.").into()
        } else {
            self.carried.to_string()
        }));

        body.extend([gap(SECTION), title(tr!("Logs"))]);
        body.push(button(Id::Logs, tr!("Open the logs folder"), Shape::Push));
        body.push(hint(tr!("Each time the app is open, a file in {folder} keeps what it did and when: which clicks it made, and what failed. The newest 60 stay.", folder = logs::folder().display())));

        body.extend([gap(SECTION), title(tr!("Help"))]);
        body.push(button(Id::Tour, tr!("Show the welcome screen again"), Shape::Push));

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

    fn size_choices(&self) -> Node {
        Self::grid(5, tr!("Text size"), SIZES.iter().enumerate().map(|(n, s)| (Id::Size(n as u8), tr(s.1), s.0 == self.theme.chosen_size())).collect())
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

    fn sound_choice(&self) -> [Node; 2] {
        [check(Id::Sounds, tr!("Play sounds"), self.theme.sounds), indented(hint(tr!("When the clicks begin, end or fail, and when a hotkey switches the profile.")))]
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
                    part(tr!("You can always stop it"), tr!("Press {key} again, or move the pointer over this window: the clicks pause there, and you can press Stop.", key = key)),
                    part(tr!("It stays on your PC"), tr!("Nothing about you or your PC is sent anywhere.").into()),
                ]);
                (tr!("Welcome to Tux Clicker"), inside)
            }
            1 => {
                let about = [
                    tr!("How fast, what to press, how long and where, with a profile for each game if you like. Here you also choose the hotkey."),
                    tr!("A box that counts what arrives. Try your clicks there first."),
                    tr!("Which ways to click and to hear the hotkey your PC has, and a report for when something doesn't work."),
                    tr!("The text size, the language, the sounds, new versions, the logs and the licenses."),
                ];
                (tr!("Where things are"), PAGES.map(tr).into_iter().zip(about).map(|(name, words)| part(name, words.into())).collect())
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
        let (margin, bar) = (t.u(16), t.font(false) + t.u(18));
        let (wide, tall) = match dialog {
            Dialog::Licenses(..) => (860, Some(620)),
            Dialog::Welcome(..) => (760, Some(540)),
            _ => (480, None),
        };
        let width = t.px(wide).min(room.w - t.u(24));
        let inside = width - 2 * margin;
        let leave = |text: &str| button(Id::Leave, text, Shape::Push);
        let body = column(6, match dialog {
            Dialog::Hotkey(question) => vec![title(tr!("Press the key that should start and stop the clicks. Any key will do, alone or with Ctrl, Shift, Alt or Super.")), hint(question.said.to_string()), leave(tr!("Cancel"))],
            Dialog::Switch(number, question) => {
                let name = self.profiles.get(*number).map_or("", |one| &one.name);
                vec![title(&tr!("Press the key that should switch to the profile {name}. Any key will do, alone or with Ctrl, Shift, Alt or Super.", name = name)), hint(question.said.to_string()), leave(tr!("Cancel"))]
            }
            Dialog::Name(number, said) => {
                let words = if number.is_some() { tr!("What should this profile be called?") } else { tr!("What should the new profile be called? It begins with the choices of now.") };
                let mut inside = vec![title(words), field(Id::Name, LONGEST_NAME as i32).named(tr!("Name of the profile"))];
                if !said.is_empty() {
                    inside.push(hint(said.to_string()));
                }
                inside.push(row(8, vec![button(Id::Yes, if number.is_some() { tr!("Rename") } else { tr!("Make it") }, Shape::Push), leave(tr!("Cancel"))]));
                inside
            }
            Dialog::Press(_, question) => vec![title(tr!("Press the key that should be pressed again and again, or click here with the mouse button that should.")), hint(question.said.to_string()), leave(tr!("Cancel"))],
            Dialog::Message(message) => vec![text(message.to_string()), leave(tr!("OK"))],
            Dialog::Sure(Wish::Replace(path)) => {
                let words = tr!("There is already a file {file}. Replace it?", file = path.display());
                vec![text(words), row(8, vec![button(Id::Yes, tr!("Replace it"), Shape::Push), leave(tr!("Cancel"))])]
            }
            Dialog::Sure(Wish::Load(path, _)) => vec![
                title(tr!("Load these settings?")),
                text(path.display().to_string()),
                hint(tr!("They replace the choices on this page, the hotkey, and those of the page Clicker, with all profiles. The settings of now are saved first, in {path}", path = before().display())),
                row(8, vec![button(Id::Yes, tr!("Load them"), Shape::Push), leave(tr!("Cancel"))]),
            ],
            Dialog::Sure(Wish::Forget(number)) => {
                let name = self.profiles.get(*number).map_or("", |one| &one.name);
                vec![text(tr!("Delete the profile {name}? This can't be undone.", name = name)), row(8, vec![button(Id::Yes, tr!("Delete"), Shape::Push), leave(tr!("Cancel"))])]
            }
            Dialog::Licenses(..) => vec![leave(tr!("Close"))],
            Dialog::Welcome(..) => vec![leave(tr!("Skip"))],
        });
        let high = b.height(&body, inside);
        let frame = bar + margin;
        let total = tall.map_or(high + frame, |tall| t.px(tall).min(room.h - t.u(24)));
        let at = rect(room.x + (room.w - width) / 2, room.y + ((room.h - total) / 2).max(0), width, total);
        layout.dialog = at;
        b.outlined(at, Ink::Bg, Ink::Edge, 1, ROUND);
        b.text(dialog.title(), at.x + margin, at.y + t.u(9), Ink::Dim, Style::Title);
        self.signs(b, rect(at.x, at.y, at.w - t.u(2), bar), &[(Id::LeaveSign, CLOSE, tr!("Close"))]);
        let place = rect(at.x + margin, at.y + bar, inside, total - frame);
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
        b.outlined(paper, Ink::Raised, Ink::Line, 1, CURVE);
        let view = paper.inset(t.u(4));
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
