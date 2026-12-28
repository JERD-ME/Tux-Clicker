//! The entry in the app menu. The desktop portal knows apps by it: GNOME only gives a hotkey to one that has an entry, and what a desktop has allowed belongs to
//! it. So where the portal is used and the user doesn't want the app in the menu, there is an entry that no menu shows.

use std::io::{self, ErrorKind};
use std::path::PathBuf;

use crate::portal::APP;
use crate::settings::{Kept, folder};

pub const ICON: &[u8] = include_bytes!("../assets/icon.svg");
const CHOICE: &str = "app-menu"; // "no" in the settings: the user has removed it, so nothing adds it again but the user

/// What there is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Entry {
    #[default]
    Nothing,
    /// One that no menu shows.
    Hidden,
    /// One for another file, or with something else in it than ours has.
    Other,
    /// One that starts this file.
    Ours,
}

fn data() -> PathBuf {
    folder("XDG_DATA_HOME", ".local/share")
}

fn path() -> PathBuf {
    data().join("applications").join(format!("{APP}.desktop"))
}

fn icon() -> PathBuf {
    data().join("icons/hicolor/scalable/apps").join(format!("{APP}.svg"))
}

/// This AppImage, or nothing when the app was started in another way. The app is its own AppImage, so it knows its file. Where a program such as
/// AppImageLauncher has unpacked it, that says which file it was.
pub fn program() -> String {
    let Ok(own) = std::env::current_exe() else { return String::new() };
    if crate::image::is_one() {
        let name = own.to_string_lossy();
        return name.strip_suffix(" (deleted)").filter(|_| !own.exists()).unwrap_or(&name).into(); // a newer file took its place
    }
    let unpacked = std::env::var_os("APPDIR").is_some_and(|folder| !folder.is_empty() && own.starts_with(folder)); // or it is about another program
    std::env::var_os("APPIMAGE").filter(|_| unpacked).map(|file| file.to_string_lossy().into_owned()).unwrap_or_default()
}

/// As one word of a command, the way a shell reads it.
pub fn quoted(text: &str) -> String {
    let mut inside = String::new();
    for c in text.chars() {
        if "\\\"`$".contains(c) {
            inside.push('\\');
        }
        inside.push(c);
    }
    format!("\"{inside}\"")
}

/// For the Exec line, by the rules of the desktop entry specification: once for the quotes, once for the file.
fn for_exec(text: &str) -> String {
    quoted(text).replace('\\', "\\\\").replace('%', "%%")
}

/// shown: menus have it. Without that, desktops only know the app by it.
fn text(file: &str, shown: bool) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Tux Clicker\nComment=Auto clicker for X11 and Wayland\nExec={}\nIcon={APP}\nTerminal=false\nCategories=Utility;\nStartupWMClass={APP}\n{}",
        for_exec(file),
        if shown { "" } else { "NoDisplay=true\n" }
    )
}

/// there: what the file of the entry holds. program: ours, or nothing.
fn judged(there: &str, program: &str) -> Entry {
    let mut main = there.lines().skip_while(|line| line.trim() != "[Desktop Entry]").skip(1).take_while(|line| !line.starts_with('['));
    if main.any(|line| line.split_once('=').is_some_and(|(name, value)| matches!(name.trim(), "NoDisplay" | "Hidden") && value.trim() == "true")) {
        Entry::Hidden
    } else if !program.is_empty() && there == text(program, true) {
        Entry::Ours
    } else {
        Entry::Other
    }
}

pub fn look() -> Entry {
    match std::fs::read(path()) {
        Ok(there) => judged(&String::from_utf8_lossy(&there), &program()),
        Err(e) if e.kind() == ErrorKind::NotFound => Entry::Nothing,
        Err(_) => Entry::Other,
    }
}

/// Whether the user has removed the app from the menu.
pub fn unwanted(kept: &Kept) -> bool {
    kept.get(CHOICE) == "no"
}

fn write(shown: bool) -> io::Result<()> {
    let program = program();
    if program.is_empty() {
        return Err(io::Error::other(tr!("Only the AppImage can be added to the menu.")));
    }
    for (path, content) in [(icon(), ICON), (path(), text(&program, shown).as_bytes())] {
        path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
        std::fs::write(path, content)?;
    }
    Ok(())
}

/// The icon belongs to the app, whichever version has put it there. A new file, because desktops look at the time of its folder.
pub fn renew_icon() {
    let icon = icon();
    if program().is_empty() || std::fs::read(&icon).map_or(true, |there| there == ICON) {
        return;
    }
    let new = icon.with_extension("new");
    let done = std::fs::write(&new, ICON).and_then(|()| std::fs::rename(&new, &icon));
    if done.is_err() {
        let _ = std::fs::remove_file(new);
    }
}

/// Puts the app into the menu, where it stays until the user removes it.
pub fn add(kept: &mut Kept) -> io::Result<()> {
    write(true)?;
    kept.forget(CHOICE);
    Ok(())
}

/// Takes the app out of the menu until the user adds it again. needed: the desktop has to know the app by its entry.
pub fn remove(kept: &mut Kept, needed: bool) -> io::Result<()> {
    if needed && !program().is_empty() {
        write(false)?;
    } else {
        for path in [path(), icon()] {
            std::fs::remove_file(path).or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
        }
    }
    kept.set(CHOICE, "no");
    Ok(())
}

/// Desktops name an app by its entry in their questions. So there is one for this file from now on, in the menu unless the user has removed it there.
/// Says whether something had to be changed for that.
pub fn introduce(kept: &Kept) -> bool {
    let program = program();
    let there = std::fs::read_to_string(path()).unwrap_or_default();
    !program.is_empty() && ![true, false].iter().any(|shown| there == text(&program, *shown)) && write(!unwanted(kept)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_any_name_can_be_started() {
        assert_eq!(for_exec("/home/a/App Images/T.AppImage"), "\"/home/a/App Images/T.AppImage\"");
        assert_eq!(for_exec("/a$b\"c%d\\e"), "\"/a\\\\$b\\\\\"c%%d\\\\\\\\e\"");
    }

    #[test]
    fn a_shell_reads_it_as_one_word() {
        for text in ["/home/a/App Images/T.AppImage", "/a$b\"c%d\\e`f'g*"] {
            let said = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {}", quoted(text))).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&said.stdout), text);
        }
    }

    #[test]
    fn it_is_seen_whether_menus_show_the_entry() {
        let own = text("/home/a/T.AppImage", true);
        assert_eq!(judged(&own, "/home/a/T.AppImage"), Entry::Ours);
        assert_eq!([judged(&own, "/home/b/T.AppImage"), judged(&own, ""), judged("", "/home/a/T.AppImage")], [Entry::Other; 3]);
        assert_eq!(judged(&text("/home/a/T.AppImage", false), "/home/a/T.AppImage"), Entry::Hidden);
        assert_eq!(judged(&format!("{own}Hidden = true\n"), "/home/a/T.AppImage"), Entry::Hidden);
        // in another section it is about something else
        assert_eq!(judged(&format!("{own}[Desktop Action x]\nNoDisplay=true\n"), "/home/a/T.AppImage"), Entry::Other);
    }
}
