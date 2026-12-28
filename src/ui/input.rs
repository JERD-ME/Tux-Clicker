//! What the user does with the mouse and the keyboard.

use std::time::{Duration, Instant};

use super::Id;
use super::app::App;
use super::canvas::Style;
use super::dialogs::{Dialog, leaves};
use super::pages::{CORNER, EDGE};
use super::pointer::Shape;
use super::reader::{Wish, number_of};
use super::scene::{Field, Role, Spot, field_start};
use super::window::{Edges, Event, Key};
use crate::codes::{CTRL, LEFT, RIGHT, SHIFT};

const DOUBLE: Duration = Duration::from_millis(400);
const FAR: i32 = 8; // pixels that the mouse moves before the window goes with it

// what is on a key, as X11 counts
const BACKSPACE: u32 = 0xff08;
const TAB: u32 = 0xff09;
const LEFT_TAB: u32 = 0xfe20;
const RETURN: u32 = 0xff0d;
const ESCAPE: u32 = 0xff1b;
const HOME: u32 = 0xff50;
const TO_LEFT: u32 = 0xff51;
const UP: u32 = 0xff52;
const TO_RIGHT: u32 = 0xff53;
const DOWN: u32 = 0xff54;
const PAGE_UP: u32 = 0xff55;
const PAGE_DOWN: u32 = 0xff56;
const END: u32 = 0xff57;
const PAD_ENTER: u32 = 0xff8d;
const DELETE: u32 = 0xffff;

impl App {
    pub fn event(&mut self, event: Event) {
        match event {
            Event::Size => self.whole = true,
            Event::Active(on) => {
                self.hands.active = on;
                self.hands.held = None;
                self.let_go_here(); // the next window gets that key
                self.grabbed = None;
                self.dirty = true;
                self.tell();
                if on {
                    self.look_again();
                }
            }
            Event::Move(x, y) => self.moved(x.floor() as i32, y.floor() as i32),
            Event::Leave => {
                self.at = None;
                self.title_pressed = None;
                self.look_around();
            }
            Event::Button(code, down) => self.button_moved(code, down),
            Event::Wheel(steps) => self.wheel(steps),
            Event::Key(key) => self.key(key),
            Event::Pasted(text) => {
                let letters = &self.theme.letters;
                if let Some(field) = self.hands.focus.and_then(|id| self.fields.get_mut(&id)) {
                    let text: String = text.trim().chars().filter(|c| letters.has(*c)).take(field.letters.unwrap_or(usize::MAX)).collect();
                    field.insert(&text);
                    self.recount();
                }
            }
            Event::Close => self.over = true,
        }
    }

    pub fn spot_at(&self, x: i32, y: i32) -> Option<&Spot> {
        self.scene.spots.iter().rev().find(|s| s.at.and(s.clip).has(x, y))
    }

    /// Which edges of the window are there to pull.
    fn edges_at(&self, x: i32, y: i32) -> Option<Edges> {
        if !self.layout.framed || self.window.filled() {
            return None;
        }
        let ((w, h), edge, corner) = (self.window.size(), self.theme.u(EDGE), self.theme.u(CORNER));
        let mut edges = Edges { left: x < edge, right: x >= w - edge, top: y < edge, bottom: y >= h - edge };
        if edges.left || edges.right {
            edges.top |= y < corner;
        }
        if y >= h - corner && (x < corner || x >= w - corner) {
            edges = Edges { left: x < corner, right: x >= corner, top: false, bottom: true };
        }
        (edges.left || edges.right || edges.top || edges.bottom).then_some(edges)
    }

    /// Finds out again what the pointer is over.
    pub fn look_around(&mut self) {
        let spot = self.at.and_then(|(x, y)| self.spot_at(x, y));
        let (hover, field) = (spot.map(|s| s.id), spot.is_some_and(|s| s.role == Role::Field && s.enabled));
        if hover != self.hands.hover {
            self.hands.hover = hover;
            self.dirty = true;
        }
        self.tell();
        let Some((x, y)) = self.at else { return };
        let shape = match self.edges_at(x, y) {
            Some(e) if (e.left && e.top) || (e.right && e.bottom) => Shape::Falling,
            Some(e) if (e.left || e.right) && (e.top || e.bottom) => Shape::Rising,
            Some(e) if e.left || e.right => Shape::Columns,
            Some(_) => Shape::Rows,
            None if field => Shape::Text,
            None => Shape::Arrow,
        };
        let now = Some((shape, self.theme.u(100)));
        if self.cursor != now {
            self.cursor = now;
            self.window.cursor(shape);
        }
    }

