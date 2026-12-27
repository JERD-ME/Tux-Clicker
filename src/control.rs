//! Between the window and the clicking: which way is used, what the user still has to allow, and starting and stopping.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::base::{Msg, Post, Res, Trouble, failed, hold};
use crate::clicks::{Ask, Mouse, Plan, Progress, Run, SharedMouse, Turns};
use crate::codes::LEFT;
use crate::hotkey::{Hotkey, shown};
use crate::kde::KdeKey;
use crate::keyboards::{self, KeyboardKey};
use crate::menu_entry;
use crate::portal::{PortalKey, PortalMouse};
use crate::settings::{Kept, SharedKept};
use crate::system::{System, Way};
use crate::uinput::VirtualMouse;
use crate::words::Words;
use crate::wlr::VirtualPointer;
use crate::x11::{Ear, Grab, XTest};
use crate::{access, logs, uinput, x11};

const SETUP: &str = later!("Set-up is needed first.");
const LATE: Duration = Duration::from_millis(700); // so much later than the first way, another one may tell of the same press
const REPORT: Duration = Duration::from_secs(5); // between two looks whether the report has changed
const AGAIN: [u64; 4] = [2, 5, 15, 60]; // seconds after which a way that was lost is tried again

type Then = Box<dyn FnOnce(&mut Control) + Send>;

fn nothing() -> Then {
    Box::new(|_| {})
}

/// The presses of the last moment, and on which ways each of them was heard. Several ways listen at once, and one press must not count twice.
#[derive(Default)]
struct Heard(Vec<(Instant, Vec<Way>)>);

impl Heard {
    /// Whether this is a new press, and not one that another way has told of already.
    fn fresh(&mut self, way: Way, now: Instant) -> bool {
        self.0.retain(|(then, _)| now.saturating_duration_since(*then) < LATE);
        if let Some((_, by)) = self.0.iter_mut().find(|(_, by)| !by.contains(&way)) {
            by.push(way);
            return false;
        }
        self.0.push((now, vec![way]));
        true
    }
}

/// The hotkey, for the threads that listen for it. It ends the clicks right there: the window may be busy, above all while it is clicked itself.
struct Presses {
    post: Post,
    run: Mutex<Option<Arc<Progress>>>,
    heard: Mutex<Heard>,
}

impl Presses {
    fn press(&self, way: Way) {
        let fresh = hold(&self.heard).fresh(way, Instant::now());
        let run = hold(&self.run).clone(); // before the window hears of it, because it may start a new one at once
        self.post.send(Msg::Pressed(way, fresh)); // before the end, so that the window learns of the key first
        if let Some(run) = run.filter(|_| fresh) {
            run.halt.set();
        }
    }
}

/// Something that listens for the hotkey, for as long as it is kept.
enum Listener {
    X11(#[allow(dead_code)] Grab),
    Kde(KdeKey),
    Portal(PortalKey),
    Keyboard(KeyboardKey),
    Ear(Ear),
}

struct Key {
    id: u64,
    way: Way,
    by: Listener,
}

impl Key {
    /// What the desktop calls the key, where it has a say in that. Nothing: it has none for us.
    fn words(&self) -> Option<String> {
        match &self.by {
            Listener::Kde(key) => Some(key.words()),
            Listener::Portal(key) => Some(key.words()),
            _ => None,
        }
    }

    /// Listens for another key from now on. No: this way has to be opened anew for that.
    fn change(&self, to: &Hotkey) -> bool {
        match &self.by {
            Listener::Keyboard(by) => by.change(to.code, to.mods),
            Listener::Ear(by) => by.change(to.code, to.mods),
            _ => return false,
        }
        true
    }

    /// Whether it hears the key in every window, as far as that depends on this way.
    fn everywhere(&self) -> bool {
        match &self.by {
            Listener::Keyboard(by) => {
                let (there, heard) = by.heard();
                heard == there
            }
            Listener::Ear(by) => !by.later,
            _ => true,
        }
    }

