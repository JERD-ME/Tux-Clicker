//! What the window knows and does. How it looks is in pages.rs, and what the user does to it in input.rs.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};

use super::{Ends, Id, Pace};
use super::canvas::{Canvas, Rect};
use super::dialogs::{Dialog, TOUR, Wish};
use super::logo::Logo;
use super::pad::Pad;
use super::pages::{Layout, ROUND};
use super::profiles::Profiles;
use super::reader::{Reader, Value};
use super::scene::{self, Field, Hands, Scene};
use super::slots::{LONGEST_WAIT, OTHER, Slots, Target};
use super::theme::{Ink, Theme};
use super::window::Window;
use crate::base::{Msg, Post, Res, Trouble, hold};
use crate::clicks::{How, Plan};
use crate::codes::{EXTRA, LEFT, MIDDLE, Mods, RIGHT, SIDE};
use crate::control::{Control, Switching};
use crate::desk;
use crate::hotkey::{Hold, Hotkey, Press};
use crate::menu_entry::Entry;
use crate::settings::{Kept, SharedKept};
use crate::sounds::{self, Sound};
use crate::system::{self, Way};
use crate::updates::{self, Answer, Release};
use crate::words::{self, Words};
use crate::x11::XTest;
use crate::{carry, logs, menu_entry, renew};

const DELAY: f64 = 3.0; // seconds between the button Start and the first click, to point at the target
const TICK: Duration = Duration::from_millis(100);
const BEAT: Duration = Duration::from_millis(60); // between Tux's flipper up and down
const HEARING: Duration = Duration::from_millis(250); // so long after a key came to our window, the desktop must have told us of it too
const SAME: Duration = Duration::from_millis(1000);
const LET_GO: f64 = 0.02; // seconds in which every program has noticed that a button was let go
const COPIED: Duration = Duration::from_secs(2); // so long a button says that it has copied something
const LOOK_AGAIN: Duration = Duration::from_secs(3600); // between two looks whether a day has gone by

/// The mouse buttons that can be held down for the clicks. Others would have no name that people know.
pub const HOLD: [u16; 5] = [LEFT, MIDDLE, RIGHT, SIDE, EXTRA];

const FARTHEST: u32 = i16::MAX as u32; // pixels that X11 can count

/// The numbers to type: what they are called in the settings, the least, the most, the usual one, and words for screen readers.
pub const NUMBERS: [(Id, &str, u32, u32, i64, &str); 16] = [
    (Id::Hours, "hours", 0, 99, 0, later!("Hours")),
    (Id::Minutes, "minutes", 0, 59, 0, later!("Minutes")),
    (Id::Seconds, "seconds", 0, 59, 0, later!("Seconds")),
    (Id::Millis, "milliseconds", 0, 999, 100, later!("Milliseconds")),
    (Id::Rate, "rate", 1, 99999, 10, later!("Clicks or key presses per second")),
    (Id::Vary, "vary", 0, 60000, 0, later!("Milliseconds that the time may vary")),
    (Id::Count, "count", 1, 9999999, 100, later!("Number of times")),
    (Id::EndHours, "end-hours", 0, 99, 0, later!("Hours until it stops")),
    (Id::EndMinutes, "end-minutes", 0, 59, 5, later!("Minutes until it stops")),
    (Id::EndSeconds, "end-seconds", 0, 59, 0, later!("Seconds until it stops")),
    (Id::RestAfter, "rest-after", 1, 9999999, 10, later!("Number of times until a pause")),
    (Id::RestSeconds, "rest-seconds", 0, 99999, 5, later!("Seconds of the pause")),
    (Id::RestMillis, "rest-milliseconds", 0, 999, 0, later!("Milliseconds of the pause")),
    (Id::HoldDelay, "hold-delay", 20, 5000, 50, later!("Milliseconds until a button that is held down clicks")),
    (Id::SpotX, "X", 0, FARTHEST, 0, later!("X of the spot, in pixels")),
    (Id::SpotY, "Y", 0, FARTHEST, 0, later!("Y of the spot, in pixels")),
];

/// What is known about new versions of the app.
#[derive(Default)]
pub struct News {
    /// GitHub is being asked. by_hand: the user has pressed the button.
    pub asking: bool,
    pub by_hand: bool,
    /// What to tell the user about the last answer, or nothing.
    pub said: Words,
    pub newer: Option<Release>,
    /// To ask once a day without the button, and to put what is newer in the place of this file.
    pub daily: bool,
    next: Option<Instant>,
    /// It has looked by itself since the start.
    looked: bool,
    /// The user has asked for the newer version, not only whether there is one.
    wanted: bool,
    /// This release is being downloaded.
    pub coming: Option<Release>,
    /// This version is in the place of our file, and waits for the next start.
    pub placed: Option<String>,
    /// Why the newer one couldn't be put there.
    pub trouble: Words,
}

/// What the threads that click have to know about the window.
#[derive(Default)]
pub struct Shared {
    /// The pointer is over the window: no clicks then, so that Stop can be pressed by hand.
    under: AtomicBool,
    on_pad: AtomicBool,
    /// The window has the keyboard: no keys then, or they would press our own buttons.
    active: AtomicBool,
    pad_active: AtomicBool,
    /// Whether keys get pressed, and whether mouse buttons do. A sequence can have both.
    keys: AtomicBool,
    buttons: AtomicBool,
    sent: AtomicU64,
    heard: AtomicU64,
}

impl Shared {
    /// Whether the pointer is over this app itself, but not where it wants clicks.
    fn over_ours(&self) -> bool {
        self.under.load(SeqCst) && !self.on_pad.load(SeqCst)
    }

    /// Whether a click or a key would hit this app itself.
    fn blocked(&self) -> bool {
        let key = self.keys.load(SeqCst) && self.active.load(SeqCst) && !self.pad_active.load(SeqCst);
        key || self.buttons.load(SeqCst) && self.over_ours()
    }

    /// While the test pad is clicked as fast as possible: whether the window has yet to work through the last burst.
    fn behind(&self, post: &Post) -> bool {
        if !(self.keys.load(SeqCst) && self.pad_active.load(SeqCst) || self.buttons.load(SeqCst) && self.on_pad.load(SeqCst)) {
            return false;
        }
        if self.sent.load(SeqCst) != self.heard.load(SeqCst) {
            return true;
        }
        self.sent.fetch_add(1, SeqCst);
        post.send(Msg::Beat);
        false
    }
}

