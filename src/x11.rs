//! X11: clicks and key presses through its XTEST extension, and one key for the whole desktop. Neither needs any permission there.

use std::collections::HashSet;
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, GrabMode, ModMask, Window, WindowClass};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::base::{Bell, Halt, Res, failed, hold, wait_for};
use crate::clicks::{Mouse, Turns, our_mods};
use crate::codes::{ALT, CTRL, LAST_BUTTON, LAST_KEY, LEFT, Mods, SHIFT, SUPER, X_OFFSET, is_key, x_button};
use crate::hotkey::{Stroke, Wanted};

const HELD: f64 = 0.02; // seconds that a click waits for the one before it. Longer than that, and the user holds the button down
const DEAF: f64 = 1.0; // seconds after which a program that doesn't answer isn't waited for
const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
pub const BUTTON_PRESS: u8 = 4;
pub const BUTTON_RELEASE: u8 = 5;
pub const MOTION: u8 = 6;
const PAUSE: f64 = 3.0; // seconds between two looks for an X server that isn't there yet
const STILL: Duration = Duration::from_millis(700); // a key that is held comes again within that
const RETURN: Duration = Duration::from_millis(20); // so long after the hotkey, a grab must have heard it too, if it hears it at all

macro_rules! x_trouble {
    ($($kind:ty),*) => { $(impl From<$kind> for crate::base::Trouble {
        fn from(e: $kind) -> Self {
            crate::base::Trouble::Failed(say!("The X server refused something: {e}", e = e))
        }
    })* };
}
x_trouble!(x11rb::errors::ConnectionError, x11rb::errors::ReplyError, x11rb::errors::ReplyOrIdError);

pub fn connect() -> Res<(RustConnection, Window)> {
    match x11rb::connect(None) {
        Ok((x, screen)) => {
            let root = x.setup().roots[screen].root;
            Ok((x, root))
        }
        Err(_) => failed(say!("The X server {name} doesn't answer.", name = std::env::var("DISPLAY").unwrap_or_else(|_| "(none)".into()))),
    }
}

pub struct XTest {
    x: RustConnection,
    root: Window,
    protocols: Atom,
    ping: Atom,
    extents: Atom,
    /// Never shown.
    window: Window,
    asked: u32,
    /// Windows that say they answer, but don't.
    deaf: HashSet<Window>,
    /// The button of the last click, until the next one has waited for it.
    last: Option<u8>,
}