    fn moved(&mut self, x: i32, y: i32) {
        self.at = Some((x, y));
        self.look_around();
        if let Some((from_x, from_y)) = self.title_pressed
            && (x - from_x).abs() + (y - from_y).abs() >= self.theme.u(FAR)
        {
            self.title_pressed = None;
            self.title_before = None;
            self.window.drag();
        }
        if let Some(grabbed) = self.grabbed {
            let (track, handle) = (self.layout.track, self.layout.handle);
            let room = (track.h - handle.h).max(1) as f64;
            self.scroll_to(((y - grabbed - track.y) as f64 / room * self.scroll_most() as f64).round() as i32);
        }
        if let Some(id) = self.hands.held
            && self.fields.contains_key(&id)
        {
            self.place_caret(id, x, true);
        }
    }

    /// The mouse is at this letter of what was typed.
    fn place_caret(&mut self, id: Id, x: i32, select: bool) {
        let theme = &self.theme;
        let Some(at) = self.scene.spot(id).map(|s| s.at) else { return };
        if let Some(field) = self.fields.get_mut(&id) {
            let start = field_start(theme, field, at);
            // the place between two letters that is the closest
            let far = |n: &usize| (start + theme.width(&field.text[..*n], Style::Text) - x).abs();
            let place = field.places().min_by_key(far).unwrap_or(0);
            field.move_to(place, select);
            self.dirty = true;
        }
    }

    fn button_moved(&mut self, code: u16, down: bool) {
        let Some((x, y)) = self.at else { return };
        let spot = self.spot_at(x, y).map(|s| (s.id, s.enabled, s.role));
        if !down {
            self.released(code, spot.map(|s| s.0));
            return;
        }
        if let Some((Id::Pad, ..)) = spot {
            self.dirty |= self.pad.button(code, true);
            if self.hands.focus != Some(Id::Pad) {
                self.focus(Some(Id::Pad));
            }
            return;
        }
        let on_own = spot.is_some_and(|s| matches!(s.0, Id::Leave | Id::LeaveSign | Id::Close | Id::Minimize | Id::Maximize));
        if self.dialog.is_some() && self.layout.dialog.has(x, y) && !on_own && self.answer_button(code) {
            return;
        }
        let title = self.layout.title.has(x, y) && spot.is_none();
        if code == RIGHT && title {
            self.window.menu(x, y);
        }
        if code != LEFT {
            return;
        }
        if let Some(edges) = self.edges_at(x, y) {
            self.window.pull(edges);
        } else if title {
            if self.title_before.take().is_some_and(|then| then.elapsed() < DOUBLE) {
                self.window.maximize(!self.window.filled());
            } else {
                self.title_pressed = Some((x, y));
                self.title_before = Some(Instant::now());
            }
        } else if let Some((id, true, role)) = spot {
            self.hands.held = Some(id);
            self.dirty = true;
            match role {
                Role::Mouse => {
                    let handle = self.layout.handle;
                    self.grabbed = Some(if handle.has(x, y) { y - handle.y } else { handle.h / 2 });
                    self.moved(x, y);
                }
                Role::Field => {
                    self.focus(Some(id));
                    self.place_caret(id, x, false);
                }
                Role::Tab(_) => {
                    self.focus(Some(id));
                    self.use_it(id);
                }
                _ if matches!(id, Id::Minimize | Id::Maximize | Id::Close | Id::LeaveSign) => {}
                _ => self.focus(Some(id)),
            }
        }
    }

    fn released(&mut self, code: u16, over: Option<Id>) {
        self.dirty |= self.pad.down && self.pad.button(code, false);
        if code != LEFT {
            return;
        }
        self.title_pressed = None;
        self.grabbed = None;
        if let Some(id) = self.hands.held.take() {
            self.dirty = true;
            if over == Some(id) && !matches!(id, Id::Page(_)) && self.scene.spot(id).is_some_and(|s| s.enabled) {
                self.use_it(id);
            }
        }
    }

    // ---- scrolling ----

