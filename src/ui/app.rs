//! What the window knows and does. How it looks is in pages.rs, and what the user does to it in input.rs.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};

use super::Id;
use super::canvas::{Canvas, Glass, Rect};
use super::dialogs::{Dialog, TOUR, Wish};
use super::logo::Logo;
use super::pad::Pad;
use super::pages::Layout;
use super::reader::Reader;
use super::scene::{self, Field, Hands, Scene};
use super::slots::{OTHER, Slot, Slots};
use super::start::{STEP, Start};
use super::theme::{Ink, Theme};
use super::window::Window;
use crate::base::{Msg, Post, Res, Trouble, hold};
use crate::clicks::Plan;
use crate::control::Control;
use crate::desk;
use crate::hotkey::{Hotkey, Press};
use crate::menu_entry::Entry;
use crate::settings::SharedKept;
use crate::sounds::{self, Sound};
use crate::system::{self, Way};
use crate::updates::{self, Answer, Release};
use crate::words::{self, Words};
use crate::x11::XTest;
use crate::{carry, logs, menu_entry, renew};

const DELAY: f64 = 3.0; // seconds between the button START and the first click, to point at the target
const TICK: Duration = Duration::from_millis(100);
const BEAT: Duration = Duration::from_millis(60); // between Tux's flipper up and down
const BLINK: Duration = Duration::from_millis(600);
const HEARING: Duration = Duration::from_millis(250); // so long after a key came to our window, the desktop must have told us of it too
const SAME: Duration = Duration::from_millis(1000);
const COPIED: Duration = Duration::from_secs(2); // so long a button says that it has copied something
const LOOK_AGAIN: Duration = Duration::from_secs(3600); // between two looks whether a day has gone by

const FARTHEST: u32 = i16::MAX as u32; // pixels that X11 can count

/// The numbers to type: what they are called in the settings, the least, the most, the usual one, and words for screen readers.
pub const NUMBERS: [(Id, &str, u32, u32, i64, &str); 8] = [
    (Id::Hours, "hours", 0, 99, 0, later!("Hours")),
    (Id::Minutes, "minutes", 0, 59, 0, later!("Minutes")),
    (Id::Seconds, "seconds", 0, 59, 0, later!("Seconds")),
    (Id::Millis, "milliseconds", 0, 999, 100, later!("Milliseconds")),
    (Id::Vary, "vary", 0, 60000, 0, later!("Milliseconds that the time may vary")),
    (Id::Count, "count", 1, 9999999, 100, later!("Number of times")),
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
    /// The pointer is over the window: no clicks then, so that STOP can be pressed by hand.
    under: AtomicBool,
    on_pad: AtomicBool,
    /// The window has the keyboard: no keys then, or they would press our own buttons.
    active: AtomicBool,
    pad_active: AtomicBool,
    /// Whether keys get pressed, and whether mouse buttons do. Of two in turn, one can be this and the other that.
    keys: AtomicBool,
    buttons: AtomicBool,
    sent: AtomicU64,
    heard: AtomicU64,
}

