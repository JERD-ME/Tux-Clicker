//! The X server that the tests use: they press keys and buttons on it, look at it, and have a window there that gets the clicks.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask, GrabMode, ImageFormat, InputFocus, MapState, PropMode, Window, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::{Res, fail};

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;
const X_OFFSET: u8 = 8; // X11 counts keys from 8
const TAP: Duration = Duration::from_millis(12); // how long a key is down
const WORK: Duration = Duration::from_micros(100); // that a program with a usual toolkit needs for one click or key, or longer
/// Numbers of the kernel for the keys that the tests press.
const KEYS: [(&str, u8); 26] = [
    ("F1", 59),
    ("F2", 60),
    ("F3", 61),
    ("F4", 62),
    ("F5", 63),
    ("F6", 64),
    ("F7", 65),
    ("F8", 66),
    ("Escape", 1),
    ("Tab", 15),
    ("q", 16),
    ("Return", 28),
    ("w", 17),
    ("a", 30),
    ("m", 50),
    ("space", 57),
    ("ctrl", 29),
    ("shift", 42),
    ("Right Ctrl", 97),
    ("Num 5", 76),
    ("Pause", 119),
    ("Up", 103),
    ("Left", 105),
    ("Right", 106),
    ("Down", 108),
    ("Delete", 111),
];

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD, UTF8_STRING, WM_PROTOCOLS, XTASK_PASTE, _MOTIF_WM_HINTS, _NET_ACTIVE_WINDOW, _NET_WM_NAME, _NET_WM_PING, _NET_WM_USER_TIME,
    }
}

pub fn pause(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds));
}

/// Waits until this is so, or for so many seconds. Says whether it is.
pub fn until(seconds: f64, fine: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(seconds);
    while !fine() {
        if Instant::now() > end {
            return false;
        }
        pause(0.02);
    }
    true
}

pub struct Screen {
    x: RustConnection,
    root: Window,
    atoms: Atoms,
}

impl Screen {
    /// display: such as ":50", or None for that of DISPLAY.
    pub fn open(display: Option<&str>) -> Res<Screen> {
        let (x, screen) = x11rb::connect(display).map_err(|e| format!("There is no X server to test on: {e}"))?;
        let atoms = Atoms::new(&x)?.reply()?;
        Ok(Screen { root: x.setup().roots[screen].root, atoms, x })
    }

    fn fake(&self, kind: u8, detail: u8, (x, y): (i16, i16)) -> Res<()> {
        self.x.xtest_fake_input(kind, detail, 0, if kind == MOTION { self.root } else { x11rb::NONE }, x, y, 0)?.check()?;
        Ok(())
    }

    pub fn hold(&self, key: &str, down: bool) -> Res<()> {
        let Some((_, code)) = KEYS.iter().find(|one| one.0 == key) else { return fail(format!("The tests don't know the key {key}.")) };
        self.fake(if down { KEY_PRESS } else { KEY_RELEASE }, code + X_OFFSET, (0, 0))
    }

    /// Whether this key is down, whoever holds it. code: as the kernel counts.
    pub fn is_down(&self, code: u8) -> Res<bool> {
        let code = code + X_OFFSET;
        Ok(self.x.query_keymap()?.reply()?.keys[usize::from(code / 8)] & 1 << (code % 8) != 0)
    }

    /// Such as "ctrl+Tab".
    pub fn key(&self, keys: &str) -> Res<()> {
        for key in keys.split('+') {
            self.hold(key, true)?;
        }
        std::thread::sleep(TAP);
        for key in keys.split('+').rev() {
            self.hold(key, false)?;
        }
        Ok(())
    }

    pub fn point(&self, x: i32, y: i32) -> Res<()> {
        self.fake(MOTION, 0, (x as i16, y as i16))
    }

    /// With the left button.
    pub fn click(&self) -> Res<()> {
        self.fake(BUTTON_PRESS, 1, (0, 0))?;
        std::thread::sleep(TAP);
        self.fake(BUTTON_RELEASE, 1, (0, 0))
    }

    fn title(&self, window: Window) -> Res<String> {
        for (name, kind) in [(self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING), (AtomEnum::WM_NAME.into(), AtomEnum::STRING.into())] {
            let title = self.x.get_property(false, window, name, kind, 0, 64)?.reply()?.value;
            if !title.is_empty() {
                return Ok(String::from_utf8_lossy(&title).into_owned());
            }
        }
        Ok(String::new())
    }

