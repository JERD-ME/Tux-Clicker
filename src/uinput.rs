//! A virtual mouse and a virtual keyboard in the kernel. They work on every desktop, but the system lets only the administrator make them, see access.rs.
//! Where Steam is installed, they are open to the user anyway.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use rustix::fs::{Access, access};

use crate::base::{Halt, Res};
use crate::clicks::{Mouse, Turns};
use crate::codes::{LAST_BUTTON, LAST_KEY, LEFT, is_key};

pub const PATH: &str = "/dev/uinput";
const SET_EVBIT: u32 = 0x4004_5564;
const SET_KEYBIT: u32 = 0x4004_5565;
const SET_RELBIT: u32 = 0x4004_5566;
const CREATE: u32 = 0x5501;
const DESTROY: u32 = 0x5502;
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
/// Most desktops hold back quick clicks of a real mouse, because a worn button can bounce. Their input library (libinput) makes an exception for
/// emulated mice, which it knows by their names. This has one of those names in it. Without it, about 35 clicks a second arrive at most.
const NAME: &str = "Tux Clicker (VirtualBox mouse integration)";
const KEYBOARD: &str = "Tux Clicker keyboard";
const BOTH: &str = "Tux Clicker mouse with keys (VirtualBox mouse integration)";
const AXES: [u16; 2] = [0, 1]; // without them it isn't taken for a mouse
const PACE: f64 = 4000.0; // clicks a second at most. The kernel has room for 32 clicks until the desktop reads them, and drops what is too much
const KEY_PACE: f64 = 1000.0; // the same for keys, for which it has only half the room
const SETTLE: Duration = Duration::from_secs(1); // that a desktop may need to notice a new mouse

pub fn allowed() -> bool {
    access(PATH, Access::WRITE_OK).is_ok()
}

pub struct VirtualMouse {
    mouse: Device,
    keyboard: Device,
    /// For a key and a button in turn. From two devices, a busy desktop reads all the clicks first and then all the keys, or the other way round. This
    /// one is only there once it is needed.
    both: Option<Device>,
    /// Whether that one is in use.
    mixed: bool,
    /// When the next click may be made.
    ready: Instant,
}

struct Device(File);

impl Device {
    fn new(name: &str, keys: impl Iterator<Item = u16>, axes: &[u16]) -> Res<Device> {
        let file = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(PATH)?;
        let tell = |request: u32, number: u16| {
            // SAFETY: these requests take a plain number, and the kernel writes nothing back.
            let done = unsafe { libc::ioctl(file.as_raw_fd(), request as libc::Ioctl, number as libc::c_int) };
            if done < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        };
        tell(SET_EVBIT, EV_KEY)?;
        for key in keys {
            tell(SET_KEYBIT, key)?;
        }
        if !axes.is_empty() {
            tell(SET_EVBIT, EV_REL)?;
        }
        for axis in axes {
            tell(SET_RELBIT, *axis)?;
        }
        // struct uinput_user_dev, which every kernel understands: the name, bus, vendor, product, version, and no ranges
        let mut about = name.as_bytes().to_vec();
        about.resize(80, 0);
        for n in [6u16, 0, 0, 1] {
            about.extend(n.to_ne_bytes());
        }
        about.resize(80 + 8 + 4 + 4 * 64 * 4, 0);
        (&file).write_all(&about)?;
        tell(CREATE, 0)?;
        Ok(Device(file))
    }

    fn write(&self, data: &[u8]) -> Res<()> {
        (&self.0).write_all(data)?;
        Ok(())
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: this request takes nothing.
        unsafe { libc::ioctl(self.0.as_raw_fd(), DESTROY as libc::Ioctl) };
    }
}

impl VirtualMouse {
    pub fn new() -> Res<VirtualMouse> {
        let mouse = Device::new(NAME, LEFT..=LAST_BUTTON, &AXES)?;
        let keyboard = Device::new(KEYBOARD, 1..=LAST_KEY, &[])?;
        Ok(VirtualMouse { mouse, keyboard, both: None, mixed: false, ready: Instant::now() + SETTLE })
    }

    fn device(&self, code: u16) -> &Device {
        match &self.both {
            Some(both) if self.mixed => both,
            _ if is_key(code) => &self.keyboard,
            _ => &self.mouse,
        }
    }

    fn press(code: u16, down: bool) -> Vec<u8> {
        let mut both = vec![];
        for (kind, code, value) in [(EV_KEY, code, down as i32), (EV_SYN, 0, 0)] {
            both.extend([0u8; 16]); // the time, which the kernel sets itself
            both.extend(kind.to_ne_bytes());
            both.extend(code.to_ne_bytes());
            both.extend(value.to_ne_bytes());
        }
        both
    }

    fn wait(&self) {
        std::thread::sleep(self.ready.saturating_duration_since(Instant::now()));
    }
}

impl Mouse for VirtualMouse {
    fn fastest(&self) -> f64 {
        0.001
    }

    fn beat(&self) -> f64 {
        0.017
    }

    fn prepare(&mut self, turns: &Turns) -> bool {
        self.mixed = turns.has_key() && turns.has_button();
        if self.mixed && self.both.is_none() {
            self.both = Device::new(BOTH, (1..=LAST_KEY).chain(LEFT..=LAST_BUTTON), &AXES).ok();
            self.ready = Instant::now() + SETTLE;
        }
        !self.mixed || self.both.is_some()
    }

    fn button(&mut self, code: u16, down: bool) -> Res<()> {
        self.wait();
        self.device(code).write(&Self::press(code, down))
    }

    fn burst(&mut self, codes: &[u16], halt: &Halt) -> Res<u32> {
        let pace = Duration::from_secs_f64(1.0 / if codes.iter().any(|code| is_key(*code)) { KEY_PACE } else { PACE });
        for (made, &code) in codes.iter().enumerate() {
            self.wait();
            if halt.is_set() {
                return Ok(made as u32);
            }
            self.device(code).write(&[Self::press(code, true), Self::press(code, false)].concat())?;
            let late = Instant::now().checked_sub(Duration::from_millis(2)).unwrap_or_else(Instant::now);
            self.ready = self.ready.max(late) + pace;
        }
        Ok(codes.len() as u32)
    }
}