/// What this key writes, if that is a letter.
fn letter(key: &Hotkey) -> Option<String> {
    let letter = if key.key == "Space" { " ".into() } else { key.key.to_lowercase() };
    (key.mods == Mods(0) && letter.chars().count() == 1).then_some(letter)
}

pub struct App {
    pub window: Box<dyn Window>,
    pub control: Control,
    pub theme: Theme,
    pub over: bool,
    shared: Arc<Shared>,
    reader: Reader,
    pub post: Post,

    // what the user has set
    pub page: u8,
    pub fields: HashMap<Id, Field>,
    pub profiles: Profiles,
    pub slots: Slots,
    pub pace: Pace,
    /// As it was chosen. Not everything can be pressed twice, see how().
    pub how: How,
    pub ends: Ends,
    pub rests: bool,
    pub place: bool,
    /// The mouse button to hold down for the clicks, if they go with one.
    pub hold_button: u16,

    // what goes on
    pub can_sound: bool,
    /// The clicks were going on when we last looked.
    going: bool,
    /// When the desktop was asked how it looks.
    asked: Instant,
    /// Ticks until the spot is taken, or 0.
    pub picking: u32,
    seen: VecDeque<(Instant, u64)>,
    pub speed: f64,
    pub pad: Pad,
    /// While something runs: whether Tux's flipper is down.
    pub down: bool,
    pub dialog: Option<Dialog>,
    /// The way to the program that a menu entry would start, what entry there is, and what went wrong with it.
    pub program: String,
    pub entry: Entry,
    pub menu_error: Words,
    pub news: News,
    /// The settings are being saved or loaded, for which the desktop asks for a file.
    pub carrying: bool,
    /// What came of that.
    pub carried: Words,
    /// What had the keyboard before a box came in front of it.
    pub before: Option<Id>,
    /// The button that has copied something, and when. It says so for a moment.
    pub copied: Option<(Id, Instant)>,
    /// To scroll to this part as soon as it is there.
    wanted: Option<Id>,
    /// The hotkey came to our window at this time, and the desktop hasn't told us of it yet.
    unheard: Option<Instant>,
    heard: Option<Instant>,
    /// The window took the hotkey for itself.
    helped: Option<Instant>,
    /// The hotkey is held down in our window.
    down_here: bool,
    /// The clicks go on only while the hotkey is held down. That makes no sounds, because it can be many times a second.
    quiet: bool,

    // the hands of the user
    pub hands: Hands,
    pub at: Option<(i32, i32)>,
    pub grabbed: Option<i32>,
    pub title_pressed: Option<(i32, i32)>,
    pub title_before: Option<Instant>,
    /// What the pointer looks like, and the scale for which that was said.
    pub cursor: Option<(super::pointer::Shape, i32)>,

    // the picture
    canvas: Canvas,
    logo: Logo,
    pub scene: Scene,
    pub layout: Layout,
    pub scroll: [i32; 4],
    /// What the wheel was turned and nothing has moved for yet.
    pub turned: f64,
    /// Something may look different now.
    pub dirty: bool,
    /// Everything has to be drawn.
    pub whole: bool,
    next_tick: Instant,
    next_beat: Instant,
}

impl App {
    pub fn new(window: Box<dyn Window>, theme: Theme, post: Post) -> App {
        let shared = Arc::new(Shared::default());
        let blocked = {
            let shared = shared.clone();
            Arc::new(move || shared.blocked())
        };
        let behind = {
            let (shared, post) = (shared.clone(), post.clone());
            Arc::new(move || shared.behind(&post))
        };
        let ours = {
            let shared = shared.clone();
            Arc::new(move || shared.over_ours())
        };
        let control = Control::new(post.clone(), blocked, behind, ours);
        let now = Instant::now();
        let mut app = App {
            window,
            control,
            theme,
            over: false,
            shared,
            reader: Reader::new(post.clone()),
            post,
            page: 0,
            fields: HashMap::new(),
            profiles: Profiles::load(&Kept::of(&[])),
            slots: Slots::default(),
            pace: Pace::Time,
            how: How::Once,
            ends: Ends::Never,
            rests: false,
            place: false,
            hold_button: LEFT,
            can_sound: sounds::possible(),
            going: false,
            asked: now,
            picking: 0,
            seen: VecDeque::new(),
            speed: 0.0,
            pad: Pad::new(),
            down: false,
            dialog: None,
            program: menu_entry::program(),
            entry: Entry::default(),
            menu_error: Words::default(),
            news: News::default(),
            carrying: false,
            carried: Words::default(),
            before: None,
            copied: None,
            wanted: None,
            unheard: None,
            heard: None,
            helped: None,
            down_here: false,
            quiet: false,
            hands: Hands::default(),
            at: None,
            grabbed: None,
            title_pressed: None,
            title_before: None,
            cursor: None,
            canvas: Canvas::new(1, 1),
            logo: Logo::default(),
            scene: Scene::default(),
            layout: Layout::default(),
            scroll: [0; 4],
            turned: 0.0,
            dirty: true,
            whole: true,
            next_tick: now,
            next_beat: now,
        };
        renew::tidy();
        menu_entry::renew_icon();
        app.look_at_menu();
        app.read_plan();
        app.recount();
        app.control.look();
        app.read_daily();
        desk::watch(app.post.clone());
        if !app.theme.welcomed {
            app.show_tour();
        }
        app
    }

    /// Whether there is an entry in the app menu, and for which file.
    fn look_at_menu(&mut self) {
        self.program = menu_entry::program();
        self.entry = menu_entry::look();
    }

    /// Whether to look for new versions by itself, which it does unless the user turned that off.
    fn read_daily(&mut self) {
        self.news.daily = hold(&self.theme.kept).get("updates-daily") != "no";
        self.news.next = self.news.daily.then(Instant::now);
    }

    // ---- the plan ----