    fn scroll_most(&self) -> i32 {
        if let Some(Dialog::Licenses(..) | Dialog::Welcome(..)) = self.dialog { self.layout.dialog_most } else { self.layout.most }
    }

    fn scroll_to(&mut self, place: i32) {
        let place = place.clamp(0, self.scroll_most());
        match &mut self.dialog {
            Some(Dialog::Licenses(_, first) | Dialog::Welcome(_, first)) => *first = place,
            Some(_) => {}
            None => self.scroll[self.page as usize] = place,
        }
        self.dirty = true;
    }

    /// A line is so many pixels of a page, while the licenses are counted in lines.
    fn line(&self) -> i32 {
        if let Some(Dialog::Licenses(..)) = self.dialog { 1 } else { self.theme.font(false) }
    }

    fn scroll_by(&mut self, lines: i32) {
        self.scroll_to(self.scrolled() + lines * self.line());
    }

    /// Where the page is that shows, or what is in front of it.
    fn scrolled(&self) -> i32 {
        if let Some(Dialog::Licenses(_, place) | Dialog::Welcome(_, place)) = self.dialog { place } else { self.scroll[self.page as usize] }
    }

    /// Touchpads and fine wheels turn by small parts of a step, which add up.
    fn wheel(&mut self, steps: f64) {
        let field = self.hands.hover.filter(|id| self.hands.focus == Some(*id) && self.fields.get(id).is_some_and(Field::is_number));
        let field = field.filter(|id| self.scene.spot(*id).is_some_and(|s| s.enabled));
        self.turned += steps * if field.is_some() { 1.0 } else { 3.0 * self.line() as f64 };
        let whole = (self.turned + self.turned.signum() * 1e-6).trunc(); // ten tenths are a little less than one
        self.turned -= whole;
        match field {
            _ if whole == 0.0 => {}
            Some(id) => self.step(id, -whole as i64),
            None => self.scroll_to(self.scrolled() + whole as i32),
        }
    }

    // ---- the keyboard ----

    /// Gives the keyboard to another part.
    pub fn focus(&mut self, id: Option<Id>) {
        if self.hands.focus != id
            && let Some(field) = self.hands.focus.and_then(|old| self.fields.get_mut(&old))
        {
            field.settle();
        }
        self.hands.focus = id;
        self.dirty = true;
        self.tell();
    }

    /// What Tab goes through. Of a group only the chosen one.
    fn stops(&self) -> Vec<Id> {
        let mut all: Vec<Id> = vec![];
        for spot in self.scene.spots.iter().filter(|s| s.enabled && s.role != Role::Mouse && !matches!(s.id, Id::Minimize | Id::Maximize | Id::Close | Id::LeaveSign)) {
            let chosen = matches!(spot.role, Role::Radio(true) | Role::Tab(true));
            match spot.id.group().and_then(|group| all.iter().position(|other| other.group() == Some(group))) {
                Some(place) if chosen => all[place] = spot.id,
                Some(_) => {}
                None => all.push(spot.id),
            }
        }
        all
    }

    fn next(&mut self, back: bool) {
        let all = self.stops();
        if all.is_empty() {
            return;
        }
        let same = |a: Id, b: Id| a == b || a.group().is_some() && a.group() == b.group();
        let now = self.hands.focus.and_then(|id| all.iter().position(|other| same(*other, id)));
        let next = match now {
            Some(n) => (n + if back { all.len() - 1 } else { 1 }) % all.len(),
            None => 0,
        };
        self.focus(Some(all[next]));
        if let Some(field) = self.fields.get_mut(&all[next]) {
            field.select_all();
        }
        self.reveal(all[next]);
    }

    /// Scrolls so that a part shows.
    pub fn reveal(&mut self, id: Id) {
        let Some(spot) = self.scene.spot(id).filter(|s| s.clip == self.layout.view) else { return };
        let (at, view, room) = (spot.at, self.layout.view, self.theme.u(12));
        let now = self.scrolled();
        if at.y < view.y + room {
            self.scroll_to(now + at.y - view.y - room);
        } else if at.bottom() > view.bottom() - room {
            self.scroll_to(now + at.bottom() - view.bottom() + room);
        }
    }

