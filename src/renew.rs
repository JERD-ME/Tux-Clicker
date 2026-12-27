//! Puts a newer version of the app in the place of this file. The open window goes on with the old one, and the next start uses the new one.
//!
//! The old file stays until the new one is there as a whole, is the one that was uploaded, and has shown that it starts on this PC. Only a file that is known
//! is replaced: the one that runs, or the one that this window put there. Nothing here needs the administrator, so where the user may not write, it says so.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rustix::fs::Access;

use crate::base::{Res, failed, hold, unhindered};
use crate::updates::{self, Asset};
use crate::{VERSION, image, menu_entry};

/// The file that this window has put in the place of the one that runs.
static PLACED: Mutex<Option<(u64, u64)>> = Mutex::new(None);
const PATIENCE: Duration = Duration::from_secs(20);

fn which(file: &Metadata) -> (u64, u64) {
    (file.dev(), file.ino())
}

/// The file to replace. An error says why that can't be done here.
fn place() -> Res<(PathBuf, Metadata)> {
    let program = menu_entry::program();
    if program.is_empty() {
        return failed("Only the AppImage can update itself.");
    }
    let Ok(path) = std::fs::canonicalize(&program) else { return failed("The file of the app isn't where it was any more.") };
    let there = std::fs::metadata(&path)?;
    // where another program has unpacked the app, that one knows its file
    let known = !image::is_one() || which(&there) == which(&std::fs::metadata("/proc/self/exe")?) || Some(which(&there)) == *hold(&PLACED);
    if !known || !there.is_file() {
        return failed("There is another file now where the app was started from.");
    }
    let folder = path.parent().unwrap_or(&path);
    if rustix::fs::access(folder, Access::WRITE_OK | Access::EXEC_OK).is_err() {
        return failed(say!("You may not change files in the folder {folder}.", folder = folder.display()));
    }
    Ok((path, there))
}

/// What the new file is called until it takes the place of the old one.
fn beside(path: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".new");
    path.with_file_name(name)
}

/// Removes what is left of a download that was cut off, such as when the window was closed.
pub fn tidy() {
    if let Ok((path, _)) = place() {
        let _ = std::fs::remove_file(beside(&path));
    }
}

/// Gets the file of this version and puts it in the place of this one.
pub fn renew(version: &str, file: &Asset) -> Res<()> {
    let (path, _) = place()?;
    let new = beside(&path);
    let done = replace(&path, &new, version, file);
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

fn replace(path: &Path, new: &Path, version: &str, file: &Asset) -> Res<()> {
    if let Err(e) = std::fs::remove_file(new)
        && e.kind() != ErrorKind::NotFound
    {
        return Err(e.into());
    }
    let mut to = OpenOptions::new().write(true).create_new(true).mode(0o600).open(new)?;
    updates::fetch(file, &mut to)?;
    let (_, there) = place()?; // it took a while, so once more
    to.set_permissions(std::fs::Permissions::from_mode(there.mode() & 0o777 | 0o500))?;
    to.sync_all()?;
    drop(to);
    if !starts(new, version) {
        return failed("The new file doesn't start on this PC, so the old one stays.");
    }
    let id = which(&std::fs::metadata(new)?);
    std::fs::rename(new, path)?;
    *hold(&PLACED) = Some(id);
    if let Some(folder) = path.parent() {
        let _ = File::open(folder).and_then(|folder| folder.sync_all());
    }
    Ok(())
}

/// Whether the file is a program that runs here, and says that it is this version of the app.
fn starts(file: &Path, version: &str) -> bool {
    let end = Instant::now() + PATIENCE;
    let mut child = loop {
        match Command::new(file).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            Ok(child) => break child,
            // another thread has just started a program, which for a moment holds what we have open too
            Err(e) if e.kind() == ErrorKind::ExecutableFileBusy && Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return false,
        }
    };
    let well = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let mut said = String::new();
    let _ = child.stdout.take().map(|out| out.take(1000).read_to_string(&mut said));
    well && is_version(&said, version)
}

/// Whether this is what the app says when it is asked for its version. So that must never change.
fn is_version(said: &str, version: &str) -> bool {
    let number = said.strip_prefix("Tux Clicker ").and_then(|rest| rest.split_whitespace().next()).and_then(updates::number);
    number.is_some() && number == updates::number(version)
}

/// What the app says when it is asked for its version. The window that is about to install this file starts it under the name of beside(). It gets the number
/// as Cargo has it, such as 1.0.1, which can't be taken for another one.
pub fn title() -> String {
    let name = std::env::current_exe().ok().and_then(|own| own.file_name().map(|name| name.to_string_lossy().into_owned())).unwrap_or_default();
    title_as(&name)
}

fn title_as(name: &str) -> String {
    let whole = env!("CARGO_PKG_VERSION");
    if name.starts_with('.') && name.ends_with(".new") { crate::title().replacen(VERSION, whole.strip_suffix(".0").unwrap_or(whole), 1) } else { crate::title() }
}

/// Starts the new file. It asks this window to end, and takes its place.
pub fn restart() -> Res<()> {
    let (path, _) = place()?;
    let mut child = unhindered(&mut Command::new(path)).stdin(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_recognized_by_what_the_app_says() {
        assert!(is_version(&format!("{}\n", crate::title()), crate::VERSION));
        assert!(is_version("Tux Clicker 1.2.1\n", "1.2.1") && is_version("Tux Clicker 0.5 (pre-release)\n", "0.5") && is_version("Tux Clicker 1.0.1\n", "1.01"));
        assert_eq!(title_as("Tux_Clicker.AppImage"), crate::title());
        assert!(is_version(&title_as(".Tux_Clicker.AppImage.new"), VERSION) && !title_as(".Tux_Clicker.AppImage.new").contains(".0 "));
        for (said, version) in [("Tux Clicker 1.20\n", "1.2"), ("Tux Crew 1.2\n", "1.2"), ("", "1.2"), ("Tux Clicker 1.2.1\n", "1.2"), ("Tux Clicker 1.1\n", "1.01"), ("Tux Clicker x\n", "x")] {
            assert!(!is_version(said, version), "{said}");
        }
    }

    #[test]
    fn a_program_that_fails_or_is_another_one_is_not_taken() {
        let file = std::env::temp_dir().join(format!("tux-clicker-renew-{}", std::process::id()));
        for (script, good) in [("echo 'Tux Clicker 7.1'", true), ("echo 'Tux Clicker 7.1'; exit 3", false), ("echo 'Tux Clicker 7.2'", false)] {
            std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(starts(&file, "7.1"), good, "{script}");
        }
        std::fs::write(&file, "nothing that runs").unwrap();
        assert!(!starts(&file, "7.1"));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(beside(Path::new("/a b/Tux.AppImage")), Path::new("/a b/.Tux.AppImage.new"));
    }

    #[test]
    fn a_plain_program_is_not_replaced() {
        assert!(place().is_err());
    }
}
