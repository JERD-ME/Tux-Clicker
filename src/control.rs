//! Between the window and the clicking: which way is used, what the user still has to allow, and starting and stopping.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::base::{Msg, Post, Res, Trouble, failed, hold};
use crate::clicks::{Ask, How, Mouse, Plan, Progress, Run, SharedMouse, Turns};
use crate::codes::Mods;
use crate::finger::{Finger, Watch};
use crate::hotkey::{Hold, Hotkey, Stroke, Wanted, button_name, shown};
use crate::kde::{Action, KdeKey};
use crate::keyboards::{self, KeyboardKey};
use crate::menu_entry;
use crate::mice::{self, Mice};
use crate::portal::{PortalKey, PortalMouse};
use crate::settings::{Kept, SharedKept};
use crate::system::{System, Way};
use crate::uinput::VirtualMouse;
use crate::words::Words;
use crate::wlr::VirtualPointer;
use crate::x11::{Ear, Grab, XTest};
use crate::x11_mice::Button;
use crate::{access, logs, uinput, x11};

const SETUP: &str = later!("Set-up is needed first.");
const NO_WAY: &str = later!("No way to click was found on this system. The page System says more.");
const LATE: Duration = Duration::from_millis(700); // so much later than the first way, another one may tell of the same press
const REPORT: Duration = Duration::from_secs(5); // between two looks whether the report has changed
const BESIDE: &str = "kde-key-beside"; // in the settings, while KDE listens for the hotkey with more modifiers than its own
const AGAIN: [u64; 4] = [2, 5, 15, 60]; // seconds after which a way that was lost is tried again

type Then = Box<dyn FnOnce(&mut Control) + Send>;

fn nothing() -> Then {
    Box::new(|_| {})
}

fn wanted(hotkey: &Hotkey, switching: &[Switching]) -> Vec<Wanted> {
    std::iter::once(hotkey.wanted(0)).chain(switching.iter().map(|one| one.key.wanted(one.what))).collect()
}

/// The presses of the last moment, what each of them is for, and on which ways it was heard. Several ways listen at once, and one press must not count twice.
#[derive(Default)]
struct Heard(Vec<(Instant, u32, Vec<Way>)>);

impl Heard {
    /// Whether this is a new press, and not one that another way has told of already.
    fn fresh(&mut self, what: u32, way: Way, now: Instant) -> bool {
        self.0.retain(|(then, ..)| now.saturating_duration_since(*then) < LATE);
        if let Some((.., by)) = self.0.iter_mut().find(|(_, other, by)| *other == what && !by.contains(&way)) {
            by.push(way);
            return false;
        }
        self.0.push((now, what, vec![way]));
        true
    }
}

/// Which way tells of the key how surely. The surest of those on which it is down decides when it was let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Sure {
    /// The desktop, which may say so when another key was let go.
    Hardly,
    /// The X server on Wayland. It also says so when another window gets the keyboard.
    Mostly,
    Fully,
}

/// Where the hotkey or the mouse button is held down just now, for clicks that go on only as long as it is.
#[derive(Default)]
struct Held {
    /// The clicks go on only while the hotkey is.
    on: bool,
    /// On which ways it is down. No way: in our own window, or it is a mouse button.
    by: Vec<(Option<Way>, Sure)>,
}

impl Held {
    /// fresh: no other way has told of this press. Says whether the clicks are to go on (true) or to end (false), if this changes that.
    fn stroke(&mut self, way: Option<Way>, sure: Sure, stroke: Stroke, fresh: bool) -> Option<bool> {
        let place = self.by.iter().position(|(one, _)| *one == way);
        match (stroke, place) {
            (Stroke::Up, None) => None,
            (Stroke::Up, Some(place)) => {
                self.by.remove(place);
                let over = self.by.iter().all(|(_, other)| *other <= sure);
                over.then(|| self.by.clear()).map(|()| false)
            }
            (Stroke::Still, _) if !self.by.is_empty() => None,
            _ => {
                if place.is_none() {
                    self.by.push((way, sure));
                }
                (fresh || stroke == Stroke::Still).then_some(true)
            }
        }
    }

    /// This way tells nothing any more.
    fn without(&mut self, way: Way) -> Option<bool> {
        self.stroke(Some(way), Sure::Fully, Stroke::Up, false)
    }
}

/// The hotkey, for the threads that listen for it. It ends the clicks right there: the window may be busy, above all while it is clicked itself.
struct Presses {
    post: Post,
    run: Mutex<Option<Arc<Progress>>>,
    heard: Mutex<Heard>,
    held: Mutex<Held>,
}

impl Presses {
    fn stroke(&self, way: Way, sure: Sure, stroke: Stroke) {
        let fresh = stroke == Stroke::Down && hold(&self.heard).fresh(0, way, Instant::now());
        let run = hold(&self.run).clone(); // before the window hears of it, because it may start a new one at once
        if stroke == Stroke::Down {
            self.post.send(Msg::Pressed(way, fresh)); // before the end, so that the window learns of the key first
        }
        let mut held = hold(&self.held);
        if held.on {
            let change = held.stroke(Some(way), sure, stroke, fresh);
            drop(held);
            self.change(change, run, Some(way));
        } else if let Some(run) = run.filter(|_| fresh) {
            run.halt.set();
        }
    }