    /// The next one of a group.
    fn go_through(&mut self, group: u8, by: i32) {
        let all: Vec<Id> = self.scene.spots.iter().filter(|s| s.enabled && s.id.group() == Some(group)).map(|s| s.id).collect();
        let Some(now) = all.iter().position(|id| Some(*id) == self.hands.focus) else { return };
        let next = now as i32 + by;
        let next = if group == 0 { next.clamp(0, all.len() as i32 - 1) } else { next.rem_euclid(all.len() as i32) } as usize;
        if next != now {
            self.focus(Some(all[next]));
            self.use_it(all[next]);
            self.reveal(all[next]);
        }
    }

    fn step(&mut self, id: Id, by: i64) {
        if let Some(field) = self.fields.get_mut(&id).filter(|field| field.is_number()) {
            field.set((field.value() as i64 + by).clamp(field.least as i64, field.most as i64) as u32);
            field.select_all();
            self.recount();
        }
    }

    fn key(&mut self, key: Key) {
        if self.dialog.is_none() && self.hands.focus == Some(Id::Pad) && self.page == 1 && self.pad.awaits(key.code) {
            // Tab may be the key that is tested, so this comes before everything else
            if !key.again {
                self.dirty |= self.pad.key(key.code, key.down);
            }
            return;
        }
        let asked = !self.control.running() && self.dialog.as_ref().is_some_and(Dialog::is_question);
        if key.code == self.control.hotkey.code && !key.down {
            self.let_go_here();
        }
        let hotkey = &self.control.hotkey;
        if !asked && key.code == hotkey.code && (hotkey.lone() || key.mods == hotkey.mods) {
            if self.types_hotkey() {
                // it is a letter of the name that is typed just now
            } else {
                if key.down && !key.again {
                    self.pressed_here();
                }
                return;
            }
        }
        let switch = self.profiles.all.iter().find(|one| one.key.as_ref().is_some_and(|own| own.code == key.code && (own.lone() || key.mods == own.mods))).map(|one| one.number);
        if let Some(number) = switch.filter(|_| !asked && !matches!(self.dialog, Some(Dialog::Name(..)))) {
            if key.down && !key.again {
                self.change_to(number);
            }
            return;
        }
        if self.answer(&key) || !key.down {
            return;
        }
        self.dirty = true;
        let (sign, ctrl) = (key.sign.0, key.mods.has(CTRL));
        match self.dialog {
            Some(Dialog::Message(_)) if leaves(key.sign) => {
                if !key.again {
                    self.leave();
                }
                return;
            }
            Some(Dialog::Licenses(..)) => {
                match sign {
                    TO_LEFT => self.use_it(Id::Own(true)),
                    TO_RIGHT => self.use_it(Id::Own(false)),
                    UP => self.scroll_by(-1),
                    DOWN => self.scroll_by(1),
                    PAGE_UP => self.scroll_by(-20),
                    PAGE_DOWN => self.scroll_by(20),
                    HOME => self.scroll_to(0),
                    END => self.scroll_to(i32::MAX),
                    _ if leaves(key.sign) && !key.again => self.leave(),
                    _ => {}
                }
                return;
            }
            // it has parts to use like a page
            Some(Dialog::Welcome(..)) => {
                match sign {
                    ESCAPE => self.leave(),
                    TAB | LEFT_TAB => self.next(key.mods.has(SHIFT) || sign == LEFT_TAB),
                    _ => self.key_for_part(&key, sign, ctrl),
                }
                return;
            }
            Some(Dialog::Name(..)) => {
                match sign {
                    ESCAPE => self.leave(),
                    TAB | LEFT_TAB => self.next(key.mods.has(SHIFT) || sign == LEFT_TAB),
                    RETURN | PAD_ENTER if self.hands.focus == Some(Id::Name) => self.take_name(),
                    _ => self.key_for_part(&key, sign, ctrl),
                }
                return;
            }
            Some(Dialog::Sure(_)) => {
                match sign {
                    ESCAPE => self.leave(),
                    TAB | LEFT_TAB | TO_LEFT | TO_RIGHT => self.next(false), // there are two
                    _ => self.key_for_part(&key, sign, ctrl),
                }
                return;
            }
            Some(_) => return,
            None => {}
        }
        match sign {
            TAB | LEFT_TAB if ctrl => self.turn_page(key.mods.has(SHIFT) || sign == LEFT_TAB),
            PAGE_UP | PAGE_DOWN if ctrl => self.turn_page(sign == PAGE_UP),
            TAB | LEFT_TAB => self.next(key.mods.has(SHIFT) || sign == LEFT_TAB),
            _ => self.key_for_part(&key, sign, ctrl),
        }
    }