impl XTest {
    pub fn new() -> Res<XTest> {
        let (x, root) = connect()?;
        if x.xtest_get_version(2, 2).ok().and_then(|c| c.reply().ok()).is_none() {
            return failed("This X server doesn't have the XTEST extension.");
        }
        let atom = |name: &str| -> Res<Atom> { Ok(x.intern_atom(false, name.as_bytes())?.reply()?.atom) };
        let (protocols, ping, extents) = (atom("WM_PROTOCOLS")?, atom("_NET_WM_PING")?, atom("_NET_REQUEST_FRAME_EXTENTS")?);
        let window = x.generate_id()?;
        x.create_window(0, window, root, -10, -10, 1, 1, 0, WindowClass::COPY_FROM_PARENT, 0, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE))?;
        x.flush()?;
        Ok(XTest { x, root, protocols, ping, extents, window, asked: 0, deaf: HashSet::new(), last: None })
    }

    /// Where the pointer is.
    pub fn place(&self) -> Res<(i32, i32)> {
        let at = self.x.query_pointer(self.root)?.reply()?;
        Ok((at.root_x as i32, at.root_y as i32))
    }

    fn fake(&self, kind: u8, detail: u8) -> Res<()> {
        self.x.xtest_fake_input(kind, detail, 0, x11rb::NONE, 0, 0, 0)?;
        Ok(())
    }

    fn click(&self, button: u8) -> Res<()> {
        self.fake(BUTTON_PRESS, button)?;
        self.fake(BUTTON_RELEASE, button)
    }

    fn sync(&self) -> Res<()> {
        self.x.get_input_focus()?.reply()?;
        Ok(())
    }

    fn is_down(&self, button: u8) -> Res<bool> {
        Ok(button <= 5 && u16::from(self.x.query_pointer(self.root)?.reply()?.mask) & 128 << button != 0)
    }

    /// Waits until the last click with this button is through.
    fn wait_up(&self, button: u8, longest: f64) -> Res<()> {
        let began = Instant::now();
        while self.is_down(button)? && began.elapsed().as_secs_f64() < longest {
            std::thread::sleep(Duration::from_micros(100));
        }
        Ok(())
    }

    /// The window below the pointer that answers questions.
    fn target(&self) -> Option<Window> {
        let (mut window, mut found) = (self.root, None);
        while window != 0 {
            if self.answers(window) {
                found = Some(window);
            }
            window = self.x.query_pointer(window).ok()?.reply().ok()?.child;
        }
        found
    }

    /// The window that gets the keys, if it answers questions.
    fn listener(&self) -> Option<Window> {
        let mut window = self.x.get_input_focus().ok()?.reply().ok()?.focus;
        while window > 1 && window != self.root {
            // 1: the keys go wherever the pointer is
            if self.answers(window) {
                return Some(window);
            }
            window = self.x.query_tree(window).ok()?.reply().ok()?.parent;
        }
        None
    }

    fn answers(&self, window: Window) -> bool {
        let look = || self.x.get_property(false, window, self.protocols, AtomEnum::ATOM, 0, 64).ok()?.reply().ok();
        window != self.root && look().is_some_and(|p| p.value32().is_some_and(|mut all| all.any(|a| a == self.ping)))
    }

    /// Waits until the program that gets the clicks has worked through them, and the window manager through what they gave it to do. The X server
    /// would keep any number of them for a slow program, which would go on clicking long after the stop. Window managers have as much to do: many
    /// programs, all those with Qt among them, note the time of every key and click at their window, and the manager is told each time.
    /// windows: that below the pointer for clicks, and that with the keyboard for keys.
    /// manager: whether to wait for that one, too. It isn't needed where it looks at every single click anyway.
    /// halt: ends the waiting. The program may be this one, whose window waits for this thread then and can't answer.
    fn settle(&mut self, halt: &Halt, mut windows: Vec<Window>, manager: bool) -> Res<()> {
        // To be told what happens to the desktop's own window and those on it. Programs answer there, Qt to the first kind only.
        // Only now, or everything that happens on the desktop would pile up here
        let news = EventMask::STRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_NOTIFY;
        self.x.change_window_attributes(self.root, &ChangeWindowAttributesAux::new().event_mask(news))?;
        self.asked = self.asked % 0x3fff_ffff + 1;
        windows.dedup(); // clicks and keys may go to the same one
        windows.extend(manager.then_some(self.window));
        for one in windows {
            // one after the other, because the first ones make work for the last
            if self.deaf.contains(&one) {
                continue;
            }
            if one == self.window {
                // how wide the frame of our window would be. The answer is written at the window, and means nothing here
                self.tell(self.root, self.window, self.extents, news | EventMask::SUBSTRUCTURE_REDIRECT, [0; 5])?;
            } else {
                // with this question, window managers find out whether a program still runs
                self.tell(one, one, self.protocols, EventMask::NO_EVENT, [self.ping, self.asked, one, 0, 0])?;
            }
            self.x.flush()?;
            if !self.hear(halt, one)? {
                if halt.is_set() {
                    break;
                }
                self.deaf.insert(one);
            }
        }
        self.x.change_window_attributes(self.root, &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT))?;
        self.x.flush()?;
        Ok(())
    }

    /// Waits for the answer to the last question.
    fn hear(&self, halt: &Halt, one: Window) -> Res<bool> {
        let began = Instant::now();
        let mut answered = false;
        while !answered && !halt.is_set() {
            let left = DEAF - began.elapsed().as_secs_f64();
            if left <= 0.0 {
                break;
            }
            let mut none = true;
            while let Some(event) = self.x.poll_for_event()? {
                none = false;
                answered |= match event {
                    Event::PropertyNotify(e) => one == self.window && e.window == self.window,
                    Event::ClientMessage(e) => e.type_ == self.protocols && e.data.as_data32()[1] == self.asked,
                    _ => false,
                };
            }
            if none {
                wait_for(&[self.x.stream().as_fd()], Some(left.min(0.01)));
            }
        }
        Ok(answered)
    }

    fn tell(&self, to: Window, about: Window, what: Atom, mask: EventMask, words: [u32; 5]) -> Res<()> {
        self.x.send_event(false, to, mask, ClientMessageEvent::new(32, about, what, words))?;
        Ok(())
    }
}

impl Mouse for XTest {
    fn fastest(&self) -> f64 {
        0.001
    }

    fn beat(&self) -> f64 {
        0.0
    }

    fn prepare(&mut self, turns: &Turns) -> bool {
        turns.all().all(|code| (1..=LAST_KEY).contains(&code) || (LEFT..=LAST_BUTTON).contains(&code))
    }