    fn change(&self, change: Option<bool>, run: Option<Arc<Progress>>, by: Option<Way>) {
        if let Some(down) = change {
            if let Some(way) = by.filter(|_| !down) {
                logs::note(&format!("The hotkey was let go, says {}", way.name()));
            }
            if let Some(run) = run.filter(|_| !down) {
                run.halt.set();
            }
            self.post.send(Msg::Held(down));
        }
    }

    /// The key is down, or was let go, in our own window, while nothing else hears it. The same for the mouse button in any window.
    fn here(&self, stroke: Stroke) {
        let change = hold(&self.held).stroke(None, Sure::Fully, stroke, true);
        self.change(change, hold(&self.run).clone(), None);
    }

    fn without(&self, way: Way) {
        let change = hold(&self.held).without(way);
        self.change(change, hold(&self.run).clone(), Some(way));
    }
}

/// Something that listens for the hotkey, or for that of a profile, for as long as it is kept.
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

    /// Listens for these from now on. No: this way has to be opened anew for another hotkey.
    fn change(&self, to: &[Wanted]) -> bool {
        match &self.by {
            Listener::Keyboard(by) => by.change(to.to_vec()),
            Listener::Ear(by) => by.change(to.to_vec()),
            _ => return false,
        }
        true
    }

    /// Whether it says without fail when the hotkey is let go, in every window.
    fn tells_up(&self) -> bool {
        self.everywhere() && matches!(self.by, Listener::X11(_) | Listener::Keyboard(_) | Listener::Ear(_))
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

/// The key that switches to a profile, and what listens for it alone. The ways that listen for several keys at once do that as well.
struct Switch {
    key: Hotkey,
    what: u32,
    by: Res<Key>,
}

/// What a profile has as its hotkey: its number, its name and the key.
#[derive(Clone, Debug, PartialEq)]
pub struct Switching {
    pub what: u32,
    pub name: String,
    pub key: Hotkey,
}

/// What listens for the mouse button that the clicks go with.
enum Listens {
    Mice(Mice),
    X11(#[allow(dead_code)] Button),
}

/// What gets in the way of clicks that go on only while the hotkey is held down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hitch {
    /// The desktop never says that the key was let go.
    Silent,
    /// It says so as soon as the app lets go of a key itself.
    OwnKeys,
    /// It says so when the user lets go of any other key.
    OtherKeys,
    /// It doesn't say so if Ctrl, Shift, Alt or Super is let go first.
    ModsFirst,
}

pub struct Control {
    pub kept: SharedKept,
    /// None while it is looked at.
    pub system: Option<System>,
    mouse: Option<(Way, SharedMouse)>,
    /// The shortest time between two clicks that arrives complete that way, in seconds.
    pub fastest: f64,
    /// The main way to listen for the hotkey.
    key: Option<Key>,
    /// What listens in addition, all at once. A single way that fails without a word would leave the hotkey dead.
    more: Vec<Key>,
    /// The profiles that have a key, and what listens for one of them alone.
    switching: Vec<Switching>,
    switches: Vec<Switch>,
    /// These are being opened just now.
    opening: bool,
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
    /// Why the mice couldn't be read, until that is said.
    button_error: Words,
    /// Something is looked for or asked for just now.
    pub job: bool,
    /// The hotkey was changed meanwhile, so it has to be set up after that.
    anew: bool,
    /// The user has to answer the desktop or the system.
    pub asking: bool,
    /// They were asked for the hotkey since the app was opened.
    key_asked: bool,
    /// What the user holds down for the clicks, if they are to go on only as long as that.
    hold: Hold,
    /// What tells of the mouse button. The mice stay open once they are, or each time would need the password.
    button: Option<Listens>,
    /// The button that is listened for just now: it is switched on.
    armed: Option<Watch>,
    /// What gets pressed, keys or mouse buttons, and how.
    pub output: Turns,
    pub how: How,
    /// How long a mouse button has to be held down before the clicks begin.
    pub hold_delay: Duration,
    pub run: Option<Run>,
    /// The run was wanted from outside, such as by a key of the user's desktop for --toggle. That can end it, too.
    pub called: bool,
    /// How many clicks the run before made.
    pub last: u64,
    blocked: Ask,
    behind: Ask,
    /// Whether the pointer is over our own window, but not over the test pad.
    ours: Ask,
    pub hotkey: Hotkey,
    post: Post,
    presses: Arc<Presses>,
    /// What the user has to be told.
    pub failures: Vec<Words>,
    runs: u64,
}

type Opened<T> = (Option<T>, Option<Trouble>);

/// What is to be opened: the ways to click and to listen, the best first, and the mice for a button that is held.
struct Opening {
    clicks: Vec<Way>,
    keys: Vec<Way>,
    mice: bool,
}

struct AllOpened {
    mouse: Opened<(Way, SharedMouse)>,
    key: Opened<Key>,
    mice: Opened<Mice>,
}

/// What a thread needs to open the ways to click and to listen. The user may take their time to answer.
#[derive(Clone)]
struct Opener {
    kept: SharedKept,
    hotkey: Hotkey,
    switching: Vec<Switching>,
    output: Turns,
    desktop: String,
    wayland: bool,
    presses: Arc<Presses>,
    ours: Ask,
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

    fn all(&self, what: &Opening, password: bool) -> AllOpened {
        let refused = |e: &Option<Trouble>| matches!(e, Some(Trouble::Refused(_)));
        let mut all = AllOpened { mouse: Self::first(&what.clicks, |way| self.mouse(way)), key: Self::first(&what.keys, |way| self.key(way)), mice: (None, None) };
        let locked_mouse = all.mouse.0.is_none() && what.clicks.contains(&Way::Kernel) && !refused(&all.mouse.1);
        let locked_key = all.key.0.is_none() && what.keys.contains(&Way::Keyboard) && !refused(&all.key.1);
        let locked_mice = what.mice && !mice::allowed() && !refused(&all.mouse.1);
        let asks = self.ask && password && (locked_mouse || locked_key || locked_mice);
        if asks {
            // one password for all of them
            let mut files = vec![];
            if locked_mouse || locked_mice {
                files.push(uinput::PATH.to_string());
            }
            if locked_key {
                files.extend(keyboards::find());
            }
            if locked_mice {
                files.extend(mice::find());
            }
            let done = access::borrow(&files, || {
                if locked_mouse {
                    all.mouse = Self::first(&[Way::Kernel], |way| self.mouse(way));
                }
                if locked_key {
                    all.key = Self::first(&[Way::Keyboard], |way| self.key(way));
                }
                if locked_mice {
                    all.mice = self.mice();
                }
            });
            if let Err(e) = done {
                if locked_mouse {
                    all.mouse.1 = Some(e.clone());
                }
                if locked_key {
                    all.key.1 = Some(e.clone());
                }
                if locked_mice {
                    all.mice.1 = Some(e);
                }
            }
        }
        if what.mice && !(asks && locked_mice) {
            all.mice = self.mice();
        }
        all
    }

    /// What the mouse button does when it is held down, or let go after that.
    fn finger(&self) -> Finger {
        let presses = self.presses.clone();
        Finger::new(self.ours.clone(), move |down| presses.here(if down { Stroke::Down } else { Stroke::Up }))
    }

    fn mice(&self) -> Opened<Mice> {
        let (post, other) = (self.presses.post.clone(), self.presses.post.clone());
        match Mice::open(self.finger(), move |e| post.send(Msg::ButtonFailed(e.into())), move || other.send(Msg::KeyChanged)) {
            Ok(mice) => (Some(mice), None),
            Err(e) => (None, Some(e)),
        }
    }

    fn button(&self, watch: Watch) -> Res<Button> {
        let (post, other) = (self.presses.post.clone(), self.presses.post.clone());
        Button::new(watch, self.finger(), move |e| post.send(Msg::ButtonFailed(e)), move || other.send(Msg::ButtonFailed(Trouble::Failed(later!("The X server is gone.").into()))))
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
                if !mouse.prepare(&self.output) && !token.is_empty() && self.ask {
                    drop(mouse); // the desktop has allowed the mouse alone
                    mouse = open("")?;
                }
                Box::new(mouse)
            }
        };
        if !mouse.prepare(&self.output) {
            return failed(say!("{way}: this can press mouse buttons here, but no keys.", way = way.name()));
        }
        Ok(Some((way, Arc::new(Mutex::new(mouse)))))
    }

    /// A main way to listen for the key. None: it needs a question first.
    fn key(&self, way: Way) -> Res<Option<Key>> {
        if way == Way::Keyboard && !keyboards::allowed() { Ok(None) } else { self.listen(way) }
    }

    /// All keys to listen for, on a way that can do that at once.
    fn wanted(&self) -> Vec<Wanted> {
        wanted(&self.hotkey, &self.switching)
    }

    fn number() -> u64 {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        NUMBER.fetch_add(1, Ordering::Relaxed)
    }

    fn lost(&self, id: u64) -> impl Fn() + Send + 'static {
        let post = self.presses.post.clone();
        move || post.send(Msg::KeyLost(id))
    }

    fn changed(&self) -> impl Fn() + Send + 'static {
        let post = self.presses.post.clone();
        move || post.send(Msg::KeyChanged)
    }

    /// Does what the hotkey or that of a profile is for, whichever it was.
    fn heard(&self, way: Way) -> impl Fn(u32, Stroke) + Send + 'static {
        let presses = self.presses.clone();
        let sure = match way {
            Way::Kde | Way::Portal => Sure::Hardly,
            Way::Ear if self.wayland => Sure::Mostly,
            _ => Sure::Fully,
        };
        move |what, stroke| {
            if what > 0 {
                if stroke == Stroke::Down && hold(&presses.heard).fresh(what, way, Instant::now()) {
                    presses.post.send(Msg::Switch(what));
                }
                return;
            }
            if stroke == Stroke::Down && way != Way::X11 && hold(&presses.run).is_none() {
                x11::wait_for_keyboard(); // the clicks begin with this
            }
            presses.stroke(way, sure, stroke);
        }
    }

    /// Listens for the key of a profile alone.
    fn switch(&self, way: Way, one: &Switching) -> Res<Key> {
        let (id, heard, what) = (Self::number(), self.heard(way), one.what);
        let heard = move |stroke| heard(what, stroke);
        let by = if way == Way::Kde {
            let (name, trigger) = (format!("kde-key-{what}"), one.key.trigger());
            let keep = hold(&self.kept).get(&name) == trigger;
            let all: Vec<u32> = self.switching.iter().map(|one| one.what).collect();
            let key = KdeKey::new(&one.key, Action::switch(what, &one.name), &all, keep, heard, self.lost(id), self.changed())?;
            hold(&self.kept).set(&name, &trigger);
            Listener::Kde(key)
        } else {
            Listener::X11(Grab::new(one.key.code, one.key.mods, heard)?)
        };
        Ok(Key { id, way, by })
    }

    fn listen(&self, way: Way) -> Res<Option<Key>> {
        let (id, key, trigger, heard) = (Self::number(), &self.hotkey, self.hotkey.trigger(), self.heard(way));
        let toggle = || {
            let heard = self.heard(way);
            move |stroke| heard(0, stroke)
        };
        let by = match way {
            Way::X11 => Listener::X11(Grab::new(key.code, key.mods, toggle())?),
            Way::Ear => Listener::Ear(Ear::new(self.wanted(), self.wayland, heard, self.lost(id))?),
            Way::Keyboard => Listener::Keyboard(KeyboardKey::new(self.wanted(), heard, self.lost(id), self.changed())?),
            Way::Kde => {
                let mut kept = hold(&self.kept);
                let keep = kept.get("kde-key") == trigger && kept.get(BESIDE).is_empty();
                kept.forget(BESIDE);
                drop(kept);
                let all: Vec<u32> = self.switching.iter().map(|one| one.what).collect();
                let one = KdeKey::new(key, Action::toggle(), &all, keep, toggle(), self.lost(id), self.changed())?;
                hold(&self.kept).set("kde-key", &trigger);
                Listener::Kde(one)
            }
            _ => {
                if !self.ask && hold(&self.kept).get("portal-key") != trigger {
                    return Ok(None);
                }
                self.show_ourselves();
                let turn = hold(&self.kept).number("portal-turn", 0);
                let open = |turn: i64| PortalKey::new(&trigger, turn, toggle(), self.lost(id), self.changed());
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
    /// ours: whether the pointer is over our own window, and not where it wants clicks.
    pub fn new(post: Post, blocked: Ask, behind: Ask, ours: Ask) -> Control {
        let kept = Kept::open("clicks");
        let hotkey = Hotkey::load(hold(&kept).get("hotkey"));
        Control {
            kept,
            system: None,
            mouse: None,
            fastest: 0.001,
            key: None,
            more: vec![],
            switching: vec![],
            switches: vec![],
            opening: false,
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
            button_error: Words::default(),
            job: false,
            anew: false,
            asking: false,
            key_asked: false,
            hold: Hold::Never,
            button: None,
            armed: None,
            output: Turns::new(vec![]),
            how: How::Once,
            hold_delay: Duration::ZERO,
            run: None,
            called: false,
            last: 0,
            blocked,
            behind,
            ours,
            hotkey,
            presses: Arc::new(Presses { post: post.clone(), run: Mutex::new(None), heard: Mutex::default(), held: Mutex::default() }),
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
            c.set_up(false, false, false, Box::new(Control::first_start));
        });
    }

    /// The first start on a desktop that asks: it asks now, or nobody would know that the hotkey needs it.
    fn first_start(&mut self) {
        let portal = |ways: Vec<Way>, there: bool| !there && ways.first() == Some(&Way::Portal);
        if !self.needs_setup().is_empty() && self.number("asked") == 0 && (portal(self.ways(true), self.mouse.is_some()) || portal(self.ways(false), self.key.is_some())) {
            self.set_up(true, true, false, nothing());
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
                    c.set_up(c.mouse.is_some(), true, false, nothing()); // whoever just said no to the clicks isn't asked for them again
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
        self.set_up(false, false, false, nothing());
    }

    pub fn set_hotkey(&mut self, key: Hotkey) {
        self.stop(); // what it holds down could keep the new key from being heard, and the key of before won't be let go
        hold(&self.presses.held).by.clear();
        hold(&self.kept).set("hotkey", key.dump());
        self.hotkey = key;
        self.dead.clear();
        self.heard.clear();
        self.heard_by = None;
        let all = self.wanted();
        self.more.retain(|one| one.change(&all));
        if !self.key.as_ref().is_some_and(|one| one.change(&all)) {
            self.drop_key();
            self.anew = self.job;
            self.set_up(true, true, false, nothing());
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
        if let Some(key) = self.key.take() {
            self.presses.without(key.way);
        }
        self.key_error.clear();
        self.deaf = false;
    }

    /// Ends these of the ways that listen in addition. The hotkey counts as let go on them.
    fn drop_more(&mut self, which: impl Fn(&Key) -> bool) -> bool {
        let gone: Vec<Key> = self.more.extract_if(.., |one| which(one)).collect();
        gone.iter().for_each(|key| self.presses.without(key.way));
        !gone.is_empty()
    }

    fn wanted(&self) -> Vec<Wanted> {
        wanted(&self.hotkey, &self.switching)
    }

    // ---- the hotkeys of the profiles ----

    /// Listens for these from now on.
    pub fn set_switches(&mut self, to: Vec<Switching>) {
        if self.switching == to {
            return;
        }
        for gone in self.switching.iter().filter(|old| to.iter().all(|new| new.what != old.what)) {
            hold(&self.kept).forget(&format!("kde-key-{}", gone.what));
        }
        self.switching = to;
        let all = self.wanted();
        for one in self.key.iter().chain(&self.more) {
            one.change(&all);
        }
        for old in self.switches.extract_if(.., |old| !self.switching.iter().any(|new| new.what == old.what && new.key == old.key)) {
            if let (Ok(Key { by: Listener::Kde(key), .. }), true) = (&old.by, self.switching.iter().all(|new| new.what != old.what)) {
                key.forget();
            }
        }
        self.open_switches();
    }

    /// The way on which each key needs something that listens for it alone. None: another one hears them all.
    fn switch_way(&self) -> Option<Way> {
        let single = self.there(false).iter().copied().find(|way| matches!(way, Way::X11 | Way::Kde));
        single.filter(|_| self.key.as_ref().is_some_and(|key| key.way != Way::Keyboard))
    }

    /// Opens what is missing, in a thread of its own, because the desktop may take its time.
    fn open_switches(&mut self) {
        let Some(way) = self.switch_way().filter(|_| !self.opening) else { return };
        let missing: Vec<Switching> = self.switching.iter().filter(|new| self.switches.iter().all(|old| old.what != new.what)).cloned().collect();
        if missing.is_empty() {
            return;
        }
        self.opening = true;
        let (opener, post) = (self.opener(false), self.post.clone());
        std::thread::spawn(move || {
            let open = |one: Switching| Switch { by: opener.switch(way, &one), what: one.what, key: one.key };
            let found: Vec<Switch> = missing.into_iter().map(open).collect();
            post.send(Msg::Done(Box::new(move |c| {
                c.opening = false;
                let wanted = |new: &Switch| c.switching.iter().any(|one| one.what == new.what && one.key == new.key);
                let found: Vec<Switch> = found.into_iter().filter(|new| c.switch_way() == Some(way) && wanted(new)).collect();
                c.switches.extend(found);
                c.open_switches(); // if others were chosen meanwhile
            })));
        });
    }

    /// Whether the key of this profile is heard in every window, and what went wrong if it isn't.
    pub fn switch_state(&self, what: u32) -> (bool, Words) {
        let one = self.switches.iter().find(|one| one.what == what);
        let whole = |key: &Key| key.everywhere() && matches!(key.by, Listener::Keyboard(_) | Listener::Ear(_));
        let works = self.key.iter().chain(&self.more).any(whole) || self.keeps_switch(what);
        let error = one.and_then(|one| one.by.as_ref().err()).map(|e| e.clone().words()).unwrap_or_default();
        (works || self.opening, error)
    }

    /// Whether the desktop keeps the key of this profile for itself, so that no window gets it.
    pub fn keeps_switch(&self, what: u32) -> bool {
        self.switches.iter().any(|one| one.what == what && one.by.as_ref().is_ok_and(|key| key.words().is_none_or(|words| !words.is_empty())))
    }

    // ---- clicks that go on only while something is held down ----

    /// What the user holds down for the clicks. Those that go on just now end if this changes, or it would no longer be clear what ends them.
    pub fn set_hold(&mut self, hold_what: Hold) {
        if self.hold != hold_what {
            self.stop();
            self.hold = hold_what;
            *hold(&self.presses.held) = Held { on: hold_what == Hold::Key, by: vec![] };
        }
    }

    pub fn hold(&self) -> Hold {
        self.hold
    }

    /// Whether the clicks go on only while the hotkey is held down.
    pub fn while_down(&self) -> bool {
        self.hold == Hold::Key
    }

    /// Whether the clicks begin as soon as the mouse button is held down.
    pub fn armed(&self) -> bool {
        self.armed.is_some()
    }

    /// Where the app clicks with the button that is held, the press of the user is the first click. This is how many seconds that lasts.
    pub fn first_click(&self) -> Option<f64> {
        self.armed.filter(|watch| watch.hide).map(|watch| watch.delay.as_secs_f64())
    }

    /// Whether something goes on, or begins as soon as the mouse button is held down.
    pub fn is_on(&self) -> bool {
        self.running() || self.armed()
    }

    /// How many mice there are, and how many of them are heard. None: it isn't known, or doesn't matter, as on X11.
    pub fn mice(&self) -> Option<(usize, usize)> {
        if let Some(Listens::Mice(mice)) = &self.button { Some(mice.heard()) } else { None }
    }

    /// Whether the system has to be asked for the password before the mouse button can be heard.
    pub fn button_needs_password(&self) -> bool {
        matches!(self.hold, Hold::Button(_)) && self.system.as_ref().is_some_and(|s| s.wayland) && self.button.is_none() && !mice::allowed()
    }

    /// Has the clicks begin as soon as the mouse button is held down, until stop().
    pub fn arm(&mut self) {
        let Hold::Button(button) = self.hold else { return };
        if self.is_on() || self.job {
            return;
        }
        if self.there(true).is_empty() {
            self.failures.push(NO_WAY.into());
            return;
        }
        let watch = Watch { button, hide: self.output.all().any(|code| code == button), delay: self.hold_delay };
        let wayland = self.system.as_ref().is_some_and(|s| s.wayland);
        let missing = wayland && !matches!(&self.button, Some(Listens::Mice(mice)) if mice.heard().0 == mice.heard().1);
        if self.mouse.is_some() && !missing && (self.key.is_some() || self.there(false).is_empty() || self.key_asked) {
            self.arm_now(watch);
            return;
        }
        // the hotkey now too, or the first press of the button would have to wait for that
        self.key_asked = true;
        let polite = self.mouse.is_some() && !missing && self.chosen(false) != Some(Way::Keyboard);
        self.set_up(true, polite, missing, Box::new(move |c| {
            let error = std::mem::take(&mut c.button_error);
            if c.mouse.is_none() {
                c.failures.push(if c.click_error.is_empty() { SETUP.into() } else { c.click_error.clone() });
            } else if !error.is_empty() {
                c.failures.push(error);
            } else {
                c.arm_now(watch);
            }
        }));
    }

    fn arm_now(&mut self, watch: Watch) {
        if self.system.as_ref().is_some_and(|s| !s.wayland) {
            match self.opener(false).button(watch) {
                Ok(button) => self.button = Some(Listens::X11(button)),
                Err(e) => return self.failures.push(e.words()),
            }
        } else if let Some(Listens::Mice(mice)) = &self.button {
            mice.watch(Some(watch));
        } else {
            return;
        }
        self.last = 0;
        self.armed = Some(watch);
        let heard = self.mice().map(|(there, heard)| format!(", read from {heard} of {there} mice")).unwrap_or_default();
        logs::note(&format!("Switched on: clicks while the {} is held down{heard}", button_name(watch.button).to_lowercase()));
    }

    fn disarm(&mut self) {
        if self.armed.take().is_some() {
            match &self.button {
                Some(Listens::Mice(mice)) => mice.watch(None),
                _ => self.button = None,
            }
            hold(&self.presses.held).by.clear();
            logs::note("Switched off");
        }
    }

    /// The mouse button is held down, and can't be used.
    pub fn button_failed(&mut self, e: Trouble) {
        if self.armed() {
            self.stop();
            self.failures.push(say!("The mouse button that you hold can't be used here: {e}", e = e));
        }
    }

    /// Whether the hotkey or the mouse button is held down just now, as far as that is known.
    pub fn is_down(&self) -> bool {
        !hold(&self.presses.held).by.is_empty()
    }

    /// The hotkey is down in our own window, or was let go there, and nothing else hears it.
    pub fn key_here(&self, down: bool) {
        self.presses.here(if down { Stroke::Down } else { Stroke::Up });
    }

    /// What gets in the way of that with the ways that listen now.
    pub fn hitch(&self) -> Option<Hitch> {
        let key = self.key.as_ref()?;
        if key.tells_up() || self.more.iter().any(Key::tells_up) {
            return None;
        }
        let of_kde = match &key.by {
            Listener::Kde(key) if !key.tells_up => return Some(Hitch::Silent),
            Listener::Kde(_) => true,
            _ => self.system.as_ref().is_some_and(|s| s.desktop.to_uppercase().contains("KDE")),
        };
        if of_kde {
            Some(if self.output.has_key() && self.how != How::Held { Hitch::OwnKeys } else { Hitch::OtherKeys })
        } else {
            (self.hotkey.mods != Mods(0)).then_some(Hitch::ModsFirst)
        }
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
        self.set_up(true, false, false, nothing());
    }

    pub fn use_password(&mut self) {
        hold(&self.kept).set("key-way", Way::Keyboard.id());
        self.dead.clear();
        self.drop_key();
        self.set_up(true, false, false, nothing());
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
                    key.change(&c.wanted());
                    c.drop_more(|k| k.way == Way::Keyboard); // which heard only some of them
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

    /// Whether the desktop keeps the hotkey for itself, so that no window gets it.
    pub fn keeps_key(&self) -> bool {
        !self.deaf && matches!(self.key_way(), Some(Way::X11 | Way::Kde | Way::Portal))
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
            self.set_up(false, false, false, nothing());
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
        Opener { kept: self.kept.clone(), hotkey: self.hotkey.clone(), switching: self.switching.clone(), output: self.output.clone(), desktop, wayland, presses: self.presses.clone(), ours: self.ours.clone(), ask }
    }

    /// Opens the ways to click and to listen. ask: the desktop or the system may put a question to the user for it. polite: but not for a password.
    /// mice: these as well, for a button that is held.
    fn set_up(&mut self, ask: bool, polite: bool, mice: bool, then: Then) {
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
        let what = Opening { clicks, keys, mice };
        let there: Vec<Way> = self.key.iter().chain(&self.more).map(|k| k.way).collect();
        let open = move || {
            let all = opener.all(&what, !polite);
            let there: Vec<Way> = there.into_iter().chain(all.key.0.iter().map(|k| k.way)).collect();
            (all, opener.more(&there))
        };
        self.work(open, move |c, result| {
            c.asking = false;
            if let Some((AllOpened { mouse: (mouse, click_error), key: (mut key, key_error), mice: (mice, button_error) }, mut more)) = result {
                let all = c.wanted();
                key = key.filter(|one| one.change(&all) || c.hotkey == hotkey);
                more.retain(|one| one.change(&all) || c.hotkey == hotkey);
                let words = |e: Option<Trouble>| e.map(Trouble::words).unwrap_or_default();
                if let Some(mice) = mice {
                    c.button = Some(Listens::Mice(mice));
                }
                c.button_error = words(button_error);
                if let Some((_, one)) = &mouse {
                    c.fastest = hold(one).fastest();
                    c.mouse = mouse;
                }
                if key.is_some() {
                    c.drop_key();
                    c.key = key;
                }
                let main = c.key_way();
                c.drop_more(|k| Some(k.way) == main); // the main one is at least as good
                c.more.extend(more);
                c.click_error = if c.mouse.is_some() { Words::default() } else { words(click_error) };
                if c.key.is_some() {
                    c.key_error.clear();
                } else if looked {
                    c.key_error = words(key_error);
                }
                if c.switches.iter().any(|one| one.by.as_ref().map_or(true, |key| Some(key.way) != c.switch_way())) {
                    c.switches.clear();
                }
                c.open_switches();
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
        let lost = self.drop_more(|k| k.id == id);
        let before = self.switches.len();
        self.switches.retain(|one| one.by.as_ref().map_or(true, |key| key.id != id));
        if lost || self.switches.len() < before {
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
            self.set_up(false, false, false, Box::new(|c| {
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

    /// while_down: only as long as the hotkey or the mouse button is held down.
    pub fn start(&mut self, plan: Plan, while_down: bool) {
        if self.running() || self.job || while_down && !self.is_down() {
            return;
        }
        if self.there(true).is_empty() {
            self.failures.push(NO_WAY.into());
            return;
        }
        if self.mouse.as_ref().is_some_and(|(_, m)| !hold(m).prepare(&plan.turns)) {
            self.drop_mouse();
        }
        if self.mouse.is_none() || self.key.is_none() && !self.there(false).is_empty() && !self.key_asked {
            // the hotkey too, or only the button Stop would end the clicks
            self.key_asked = true;
            let polite = self.mouse.is_some() && self.chosen(false) != Some(Way::Keyboard);
            let then = move |c: &mut Control| {
                if c.mouse.is_some() {
                    c.start(plan, while_down); // whoever has let go of the key to answer the question has to press it again
                } else {
                    c.failures.push(if c.click_error.is_empty() { SETUP.into() } else { c.click_error.clone() });
                }
            };
            self.set_up(true, polite, false, Box::new(then));
            return;
        }
        if let Some(why) = self.unwise(&plan, while_down) {
            self.failures.push(why);
            return;
        }
        let Some((_, mouse)) = &self.mouse else { return };
        self.last = 0;
        self.runs += 1;
        logs::note(&format!("Clicks begin: {plan}"));
        let run = Run::start(self.runs, plan, mouse.clone(), self.blocked.clone(), self.behind.clone(), self.post.clone());
        *hold(&self.presses.run) = Some(run.at.clone());
        self.run = Some(run);
    }

    /// Why this can't be done with the ways that listen now, if that is so. Whatever is started has to end by the hotkey.
    fn unwise(&self, plan: &Plan, while_down: bool) -> Option<Words> {
        if self.armed() {
            return None; // it ends when the mouse button is let go
        }
        if plan.spot.is_some() && !self.listens() {
            return Some(later!("Clicking at a fixed spot takes the pointer away from you, so it needs a working hotkey to stop it.").into());
        }
        if while_down {
            let key = self.shown_key();
            match self.hitch() {
                Some(Hitch::Silent) => return Some(say!("This version of KDE Plasma doesn't tell when {key} is let go, so the clicks would never end. Press \"Read the keyboard too\" on the page Clicker, or choose to start and stop with the hotkey.", key = key)),
                Some(Hitch::OwnKeys) => return Some(say!("KDE Plasma takes {key} for let go as soon as the app itself lets go of a key. Press \"Read the keyboard too\" on the page Clicker, or choose to start and stop with the hotkey.", key = key)),
                _ => {}
            }
        }
        let held = plan.how == How::Held;
        if held && plan.turns.has_button() && !self.listens() && !self.called {
            return Some(later!("While a mouse button is held down, no other window gets the mouse, so it needs a working hotkey to let it go.").into());
        }
        // one that is only pressed now and then leaves enough time for the hotkey between two presses
        if !self.hears_beside(plan.turns.mods()) && held {
            return Some(later!("Your desktop doesn't hear the hotkey while Ctrl, Shift, Alt or Super is held down. Press \"Read the keyboard too\" on the page Clicker, or hold down another key.").into());
        }
        None
    }

    /// Whether the hotkey still arrives while the app itself has these down. On KDE this sees to it.
    fn hears_beside(&self, mods: Mods) -> bool {
        // these look at the keys of the user alone
        if mods == Mods(0) || self.key.iter().chain(&self.more).any(|key| key.everywhere() && matches!(key.by, Listener::Keyboard(_) | Listener::Ear(_))) {
            return true;
        }
        match self.key.as_ref().map(|key| &key.by) {
            Some(Listener::Kde(key)) => {
                hold(&self.kept).set(BESIDE, 1);
                let heard = key.beside(mods);
                if !heard {
                    hold(&self.kept).forget(BESIDE);
                }
                heard
            }
            Some(_) => false,
            None => true, // it only works in our own window anyway, and there everything is let go
        }
    }

    /// KDE listens for the hotkey as before.
    fn hear_alone(&self) {
        if let Some(Key { by: Listener::Kde(key), .. }) = &self.key {
            key.alone();
        }
        hold(&self.kept).forget(BESIDE);
    }

    /// Ends everything, also the listening for the mouse button.
    pub fn stop(&mut self) {
        self.disarm();
        self.end_clicks();
    }

    /// Ends the clicks. With the next time that the mouse button is held down, they begin again.
    pub fn end_clicks(&mut self) {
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
        self.hear_alone();
        self.last = if run.at.plan.how == How::Held { 0 } else { run.at.made() };
        logs::note(&format!("Clicks end: {} in {:.1} s{}", run.at.made(), run.at.lasted(), if error.is_empty() { String::new() } else { format!(". {}", error.english()) }));
        if !error.is_empty() {
            self.disarm();
            self.drop_mouse(); // such as a permission that was taken back
            self.click_error = error.clone();
            self.failures.push(error);
        }
    }

    pub fn close(&mut self) {
        self.stop();
        self.button = None;
        self.keep_report(true);
        self.more.clear();
        self.switches.clear();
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
        let mut press = |way, ms| heard.fresh(0, way, start + Duration::from_millis(ms));
        assert!(press(Way::Kde, 0) && !press(Way::Ear, 2) && !press(Way::Keyboard, 400));
        // a second one soon after it, and now the other way is faster
        assert!(press(Way::Ear, 450) && !press(Way::Kde, 460) && !press(Way::Keyboard, 470));
        // one way alone, as fast as somebody can press
        assert!(press(Way::Kde, 2000) && press(Way::Kde, 2080) && press(Way::Kde, 2160));
        assert!(!press(Way::Ear, 2170) && !press(Way::Ear, 2171) && !press(Way::Ear, 2172) && press(Way::Ear, 2250));
        // much later it is a new press, whoever tells of it
        assert!(press(Way::Keyboard, 5000));
        // another key at the same time is another press
        assert!(heard.fresh(2, Way::Ear, start + Duration::from_millis(5001)) && !heard.fresh(2, Way::Keyboard, start + Duration::from_millis(5002)));
    }

    #[test]
    fn a_held_key_ends_with_the_surest_way_that_hears_it() {
        let (kde, keyboard, ear) = ((Some(Way::Kde), Sure::Hardly), (Some(Way::Keyboard), Sure::Fully), (Some(Way::Ear), Sure::Mostly));
        let mut held = Held::default();
        let mut stroke = |(way, sure), stroke, fresh| held.stroke(way, sure, stroke, fresh);
        // KDE alone: whatever it says goes, and a key that comes again is still down
        assert_eq!([stroke(kde, Stroke::Down, true), stroke(kde, Stroke::Up, false), stroke(kde, Stroke::Up, false)], [Some(true), Some(false), None]);
        assert_eq!([stroke(kde, Stroke::Still, false), stroke(kde, Stroke::Still, false), stroke(kde, Stroke::Up, false)], [Some(true), None, Some(false)]);
        // the keyboard itself knows better
        assert_eq!([stroke(kde, Stroke::Down, true), stroke(keyboard, Stroke::Down, false), stroke(kde, Stroke::Up, false)], [Some(true), None, None]);
        assert_eq!([stroke(ear, Stroke::Down, false), stroke(ear, Stroke::Up, false), stroke(keyboard, Stroke::Up, false)], [None, None, Some(false)]);
        // a way that is late tells of a press that is over
        assert_eq!([stroke(keyboard, Stroke::Down, true), stroke(keyboard, Stroke::Up, false), stroke(kde, Stroke::Down, false)], [Some(true), Some(false), None]);
        // one that is gone says nothing more, so what it said last doesn't count
        stroke(keyboard, Stroke::Down, true);
        assert_eq!([held.without(Way::Keyboard), held.without(Way::Keyboard)], [Some(false), None]);
        assert!(held.by.is_empty());
    }
}