    /// Its name, and how many of the keyboards it hears, if that isn't all.
    fn name(&self) -> Words {
        match &self.by {
            Listener::Keyboard(by) if !self.everywhere() => {
                let (there, heard) = by.heard();
                say!("Keyboard ({heard} of {there})", heard = heard, there = there)
            }
            _ => self.way.name().into(),
        }
    }
}

pub struct Control {
    pub kept: SharedKept,
    /// None while it is looked at.
    pub system: Option<System>,
    mouse: Option<(Way, SharedMouse)>,
    /// The main way to listen for the hotkey.
    key: Option<Key>,
    /// What listens in addition, all at once. A single way that fails without a word would leave the hotkey dead.
    more: Vec<Key>,
    /// Ways that said they listen, and didn't hear the key.
    dead: Vec<Way>,
    /// When a way that was lost is tried again, and how often that was done.
    again: Option<Instant>,
    tries: usize,
    /// How often each way heard the key, and which one was the first to hear the last press.
    pub heard: Vec<(Way, u32)>,
    pub heard_by: Option<Way>,
    /// When the report was written, and what it said.
    reported: (Instant, String),
    /// The state that the log has already.
    noted: String,
    pub click_error: Words,
    pub key_error: Words,
    /// The key came to our window, although the desktop said that it listens for it.
    pub deaf: bool,
    /// Something is looked for or asked for just now.
    pub job: bool,
    /// The hotkey was changed meanwhile, so it has to be set up after that.
    anew: bool,
    /// The user has to answer the desktop or the system.
    pub asking: bool,
    /// They were asked for the hotkey since the app was opened.
    key_asked: bool,
    /// What gets pressed, keys or mouse buttons.
    pub output: Turns,
    pub run: Option<Run>,
    /// How many clicks the run before made.
    pub last: u64,
    blocked: Ask,
    behind: Ask,
    pub hotkey: Hotkey,
    post: Post,
    presses: Arc<Presses>,
    /// What the user has to be told.
    pub failures: Vec<Words>,
    runs: u64,
}

type Opened<T> = (Option<T>, Option<Trouble>);

/// What a thread needs to open the ways to click and to listen. The user may take their time to answer.
#[derive(Clone)]
struct Opener {
    kept: SharedKept,
    hotkey: Hotkey,
    output: Turns,
    desktop: String,
    wayland: bool,
    presses: Arc<Presses>,
    ask: bool,
}

impl Opener {
    /// The first way that works. None: some may still, with a question.
    fn first<T>(ways: &[Way], open: impl Fn(Way) -> Res<Option<T>>) -> Opened<T> {
        let mut error = None;
        for way in ways {
            match open(*way) {
                Ok(Some(found)) => return (Some(found), None),
                Ok(None) => {}
                Err(e @ Trouble::Refused(_)) => return (None, Some(e)), // they said no, so don't go on asking in another way
                Err(e) => error = error.or(Some(e)),
            }
        }
        (None, error)
    }

    fn all(&self, clicks: &[Way], keys: &[Way], password: bool) -> (Opened<(Way, SharedMouse)>, Opened<Key>) {
        let mut mouse = Self::first(clicks, |way| self.mouse(way));
        let mut key = Self::first(keys, |way| self.key(way));
        let refused = |e: &Option<Trouble>| matches!(e, Some(Trouble::Refused(_)));
        let locked_mouse = mouse.0.is_none() && clicks.contains(&Way::Kernel) && !refused(&mouse.1);
        let locked_key = key.0.is_none() && keys.contains(&Way::Keyboard) && !refused(&key.1);
        if self.ask && password && (locked_mouse || locked_key) {
            // one password for both
            let mut files = vec![];
            if locked_mouse {
                files.push(uinput::PATH.to_string());
            }
            if locked_key {
                files.extend(keyboards::find());
            }
            let done = access::borrow(&files, || (locked_mouse.then(|| Self::first(&[Way::Kernel], |way| self.mouse(way))), locked_key.then(|| Self::first(&[Way::Keyboard], |way| self.key(way)))));
            match done {
                Ok((new_mouse, new_key)) => {
                    mouse = new_mouse.unwrap_or(mouse);
                    key = new_key.unwrap_or(key);
                }
                Err(e) => {
                    if locked_mouse {
                        mouse.1 = Some(e.clone());
                    }
                    if locked_key {
                        key.1 = Some(e);
                    }
                }
            }
        }
        (mouse, key)
    }