    fn button(&mut self, code: u16, down: bool) -> Res<()> {
        let button = (!is_key(code)).then(|| x_button(code));
        if down {
            // the click before may have been one with another button
            for one in button.into_iter().chain(self.last.take().filter(|last| Some(*last) != button)) {
                self.wait_up(one, HELD)?;
            }
        } else {
            self.last = button;
        }
        match button {
            Some(button) => self.fake(if down { BUTTON_PRESS } else { BUTTON_RELEASE }, button)?,
            None => {
                PRESSED.store(code as u8 + X_OFFSET, Relaxed);
                self.fake(if down { KEY_PRESS } else { KEY_RELEASE }, code as u8 + X_OFFSET)?;
            }
        }
        self.x.flush()?;
        while self.x.poll_for_event()?.is_some() {}
        Ok(())
    }

    fn burst(&mut self, codes: &[u16], halt: &Halt) -> Res<u32> {
        let (mut made, mut tried, mut clicked, mut typed) = (0, vec![], false, false);
        for &code in codes {
            made += 1;
            if is_key(code) {
                typed = true;
                PRESSED.store(code as u8 + X_OFFSET, Relaxed);
                self.fake(KEY_PRESS, code as u8 + X_OFFSET)?;
                self.fake(KEY_RELEASE, code as u8 + X_OFFSET)?;
                continue;
            }
            clicked = true;
            let button = x_button(code);
            self.click(button)?;
            if tried.contains(&button) {
                continue;
            }
            tried.push(button);
            if button > 5 || self.is_down(button)? {
                // It doesn't tell that about more than five buttons.
                // The window manager looks at every click before the program gets it, and the X server holds back what comes meanwhile. Some, such as
                // Openbox, Xfwm4 and i3, swallow a second click that is already waiting then. So here it has to be one after the other
                self.wait_up(button, DEAF)?;
                break;
            }
        }
        self.sync()?;
        let below = if clicked { self.target() } else { None };
        let front = if typed { self.listener() } else { None };
        self.settle(halt, below.into_iter().chain(front).collect(), typed || made > 1)?;
        Ok(made)
    }

    fn move_to(&mut self, x: i32, y: i32) -> Res<()> {
        self.x.xtest_fake_input(MOTION, 0, 0, self.root, x.min(i16::MAX as i32) as i16, y.min(i16::MAX as i32) as i16, 0)?;
        Ok(())
    }
}

/// How many grabs there are, and when one of them last gave the keyboard back.
static GRABS: Mutex<(usize, Option<Instant>)> = Mutex::new((0, None));
static RETURNED: Condvar = Condvar::new();
/// The last key that was pressed here, as X11 counts.
static PRESSED: AtomicU8 = AtomicU8::new(0);

/// When the hotkey is pressed, the X server gives all keys to its grab, also those that we press, until the grab gives the keyboard back.
/// Another way may hear the hotkey sooner. It waits here, or the first key of the clicks would never get to the program that it is meant for.
pub fn wait_for_keyboard() {
    let _ = RETURNED.wait_timeout_while(hold(&GRABS), RETURN, |(grabs, last)| *grabs > 0 && last.take().is_none_or(|then| then.elapsed() > RETURN));
}

/// Listens for one key, whichever window has the keyboard. The other programs don't get this key meanwhile.
pub struct Grab {
    bell: Arc<Bell>,
    thread: Option<JoinHandle<()>>,
}

impl Grab {
    pub fn new(code: u16, mods: Mods, heard: impl Fn(Stroke) + Send + 'static) -> Res<Grab> {
        let (x, root) = connect()?;
        if x.xkb_use_extension(1, 0)?.reply().is_ok_and(|r| r.supported) {
            // so that a key that is held doesn't look as if it was let go all the time
            let repeat = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
            let _ = x.xkb_per_client_flags(xkb::ID::USE_CORE_KBD.into(), repeat, repeat, xkb::BoolCtrl::default(), xkb::BoolCtrl::default(), xkb::BoolCtrl::default())?.reply();
        }
        let key = code as u8 + X_OFFSET;
        let mut mask = ModMask::default();
        for (one, bit) in [(SHIFT, ModMask::SHIFT), (CTRL, ModMask::CONTROL), (ALT, ModMask::M1), (SUPER, ModMask::M4)] {
            if mods.has(one) {
                mask |= bit;
            }
        }
        for lock in [ModMask::default(), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2] {
            // Caps Lock and Num Lock must not matter
            if x.grab_key(false, root, mask | lock, key, GrabMode::ASYNC, GrabMode::ASYNC)?.check().is_err() {
                return failed("Another program uses this key already. Choose another one.");
            }
        }
        let bell = Arc::new(Bell::new()?);
        let end = bell.clone();
        let thread = std::thread::Builder::new().name("hotkey".into()).spawn(move || {
            let mut told = false;
            let _ = Self::listen(&x, key, &end, &heard, &mut told); // the connection ends with this thread, and that gives the key back
            if told {
                heard(Stroke::Up); // nobody will say that any more
            }
        })?;
        hold(&GRABS).0 += 1;
        Ok(Grab { bell, thread: Some(thread) })
    }