impl Shared {
    /// Whether a click or a key would hit this app itself.
    fn blocked(&self) -> bool {
        let key = self.keys.load(SeqCst) && self.active.load(SeqCst) && !self.pad_active.load(SeqCst);
        key || self.buttons.load(SeqCst) && self.under.load(SeqCst) && !self.on_pad.load(SeqCst)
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
    pub slots: Slots,
    pub flat_out: bool,
    pub double: bool,
    pub ends: bool,
    pub place: bool,

    // what goes on
    /// The startup screen, while it shows.
    pub start: Option<Start>,
    /// A click ended it. The second half of a double click isn't for a button below either.
    pub skipped: Option<Instant>,
    pub can_sound: bool,
    greeted: bool,
    /// The clicks were going on when we last looked.
    going: bool,
    /// When the desktop was asked how it looks, and whether somebody waits for it to change that.
    asked: Instant,
    watched: bool,
    /// Ticks until the spot is taken, or 0.
    pub picking: u32,
    began: Instant,
    seen: VecDeque<(Instant, u64)>,
    pub speed: f64,
    pub pad: Pad,
    pub pose: usize,
    pub block: bool,
    pub meter_on: bool,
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
    /// To show the welcome screen once the startup screen is over.
    touring: bool,
    /// To scroll to this part as soon as it is there.
    wanted: Option<Id>,
    /// The hotkey came to our window at this time, and the desktop hasn't told us of it yet.
    unheard: Option<Instant>,
    heard: Option<Instant>,
    /// The window took the hotkey for itself.
    helped: Option<Instant>,

    // the hands of the user
    pub hands: Hands,
    pub at: Option<(i32, i32)>,
    pub grabbed: Option<i32>,
    pub title_pressed: Option<(i32, i32)>,
    pub title_before: Option<Instant>,
    pub cursor: Option<(super::pointer::Shape, bool, usize, i32)>,

    // the picture
    canvas: Canvas,
    logo: Logo,
    glass: Glass,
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
    next_blink: Instant,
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
        let control = Control::new(post.clone(), blocked, behind);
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
            slots: Slots::default(),
            flat_out: false,
            double: false,
            ends: false,
            place: false,
            start: None,
            skipped: None,
            can_sound: sounds::possible(),
            greeted: false,
            going: false,
            asked: now,
            watched: false,
            picking: 0,
            began: now,
            seen: VecDeque::new(),
            speed: 0.0,
            pad: Pad::new(),
            pose: 0,
            block: true,
            meter_on: false,
            dialog: None,
            program: menu_entry::program(),
            entry: Entry::default(),
            menu_error: Words::default(),
            news: News::default(),
            carrying: false,
            carried: Words::default(),
            before: None,
            copied: None,
            touring: false,
            wanted: None,
            unheard: None,
            heard: None,
            helped: None,
            hands: Hands::default(),
            at: None,
            grabbed: None,
            title_pressed: None,
            title_before: None,
            cursor: None,
            canvas: Canvas::new(1, 1),
            logo: Logo::default(),
            glass: Glass::default(),
            scene: Scene::default(),
            layout: Layout::default(),
            scroll: [0; 4],
            turned: 0.0,
            dirty: true,
            whole: true,
            next_tick: now,
            next_beat: now,
            next_blink: now + BLINK,
        };
        renew::tidy();
        app.look_at_menu();
        app.read_plan();
        app.recount();
        app.control.look();
        if app.theme.retro && app.theme.startup {
            app.start = Some(Start::new(&app.control.hotkey.shown(), app.theme.palette, |c| app.theme.letters.has(c)));
        }
        app.touring = !app.theme.welcomed;
        app.read_daily();
        app.watch_desktop();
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
        self.fields = NUMBERS.iter().map(|(id, name, least, most, usual, _)| (*id, Field::new(kept.number(name, *usual), *least, *most))).collect();
        let on = |name: &str| kept.number(name, 0) == 1;
        self.slots = Slots::load(&kept, self.control.hotkey.code);
        (self.flat_out, self.double, self.ends, self.place) = (on("flat-out"), on("double"), on("ends"), on("place"));
    }

    pub fn number(&self, id: Id) -> u32 {
        self.fields.get(&id).map_or(0, Field::value)
    }

    /// Seconds between two clicks, as typed.
    pub fn interval(&self) -> f64 {
        self.number(Id::Hours) as f64 * 3600.0 + self.number(Id::Minutes) as f64 * 60.0 + self.number(Id::Seconds) as f64 + self.number(Id::Millis) as f64 / 1000.0
    }

    /// What gets pressed, one or two in turn.
    pub fn outputs(&self) -> Vec<Press> {
        self.slots.outputs()
    }

    /// Whether the clicks go to one spot, which only X11 can do.
    pub fn fixed(&self) -> bool {
        self.place && self.control.there(true).contains(&Way::X11)
    }

    /// Whether there can be double clicks: only with a single button, and with a time to keep.
    pub fn can_double(&self) -> bool {
        !self.flat_out && !self.slots.alternate && !self.slots.turns().has_key()
    }

    /// Whether the plan makes sense, so that it can start.
    pub fn ready(&self) -> bool {
        self.flat_out || self.interval() > 0.0
    }

    /// Something of the plan was changed: keep it.
    pub fn recount(&mut self) {
        let mut kept = hold(&self.control.kept);
        for (id, name, ..) in NUMBERS {
            kept.set(name, self.number(id));
        }
        self.slots.save(&mut kept);
        for (name, on) in [("double", self.double), ("ends", self.ends), ("place", self.place), ("flat-out", self.flat_out)] {
            kept.set(name, on as u8);
        }
        drop(kept);
        let turns = self.slots.turns();
        self.control.output = turns;
        self.shared.keys.store(turns.has_key(), SeqCst);
        self.shared.buttons.store(turns.has_button(), SeqCst);
        self.pad.awaited = self.outputs().into_iter().filter(Press::is_key).collect();
        self.dirty = true;
    }

    fn plan(&self, delay: f64) -> Plan {
        let turns = self.slots.turns();
        Plan {
            interval: if self.flat_out { 0.0 } else { self.interval() },
            vary: self.number(Id::Vary) as f64 / 1000.0,
            turns,
            double: self.double && self.can_double(),
            count: if self.ends { self.number(Id::Count) as u64 } else { 0 },
            spot: self.fixed().then(|| (self.number(Id::SpotX) as i32, self.number(Id::SpotY) as i32)),
            delay,
        }
    }

    pub fn toggle(&mut self, delay: f64) {
        self.end_start(false); // STOP has to be there to see
        if self.control.running() {
            self.control.stop();
        } else if self.ready() {
            self.seen.clear();
            self.speed = 0.0;
            self.control.start(self.plan(delay));
        } else {
            self.control.failures.push(later!("The time between two clicks is 0. It has to be at least 1 ms.").into());
        }
        self.dirty = true;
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
            Msg::KeyLost(id) => self.control.key_gone(id),
            Msg::Over(id, error) => self.control.run_over(id, error),
            Msg::Call(wish, token, done) => {
                if wish == "show" {
                    self.window.raise(&token);
                } else if wish == "toggle" || (wish == "start") != self.control.running() {
                    self.toggle(0.0);
                }
                let _ = done.send(());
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
        if self.helped.take().is_none_or(|then| then.elapsed() > SAME) {
            self.start_or_stop();
        }
    }

    /// The hotkey came to our own window. Desktops keep it for themselves while they listen for it, so either nobody does, or it doesn't work as it should.
    pub fn pressed_here(&mut self) {
        if !self.control.listens() {
            self.helped = Some(Instant::now());
            self.start_or_stop();
        } else if self.control.ought_to_hear() && self.heard.is_none_or(|then| then.elapsed() > HEARING) {
            self.unheard = Some(Instant::now());
        }
    }

    fn start_or_stop(&mut self) {
        if self.control.running() || !self.dialog.as_mut().is_some_and(Dialog::hotkey_pressed) {
            self.toggle(0.0);
        } else if matches!(self.dialog, Some(Dialog::Hotkey(_))) {
            self.leave(); // the same key again
        } else {
            self.say_that_it_stops();
        }
        self.dirty = true;
    }

    // ---- the look ----

    /// Ends the startup screen.
    pub fn end_start(&mut self, clicked: bool) {
        if self.start.take().is_some() {
            self.skipped = clicked.then(Instant::now);
            self.whole = true;
        }
    }

    /// While the app looks like the desktop: hears of it when that changes.
    fn watch_desktop(&mut self) {
        if self.theme.wants_plain && !self.watched {
            self.watched = true;
            desk::watch(self.post.clone());
        }
    }

    /// Not every desktop says that its look was changed. Whoever did that comes back to this window afterwards.
    pub fn look_again(&mut self) {
        if self.theme.wants_plain && self.asked.elapsed() > Duration::from_secs(3) {
            self.asked = Instant::now();
            desk::ask_for(self.post.clone());
        }
    }

    /// The desktop has said how it looks.
    fn dress(&mut self, desk: desk::Desk) {
        let before = self.theme.own_frame();
        if self.theme.dress(desk) {
            self.changed_look(before);
        }
    }

    /// before: whether the window had our own frame.
    fn changed_look(&mut self, before: bool) {
        if self.theme.own_frame() != before {
            self.window.frame(self.theme.own_frame());
        }
        self.whole = true;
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
            self.helped = Some(now);
            self.start_or_stop();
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
            let busy = self.theme.moves() && self.control.run.as_ref().is_some_and(|run| run.at.made() > 0 && !run.at.paused.load(SeqCst));
            let pose = if busy { 1 - self.pose } else { 0 };
            self.dirty |= pose != self.pose;
            self.pose = pose;
        }
        if now >= self.next_blink {
            self.next_blink = now + BLINK;
            let block = !(self.theme.moves() && self.hands.active && self.block);
            self.dirty |= block != self.block;
            self.block = block;
        }
        if let Some(start) = &self.start {
            if start.is_over() {
                self.end_start(false);
            }
            self.dirty = true;
        }
        let going = self.control.run.as_ref().is_some_and(|run| run.at.waiting() <= 0.0);
        if going != self.going {
            self.going = going;
            // what went wrong has a sound of its own
            if going || self.control.failures.is_empty() {
                self.sound(if going { Sound::On } else { Sound::Off });
            }
        }
        self.daily_news(now);
        if self.touring && self.dialog.is_none() && self.start.is_none() {
            self.touring = false;
            self.show_tour();
        }
        if let Some(Dialog::Message(shown)) = &self.dialog {
            self.control.failures.retain(|words| words != shown); // the hotkey was pressed again, and it is said already
        }
        if self.dialog.is_none() && self.start.is_none() && !self.control.failures.is_empty() {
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
        let mut next = self.next_tick.min(self.next_blink);
        if self.control.running() {
            next = next.min(self.next_beat);
        }
        if self.start.is_some() {
            next = next.min(now + STEP);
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
            self.meter_on = clicks > 0 && now.duration_since(self.began).as_millis() % 500 < 250;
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
            Id::FlatOut => self.flat_out = !self.flat_out,
            Id::Button(which, code) => {
                let own = self.slots.both[which as usize].own.clone();
                let stops = own.as_ref().is_some_and(|press| press.code == self.control.hotkey.code); // it became the hotkey meanwhile
                if code == OTHER && (own.is_none() || stops) {
                    self.put_in_front(Dialog::press(which), None);
                    if stops {
                        self.say_that_it_stops();
                    }
                } else {
                    self.slots.choose(which, Slot { button: code, own });
                }
            }
            Id::ChoosePress(which) => self.put_in_front(Dialog::press(which), None),
            Id::Alternate => {
                self.slots.alternate = !self.slots.alternate;
                if self.slots.both[1].output().code == self.control.hotkey.code {
                    self.slots.free_second(); // it became the hotkey while it wasn't in use
                }
            }
            Id::Double(on) => self.double = on,
            Id::Ends(on) => self.ends = on,
            Id::Place(on) => self.place = on,
            Id::Pick => self.picking = 30,
            Id::ChangeKey => self.put_in_front(Dialog::hotkey(), None),
            Id::Games => self.control.do_games(),
            Id::Reset => self.pad.reset(),
            Id::Way(clicks, way) => self.control.choose(clicks, way),
            Id::CopyReport => self.copy(id, format!("{}\n{}", crate::title(), self.control.report())),
            Id::CopyCommand => self.copy(id, self.command()),
            Id::Colour(n) => self.theme.palette = n as usize,
            Id::Size(n) => self.theme.resize(super::theme::SIZES[n as usize].0),
            Id::Effect(n) => self.theme.effect = n as usize,
            Id::Pointer => self.theme.pointer = !self.theme.pointer,
            Id::Retro if self.theme.wants_plain => {
                let before = self.theme.own_frame();
                self.theme.undress();
                self.changed_look(before);
            }
            Id::Retro => {
                // it changes as soon as the desktop has said how it looks
                self.theme.wants_plain = true;
                self.asked = Instant::now();
                desk::ask_for(self.post.clone());
                self.watch_desktop();
            }
            Id::Frame => {
                self.theme.frame = !self.theme.frame;
                self.window.frame(self.theme.frame);
            }
            Id::Startup => self.theme.startup = !self.theme.startup,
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
            Id::Yes => self.agree(),
            Id::Language(n) => {
                let code = words::languages()[n as usize].code;
                words::choose(code);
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
            Id::Go => self.toggle(DELAY),
            Id::Leave | Id::LeaveSign => self.leave(),
            _ => {}
        }
        match id {
            Id::FlatOut | Id::Button(..) | Id::Alternate | Id::Double(_) | Id::Ends(_) | Id::Place(_) => self.recount(),
            Id::Language(_) | Id::Retro | Id::Colour(_) | Id::Size(_) | Id::Effect(_) | Id::Pointer | Id::Frame | Id::Startup | Id::Sounds => {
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
        if self.control.running() {
            self.control.stop();
        }
        let save = |kept: &SharedKept| hold(kept).save();
        chosen.apply(&mut hold(&self.theme.kept), &mut hold(&self.control.kept));
        save(&self.theme.kept);
        save(&self.control.kept);
        let hotkey = Hotkey::load(hold(&self.control.kept).get("hotkey"));
        if hotkey != self.control.hotkey {
            self.control.set_hotkey(hotkey);
        }
        self.read_plan();
        self.recount();
        let before = self.theme.own_frame();
        self.theme.read_again();
        words::choose(hold(&self.theme.kept).get("language"));
        self.changed_look(before);
        if self.theme.wants_plain && self.theme.retro {
            self.asked = Instant::now();
            desk::ask_for(self.post.clone());
            self.watch_desktop();
        }
        self.read_daily();
        self.carried = later!("The settings are loaded.").into();
        logs::note(&self.carried.english());
    }

    fn copy(&mut self, id: Id, text: String) {
        self.window.copy(&text);
        self.copied = Some((id, Instant::now()));
    }

    pub fn command(&self) -> String {
        format!("{} --toggle", if self.program.is_empty() { "tux-clicker".into() } else { menu_entry::quoted(&self.program) })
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
        if !self.greeted {
            self.greeted = true;
            self.sound(Sound::Start);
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
        self.reader.update(&self.scene, focus, active, |id| self.fields.get(&id).map(|f| (f.value(), f.least, f.most)));
        if part.empty() {
            return Ok(false);
        }
        self.draw(part);
        self.window.show(&self.canvas, part)?;
        if let Some(start) = &mut self.start {
            start.began.get_or_insert_with(Instant::now);
        }
        Ok(true)
    }

    fn draw(&mut self, part: Rect) {
        self.canvas.clip = part;
        self.canvas.fill(part, self.theme.ink(Ink::Bg));
        for item in &self.scene.items {
            scene::draw(&mut self.canvas, &mut self.logo, &self.theme, item);
        }
        if let Some(strength) = self.theme.strength() {
            self.glass.lay_over(&mut self.canvas, strength, self.theme.line(2), self.theme.ink(Ink::Fg));
        }
        self.canvas.clip = self.canvas.whole();
    }
}