    /// Takes it out of the settings.
    fn read_plan(&mut self) {
        let kept = hold(&self.control.kept);
        self.profiles = Profiles::load(&kept);
        let name = self.fields.remove_entry(&Id::Name); // it may be typed just now
        self.fields = NUMBERS.iter().map(|(id, name, least, most, usual, _)| (*id, Field::new(kept.number(name, *usual), *least, *most))).chain(name).collect();
        let on = |name: &str| kept.number(name, 0) == 1;
        self.slots = Slots::load(&kept, &self.hotkeys());
        self.how = if on("held") { How::Held } else if on("double") { How::Twice } else { How::Once };
        self.ends = [Ends::Never, Ends::Count, Ends::Time].into_iter().find(|one| *one as i64 == kept.number("ends", 0)).unwrap_or_default();
        self.pace = if on("flat-out") { Pace::Flood } else if on("by-rate") { Pace::Rate } else { Pace::Time };
        (self.rests, self.place) = (on("rests"), on("place"));
        self.hold_button = HOLD.into_iter().find(|code| i64::from(*code) == kept.number("hold-button", 0)).unwrap_or(LEFT);
        let when = kept.number("while-down", 0) as u8;
        drop(kept);
        self.set_when(when);
        self.read_waits();
        self.tell_switches();
    }

    /// How long the clicks go on, see Id::When.
    fn set_when(&mut self, when: u8) {
        self.control.set_hold(match when {
            1 => Hold::Key,
            2 => Hold::Button(self.hold_button),
            _ => Hold::Never,
        });
    }

    /// Makes a field for the time of each step.
    pub fn read_waits(&mut self) {
        self.fields.retain(|id, _| !matches!(id, Id::Wait(_)));
        self.fields.extend(self.slots.steps.iter().enumerate().map(|(n, step)| (Id::Wait(n as u8), Field::new(step.wait as i64, 0, LONGEST_WAIT))));
    }

    /// The keys that start, stop and switch.
    pub fn hotkeys(&self) -> Vec<u16> {
        std::iter::once(self.control.hotkey.code).chain(self.profiles.all.iter().filter_map(|one| one.key.as_ref()).map(|key| key.code)).collect()
    }

    pub fn number(&self, id: Id) -> u32 {
        self.fields.get(&id).map_or(0, Field::value)
    }

    /// Whether the clicks come as fast as possible.
    pub fn flood(&self) -> bool {
        self.pace == Pace::Flood
    }

    /// Seconds between two clicks, as typed.
    pub fn interval(&self) -> f64 {
        if self.pace == Pace::Rate {
            return 1.0 / self.number(Id::Rate).max(1) as f64;
        }
        self.number(Id::Hours) as f64 * 3600.0 + self.number(Id::Minutes) as f64 * 60.0 + self.number(Id::Seconds) as f64 + self.number(Id::Millis) as f64 / 1000.0
    }

    /// The shortest time between two clicks that arrives complete.
    pub fn shortest(&self) -> f64 {
        self.control.fastest * if self.how() == How::Twice { 2.0 } else { 1.0 }
    }

    /// Seconds after which the clicks end, as typed.
    pub fn end_time(&self) -> f64 {
        self.number(Id::EndHours) as f64 * 3600.0 + self.number(Id::EndMinutes) as f64 * 60.0 + self.number(Id::EndSeconds) as f64
    }

    /// What gets pressed, one after the other.
    pub fn outputs(&self) -> Vec<Press> {
        self.slots.outputs()
    }

    /// Whether the clicks go to one spot, which only X11 can do.
    pub fn fixed(&self) -> bool {
        self.place && self.control.there(true).contains(&Way::X11)
    }

    /// Whether there can be double clicks: only with a single button, and with a time to keep.
    pub fn can_double(&self) -> bool {
        !self.flood() && !self.slots.in_turn && !self.slots.turns().has_key()
    }

    /// How it is pressed, as far as that is possible.
    pub fn how(&self) -> How {
        if self.how == How::Twice && !self.can_double() { How::Once } else { self.how }
    }

    /// When it ends. What is held down is pressed only once.
    pub fn ends(&self) -> Ends {
        if self.how() == How::Held && self.ends == Ends::Count { Ends::Never } else { self.ends }
    }

