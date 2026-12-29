//! What this system is, and which ways to click and to listen for a key it has.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::base::{Res, failed, unhindered};
use crate::{access, kde, keyboards, mice, portal, uinput, wlr, x11};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Way {
    X11,
    Pointer,
    Portal,
    Kernel,
    Kde,
    Keyboard,
    Ear,
}

pub const CLICK_WAYS: [Way; 4] = [Way::X11, Way::Pointer, Way::Portal, Way::Kernel];
pub const KEY_WAYS: [Way; 5] = [Way::X11, Way::Kde, Way::Portal, Way::Keyboard, Way::Ear];

impl Way {
    /// In the settings.
    pub fn id(self) -> &'static str {
        match self {
            Way::X11 => "x11",
            Way::Pointer => "pointer",
            Way::Portal => "portal",
            Way::Kernel => "kernel",
            Way::Kde => "kde",
            Way::Keyboard => "keyboard",
            Way::Ear => "x11-listening",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Way::X11 => later!("X11"),
            Way::Pointer => later!("Virtual pointer"),
            Way::Portal => later!("Desktop portal"),
            Way::Kernel => later!("Virtual mouse"),
            Way::Kde => later!("KDE shortcut"),
            Way::Keyboard => later!("Keyboard"),
            Way::Ear => later!("X11 listening"),
        }
    }

    pub fn words(self, clicks: bool) -> &'static str {
        match self {
            Way::X11 => later!("The usual way on X11. No permission needed."),
            Way::Pointer => later!("Made for this by Sway, Hyprland, niri, labwc and others. No permission needed."),
            Way::Portal if clicks => later!("GNOME, KDE Plasma and others: your desktop asks once whether Tux Clicker may control the mouse."),
            Way::Portal => later!("KDE Plasma, GNOME 48 and newer, and Hyprland: your desktop asks which key it should be."),
            Way::Kernel => later!("Works on every desktop. Needs the administrator's password each time the app is opened, unless your system lets you use it anyway, as with Steam installed."),
            Way::Kde => later!("KDE Plasma: the same way as KDE's own programs. No permission needed."),
            Way::Keyboard => {
                later!("Works on every desktop and in every window, also in games that keep all keys for themselves. Reads the keyboards, looks only for the hotkey, and keeps nothing. Needs the administrator's password each time the app is opened.")
            }
            Way::Ear => later!("On X11: hears the key in every window, and leaves it to the program in front. On Wayland: only while a program made for X11 is in front, as many games are. No permission needed."),
        }
    }
}

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

fn distro(text: &str) -> String {
    let line = text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).unwrap_or("").trim();
    let name = line.trim_matches(|c| c == '"' || c == '\'');
    if name.is_empty() { "Linux".into() } else { name.into() }
}

/// What this system calls itself, such as "Fedora Linux 45 (KDE Plasma)".
pub fn name() -> String {
    let about = std::fs::read("/etc/os-release").or_else(|_| std::fs::read("/usr/lib/os-release")).unwrap_or_default();
    distro(&String::from_utf8_lossy(&about))
}

/// The name of the desktop, such as GNOME or KDE.
pub fn desktop() -> String {
    let names = var("XDG_CURRENT_DESKTOP");
    names.split(':').rfind(|n| !n.is_empty() && !n.eq_ignore_ascii_case("ubuntu")).map_or_else(|| var("XDG_SESSION_DESKTOP"), String::from)
}

pub fn wayland() -> bool {
    !var("WAYLAND_DISPLAY").is_empty() || var("XDG_SESSION_TYPE") == "wayland" && PathBuf::from(var("XDG_RUNTIME_DIR")).join("wayland-0").exists()
}

/// Opens a folder or a page with the program that the user has for it.
pub fn open(what: &str) -> Res<()> {
    const OPENERS: [&[&str]; 3] = [&["xdg-open"], &["gio", "open"], &["kde-open"]];
    let path = std::env::var_os("PATH").unwrap_or_default();
    let there = |name: &str| std::env::split_paths(&path).any(|folder| folder.join(name).is_file());
    let Some(opener) = OPENERS.iter().find(|one| there(one[0])) else { return failed(say!("No program was found here that opens this: {what}", what = what)) };
    let mut child = unhindered(&mut Command::new(opener[0])).args(&opener[1..]).arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()?;
    std::thread::spawn(move || child.wait()); // some run until the program that they started is closed
    Ok(())
}

#[derive(Clone, Debug)]
pub struct System {
    pub name: String,
    pub desktop: String,
    pub wayland: bool,
    /// The ways that this system has, the best first.
    pub clicks: Vec<Way>,
    pub keys: Vec<Way>,
    /// The report, as of the start.
    pub about: String,
}

impl System {
    /// Looks, and changes nothing. The user isn't asked anything here.
    pub fn detect() -> System {
        let mut s = System { name: name(), desktop: desktop(), wayland: wayland(), clicks: vec![], keys: vec![], about: String::new() };
        let root = access::possible();
        if s.wayland {
            if wlr::VirtualPointer::new().is_ok() {
                s.clicks.push(Way::Pointer);
            }
            let (clicks, keys) = portal::offers();
            if clicks {
                s.clicks.push(Way::Portal);
            }
            if s.desktop.to_uppercase().contains("KDE") && kde::offers() {
                s.keys.push(Way::Kde);
            }
            if keyboards::allowed() {
                s.keys.push(Way::Keyboard);
            }
            if keys {
                s.keys.push(Way::Portal);
            }
            if root && !s.keys.contains(&Way::Keyboard) && !keyboards::find().is_empty() {
                s.keys.push(Way::Keyboard);
            }
        } else if !var("DISPLAY").is_empty() && x11::XTest::new().is_ok() {
            s.clicks.push(Way::X11);
            s.keys.extend([Way::X11, Way::Ear]);
        }
        if uinput::allowed() || root && (Path::new(uinput::PATH).exists() || Path::new("/lib/modules").is_dir()) {
            s.clicks.push(Way::Kernel);
        }
        s.about = s.report();
        s
    }

    pub fn session(&self) -> &'static str {
        if self.wayland { "Wayland" } else { "X11" }
    }

    fn report(&self) -> String {
        let ways = |found: &[Way]| if found.is_empty() { "none found".into() } else { found.iter().map(|w| w.name()).collect::<Vec<_>>().join(", ") };
        let desktop = if self.desktop.is_empty() { String::new() } else { format!(", {}", self.desktop) };
        let mut lines = vec![
            format!("System:    {}", self.name),
            format!("Processor: {}", std::env::consts::ARCH),
            format!("Session:   {}{desktop}", self.session()),
            format!("Clicks:    {}", ways(&self.clicks)),
            format!("Hotkey:    {}", ways(&self.keys)),
        ];
        if self.wayland {
            lines.push(format!("Portal:    {}", portal::report()));
        }
        let uinput = if uinput::allowed() {
            "open to you"
        } else if Path::new(uinput::PATH).exists() {
            "there"
        } else {
            "not there"
        };
        lines.push(format!("/dev/uinput: {uinput}"));
        let (there, open) = keyboards::count();
        lines.push(format!("Keyboards: {there} found, {open} open to you"));
        let (there, open) = mice::count();
        lines.push(format!("Mice:      {there} found, {open} open to you"));
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_the_distro_is_read() {
        assert_eq!(distro("NAME=Fedora\nPRETTY_NAME=\"Fedora Linux 45 (KDE Plasma)\"\n"), "Fedora Linux 45 (KDE Plasma)");
        assert_eq!(distro("PRETTY_NAME='Void'\n"), "Void");
        assert_eq!(distro(""), "Linux");
    }
}
