//! What the app did, for somebody who wants to look at it later: one file for each time that it was open. Settings opens the folder.
//!
//! In English, for whoever helps. Which key was typed when is never written down, only what the user has set to be pressed and when the clicks went on.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::base::hold;
use crate::settings::folder as folder_of;

const KEEP: usize = 60; // files
const MOST: usize = 1 << 20; // bytes in one of them

struct Log {
    file: File,
    size: usize,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

pub fn folder() -> PathBuf {
    folder_of("XDG_STATE_HOME", ".local/state").join("tux-clicker/logs")
}

/// Makes the folder, if it isn't there. Only the user can look into it.
pub fn make_folder() -> io::Result<PathBuf> {
    let path = folder();
    DirBuilder::new().recursive(true).mode(0o700).create(&path)?;
    Ok(path)
}

/// The time here, in this form of strftime.
fn time(form: &std::ffi::CStr) -> String {
    // SAFETY: nothing is written anywhere.
    time_of(unsafe { libc::time(std::ptr::null_mut()) }, form)
}

/// This time, given in seconds since 1970.
pub fn time_of(now: i64, form: &std::ffi::CStr) -> String {
    let mut out = [0u8; 40];
    // SAFETY: the time is made before it is read, and strftime writes no more than there is room.
    let long = unsafe {
        let mut here = std::mem::zeroed();
        if libc::localtime_r(&now, &mut here).is_null() {
            return String::new();
        }
        libc::strftime(out.as_mut_ptr().cast(), out.len(), form.as_ptr(), &here)
    };
    String::from_utf8_lossy(&out[..long]).into_owned()
}

/// Whether the app gives its files such names: 2026-12-25_134700.log
fn is_ours(name: &str) -> bool {
    name.len() == 21 && name.bytes().zip(b"0000-00-00_000000.log").all(|(is, like)| if *like == b'0' { is.is_ascii_digit() } else { is == *like })
}

fn prune(folder: &Path) -> io::Result<()> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder)?.flatten().filter(|one| one.file_name().to_str().is_some_and(is_ours)).map(|one| one.path()).collect();
    all.sort();
    for old in all.iter().rev().skip(KEEP) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

/// Starts the file of this time. Without one, such as on a full disk, the app works all the same.
pub fn begin() {
    let open = || -> io::Result<File> {
        let folder = make_folder()?;
        let file = OpenOptions::new().append(true).create(true).mode(0o600).open(folder.join(time(c"%Y-%m-%d_%H%M%S.log")))?;
        prune(&folder)?;
        Ok(file)
    };
    *hold(&LOG) = open().ok().map(|file| Log { file, size: 0 });
    note(&format!("{} was opened", crate::title()));
}

/// Writes something down, with the time before it. Nothing happens unless the window is open.
pub fn note(text: &str) {
    let mut held = hold(&LOG);
    let Some(log) = held.as_mut() else { return };
    let clean: String = text.chars().map(|c| if c.is_control() && c != '\n' { '\u{fffd}' } else { c }).collect(); // a terminal obeys some of these
    let line = format!("{}  {}\n", time(c"%H:%M:%S"), clean.trim_end().replace('\n', "\n          "));
    log.size += line.len();
    let full = log.size > MOST;
    let wrote = log.file.write_all(if full { b"This file is long enough. Nothing more is written.\n" } else { line.as_bytes() });
    if full || wrote.is_err() {
        *held = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_files_are_deleted() {
        assert!(is_ours("2026-12-25_134700.log") && !is_ours("2026-12-25_1347000.log") && !is_ours("notes-of-mine_xxxx.log") && !is_ours("2026-12-25_134700.txt"));
        assert!(is_ours(&time(c"%Y-%m-%d_%H%M%S.log")));
        let folder = std::env::temp_dir().join(format!("tux-clicker-logs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for n in 0..70 {
            std::fs::write(folder.join(format!("2026-01-01_0000{n:02}.log")), "").unwrap();
        }
        std::fs::write(folder.join("mine.log"), "").unwrap();
        prune(&folder).unwrap();
        let mut left: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().map(|one| one.file_name().into_string().unwrap()).collect();
        left.sort();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!((left.len(), left[0].as_str(), left[60].as_str()), (61, "2026-01-01_000010.log", "mine.log"));
    }
}
