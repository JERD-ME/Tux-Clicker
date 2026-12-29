// Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
//! Starts the window, or hands a wish to the one that is open.

#[macro_use]
mod words;

mod access;
mod backlog;
mod base;
mod bus;
mod carry;
mod clicks;
mod codes;
mod control;
mod desk;
mod devices;
mod ei;
mod finger;
mod hotkey;
mod image;
mod instance;
mod kde;
mod keyboards;
mod logs;
mod menu_entry;
mod mice;
mod portal;
mod renew;
mod settings;
mod sounds;
mod system;
mod uinput;
mod ui;
mod updates;
mod wire;
mod wlr;
mod x11;
mod x11_mice;

/// When this file was built. It tells one file of the app from another, and is never shown.
pub const BUILD: &str = match option_env!("SOURCE_DATE_EPOCH") {
    Some(time) => time,
    None => "unknown",
};

/// As it is shown, such as 1.0 or 1.01. Cargo wants three numbers, and none that begins with a 0, so there these are 1.0.0 and 1.0.1.
pub const VERSION: &str = match (env!("CARGO_PKG_VERSION_MINOR").as_bytes(), env!("CARGO_PKG_VERSION_PATCH").as_bytes()) {
    (_, b"0") => concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR")),
    (b"0", [_]) => concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".0", env!("CARGO_PKG_VERSION_PATCH")),
    _ => env!("CARGO_PKG_VERSION"),
};

/// The app with its version, for whoever helps. One that begins with 0 is a pre-release.
pub fn title() -> String {
    format!("Tux Clicker {VERSION}{}", if is_early() { " (pre-release)" } else { "" })
}

pub fn is_early() -> bool {
    VERSION.starts_with("0.")
}

fn usage() -> String {
    let rows = |all: &[(&str, &str)]| all.iter().map(|(option, words)| format!("  {option:<16}{words}\n")).collect::<String>();
    format!(
        "{}\n\n{}\n\n{}\n{}\n{}",
        tr!("Tux Clicker: an auto clicker for Linux desktops, on X11 and Wayland."),
        tr!("Start it without options to open the window. While it is open, these do something with it:"),
        rows(&[("--toggle", tr!("start the clicks, or stop them")), ("--start", tr!("start them")), ("--stop", tr!("stop them")), ("--profile NAME", tr!("switch to the profile with this name"))]),
        tr!("These need no window:"),
        rows(&[("--check", tr!("say what was found on this system: the desktop, and the ways to click")), ("--version", tr!("show the version")), ("--help", tr!("show this text"))]).trim_end()
    )
}

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let options: Vec<String> = std::env::args_os().skip(1).map(|o| o.to_string_lossy().into_owned()).collect();
    if let Some(end) = image::option(&options) {
        return end;
    }
    words::choose(base::hold(&settings::Kept::open("look")).get("language"));
    match options.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => window(),
        ["--help" | "-h"] => {
            print_out!("{}", usage());
            0
        }
        ["--version"] => {
            print_out!("{}", renew::title());
            0
        }
        ["--check"] => {
            print_out!("{}\n{}", title(), system::System::detect().about);
            0
        }
        [wish @ ("--toggle" | "--start" | "--stop")] => {
            if instance::call_first(&wish[2..]) {
                return 0;
            }
            print_error!("{}", tr!("The window of Tux Clicker isn't open. Open it first."));
            1
        }
        ["--profile", name] => match instance::call_profile(name) {
            Some(true) => 0,
            Some(false) => {
                print_error!("{}", tr!("There is no profile {name}.", name = name));
                1
            }
            None => {
                print_error!("{}", tr!("The window of Tux Clicker isn't open. Open it first."));
                1
            }
        },
        _ => {
            print_error!("{}\n\n{}", tr!("Unknown option: {option}", option = options.join(" ")), usage());
            2
        }
    }
}

fn window() -> i32 {
    let Some(only) = instance::Only::first().or_else(instance::Only::replace) else {
        if instance::call_first("show") {
            print_out!("{}", tr!("Tux Clicker is already open. Its window comes to the front."));
            return 0;
        }
        print_error!("{}", tr!("Tux Clicker is already open, but its window doesn't answer."));
        return 1;
    };
    logs::begin();
    match ui::main(&only) {
        Ok(()) => {
            logs::note("It was closed");
            0
        }
        Err(e) => {
            logs::note(&format!("The window can't be opened: {}", e.clone().words().english()));
            print_error!("{}", tr!("Tux Clicker can't open its window: {e}", e = e));
            1
        }
    }
}
