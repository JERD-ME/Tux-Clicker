//! The keyboards and mice, as the kernel lists them. Everybody may read the list, but only the administrator what comes from the devices.

use rustix::fs::{Access, access};

const LIST: &str = "/proc/bus/input/devices";
/// Where the devices that the app itself makes are plugged in, as the kernel shows it.
pub const OURS: &str = "tux-clicker";

/// What a device can have, as the list calls it.
#[derive(Clone, Copy)]
pub enum Has {
    Key,
    Rel,
    Abs,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub path: String,
    /// A program made it, and it stands for no real one.
    pub made: bool,
}

/// Those in the list that this is true for. Those of this app aren't among them.
fn find_in(list: &str, wanted: impl Fn(&dyn Fn(Has, usize) -> bool) -> bool) -> Vec<Device> {
    let mut found = vec![];
    for block in list.split("\n\n") {
        let line = |start: &str| block.lines().find_map(|l| l.strip_prefix(start));
        let event = line("H: Handlers=").and_then(|all| all.split_whitespace().find(|h| h.strip_prefix("event").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))));
        let has = |kind: Has, number: usize| {
            let start = match kind {
                Has::Key => "B: KEY=",
                Has::Rel => "B: REL=",
                Has::Abs => "B: ABS=",
            };
            // the last word holds the numbers 0 to 63, the one before it 64 to 127, and so on
            let word = line(start).and_then(|all| all.split_whitespace().rev().nth(number / 64));
            word.and_then(|word| u64::from_str_radix(word, 16).ok()).is_some_and(|bits| bits >> (number % 64) & 1 == 1)
        };
        let ours = block.contains("Tux Clicker") || line("P: Phys=").is_some_and(|place| place.trim() == OURS);
        if let Some(event) = event.filter(|_| !ours && wanted(&has)) {
            let made = line("S: Sysfs=").is_some_and(|place| place.starts_with("/devices/virtual/input/"));
            found.push(Device { path: format!("/dev/input/{event}"), made });
        }
    }
    found
}

pub fn find(wanted: impl Fn(&dyn Fn(Has, usize) -> bool) -> bool) -> Vec<Device> {
    std::fs::read(LIST).map(|list| find_in(&String::from_utf8_lossy(&list), wanted)).unwrap_or_default()
}

/// Whether the user may do this with it.
pub fn open_for(path: &str, what: Access) -> bool {
    access(path, what).is_ok()
}

#[cfg(test)]
pub const EXAMPLE: &str = "I: Bus=0019\nN: Name=\"Power Button\"\nH: Handlers=kbd event0 \nB: EV=3\nB: KEY=10000000000000 0\n\n\
    I: Bus=0011\nN: Name=\"AT Translated Set 2 keyboard\"\nS: Sysfs=/devices/platform/i8042/serio0/input/input3\nH: Handlers=sysrq kbd event3 leds \nB: EV=120013\nB: KEY=402000000 3803078f800d001 feffffdfffefffff fffffffffffffffe\n\n\
    I: Bus=0006\nN: Name=\"Tux Clicker keyboard\"\nH: Handlers=sysrq kbd event9 \nB: EV=3\nB: KEY=ffffffffffffff ffffffffffffffff ffffffffffffffff fffffffffffffffe\n\n\
    N: Name=\"Mouse\"\nP: Phys=usb-0000:00:14.0-1/input0\nS: Sysfs=/devices/pci0000:00/0000:00:14.0/usb1/input/input4\nH: Handlers=mouse0 event4 \nB: EV=17\nB: KEY=1f0000 0 0 0 0\nB: REL=1943\n\n\
    N: Name=\"Mouse\"\nP: Phys=tux-clicker\nS: Sysfs=/devices/virtual/input/input31\nH: Handlers=mouse3 event31 \nB: EV=17\nB: KEY=1f0000 0 0 0 0\nB: REL=1943\n\n\
    N: Name=\"SynPS/2 Synaptics TouchPad\"\nS: Sysfs=/devices/platform/i8042/serio1/input/input5\nH: Handlers=mouse1 event5 \nB: PROP=5\nB: EV=b\nB: KEY=e520 10000 0 0 0 0\nB: ABS=660800011000003\n\n\
    N: Name=\"Mouse of a program\"\nS: Sysfs=/devices/virtual/input/input7\nH: Handlers=mouse2 event7 \nB: EV=7\nB: KEY=70000 0 0 0 0\nB: REL=3\n";

#[cfg(test)]
pub fn example(wanted: impl Fn(&dyn Fn(Has, usize) -> bool) -> bool) -> Vec<Device> {
    find_in(EXAMPLE, wanted)
}