    fn turn_page(&mut self, back: bool) {
        self.open_page((self.page + if back { 3 } else { 1 }) % 4);
        self.focus(Some(Id::Page(self.page)));
    }

    fn key_for_part(&mut self, key: &Key, sign: u32, ctrl: bool) {
        let focus = self.hands.focus.and_then(|id| self.scene.spot(id)).filter(|s| s.enabled).map(|s| s.id);
        if let Some(id) = focus.filter(|id| self.fields.contains_key(id)) {
            self.edit(id, key, sign, ctrl);
            return;
        }
        let by = match sign {
            UP | TO_LEFT => -1,
            DOWN | TO_RIGHT => 1,
            _ => 0,
        };
        match (focus, sign) {
            (Some(id), 0x20 | RETURN | PAD_ENTER) if !key.again && id != Id::Pad => self.use_it(id),
            (_, PAGE_UP) => self.scroll_by(-10),
            (_, PAGE_DOWN) => self.scroll_by(10),
            (_, HOME) => self.scroll_to(0),
            (_, END) => self.scroll_to(i32::MAX),
            (Some(id), _) if by != 0 && id.group().is_some() => self.go_through(id.group().unwrap_or(0), by),
            (_, UP | DOWN) => self.scroll_by(3 * by),
            _ => {}
        }
    }

    fn edit(&mut self, id: Id, key: &Key, sign: u32, ctrl: bool) {
        let steps = match sign {
            UP => 1,
            DOWN => -1,
            PAGE_UP => 10,
            PAGE_DOWN => -10,
            _ => 0,
        };
        if steps != 0 {
            self.step(id, steps);
            return;
        }
        let letters = &self.theme.letters;
        let letter = key.letter.filter(|c| !ctrl && !c.is_control() && letters.has(*c));
        let Some(field) = self.fields.get_mut(&id) else { return };
        let (select, (from, to)) = (key.mods.has(SHIFT), field.selected());
        match (sign, char::from_u32(sign)) {
            (TO_LEFT, _) => field.move_to(if from < to && !select { from } else { field.beside(false) }, select),
            (TO_RIGHT, _) => field.move_to(if from < to && !select { to } else { field.beside(true) }, select),
            (HOME, _) => field.move_to(0, select),
            (END, _) => field.move_to(usize::MAX, select),
            (BACKSPACE, _) => field.erase(false),
            (DELETE, _) => field.erase(true),
            (_, Some('a')) if ctrl => field.select_all(),
            (_, Some('c' | 'x')) if ctrl && from < to => {
                let text = field.text[from..to].to_string();
                if sign == 'x' as u32 {
                    field.insert("");
                }
                self.window.copy(&text);
            }
            (_, Some('v')) if ctrl => self.window.paste(),
            _ => {
                if let Some(letter) = letter {
                    field.insert(&letter.to_string());
                }
            }
        }
        self.recount();
    }

    // ---- screen readers ----

    pub fn obey(&mut self, wish: Wish) {
        let find = |n: u64| self.scene.spots.iter().find(|s| number_of(s.id) == n && s.enabled).map(|s| s.id);
        match wish {
            Wish::Look => {}
            Wish::Use(n) => {
                if let Some(id) = find(n) {
                    self.focus(Some(id));
                    self.use_it(id);
                }
            }
            Wish::Focus(n) => {
                if let Some(id) = find(n) {
                    self.focus(Some(id));
                    self.reveal(id);
                }
            }
            Wish::Set(n, value) => {
                if let Some(field) = find(n).and_then(|id| self.fields.get_mut(&id)).filter(|field| field.is_number()) {
                    field.set(value.clamp(0.0, 1e9) as u32);
                    self.recount();
                }
            }
            Wish::Write(n, text) => {
                if let Some(field) = find(n).and_then(|id| self.fields.get_mut(&id)) {
                    if let Some(most) = field.letters {
                        *field = Field::name(&text.chars().filter(|c| !c.is_control()).take(most).collect::<String>(), most);
                    } else if let Ok(value) = text.trim().parse::<f64>() {
                        field.set(value.clamp(0.0, 1e9) as u32);
                    }
                    self.recount();
                }
            }
        }
    }
}
