//! The entry in the app menu. GNOME only lets apps choose a hotkey that have one.

use std::io;
use std::path::PathBuf;

use crate::portal::APP;
use crate::settings::folder;

pub const ICON: &[u8] = include_bytes!("../assets/icon.svg");

fn data() -> PathBuf {
    folder("XDG_DATA_HOME", ".local/share")
}

fn path() -> PathBuf {
    data().join("applications").join(format!("{APP}.desktop"))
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

/// For the Exec line, by the rules of the desktop entry specification: once for the quotes, once for the file.
pub fn quoted(text: &str) -> String {
    let mut inside = String::new();
    for c in text.chars() {
        if "\\\"`$".contains(c) {
            inside.push('\\');
        }
        inside.push(c);
    }
    format!("\"{}\"", inside.replace('\\', "\\\\").replace('%', "%%"))
}

fn text(file: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Tux Clicker\nComment=Auto clicker for X11 and Wayland\nExec={}\nIcon={APP}\nTerminal=false\nCategories=Utility;\nStartupWMClass={APP}\n",
        quoted(file)
    )
}

/// Whether there is an entry, for this file or for another one.
pub fn exists() -> bool {
    path().exists()
}

pub fn up_to_date() -> bool {
    let program = program();
    !program.is_empty() && std::fs::read_to_string(path()).is_ok_and(|there| there == text(&program))
}

pub fn add() -> io::Result<()> {
    let program = program();
    if program.is_empty() {
        return Err(io::Error::other(tr!("Only the AppImage can be added to the menu.")));
    }
    let icons = data().join("icons/hicolor/scalable/apps");
    std::fs::create_dir_all(&icons)?;
    std::fs::write(icons.join(format!("{APP}.svg")), ICON)?;
    if let Some(folder) = path().parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path(), text(&program))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_any_name_can_be_started() {
        assert_eq!(quoted("/home/a/App Images/T.AppImage"), "\"/home/a/App Images/T.AppImage\"");
        assert_eq!(quoted("/a$b\"c%d\\e"), "\"/a\\\\$b\\\\\"c%%d\\\\\\\\e\"");
    }
}