    /// told: whether the last thing that it told is that the key is down.
    fn listen(x: &RustConnection, key: u8, end: &Bell, heard: &impl Fn(Stroke), told: &mut bool) -> Res<()> {
        let mut down = false;
        let mut whole = 0; // a key that was pressed while this had the keyboard
        loop {
            while let Some(event) = x.poll_for_event()? {
                if let Event::KeyRelease(e) = event
                    && e.detail != key
                    && e.detail == PRESSED.load(Relaxed)
                    && e.detail != std::mem::take(&mut whole)
                {
                    // Some program got the press and not the release, and would take the key for held from now on
                    for kind in [KEY_PRESS, KEY_RELEASE] {
                        x.xtest_fake_input(kind, e.detail, 0, x11rb::NONE, 0, 0, 0)?;
                    }
                    x.flush()?;
                }
                if let Event::KeyPress(e) = event {
                    whole = if e.detail == key { 0 } else { e.detail };
                    x.ungrab_keyboard(x11rb::CURRENT_TIME)?; // or all keys would come here until this one is let go
                    x.get_input_focus()?.reply()?; // with this answer, it has done that
                    hold(&GRABS).1 = Some(Instant::now());
                    RETURNED.notify_all();
                    if !down && e.detail == key {
                        *told = true;
                        heard(Stroke::Down);
                    }
                    down = true;
                }
            }
            if wait_for(&[x.stream().as_fd(), end.as_fd()], down.then_some(0.02))[1] {
                return Ok(());
            }
            down = down && x.query_keymap()?.reply()?.keys[key as usize / 8] >> (key % 8) & 1 == 1;
            if !down && std::mem::take(told) {
                heard(Stroke::Up);
            }
        }
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        self.bell.ring();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        hold(&GRABS).0 -= 1;
    }
}

/// Whether an X server runs. Many Wayland desktops start theirs only when the first program needs it, and asking the server itself would do that.
fn awake(sockets: &str, display: &str) -> bool {
    const CONNECTED: &str = "03";
    let Some(number) = display.strip_prefix(':').and_then(|d| d.split('.').next()) else { return true };
    let path = format!("/tmp/.X11-unix/X{number}");
    sockets.lines().map(|line| line.split_whitespace().collect::<Vec<_>>()).any(|words| words.get(5) == Some(&CONNECTED) && words.last().is_some_and(|last| last.trim_start_matches('@') == path))
}

/// One of our keys that is down.
#[derive(Clone, Copy)]
struct Held {
    code: u16,
    /// When it was last heard of.
    last: Instant,
    /// What it is for. None: it came with other modifiers.
    what: Option<u32>,
}

/// Hears some keys in passing, and leaves them to the program that they were typed for. On X11 that is so in every window. On Wayland the X server only gets
/// what is typed while a program made for X11 is in front, and many games are. It also works while a program keeps all keys for itself.
pub struct Ear {
    /// The X server may come and go, as on Wayland. It doesn't get all keys there.
    pub later: bool,
    keys: Arc<Mutex<Vec<Wanted>>>,
    bell: Arc<Bell>,
    thread: Option<JoinHandle<()>>,
}

impl Ear {
    /// heard: what the key is for, and what happened to it.
    pub fn new(keys: Vec<Wanted>, later: bool, heard: impl Fn(u32, Stroke) + Send + 'static, lost: impl Fn() + Send + 'static) -> Res<Ear> {
        let first = if later { None } else { Some(Self::open()?) };
        let (keys, bell) = (Arc::new(Mutex::new(keys)), Arc::new(Bell::new()?));
        let (now, end) = (keys.clone(), bell.clone());
        let thread = std::thread::Builder::new().name("hotkey".into()).spawn(move || {
            let display = std::env::var("DISPLAY").unwrap_or_default();
            let mut open = first;
            loop {
                if let Some(x) = &open
                    && Self::listen(x, &now, &end, &heard).is_ok()
                {
                    return;
                }
                if !later {
                    return lost();
                }
                if wait_for(&[end.as_fd()], Some(PAUSE))[0] {
                    return;
                }
                open = std::fs::read_to_string("/proc/net/unix").is_ok_and(|list| awake(&list, &display)).then(|| Self::open().ok()).flatten();
            }
        })?;
        Ok(Ear { later, keys, bell, thread: Some(thread) })
    }