    /// The window with this title, if it is there to see.
    pub fn window(&self, title: &str) -> Option<Window> {
        let mut todo = vec![self.root];
        while let Some(one) = todo.pop() {
            // it may be gone by now
            let Ok(tree) = self.x.query_tree(one).ok()?.reply() else { continue };
            todo.extend(tree.children);
            let visible = self.x.get_window_attributes(one).ok()?.reply().is_ok_and(|about| about.map_state == MapState::VIEWABLE);
            if visible && self.title(one).is_ok_and(|there| there == title) {
                return Some(one);
            }
        }
        None
    }

    fn need(&self, title: &str) -> Res<Window> {
        self.window(title).ok_or_else(|| format!("There is no window with the title {title}.").into())
    }

    /// Gives the keyboard to the window with this title.
    pub fn front(&self, title: &str) -> Res<()> {
        let window = self.need(title)?;
        let active = || -> Res<bool> { Ok(self.x.get_property(false, self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, 0, 1)?.reply()?.value32().and_then(|mut all| all.next()) == Some(window)) };
        let ask = ClientMessageEvent::new(32, window, self.atoms._NET_ACTIVE_WINDOW, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
        self.x.send_event(false, self.root, EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT, ask)?.check()?;
        if !until(5.0, || active().unwrap_or(false)) {
            return fail(format!("The window manager doesn't bring {title} to the front."));
        }
        pause(0.4);
        Ok(())
    }

    /// Where a window is on the screen, and its size.
    pub fn place(&self, title: &str) -> Res<(i32, i32, i32, i32)> {
        let window = self.need(title)?;
        let (size, at) = (self.x.get_geometry(window)?.reply()?, self.x.translate_coordinates(window, self.root, 0, 0)?.reply()?);
        Ok((at.dst_x.into(), at.dst_y.into(), size.width.into(), size.height.into()))
    }

    /// What is to see in a part of the screen: red, green and blue of every pixel.
    pub fn picture(&self, (x, y, wide, high): (i32, i32, i32, i32)) -> Res<Vec<[u8; 3]>> {
        let data = self.x.get_image(ImageFormat::Z_PIXMAP, self.root, x as i16, y as i16, wide as u16, high as u16, !0)?.reply()?.data;
        Ok(data.as_chunks::<4>().0.iter().map(|[blue, green, red, _]| [*red, *green, *blue]).collect())
    }

    /// What a program has copied, as another one gets it.
    pub fn copied(&self) -> Res<String> {
        let window = self.x.generate_id()?;
        self.x.create_window(0, window, self.root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?.check()?;
        self.x.convert_selection(window, self.atoms.CLIPBOARD, self.atoms.UTF8_STRING, self.atoms.XTASK_PASTE, x11rb::CURRENT_TIME)?.check()?;
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            if let Some(Event::SelectionNotify(e)) = self.x.poll_for_event()? {
                if e.property == x11rb::NONE {
                    break;
                }
                return Ok(String::from_utf8(self.x.get_property(true, window, e.property, self.atoms.UTF8_STRING, 0, 1 << 16)?.reply()?.value)?);
            }
            pause(0.01);
        }
        fail("Nothing was copied.")
    }

    /// A window in this place, without a frame.
    fn make(&self, title: &str, (x, y, wide, high): (i16, i16, u16, u16)) -> Res<Window> {
        let (c, window) = (&self.x, self.x.generate_id()?);
        let events = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::STRUCTURE_NOTIFY;
        c.create_window(x11rb::COPY_DEPTH_FROM_PARENT, window, self.root, x, y, wide, high, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new().event_mask(events).background_pixel(0x33_3333))?;
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
        c.change_property32(PropMode::REPLACE, window, self.atoms.WM_PROTOCOLS, AtomEnum::ATOM, &[self.atoms._NET_WM_PING])?;
        c.change_property32(PropMode::REPLACE, window, self.atoms._MOTIF_WM_HINTS, self.atoms._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0])?;
        let mut hints = x11rb::properties::WmSizeHints::new();
        hints.position = Some((x11rb::properties::WmSizeHintsSpecification::UserSpecified, x.into(), y.into()));
        hints.set_normal_hints(c, window)?;
        c.map_window(window)?.check()?;
        c.configure_window(window, &ConfigureWindowAux::new().x(i32::from(x)).y(i32::from(y)))?.check()?;
        Ok(window)
    }