    /// What can listen in addition without a question, beside the ways that are there already.
    fn more(&self, there: &[Way]) -> Vec<Key> {
        let mut can = vec![];
        if !std::env::var("DISPLAY").unwrap_or_default().is_empty() {
            can.push(Way::Ear);
        }
        if self.wayland && keyboards::count().1 > 0 {
            can.push(Way::Keyboard); // even when it isn't all of them
        }
        can.into_iter().filter(|way| !there.contains(way)).filter_map(|way| self.listen(way).ok().flatten()).collect()
    }

    /// The desktop has to know who asks.
    fn show_ourselves(&self) {
        if menu_entry::introduce(&hold(&self.kept)) {
            std::thread::sleep(Duration::from_millis(500)); // the portal has to notice it
        }
    }

    /// None: it needs a question first.
    fn mouse(&self, way: Way) -> Res<Option<(Way, SharedMouse)>> {
        let mut mouse: Box<dyn Mouse> = match way {
            Way::X11 => Box::new(XTest::new()?),
            Way::Pointer => Box::new(VirtualPointer::new()?),
            Way::Kernel if !uinput::allowed() => return Ok(None),
            Way::Kernel => Box::new(VirtualMouse::new()?),
            _ => {
                let token = hold(&self.kept).get("portal-token").to_string();
                if !self.ask && token.is_empty() {
                    return Ok(None);
                }
                self.show_ourselves();
                let open = |token: &str| PortalMouse::new(token, |new| hold(&self.kept).set("portal-token", new));
                let mut mouse = open(&token)?;
                if !mouse.prepare(self.output) && !token.is_empty() && self.ask {
                    drop(mouse); // the desktop has allowed the mouse alone
                    mouse = open("")?;
                }
                Box::new(mouse)
            }
        };
        if !mouse.prepare(self.output) {
            return failed(say!("{way}: this can press mouse buttons here, but no keys.", way = way.name()));
        }
        Ok(Some((way, Arc::new(Mutex::new(mouse)))))
    }

    /// A main way to listen for the key. None: it needs a question first.
    fn key(&self, way: Way) -> Res<Option<Key>> {
        if way == Way::Keyboard && !keyboards::allowed() { Ok(None) } else { self.listen(way) }
    }

    fn listen(&self, way: Way) -> Res<Option<Key>> {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let id = NUMBER.fetch_add(1, Ordering::Relaxed);
        let key = &self.hotkey;
        let pressed = || {
            let presses = self.presses.clone();
            move || {
                if way != Way::X11 && hold(&presses.run).is_none() {
                    x11::wait_for_keyboard(); // the clicks begin with this
                }
                presses.press(way);
            }
        };
        let post = || self.presses.post.clone();
        let lost = || {
            let post = post();
            move || post.send(Msg::KeyLost(id))
        };
        let changed = || {
            let post = post();
            move || post.send(Msg::KeyChanged)
        };
        let trigger = key.trigger();
        let by = match way {
            Way::X11 => Listener::X11(Grab::new(key.code, key.mods, pressed())?),
            Way::Ear => Listener::Ear(Ear::new(key.code, key.mods, self.wayland, pressed(), lost())?),
            Way::Keyboard => Listener::Keyboard(KeyboardKey::new(key.code, key.mods, pressed(), lost(), changed())?),
            Way::Kde => {
                let keep = hold(&self.kept).get("kde-key") == trigger;
                let one = KdeKey::new(key, keep, pressed(), lost(), changed())?;
                hold(&self.kept).set("kde-key", &trigger);
                Listener::Kde(one)
            }
            _ => {
                if !self.ask && hold(&self.kept).get("portal-key") != trigger {
                    return Ok(None);
                }
                self.show_ourselves();
                let turn = hold(&self.kept).number("portal-turn", 0);
                let open = |turn: i64| PortalKey::new(&trigger, turn, pressed(), lost(), changed());
                let mut one = open(turn)?;
                if self.ask && one.words().is_empty() && self.desktop.to_uppercase().contains("KDE") {
                    // KDE keeps a no, or a closed question, as "this has no key", and never asks about it again. So it gets a new one to ask about
                    drop(one);
                    hold(&self.kept).set("portal-turn", turn + 1);
                    one = open(turn + 1)?;
                }
                hold(&self.kept).set("portal-key", &trigger);
                Listener::Portal(one)
            }
        };
        Ok(Some(Key { id, way, by }))
    }
}

impl Control {
    pub fn new(post: Post, blocked: Ask, behind: Ask) -> Control {
        let kept = Kept::open("clicks");
        let hotkey = Hotkey::load(hold(&kept).get("hotkey"));
        Control {
            kept,
            system: None,
            mouse: None,
            key: None,
            more: vec![],
            dead: vec![],
            again: None,
            tries: 0,
            heard: vec![],
            heard_by: None,
            reported: (Instant::now(), String::new()),
            noted: String::new(),
            click_error: Words::default(),
            key_error: Words::default(),
            deaf: false,
            job: false,
            anew: false,
            asking: false,
            key_asked: false,
            output: Turns { first: LEFT, second: None },
            run: None,
            last: 0,
            blocked,
            behind,
            hotkey,
            presses: Arc::new(Presses { post: post.clone(), run: Mutex::new(None), heard: Mutex::default() }),
            post,
            failures: vec![],
            runs: 0,
        }
    }