    fn open() -> Res<RustConnection> {
        let (x, root) = connect()?;
        // before 2.1 the server is silent while a program keeps the keyboard for itself
        let version = x.xinput_xi_query_version(2, 2)?.reply()?;
        if (version.major_version, version.minor_version) < (2, 1) {
            return failed("This X server is too old to listen for a key in passing.");
        }
        let what = xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![xinput::XIEventMask::RAW_KEY_PRESS | xinput::XIEventMask::RAW_KEY_RELEASE] };
        x.xinput_xi_select_events(root, &[what])?.check()?;
        Ok(x)
    }

    pub fn change(&self, keys: Vec<Wanted>) {
        *hold(&self.keys) = keys;
    }

    /// Until the end, or an error when the server is gone.
    fn listen(x: &RustConnection, keys: &Mutex<Vec<Wanted>>, end: &Bell, heard: &impl Fn(u32, Stroke)) -> Res<()> {
        let mut down = vec![];
        let result = Self::hear(x, keys, end, heard, &mut down);
        // nobody will say any more that these were let go
        down.into_iter().filter_map(|held| held.what).for_each(|what| heard(what, Stroke::Up));
        result
    }

    fn hear(x: &RustConnection, keys: &Mutex<Vec<Wanted>>, end: &Bell, heard: &impl Fn(u32, Stroke), down: &mut Vec<Held>) -> Res<()> {
        loop {
            match x.poll_for_event()? {
                Some(Event::XinputRawKeyPress(e)) => {
                    let code = (e.detail as u16).saturating_sub(u16::from(X_OFFSET));
                    let ours: Vec<Wanted> = hold(keys).iter().filter(|key| key.code == code).copied().collect();
                    if ours.is_empty() {
                        continue;
                    }
                    let before = down.extract_if(.., |held| held.code == code).next();
                    // some servers for remote desktops send a key that is held again and again
                    if let Some(held) = before.filter(|held| held.last.elapsed() < STILL) {
                        down.push(Held { last: Instant::now(), ..held });
                        continue;
                    }
                    // what this app holds down itself isn't pressed by the user
                    let (mods, own) = (Self::held(x, code)?.0, our_mods().0);
                    let what = ours.iter().find(|key| key.mods.0 | own == mods | own).map(|key| key.what);
                    down.push(Held { code, last: Instant::now(), what });
                    if let Some(what) = what {
                        heard(what, Stroke::Down);
                    }
                }
                Some(Event::XinputRawKeyRelease(e)) => {
                    let code = (e.detail as u16).saturating_sub(u16::from(X_OFFSET));
                    down.extract_if(.., |held| held.code == code).filter_map(|held| held.what).for_each(|what| heard(what, Stroke::Up));
                }
                Some(_) => {}
                None => {
                    if wait_for(&[x.stream().as_fd(), end.as_fd()], None)[1] {
                        return Ok(());
                    }
                }
            }
        }
    }

    /// Ctrl, Shift, Alt and Super, as far as they are down beside this key.
    fn held(x: &RustConnection, but: u16) -> Res<Mods> {
        let keys = x.query_keymap()?.reply()?.keys;
        let down = |code: u16| code != but && keys.get((code + u16::from(X_OFFSET)) as usize / 8).is_some_and(|part| part >> ((code + u16::from(X_OFFSET)) % 8) & 1 == 1);
        Ok((1..=LAST_KEY).filter(|code| down(*code)).filter_map(Mods::of_key).fold(Mods(0), |all, one| all.with(one, true)))
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.bell.ring();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_x_server_that_sleeps_is_left_alone() {
        let sleeps = "Num       RefCount Protocol Flags    Type St Inode Path\n\
                      0000000000000000: 00000002 00000000 00010000 0001 01 16842 /tmp/.X11-unix/X0\n\
                      0000000000000000: 00000003 00000000 00000000 0001 03 19999 /run/user/1000/bus\n\
                      0000000000000000: 00000003 00000000 00000000 0001 03 17001 @/tmp/.X11-unix/X10\n";
        assert!(!awake(sleeps, ":0") && !awake(sleeps, ":1.0") && awake(sleeps, ":10.0"));
        let runs = format!("{sleeps}0000000000000000: 00000003 00000000 00000000 0001 03 17000 @/tmp/.X11-unix/X0\n");
        assert!(awake(&runs, ":0") && awake(&runs, ":0.0"));
    }
}