    /// Why the plan makes no sense, so that it can't start.
    pub fn missing(&self) -> Option<&'static str> {
        if self.how() != How::Held && !self.flood() && self.interval() == 0.0 && self.slots.needs_time() {
            Some(later!("The time between two clicks is 0. It has to be at least 1 ms."))
        } else if self.ends() == Ends::Time && self.end_time() == 0.0 {
            Some(later!("The time after which it stops is 0. It has to be at least 1 s."))
        } else {
            None
        }
    }

    /// Something of the plan was changed: keep it.
    pub fn recount(&mut self) {
        for (n, step) in self.slots.steps.iter_mut().enumerate() {
            step.wait = self.fields.get(&Id::Wait(n as u8)).map_or(step.wait, Field::value);
        }
        let mut kept = hold(&self.control.kept);
        for (id, name, ..) in NUMBERS {
            kept.set(name, self.number(id));
        }
        self.slots.save(&mut kept);
        let when = match self.control.hold() {
            Hold::Never => 0,
            Hold::Key => 1,
            Hold::Button(_) => 2,
        };
        kept.set("while-down", when);
        kept.set("hold-button", self.hold_button);
        for (name, on) in [("double", self.how == How::Twice), ("held", self.how == How::Held), ("rests", self.rests), ("place", self.place), ("flat-out", self.flood()), ("by-rate", self.pace == Pace::Rate)] {
            kept.set(name, on as u8);
        }
        kept.set("ends", self.ends as u8);
        self.profiles.save(&mut kept);
        drop(kept);
        let turns = self.slots.turns();
        self.shared.keys.store(turns.has_key(), SeqCst);
        self.shared.buttons.store(turns.has_button(), SeqCst);
        (self.control.output, self.control.how) = (turns, self.how());
        self.control.hold_delay = Duration::from_millis(self.number(Id::HoldDelay).into());
        self.pad.awaited = self.outputs().into_iter().filter(Press::is_key).collect();
        self.dirty = true;
    }

    fn plan(&self, delay: f64) -> Plan {
        let (held, rest) = (self.how() == How::Held, self.number(Id::RestSeconds) as f64 + self.number(Id::RestMillis) as f64 / 1000.0);
        Plan {
            interval: if self.flood() { 0.0 } else { self.interval() },
            vary: if self.flood() { 0.0 } else { self.number(Id::Vary) as f64 / 1000.0 },
            turns: self.slots.turns(),
            how: self.how(),
            count: if self.ends() == Ends::Count { self.number(Id::Count) as u64 } else { 0 },
            time: if self.ends() == Ends::Time { self.end_time() } else { 0.0 },
            rest: (self.rests && !held && rest > 0.0).then(|| (self.number(Id::RestAfter) as u64, rest)),
            spot: self.fixed().then(|| (self.number(Id::SpotX) as i32, self.number(Id::SpotY) as i32)),
            delay,
        }
    }

    /// while_down: only as long as the hotkey or the mouse button is held down.
    fn begin(&mut self, delay: f64, while_down: bool) {
        if let Some(why) = self.missing() {
            self.control.failures.push(why.into());
        } else {
            self.seen.clear();
            self.speed = 0.0;
            self.quiet = while_down && !self.control.armed();
            self.control.start(self.plan(delay), while_down);
        }
        self.dirty = true;
    }

    /// called: another start of the app wants it, such as one by a key of the user's desktop.
    pub fn toggle(&mut self, delay: f64, called: bool) {
        self.dirty = true;
        if self.control.is_on() {
            self.control.stop();
            return;
        }
        self.control.called = called;
        if let Hold::Button(_) = self.control.hold() {
            match self.missing() {
                Some(why) => self.control.failures.push(why.into()),
                None => self.control.arm(),
            }
        } else {
            self.begin(delay, false);
        }
    }

    // ---- profiles ----

    /// Has the hotkeys of the profiles listened for.
    fn tell_switches(&mut self) {
        let all = self.profiles.all.iter().filter_map(|one| Some(Switching { what: one.number, name: one.name.clone(), key: one.key.clone()? })).collect();
        self.control.set_switches(all);
    }

    /// Does something to the profiles, and takes over what comes of it. The clicks end, because they belong to the settings of before.
    fn with_profiles<T>(&mut self, what: impl FnOnce(&mut Profiles, &mut Kept) -> T) -> T {
        self.control.stop();
        self.picking = 0;
        let mut kept = hold(&self.control.kept);
        let result = what(&mut self.profiles, &mut kept);
        self.profiles.save(&mut kept);
        drop(kept);
        self.read_plan();
        self.recount();
        result
    }

    /// Takes the settings of this profile. No: there is none, or it is in use already.
    pub fn switch_to(&mut self, number: u32) -> bool {
        if number == self.profiles.now || self.profiles.get(number).is_none() {
            return false;
        }
        if let Some(Dialog::Press(..)) = self.dialog {
            self.leave(); // it asks about a key of the profile that was in use
        }
        logs::note("Another profile is in use now");
        self.with_profiles(|all, kept| all.switch(number, kept))
    }

    /// The same with a sound, for whoever doesn't look at the window.
    pub fn change_to(&mut self, number: u32) {
        if self.switch_to(number) {
            self.going = false; // one sound is enough
            self.sound(Sound::Switch);
        }
    }

    /// The hotkey of this profile was pressed, whichever window is in front.
    fn switched(&mut self, number: u32) {
        let Some(one) = self.profiles.get(number) else { return };
        if let Some(key) = one.key.clone().filter(|key| self.types(key)) {
            if self.control.keeps_switch(number) {
                self.type_letter(&key);
            }
            return;
        }
        if self.dialog.as_ref().is_some_and(Dialog::is_question) {
            if matches!(self.dialog, Some(Dialog::Switch(asked, _)) if asked == number) {
                return self.leave(); // the same key again
            }
            let key = one.key.as_ref().map(Hotkey::shown).unwrap_or_default();
            return self.say_in_dialog(say!("{key} switches to the profile {name}. Take another key.", key = key, name = one.name));
        }
        self.change_to(number);
    }

    /// Gives a profile another name. None: makes a new one.
    pub fn name_profile(&mut self, number: Option<u32>, name: String) {
        self.with_profiles(|all, kept| match number.map(|number| all.get_mut(number)) {
            Some(Some(one)) => one.name = name,
            Some(None) => {}
            None => all.add(name, kept),
        });
    }

    pub fn forget_profile(&mut self, number: u32) {
        self.with_profiles(|all, kept| all.remove(number, kept));
    }

    pub fn set_switch(&mut self, number: u32, key: Option<Hotkey>) {
        self.with_profiles(|all, _| {
            if let Some(one) = all.get_mut(number) {
                one.key = key;
            }
        });
    }

    // ---- what the other threads say ----

    pub fn message(&mut self, message: Msg) {
        if let Msg::Beat = message {
            self.shared.heard.fetch_add(1, SeqCst);
            return;
        }
        self.dirty = true;
        match message {
            Msg::Done(what) => {
                what(&mut self.control);
                self.look_at_menu(); // the desktop may have wanted an entry for it
            }
            Msg::Pressed(way, first) => {
                self.control.was_heard(way, first);
                if first {
                    self.pressed();
                }
            }
            Msg::Held(true) => self.begin_held(),
            Msg::Held(false) => self.control.end_clicks(),
            Msg::ButtonFailed(e) => self.control.button_failed(e),
            Msg::Switch(number) => self.switched(number),
            Msg::KeyLost(id) => self.control.key_gone(id),
            Msg::Over(id, error) => self.control.run_over(id, error),
            Msg::Call(wish, with, done) => {
                let mut heard = true;
                match wish.as_str() {
                    "show" => self.window.raise(&with),
                    "profile" => match self.profiles.find(&with) {
                        Some(number) => self.change_to(number),
                        None => heard = false,
                    },
                    _ if wish == "toggle" || (wish == "start") != self.control.is_on() => self.toggle(0.0, true),
                    _ => {}
                }
                let _ = done.send(heard);
            }
            Msg::Reader(wish) => self.obey(wish),
            Msg::Desk(desk) => self.dress(*desk),
            Msg::News(answer, by_hand) => self.learn_news(answer, by_hand),
            Msg::Renewed(version, done) => self.renewed(version, done),
            Msg::Carried(news) => self.carried(news),
            Msg::End => self.over = true,
            Msg::KeyChanged | Msg::Beat => {}
        }
    }

    /// The hotkey was pressed, whichever window is in front.
    fn pressed(&mut self) {
        self.unheard = None;
        self.heard = Some(Instant::now());
        if self.types_hotkey() {
            if self.control.keeps_key() {
                self.type_letter(&self.control.hotkey.clone());
            }
        } else if self.helped.take().is_none_or(|then| then.elapsed() > SAME) && !self.control.while_down() {
            self.start_or_stop();
        }
    }

    /// The hotkey came to our own window. Desktops keep it for themselves while they listen for it, so either nobody does, or it doesn't work as it should.
    pub fn pressed_here(&mut self) {
        self.down_here = true;
        if !self.control.listens() {
            if self.control.while_down() {
                self.control.key_here(true);
            } else {
                self.helped = Some(Instant::now());
                self.start_or_stop();
            }
        } else if self.control.ought_to_hear() && self.heard.is_none_or(|then| then.elapsed() > HEARING) {
            self.unheard = Some(Instant::now());
        }
    }

    /// The hotkey was let go in our own window, or the window has the keyboard no more.
    pub fn let_go_here(&mut self) {
        if std::mem::take(&mut self.down_here) && self.control.while_down() {
            self.control.key_here(false);
        }
    }

    fn start_or_stop(&mut self) {
        if self.control.is_on() || !self.answered_by_hotkey() {
            self.toggle(0.0, false);
        }
        self.dirty = true;
    }

    /// The hotkey or the mouse button is held down, and the clicks go on as long as it is.
    fn begin_held(&mut self) {
        if self.control.armed() {
            let every = if self.flood() || self.how() == How::Held { 0.0 } else { self.interval() };
            let delay = self.control.first_click().map_or(0.0, |lasted| (every - lasted).max(LET_GO));
            return self.begin(delay, true);
        }
        if !self.control.running() && !self.types_hotkey() && !self.answered_by_hotkey() {
            self.begin(0.0, true);
        }
    }

    /// The hotkey was the answer to a question for a key, if there is one.
    fn answered_by_hotkey(&mut self) -> bool {
        match self.dialog {
            Some(Dialog::Hotkey(_)) => self.leave(), // the same key again
            Some(Dialog::Press(..)) => self.say_that_it_stops(),
            Some(Dialog::Switch(..)) => self.say_in_dialog(say!("{key} starts and stops the clicks. Take another key.", key = self.control.shown_key())),
            _ => return false,
        }
        true
    }

    /// Whether the user types a name just now, and this key is a letter for it.
    pub fn types(&self, key: &Hotkey) -> bool {
        matches!(self.dialog, Some(Dialog::Name(..))) && self.hands.active && self.hands.focus == Some(Id::Name) && !self.control.is_on() && letter(key).is_some()
    }

    pub fn types_hotkey(&self) -> bool {
        self.types(&self.control.hotkey)
    }

    /// The desktop keeps this key from our window, so it wouldn't come out in the name.
    fn type_letter(&mut self, key: &Hotkey) {
        if let (Some(letter), Some(field)) = (letter(key), self.fields.get_mut(&Id::Name)) {
            field.insert(&letter);
        }
    }

    // ---- the look ----

    /// Not every desktop says that its look was changed. Whoever did that comes back to this window afterwards.
    pub fn look_again(&mut self) {
        if self.asked.elapsed() > Duration::from_secs(3) {
            self.asked = Instant::now();
            desk::ask_for(self.post.clone());
        }
    }

    /// The desktop has said how it looks.
    fn dress(&mut self, desk: desk::Desk) {
        self.whole |= self.theme.dress(desk);
    }

    fn sound(&self, sound: Sound) {
        if self.theme.sounds && self.can_sound {
            sounds::play(sound);
        }
    }

    // ---- new versions ----

    /// Asks GitHub in a thread of its own.
    fn ask_for_news(&mut self, by_hand: bool) {
        self.news.by_hand |= by_hand; // the button was pressed while the app was asking by itself
        if !std::mem::replace(&mut self.news.asking, true) {
            let post = self.post.clone();
            std::thread::spawn(move || post.send(Msg::News(updates::ask(), by_hand)));
        }
    }

    fn learn_news(&mut self, answer: Answer, by_hand: bool) {
        let (by_hand, wanted) = (by_hand || self.news.by_hand, self.news.wanted);
        (self.news.asking, self.news.by_hand, self.news.wanted) = (false, false, false);
        updates::remember(&mut hold(&self.theme.kept), &answer, updates::now());
        logs::note(&format!("Asked GitHub for new versions: {}", answer.words().english()));
        match answer {
            Answer::Newer(release) if self.news.placed.as_ref() == Some(&release.version) => self.news.newer = None, // it waits for the next start
            Answer::Newer(release) => {
                self.news.said = release.words();
                self.news.newer = Some(release.clone());
                if self.news.daily || wanted {
                    self.renew(release);
                }
            }
            Answer::Nothing(words) => {
                self.news.newer = None;
                if by_hand {
                    self.news.said = words;
                }
            }
            // without the button, nobody wants to hear of problems
            Answer::Trouble(words, _) if by_hand => self.news.said = words,
            Answer::Trouble(..) => {}
        }
    }

    /// Downloads the file of a release, and puts it in the place of this one, in a thread of its own.
    fn renew(&mut self, release: Release) {
        self.news.trouble.clear();
        if self.news.coming.is_some() {
            return;
        }
        let Some(file) = release.file.clone() else {
            self.news.trouble = later!("The release has no file that the app can check.").into();
            logs::note(&self.news.trouble.english());
            return;
        };
        logs::note(&format!("Version {} is being downloaded", release.version));
        let (post, version) = (self.post.clone(), release.version.clone());
        self.news.coming = Some(release);
        std::thread::spawn(move || {
            let done = renew::renew(&version, &file);
            post.send(Msg::Renewed(version, done));
        });
    }

    fn renewed(&mut self, version: String, done: Res<()>) {
        self.news.coming = None;
        match done {
            Ok(()) => {
                logs::note(&format!("Version {version} is in the place of this one, and is used from the next start"));
                self.news.newer = None;
                self.news.placed = Some(version);
                if self.hands.focus == Some(Id::Renew) {
                    self.focus(Some(Id::Restart)); // that is there instead now
                }
            }
            Err(e) => {
                self.news.trouble = e.words();
                logs::note(&format!("Version {version} couldn't be put in the place of this one: {}", self.news.trouble.english()));
            }
        }
    }

    /// Starts the version that was installed, which takes the place of this window.
    fn restart(&mut self) {
        logs::note("The new version is started, and takes the place of this window");
        if let Err(e) = renew::restart() {
            self.control.failures.push(e.words());
        }
    }

    /// Once a day, unless the user turned it off. Not before they have seen the welcome screen, where they can.
    fn daily_news(&mut self, now: Instant) {
        if !self.news.daily || !self.theme.welcomed || self.news.next.is_none_or(|next| now < next) {
            return;
        }
        let first = !std::mem::replace(&mut self.news.looked, true);
        self.news.next = Some(now + LOOK_AGAIN);
        let kept = hold(&self.theme.kept);
        let (known, due) = (updates::known(&kept), updates::due(&kept, updates::now()));
        drop(kept);
        // one that is known and not in place yet is tried once more at each start
        let due = due || known.is_some() && first;
        if let Some(release) = known.filter(|release| self.news.placed.as_ref() != Some(&release.version)) {
            self.news.said = release.words();
            self.news.newer = Some(release);
            self.dirty = true;
        }
        if due {
            self.ask_for_news(false);
        }
    }

    /// Opens a folder or a page outside of the window.
    fn open(&mut self, what: Res<String>) {
        if let Err(e) = what.and_then(|what| system::open(&what)) {
            self.control.failures.push(e.words());
        }
    }

    // ---- time ----

    /// Does what is due. Says whether it did something.
    pub fn clocks(&mut self) -> bool {
        let now = Instant::now();
        let mut done = false;
        if self.unheard.is_some_and(|then| now.duration_since(then) >= HEARING) {
            // The desktop said that it listens for the key, and it doesn't
            self.unheard = None;
            if !self.control.while_down() {
                self.helped = Some(now);
                self.start_or_stop();
            } else if self.down_here {
                self.control.key_here(true);
                self.begin_held();
            }
            self.control.went_deaf();
            done = true;
        }
        self.control.clock();
        if now >= self.next_tick {
            self.next_tick = now + TICK;
            self.tick(now);
            done = true;
        }
        if now >= self.next_beat {
            self.next_beat = now + BEAT;
            // up and down while the app clicks, and down for as long as it holds something down
            let down = self.control.run.as_ref().map(|run| &run.at).is_some_and(|at| {
                let works = at.waiting() <= 0.0 && !at.paused.load(SeqCst) && at.rests().is_none();
                works && (at.plan.how == How::Held || self.theme.moves() && !self.down)
            });
            self.dirty |= down != self.down;
            self.down = down;
        }
        // with a mouse button, the sounds are for when that is switched on and off
        let going = self.control.armed() || self.control.run.as_ref().is_some_and(|run| run.at.waiting() <= 0.0);
        self.quiet &= !self.control.armed();
        if going != self.going {
            self.going = going;
            // what went wrong has a sound of its own
            if !self.quiet && (going || self.control.failures.is_empty()) {
                self.sound(if going { Sound::On } else { Sound::Off });
            }
        }
        self.daily_news(now);
        if let Some(Dialog::Message(shown)) = &self.dialog {
            self.control.failures.retain(|words| words != shown); // the hotkey was pressed again, and it is said already
        }
        if self.dialog.is_none() && !self.control.failures.is_empty() {
            let words = self.control.failures.remove(0);
            self.sound(Sound::Fail);
            logs::note(&format!("Told the user: {}", words.english()));
            self.put_in_front(Dialog::Message(words), Some(Id::Leave));
        }
        if self.copied.is_some_and(|(_, then)| now.duration_since(then) > COPIED) {
            self.copied = None;
            self.dirty = true;
        }
        done
    }

    pub fn patience(&self) -> f64 {
        let now = Instant::now();
        let mut next = self.next_tick;
        if self.control.running() {
            next = next.min(self.next_beat);
        }
        if let Some(then) = self.unheard {
            next = next.min(then + HEARING);
        }
        let own = next.saturating_duration_since(now).as_secs_f64();
        self.window.patience().map_or(own, |window| window.min(own))
    }

    /// Ten times a second: the numbers.
    fn tick(&mut self, now: Instant) {
        if let Some(run) = &self.control.run {
            if self.seen.len() == 12 {
                self.seen.pop_front();
            }
            self.seen.push_back((now, run.at.made()));
            let ((then, before), (now, clicks)) = (self.seen[0], self.seen[self.seen.len() - 1]);
            let time = now.duration_since(then).as_secs_f64();
            self.speed = if time > 0.0 { clicks.saturating_sub(before) as f64 / time } else { 0.0 };
            self.dirty = true;
        }
        if self.picking > 0 {
            self.picking -= 1;
            if self.picking == 0 {
                self.pick_now();
            }
            self.dirty = true;
        }
        if self.page == 1 {
            self.pad.count();
            self.dirty = true;
        }
        hold(&self.control.kept).save();
        hold(&self.theme.kept).save();
        self.control.keep_report(false);
    }

    /// The countdown is over: the pointer is at the spot.
    fn pick_now(&mut self) {
        match XTest::new().and_then(|x| x.place()) {
            Ok((x, y)) => {
                self.place = true;
                for (id, value) in [(Id::SpotX, x), (Id::SpotY, y)] {
                    if let Some(field) = self.fields.get_mut(&id) {
                        field.set(value.max(0) as u32);
                    }
                }
                self.recount();
            }
            Err(e) => self.control.failures.push(e.words()),
        }
    }

    // ---- what the parts of the window do ----

    pub fn open_page(&mut self, page: u8) {
        if self.page != page {
            self.page = page;
            self.look_at_menu();
        }
        self.dirty = true;
    }

    /// Something was clicked, or Space was pressed on it.
    pub fn use_it(&mut self, id: Id) {
        self.dirty = true;
        match id {
            Id::Minimize => self.window.minimize(),
            Id::Maximize => self.window.maximize(!self.window.filled()),
            Id::Close => self.over = true,
            Id::Page(page) => self.open_page(page),
            Id::Pace(pace) => self.pace = pace,
            Id::Profile(number) => _ = self.switch_to(number),
            Id::NewProfile => self.ask_for_name(None),
            Id::Rename => self.ask_for_name(Some(self.profiles.now)),
            Id::Delete => self.ask(Wish::Forget(self.profiles.now)),
            Id::SwitchKey => self.put_in_front(Dialog::switch(self.profiles.now), None),
            Id::NoSwitchKey => self.set_switch(self.profiles.now, None),
            Id::Button(code) => {
                let stops = self.slots.one.own.as_ref().is_some_and(|press| self.hotkeys().contains(&press.code)); // it became a hotkey meanwhile
                if code == OTHER && (self.slots.one.own.is_none() || stops) {
                    self.put_in_front(Dialog::press(Target::One), None);
                    if self.slots.one.own.as_ref().is_some_and(|press| press.code == self.control.hotkey.code) {
                        self.say_that_it_stops();
                    }
                } else {
                    self.slots.one.button = code;
                }
            }
            Id::Choose(place) => self.put_in_front(Dialog::press(place), None),
            Id::Sequence => {
                let taken = self.hotkeys();
                self.slots.steps.retain(|step| !taken.contains(&step.press.code)); // some became a hotkey while they weren't in use
                self.slots.turn();
                self.read_waits();
            }
            Id::StepUp(n) => {
                self.slots.move_up(n as usize);
                self.read_waits();
                if self.hands.focus == Some(id) && n > 0 {
                    self.focus(Some(Id::StepUp(n - 1))); // it goes along
                }
            }
            Id::StepOut(n) => {
                self.slots.remove(n as usize);
                self.read_waits();
                if n as usize >= self.slots.steps.len() && self.hands.focus == Some(id) {
                    self.focus(Some(Id::StepOut(n - 1)));
                }
            }
            Id::How(how) => self.how = how,
            Id::Ends(ends) => self.ends = ends,
            Id::Rests => self.rests = !self.rests,
            Id::When(when) => self.set_when(when),
            Id::HoldButton(code) => {
                self.hold_button = code;
                self.set_when(2);
            }
            Id::Place(on) => self.place = on,
            Id::Pick => self.picking = 30,
            Id::ChangeKey => self.put_in_front(Dialog::hotkey(), None),
            Id::Games => self.control.do_games(),
            Id::Reset => self.pad.reset(),
            Id::Way(clicks, way) => self.control.choose(clicks, way),
            Id::CopyReport => self.copy(id, format!("{}\n{}", crate::title(), self.control.report())),
            Id::CopyCommand => self.copy(id, self.command("--toggle")),
            Id::Size(n) => self.theme.resize(super::theme::SIZES[n as usize].0),
            Id::Sounds => {
                self.theme.sounds = !self.theme.sounds;
                self.sound(Sound::On); // what it sounds like
            }
            Id::AddMenu | Id::RemoveMenu => {
                let (done, other) = if id == Id::AddMenu { (self.control.add_to_menu(), Id::RemoveMenu) } else { (self.control.remove_from_menu(), Id::AddMenu) };
                self.look_at_menu();
                self.menu_error = done.map_or_else(|e| say!("That didn't work: {e}", e = e), |()| Words::default());
                if self.menu_error.is_empty() {
                    logs::note(match self.entry {
                        Entry::Ours => "The app was added to the app menu",
                        Entry::Hidden => "The app was removed from the app menu. An entry that no menu shows stays for the desktop",
                        _ => "The app was removed from the app menu",
                    });
                    if self.hands.focus == Some(id) {
                        self.focus(Some(other)); // the one that can be used now
                    }
                } else {
                    logs::note(&format!("The app menu wasn't changed: {}", self.menu_error.english()));
                }
            }
            Id::Save => {
                self.carrying = true;
                let window = self.window.name();
                carry::save(&self.post, window, self.settings_as_text());
            }
            Id::Load => {
                self.carrying = true;
                let window = self.window.name();
                carry::load(&self.post, window);
            }
            Id::Yes if matches!(self.dialog, Some(Dialog::Name(..))) => self.take_name(),
            Id::Yes => self.agree(),
            Id::Language(n) => {
                let (code, used) = (words::languages()[n as usize].code, self.profiles.are_used());
                words::choose(code);
                if !used {
                    self.profiles = Profiles::load(&hold(&self.control.kept)); // the name of the usual one is a word of the language
                }
                hold(&self.theme.kept).set("language", code);
            }
            Id::Tour => self.show_tour(),
            Id::Turn(on) => match self.dialog {
                Some(Dialog::Welcome(page, _)) if on && page + 1 == TOUR => self.leave(),
                Some(Dialog::Welcome(page, _)) => self.dialog = Some(Dialog::Welcome(if on { page + 1 } else { page.saturating_sub(1) }, 0)),
                _ => {}
            },
            Id::Check => self.ask_for_news(true),
            Id::Renew => {
                self.news.wanted = true; // GitHub is asked once more, because the answer of another day may no longer be true
                self.ask_for_news(true);
            }
            Id::Restart => self.restart(),
            Id::News if self.news.placed.is_some() => self.restart(),
            Id::Download => {
                let page = self.news.newer.as_ref().map_or(updates::PAGE, |release| &release.page).to_string();
                self.open(Ok(page));
            }
            Id::Daily => {
                self.news.daily = !self.news.daily;
                (self.news.next, self.news.looked) = (self.news.daily.then(Instant::now), false);
                hold(&self.theme.kept).set("updates-daily", if self.news.daily { "yes" } else { "no" });
            }
            Id::News => {
                self.open_page(3);
                self.wanted = Some(Id::Download);
            }
            Id::Logs => self.open(logs::make_folder().map(|folder| folder.to_string_lossy().into_owned()).map_err(|e| Trouble::Failed(say!("The folder couldn't be made: {e}", e = e)))),
            Id::Licenses => self.put_in_front(Dialog::licenses(), Some(Id::Leave)),
            Id::Own(own) => self.dialog = Some(Dialog::Licenses(own, 0)),
            Id::Allow => self.control.ask_again(),
            Id::OtherWay => self.control.use_password(),
            Id::Go => self.toggle(DELAY, false),
            Id::Leave | Id::LeaveSign => self.leave(),
            _ => {}
        }
        match id {
            Id::Pace(_) | Id::Button(_) | Id::Sequence | Id::StepUp(_) | Id::StepOut(_) | Id::How(_) | Id::Ends(_) | Id::Rests | Id::Place(_) | Id::When(_) | Id::HoldButton(_) => self.recount(),
            Id::Language(_) | Id::Size(_) | Id::Sounds => {
                self.theme.save();
                self.whole = true;
            }
            _ => {}
        }
    }

    // ---- the settings in a file ----

    pub fn settings_as_text(&self) -> String {
        carry::written(&hold(&self.theme.kept), &hold(&self.control.kept))
    }

    fn carried(&mut self, news: carry::News) {
        self.carrying = false;
        logs::note(&match &news {
            carry::News::Nothing => "No file was chosen for the settings".into(),
            carry::News::Taken(path) | carry::News::Found(path, _) => format!("Asks the user about {}", path.display()),
            carry::News::Saved(path) => format!("The settings were saved as {}", path.display()),
            carry::News::NotSaved(e) => format!("The settings couldn't be saved: {}", e.english()),
            carry::News::NotLoaded(e) => format!("The settings couldn't be loaded: {}", e.english()),
        });
        self.carried = match news {
            carry::News::Nothing => return,
            carry::News::Taken(path) => return self.ask(Wish::Replace(path)),
            carry::News::Found(path, chosen) => return self.ask(Wish::Load(path, chosen)),
            carry::News::Saved(path) => say!("Saved as {path}.", path = path.display()),
            carry::News::NotSaved(e) => say!("The settings couldn't be saved: {e}", e = e),
            carry::News::NotLoaded(e) => say!("The settings couldn't be loaded: {e}", e = e),
        };
    }

    /// Makes these settings those of the app, and shows them at once.
    pub fn take_over(&mut self, chosen: &carry::Chosen) {
        let now = self.settings_as_text();
        if let Err(e) = hold(&self.theme.kept).beside(carry::BEFORE, &now) {
            self.carried = say!("The settings of now couldn't be saved, so nothing was changed: {e}", e = e);
            return;
        }
        self.control.stop();
        let save = |kept: &SharedKept| hold(kept).save();
        chosen.apply(&mut hold(&self.theme.kept), &mut hold(&self.control.kept));
        save(&self.theme.kept);
        save(&self.control.kept);
        let hotkey = Hotkey::load(hold(&self.control.kept).get("hotkey"));
        if hotkey != self.control.hotkey {
            self.control.set_hotkey(hotkey);
        }
        words::choose(hold(&self.theme.kept).get("language")); // the plan has a word of it
        self.read_plan();
        self.recount();
        self.theme.read_again();
        self.whole = true;
        self.read_daily();
        self.carried = later!("The settings are loaded.").into();
        logs::note(&self.carried.english());
    }

    fn copy(&mut self, id: Id, text: String) {
        self.window.copy(&text);
        self.copied = Some((id, Instant::now()));
    }

    /// A command for the settings of the desktop, with this option.
    pub fn command(&self, option: &str) -> String {
        format!("{} {option}", if self.program.is_empty() { "tux-clicker".into() } else { menu_entry::quoted(&self.program) })
    }

    pub fn has_letter(&self, letter: char) -> bool {
        self.theme.letters.has(letter)
    }

    // ---- the picture ----

    /// Where the pointer and the keyboard are, for the threads that click.
    pub fn tell(&self) {
        let on_pad = self.at.is_some_and(|(x, y)| self.spot_at(x, y).is_some_and(|s| s.id == Id::Pad));
        self.shared.on_pad.store(on_pad, SeqCst);
        self.shared.under.store(self.at.is_some(), SeqCst);
        self.shared.pad_active.store(self.hands.active && self.hands.focus == Some(Id::Pad) && self.page == 1 && self.dialog.is_none(), SeqCst);
        self.shared.active.store(self.hands.active, SeqCst);
    }

    /// Draws what has changed. Says whether there was something.
    pub fn show(&mut self) -> Res<bool> {
        if !self.dirty && !self.whole {
            return Ok(false);
        }
        let (w, h) = self.window.size();
        self.theme.scale = self.window.scale();
        if (self.canvas.w, self.canvas.h) != (w, h) {
            self.canvas = Canvas::new(w, h);
            self.whole = true;
        }
        let (scene, layout) = self.compose();
        let part = if self.whole { self.canvas.whole() } else { scene.changed(&self.scene).and(self.canvas.whole()) };
        let settled = part.empty() || self.window.ready();
        if settled {
            self.dirty = false;
            self.whole = false;
        }
        // The spots count at once, even if the desktop wants no picture now, such as of a minimized window
        self.scroll[self.page as usize] = self.scroll[self.page as usize].clamp(0, layout.most);
        if let Some(Dialog::Licenses(_, first) | Dialog::Welcome(_, first)) = &mut self.dialog {
            *first = (*first).clamp(0, layout.dialog_most);
        }
        self.layout = layout;
        if !settled {
            self.scene.spots = scene.spots;
            self.scene.words = scene.words;
            self.look_around();
            return Ok(false);
        }
        self.scene = scene;
        self.look_around();
        if let Some(id) = self.wanted.take() {
            self.reveal(id);
        }
        let (focus, active) = (self.hands.focus, self.hands.active);
        self.reader.update(&self.scene, focus, active, |id| self.fields.get(&id).map(|f| if f.is_number() { Value::Number(f.value(), f.least, f.most) } else { Value::Name(f.text.clone()) }));
        if part.empty() {
            return Ok(false);
        }
        self.draw(part);
        self.window.show(&self.canvas, part)?;
        Ok(true)
    }

    fn draw(&mut self, part: Rect) {
        self.canvas.clip = part;
        self.canvas.fill(part, self.theme.ink(Ink::Bg));
        for item in &self.scene.items {
            scene::draw(&mut self.canvas, &mut self.logo, &self.theme, item);
        }
        if self.layout.framed && !self.window.filled() {
            self.canvas.cut(self.theme.u(ROUND));
        }
        self.canvas.clip = self.canvas.whole();
    }
}