    // ---- what there is, and what is chosen ----

    pub fn look(&mut self) {
        self.work(System::detect, |c, found| {
            match found {
                Some(system) => {
                    logs::note(&system.about);
                    c.system = Some(system);
                }
                None => c.click_error = Words::from(later!("This system couldn't be looked at.")),
            }
            c.set_up(false, false, Box::new(Control::first_start));
        });
    }

    /// The first start on a desktop that asks: it asks now, or nobody would know that the hotkey needs it.
    fn first_start(&mut self) {
        let portal = |ways: Vec<Way>, there: bool| !there && ways.first() == Some(&Way::Portal);
        if !self.needs_setup().is_empty() && self.number("asked") == 0 && (portal(self.ways(true), self.mouse.is_some()) || portal(self.ways(false), self.key.is_some())) {
            self.set_up(true, true, nothing());
        }
    }

    fn number(&self, name: &str) -> i64 {
        hold(&self.kept).number(name, 0)
    }

    /// Does something in a thread of its own, and then something with the result here. None: it broke down.
    fn work<T: Send + 'static>(&mut self, what: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Control, Option<T>) + Send + 'static) {
        self.job = true;
        let post = self.post.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(what)).ok();
            post.send(Msg::Done(Box::new(move |c| {
                c.job = false;
                then(c, result);
                if !c.job && std::mem::take(&mut c.anew) {
                    c.set_up(c.mouse.is_some(), true, nothing()); // whoever just said no to the clicks isn't asked for them again
                }
            })));
        });
    }

    pub fn chosen(&self, clicks: bool) -> Option<Way> {
        let kept = hold(&self.kept);
        let name = kept.get(if clicks { "click-way" } else { "key-way" });
        self.there(clicks).iter().copied().find(|way| way.id() == name)
    }

    pub fn there(&self, clicks: bool) -> &[Way] {
        self.system.as_ref().map_or(&[], |s| if clicks { &s.clicks } else { &s.keys })
    }

    /// What to try, the best first: only the chosen one, or all of them.
    fn ways(&self, clicks: bool) -> Vec<Way> {
        let mut there = self.there(clicks).to_vec();
        if !clicks && self.hotkey.lone() {
            there.retain(|way| !matches!(way, Way::Portal | Way::Kde)); // desktops only listen for keys that aren't Ctrl, Shift, Alt or Super
        }
        if !clicks {
            there.retain(|way| !self.dead.contains(way));
        }
        self.chosen(clicks).filter(|way| there.contains(way)).map_or(there, |way| vec![way])
    }

    pub fn choose(&mut self, clicks: bool, way: Option<Way>) {
        self.stop();
        hold(&self.kept).set(if clicks { "click-way" } else { "key-way" }, way.map_or("", Way::id));
        if clicks {
            self.drop_mouse();
        } else {
            self.dead.clear();
            self.drop_key();
        }
        self.set_up(false, false, nothing());
    }

    pub fn set_hotkey(&mut self, key: Hotkey) {
        hold(&self.kept).set("hotkey", key.dump());
        self.hotkey = key;
        self.dead.clear();
        self.heard.clear();
        self.heard_by = None;
        self.more.retain(|one| one.change(&self.hotkey));
        if !self.key.as_ref().is_some_and(|one| one.change(&self.hotkey)) {
            self.drop_key();
            self.anew = self.job;
            self.set_up(true, true, nothing());
        }
    }

    pub fn mouse_way(&self) -> Option<Way> {
        self.mouse.as_ref().map(|m| m.0)
    }

    pub fn key_way(&self) -> Option<Way> {
        self.key.as_ref().map(|k| k.way)
    }

    fn drop_mouse(&mut self) {
        self.mouse = None;
        self.click_error.clear();
    }

    fn drop_key(&mut self) {
        self.key = None;
        self.key_error.clear();
        self.deaf = false;
    }

    // ---- the app menu ----

    /// Whether the desktop has to know the app by its menu entry: for the portal, or for what it has allowed before.
    fn needs_entry(&self) -> bool {
        let kept = hold(&self.kept);
        self.job || self.mouse_way() == Some(Way::Portal) || self.key_way() == Some(Way::Portal) || ["portal-token", "portal-key"].iter().any(|name| !kept.get(name).is_empty())
    }

    pub fn add_to_menu(&self) -> std::io::Result<()> {
        menu_entry::add(&mut hold(&self.kept))
    }

    pub fn remove_from_menu(&self) -> std::io::Result<()> {
        let needed = self.needs_entry();
        menu_entry::remove(&mut hold(&self.kept), needed)
    }

    /// Whether the user has removed the app from the menu.
    pub fn out_of_menu(&self) -> bool {
        menu_entry::unwanted(&hold(&self.kept))
    }

    // ---- getting permission ----

    /// What the user still has to allow, or nothing.
    pub fn needs_setup(&self) -> &'static str {
        let missing = |there: bool, clicks: bool| !self.job && !there && !self.there(clicks).is_empty();
        match (missing(self.mouse.is_some(), true), missing(self.key.is_some(), false)) {
            (true, true) => later!("the clicks and the hotkey"),
            (true, false) => later!("the clicks"),
            (false, true) => later!("the hotkey"),
            _ => "",
        }
    }

    /// Whether the hotkey could still work by reading the keyboard, after the desktop's own way didn't.
    pub fn can_use_password(&self) -> bool {
        (self.key.is_none() && !self.key_error.is_empty() || self.key.is_some() && !self.listens()) && self.there(false).contains(&Way::Keyboard) && self.ways(false).first() != Some(&Way::Keyboard)
    }

    /// Whether the keyboards could be read as well, for windows that keep all keys for themselves.
    pub fn can_do_games(&self) -> bool {
        self.key.is_some() && !self.does_games() && self.there(false).contains(&Way::Keyboard)
    }

    /// Whether it is heard even in windows that keep all keys for themselves.
    pub fn does_games(&self) -> bool {
        self.key.iter().chain(&self.more).any(|k| matches!(k.way, Way::Keyboard | Way::Ear) && k.everywhere())
    }

    pub fn ask_again(&mut self) {
        if self.key.is_some() && !self.listens() {
            self.drop_key();
        }
        if self.key.is_none() && self.ways(false).is_empty() {
            self.dead.clear();
        }
        self.set_up(true, false, nothing());
    }

    pub fn use_password(&mut self) {
        hold(&self.kept).set("key-way", Way::Keyboard.id());
        self.dead.clear();
        self.drop_key();
        self.set_up(true, false, nothing());
    }

    pub fn do_games(&mut self) {
        if self.job {
            return;
        }
        self.asking = !keyboards::allowed();
        let opener = self.opener(true);
        let open = move || {
            let one = || Opener::first(&[Way::Keyboard], |way| opener.key(way));
            if keyboards::allowed() { Ok(one()) } else { access::borrow(&keyboards::find(), one) }
        };
        self.work(open, |c, result| {
            c.asking = false;
            match result {
                Some(Ok((Some(key), _))) => {
                    key.change(&c.hotkey);
                    c.more.retain(|k| k.way != Way::Keyboard); // which heard only some of them
                    c.more.push(key);
                }
                Some(Ok((None, Some(e))) | Err(e)) => c.failures.push(e.words()),
                _ => c.failures.push(later!("The keyboards couldn't be read.").into()),
            }
        });
    }

    /// The desktop took our wish for a hotkey, but has no key for it.
    pub fn no_key_yet(&self) -> bool {
        self.key.as_ref().and_then(Key::words).is_some_and(|words| words.is_empty())
    }

    /// Whether the hotkey works in every window, as far as that is known.
    pub fn listens(&self) -> bool {
        self.key.as_ref().is_some_and(|k| !self.no_key_yet() && !self.deaf && k.everywhere()) || self.more.iter().any(Key::everywhere)
    }

    /// The hotkey was pressed in our own window. Desktops don't pass on a key that they listen for, so either nobody listens, or something is wrong.
    pub fn ought_to_hear(&self) -> bool {
        self.key.as_ref().is_some_and(|k| k.words().is_none_or(|w| w.eq_ignore_ascii_case(&self.hotkey.to_string()))) || self.more.iter().any(Key::everywhere)
    }

    /// The hotkey was heard on this way. first: before all others.
    pub fn was_heard(&mut self, way: Way, first: bool) {
        match self.heard.iter_mut().find(|(one, _)| *one == way) {
            Some((_, times)) => *times += 1,
            None => self.heard.push((way, 1)),
        }
        if first {
            if self.heard_by != Some(way) {
                logs::note(&format!("The hotkey was heard: {}", way.name()));
            }
            self.heard_by = Some(way);
        }
        self.dead.retain(|one| *one != way);
        if self.key_way() == Some(way) {
            self.deaf = false;
            self.tries = 0;
        }
    }

    /// The key came to our own window, and the main way didn't hear it. So it is out, and the next one that needs no question takes over.
    pub fn went_deaf(&mut self) {
        self.deaf = true;
        self.dead.extend(self.key_way());
        if self.chosen(false).is_none() {
            self.set_up(false, false, nothing());
        }
    }

    /// All ways that listen now.
    pub fn listeners(&self) -> Vec<Words> {
        self.key.iter().chain(&self.more).map(Key::name).collect()
    }

    /// Whether this way listens in addition to the main one, and then whether it hears the key everywhere.
    pub fn also(&self, way: Way) -> Option<bool> {
        self.more.iter().find(|k| k.way == way).map(Key::everywhere)
    }

    /// Something still hears the key in some of the other windows.
    pub fn hears_some(&self) -> bool {
        self.also(Way::Ear).is_some()
    }

    /// What to do in the desktop's own window, where that isn't clear by itself.
    pub fn advice(&self) -> String {
        let Some(s) = &self.system else { return String::new() };
        let mut words = vec![];
        if self.mouse.is_none() && self.ways(true).first() == Some(&Way::Portal) {
            let gnome = s.desktop.contains("GNOME");
            words.push(if gnome { tr!("In GNOME's window, switch on \"Allow Remote Interaction\", then press Share.") } else { tr!("One window asks whether Tux Clicker may click.") });
        }
        if self.key.is_none() && self.ways(false).first() == Some(&Way::Portal) {
            words.push(if words.is_empty() { tr!("It asks for the hotkey. Without it, the hotkey only works in this window.") } else { tr!("Another one asks for the hotkey. Without it, the hotkey only works in this window.") });
        }
        words.join(" ")
    }

    fn opener(&self, ask: bool) -> Opener {
        let desktop = self.system.as_ref().map(|s| s.desktop.clone()).unwrap_or_default();
        let wayland = self.system.as_ref().is_some_and(|s| s.wayland);
        Opener { kept: self.kept.clone(), hotkey: self.hotkey.clone(), output: self.output, desktop, wayland, presses: self.presses.clone(), ask }
    }

    /// Opens the ways to click and to listen. ask: the desktop or the system may put a question to the user for it. polite: but not for a password.
    fn set_up(&mut self, ask: bool, polite: bool, then: Then) {
        if self.job {
            return;
        }
        let clicks = if self.mouse.is_some() { vec![] } else { self.ways(true) };
        let keys = if self.key.is_some() && !self.deaf { vec![] } else { self.ways(false) };
        self.again = None;
        // Only the desktop itself asks politely, and once. The other ways need a password each time
        let ask = ask && (!polite || clicks.first() == Some(&Way::Portal) || keys.first() == Some(&Way::Portal));
        if ask {
            hold(&self.kept).set("asked", 1);
            self.key_asked |= !keys.is_empty();
        }
        self.asking = ask;
        let (opener, looked, hotkey) = (self.opener(ask), !keys.is_empty(), self.hotkey.clone());
        let there: Vec<Way> = self.key.iter().chain(&self.more).map(|k| k.way).collect();
        let open = move || {
            let (mouse, key) = opener.all(&clicks, &keys, !polite);
            let there: Vec<Way> = there.into_iter().chain(key.0.iter().map(|k| k.way)).collect();
            (mouse, key, opener.more(&there))
        };
        self.work(open, move |c, result| {
            c.asking = false;
            if let Some(((mouse, click_error), (mut key, key_error), mut more)) = result {
                if c.hotkey != hotkey {
                    key = key.filter(|one| one.change(&c.hotkey));
                    more.retain(|one| one.change(&c.hotkey));
                }
                let words = |e: Option<Trouble>| e.map(Trouble::words).unwrap_or_default();
                if mouse.is_some() {
                    c.mouse = mouse;
                }
                if key.is_some() {
                    c.key = key;
                    c.deaf = false;
                }
                c.more.retain(|k| Some(k.way) != c.key.as_ref().map(|main| main.way)); // the main one is at least as good
                c.more.extend(more);
                c.click_error = if c.mouse.is_some() { Words::default() } else { words(click_error) };
                if c.key.is_some() {
                    c.key_error.clear();
                } else if looked {
                    c.key_error = words(key_error);
                }
            } else {
                c.click_error = later!("The set-up broke down.").into();
            }
            then(c);
        });
    }

    pub fn key_gone(&mut self, id: u64) {
        if self.key.as_ref().is_some_and(|k| k.id == id) {
            self.drop_key();
            self.key_error = later!("The keyboard was unplugged, or the desktop took the hotkey back.").into();
            self.try_again();
        }
        let before = self.more.len();
        self.more.retain(|k| k.id != id);
        if self.more.len() < before {
            self.try_again();
        }
    }

    fn try_again(&mut self) {
        self.again = AGAIN.get(self.tries).map(|seconds| Instant::now() + Duration::from_secs(*seconds));
        self.tries += 1;
    }

    /// A way that was lost is tried again after a while, without a question.
    pub fn clock(&mut self) {
        if !self.job && self.again.is_some_and(|then| then <= Instant::now()) {
            self.set_up(false, false, Box::new(|c| {
                if c.key.is_none() {
                    c.try_again();
                }
            }));
        }
    }

    /// The same in the language of the user.
    pub fn shown_key(&self) -> String {
        shown(&self.key_words())
    }

    /// What the user presses. Desktops let them choose another key than the one here.
    pub fn key_words(&self) -> String {
        self.key.as_ref().and_then(Key::words).filter(|w| !w.is_empty()).unwrap_or_else(|| self.hotkey.to_string())
    }

    /// Everything that helps to find out why something doesn't work, in English for whoever helps. It holds nothing personal.
    pub fn report(&self) -> String {
        let Some(s) = &self.system else { return "The system is still being looked at.".into() };
        let heard = if self.heard.is_empty() { "not yet".into() } else { self.heard.iter().map(|(way, times)| format!("{} {times}", way.name())).collect::<Vec<_>>().join(", ") };
        let mut lines = self.state();
        lines.insert(1, format!("Heard:     {heard}"));
        format!("{}\n{}", s.about, lines.join("\n"))
    }

    /// The ways in use, and what failed. The first line is always there.
    fn state(&self) -> Vec<String> {
        let name = |way: Option<Way>| way.map_or("nothing", Way::name);
        let listeners = if self.key.is_none() && self.more.is_empty() { "nothing".into() } else { self.listeners().iter().map(Words::english).collect::<Vec<_>>().join(", ") };
        let main = if self.key.is_none() && !self.more.is_empty() { ", but nothing that hears it everywhere" } else { "" };
        let mut lines = vec![format!("In use:    clicks: {}; hotkey {}: {listeners}{main}", name(self.mouse_way()), self.key_words())];
        let deaf = if self.deaf { "the key came to the app's own window" } else { "" };
        for (what, error) in [("Clicks failed", self.click_error.english()), ("Hotkey failed", self.key_error.english()), ("Hotkey not heard", deaf.into())] {
            if !error.is_empty() {
                lines.push(format!("{what}: {error}"));
            }
        }
        lines
    }

    /// Keeps the report in a file as well, for somebody who helps from afar.
    pub fn keep_report(&mut self, now: bool) {
        if self.system.is_none() || !now && self.reported.0.elapsed() < REPORT {
            return;
        }
        let state = self.state().join("\n");
        if state != self.noted && !self.job {
            logs::note(&state);
            self.noted = state;
        }
        let report = format!("{}\n{}\n", crate::title(), self.report());
        if report != self.reported.1 {
            let _ = hold(&self.kept).beside("report.txt", &report); // it is no loss without
            self.reported.1 = report;
        }
        self.reported.0 = Instant::now();
    }

    // ---- clicking ----

    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    pub fn start(&mut self, mut plan: Plan) {
        if self.running() || self.job {
            return;
        }
        if self.there(true).is_empty() {
            self.failures.push(later!("No way to click was found on this system. The page SYSTEM says more.").into());
            return;
        }
        if self.mouse.as_ref().is_some_and(|(_, m)| !hold(m).prepare(plan.turns)) {
            self.drop_mouse();
        }
        if self.mouse.is_none() || self.key.is_none() && !self.there(false).is_empty() && !self.key_asked {
            // the hotkey too, or only STOP would end the clicks
            self.key_asked = true;
            let polite = self.mouse.is_some() && self.chosen(false) != Some(Way::Keyboard);
            let then = move |c: &mut Control| {
                if c.mouse.is_some() {
                    c.start(plan);
                } else {
                    c.failures.push(if c.click_error.is_empty() { SETUP.into() } else { c.click_error.clone() });
                }
            };
            self.set_up(true, polite, Box::new(then));
            return;
        }
        let Some((_, mouse)) = &self.mouse else { return };
        if plan.spot.is_some() && !self.listens() {
            self.failures.push(later!("Clicking at a fixed spot takes the pointer away from you, so it needs a working hotkey to stop it.").into());
            return;
        }
        if plan.interval > 0.0 {
            plan.interval = plan.interval.max(hold(mouse).fastest() * if plan.double { 2.0 } else { 1.0 });
        }
        self.last = 0;
        self.runs += 1;
        logs::note(&format!("Clicks begin: {plan}"));
        let run = Run::start(self.runs, plan, mouse.clone(), self.blocked.clone(), self.behind.clone(), self.post.clone());
        *hold(&self.presses.run) = Some(run.at.clone());
        self.run = Some(run);
    }

    pub fn stop(&mut self) {
        if let Some(run) = &mut self.run {
            let (over, id) = (run.stop(), run.at.id);
            self.run_over(id, Words::default());
            if !over {
                logs::note("The desktop doesn't answer, so the last click hangs. The next start opens the way to click anew");
                self.drop_mouse(); // that thread has it, and whoever wants it would hang as well
            }
        }
    }

    pub fn run_over(&mut self, id: u64, error: Words) {
        let Some(run) = self.run.take_if(|run| run.at.id == id) else { return }; // stopped by hand a moment ago
        *hold(&self.presses.run) = None;
        self.last = run.at.made();
        logs::note(&format!("Clicks end: {} in {:.1} s{}", self.last, run.at.lasted(), if error.is_empty() { String::new() } else { format!(". {}", error.english()) }));
        if !error.is_empty() {
            self.drop_mouse(); // such as a permission that was taken back
            self.click_error = error.clone();
            self.failures.push(error);
        }
    }

    pub fn close(&mut self) {
        self.stop();
        self.keep_report(true);
        self.more.clear();
        self.drop_key();
        self.drop_mouse();
        hold(&self.kept).save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_press_counts_once_on_however_many_ways_it_comes() {
        let (mut heard, start) = (Heard::default(), Instant::now());
        let mut press = |way, ms| heard.fresh(way, start + Duration::from_millis(ms));
        assert!(press(Way::Kde, 0) && !press(Way::Ear, 2) && !press(Way::Keyboard, 400));
        // a second one soon after it, and now the other way is faster
        assert!(press(Way::Ear, 450) && !press(Way::Kde, 460) && !press(Way::Keyboard, 470));
        // one way alone, as fast as somebody can press
        assert!(press(Way::Kde, 2000) && press(Way::Kde, 2080) && press(Way::Kde, 2160));
        assert!(!press(Way::Ear, 2170) && !press(Way::Ear, 2171) && !press(Way::Ear, 2172) && press(Way::Ear, 2250));
        // much later it is a new press, whoever tells of it
        assert!(press(Way::Keyboard, 5000));
    }
}