    /// Something that wants to know when the pointer comes to a window, and then never looks: for everybody else, a program that is frozen.
    pub fn frozen(title: &str) -> Res<Screen> {
        let new = Screen::open(None)?;
        let what = x11rb::protocol::xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::ENTER_WINDOW | EventMask::LEAVE_WINDOW | EventMask::POINTER_MOTION);
        new.x.change_window_attributes(new.need(title)?, &what)?.check()?;
        Ok(new)
    }

    /// As some games do: a window that keeps all keys for itself, so that nobody else can get one the usual way.
    pub fn keeper() -> Res<Screen> {
        let new = Screen::open(None)?;
        let window = new.make("keeper", (200, 0, 100, 60))?;
        if !until(5.0, || new.window("keeper").is_some()) {
            return fail("The window that keeps the keys doesn't show.");
        }
        pause(0.5);
        new.x.set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME)?.check()?;
        let done = new.x.grab_keyboard(false, window, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?.reply()?;
        if done.status == x11rb::protocol::xproto::GrabStatus::SUCCESS { Ok(new) } else { fail("The window doesn't get all keys for itself.") }
    }
}

/// A click or a key that arrived.
#[derive(Clone, Copy, Debug)]
pub struct Arrived {
    pub when: Instant,
    /// The number of the button, as X11 counts, or that of the key from 1000 on, as the kernel counts.
    pub what: u32,
    pub down: bool,
    pub at: (i16, i16),
}

/// The number of a key among what arrives.
pub const fn key(code: u32) -> u32 {
    1000 + code
}

/// A window that writes down every click and every key that it gets.
pub struct Receiver(Arc<Mutex<Vec<Arrived>>>);

impl Receiver {
    /// In this place, on the X server of DISPLAY or on another one.
    pub fn open(display: Option<&str>, place: (i16, i16, u16, u16)) -> Res<Receiver> {
        let screen = Screen::open(display)?;
        let window = screen.make("receiver", place)?;
        let all = Arc::new(Mutex::new(vec![]));
        let new = Receiver(all.clone());
        std::thread::spawn(move || {
            // the end of the X server is that of the window, too
            let _ = listen(&screen, window, &all);
        });
        pause(0.5);
        Ok(new)
    }

    /// What has arrived since then.
    pub fn since(&self, then: Instant) -> Vec<Arrived> {
        pause(0.1);
        self.0.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|one| one.when >= then).copied().collect()
    }
}

fn listen(screen: &Screen, window: Window, all: &Mutex<Vec<Arrived>>) -> Res<()> {
    let (x, atoms) = (&screen.x, &screen.atoms);
    loop {
        let event = x.wait_for_event()?;
        let (time, what, down, at) = match event {
            Event::ButtonPress(e) => (e.time, e.detail.into(), true, (e.event_x, e.event_y)),
            Event::ButtonRelease(e) => (e.time, e.detail.into(), false, (e.event_x, e.event_y)),
            Event::KeyPress(e) => (e.time, key(u32::from(e.detail - X_OFFSET)), true, (0, 0)),
            Event::KeyRelease(e) => (e.time, key(u32::from(e.detail - X_OFFSET)), false, (0, 0)),
            Event::ClientMessage(e) if e.type_ == atoms.WM_PROTOCOLS && e.data.as_data32()[0] == atoms._NET_WM_PING => {
                // whether it has got through everything so far. The app under test asks that
                let answer = ClientMessageEvent::new(32, screen.root, atoms.WM_PROTOCOLS, e.data.as_data32());
                x.send_event(false, screen.root, EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT, answer)?;
                x.flush()?;
                continue;
            }
            _ => continue,
        };
        all.lock().unwrap_or_else(PoisonError::into_inner).push(Arrived { when: Instant::now(), what, down, at });
        // as many programs do, which gives the window manager something to do as well
        x.change_property32(PropMode::REPLACE, window, atoms._NET_WM_USER_TIME, AtomEnum::CARDINAL, &[time])?;
        x.flush()?;
        std::thread::sleep(WORK);
    }
}
