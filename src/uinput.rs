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
use crate::devices;

pub const PATH: &str = "/dev/uinput";
const SET_EVBIT: u32 = 0x4004_5564;
const SET_KEYBIT: u32 = 0x4004_5565;
const SET_RELBIT: u32 = 0x4004_5566;
const SET_ABSBIT: u32 = 0x4004_5567;
const SET_PROPBIT: u32 = 0x4004_556e;
const SET_PHYS: u32 = 0x4008_556c;
const CREATE: u32 = 0x5501;
const DESTROY: u32 = 0x5502;
pub const EV_SYN: u16 = 0;
pub const EV_KEY: u16 = 1;
pub const EV_REL: u16 = 2;
pub const EV_ABS: u16 = 3;
/// Most desktops hold back quick clicks of a real mouse, because a worn button can bounce. Their input library (libinput) makes an exception for
/// emulated mice, which it knows by their names. This has one of those names in it. Without it, about 35 clicks a second arrive at most.
const NAME: &str = "Tux Clicker (VirtualBox mouse integration)";
const KEYBOARD: &str = "Tux Clicker keyboard";
const BOTH: &str = "Tux Clicker mouse with keys (VirtualBox mouse integration)";
const AXES: [u16; 2] = [0, 1]; // without them it isn't taken for a mouse
const PACE: f64 = 4000.0; // clicks a second at most. The kernel has room for 32 clicks until the desktop reads them, and drops what is too much
const KEY_PACE: f64 = 1000.0; // the same for keys, for which it has only half the room
pub const SETTLE: Duration = Duration::from_secs(1); // that a desktop may need to notice a new mouse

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

/// What a device is called, and what it can do.
#[derive(Default)]
pub struct Kind {
    pub name: String,
    /// The bus, the vendor, the product and the version.
    pub ids: [u16; 4],
    pub keys: Vec<u16>,
    pub axes: Vec<u16>,
    /// Axes that say a place, each with its largest and smallest number, and by how much it may be wrong or rest.
    pub places: Vec<(u16, [i32; 4])>,
    pub props: Vec<u16>,
}

pub struct Device(File);

/// Something to make one device with.
pub fn maker() -> std::io::Result<File> {
    OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(PATH)
}

impl Device {
    fn new(name: &str, keys: impl Iterator<Item = u16>, axes: &[u16]) -> Res<Device> {
        Ok(Device::make(maker()?, &Kind { name: name.into(), ids: [6, 0, 0, 1], keys: keys.collect(), axes: axes.to_vec(), ..Kind::default() })?)
    }

    pub fn make(file: File, kind: &Kind) -> std::io::Result<Device> {
        let ask = |request: u32, what: usize| {
            // SAFETY: these requests take a plain number, or the text below, which is still there. The kernel writes nothing back.
            let done = unsafe { libc::ioctl(file.as_raw_fd(), request as libc::Ioctl, what) };
            if done < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        };
        let place = std::ffi::CString::new(devices::OURS)?;
        ask(SET_PHYS, place.as_ptr() as usize)?;
        let places: Vec<u16> = kind.places.iter().map(|(axis, _)| *axis).collect();
        for (sort, request, numbers) in [(EV_KEY, SET_KEYBIT, &kind.keys), (EV_REL, SET_RELBIT, &kind.axes), (EV_ABS, SET_ABSBIT, &places)] {
            if !numbers.is_empty() {
                ask(SET_EVBIT, sort.into())?;
            }
            for number in numbers {
                ask(request, (*number).into())?;
            }
        }
        for prop in &kind.props {
            ask(SET_PROPBIT, (*prop).into())?;
        }
        // struct uinput_user_dev, which every kernel understands: the name, bus, vendor, product, version, and four numbers for each of 64 axes
        let mut about = kind.name.bytes().take(79).collect::<Vec<u8>>();
        about.resize(80, 0);
        for n in kind.ids {
            about.extend(n.to_ne_bytes());
        }
        about.extend([0; 4]);
        for part in 0..4 {
            let mut all = [0i32; 64];
            for (axis, numbers) in kind.places.iter().filter(|(axis, _)| *axis < 64) {
                all[usize::from(*axis)] = numbers[part];
            }
            about.extend(all.iter().flat_map(|n| n.to_ne_bytes()));
        }
        (&file).write_all(&about)?;
        ask(CREATE, 0)?;
        Ok(Device(file))
    }

    pub fn write(&self, data: &[u8]) -> std::io::Result<()> {
        (&self.0).write_all(data)
    }

    /// Ends it, and gives back what it was made with, for another one.
    pub fn end(self) -> std::io::Result<File> {
        self.0.try_clone()
    }
}

/// An event as the kernel wants it. It sets the time itself.
pub fn event(kind: u16, code: u16, value: i32) -> [u8; 24] {
    let mut all = [0; 24];
    all[16..18].copy_from_slice(&kind.to_ne_bytes());
    all[18..20].copy_from_slice(&code.to_ne_bytes());
    all[20..].copy_from_slice(&value.to_ne_bytes());
    all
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
        [event(EV_KEY, code, down.into()), event(EV_SYN, 0, 0)].concat()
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
        Ok(self.device(code).write(&Self::press(code, down))?)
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
