//! What the app remembers, in two small files in ~/.config/tux-clicker, in the form that Qt has for settings.

use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::logs;

const USUAL: &str = "General";
const AGAIN: Duration = Duration::from_secs(20); // after which a file that couldn't be written is tried once more

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty()).unwrap_or_else(|| "/".into()))
}

/// The folder in this variable, or the usual one below the user's.
pub fn folder(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(usual))
}

pub struct Kept {
    path: PathBuf,
    /// Section, name and value, in the order of the file.
    all: Vec<(String, String, String)>,
    changed: bool,
    /// When it couldn't be written.
    failed: Option<Instant>,
}

pub type SharedKept = Arc<Mutex<Kept>>;

impl Kept {
    /// name: "clicks" or "look".
    pub fn open(name: &str) -> SharedKept {
        let path = folder("XDG_CONFIG_HOME", ".config").join("tux-clicker").join(format!("{name}.conf"));
        let all = std::fs::read(&path).map(|text| read(&String::from_utf8_lossy(&text))).unwrap_or_default();
        Arc::new(Mutex::new(Kept { path, all, changed: false, failed: None }))
    }

    /// Settings that are in no file.
    pub fn of(all: &[(String, String)]) -> Kept {
        let all = all.iter().map(|(name, value)| (USUAL.into(), name.clone(), value.clone())).collect();
        Kept { path: PathBuf::new(), all, changed: false, failed: None }
    }

    pub fn get(&self, name: &str) -> &str {
        self.all.iter().find(|(section, n, _)| section == USUAL && n == name).map_or("", |(.., value)| value)
    }

    pub fn number(&self, name: &str, usual: i64) -> i64 {
        self.get(name).parse().unwrap_or(usual)
    }

    pub fn set(&mut self, name: &str, value: impl ToString) {
        let value = value.to_string();
        match self.all.iter_mut().find(|(section, n, _)| section == USUAL && n == name) {
            Some(one) if one.2 == value => return,
            Some(one) => one.2 = value,
            None => self.all.push((USUAL.into(), name.into(), value)),
        }
        self.changed = true;
    }

    pub fn forget(&mut self, name: &str) {
        let before = self.all.len();
        self.all.retain(|(section, n, _)| section != USUAL || n != name);
        self.changed |= self.all.len() != before;
    }

    /// Another file in the same folder. It is there as a whole or not at all, and only the user can read it.
    pub fn beside(&self, name: &str, text: &str) -> std::io::Result<()> {
        let path = self.path.with_file_name(name);
        let part = path.with_extension("part");
        path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
        OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?.write_all(text.as_bytes())?;
        std::fs::rename(&part, &path)
    }

    /// Writes the file if something has changed. If that fails, such as on a full disk, a later call tries it again.
    pub fn save(&mut self) {
        if !self.changed || self.failed.is_some_and(|then| then.elapsed() < AGAIN) {
            return;
        }
        let name = self.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let done = self.beside(&name, &write(&self.all));
        self.changed = done.is_err();
        let before = std::mem::replace(&mut self.failed, done.is_err().then(Instant::now));
        if let Err(e) = done
            && before.is_none()
        {
            logs::note(&format!("The settings couldn't be written to {}: {e}", self.path.display()));
            print_error!("The settings couldn't be written to {}: {e}", self.path.display());
        }
    }
}

pub fn read(text: &str) -> Vec<(String, String, String)> {
    let (mut section, mut all) = (USUAL.to_string(), vec![]);
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.into();
        } else if let Some((name, value)) = line.split_once('=').filter(|_| !line.starts_with(';')) {
            all.push((section.clone(), name.trim().into(), unquoted(value.trim())));
        }
    }
    all
}

fn unquoted(value: &str) -> String {
    let inside = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
    let (mut out, mut rest) = (String::new(), inside.chars().peekable());
    while let Some(c) = rest.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match rest.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => {}
            Some('x') => {
                let mut number = 0;
                while let Some(digit) = rest.peek().and_then(|d| d.to_digit(16)) {
                    number = (number << 4 | digit) & 0xff_ffff;
                    rest.next();
                }
                out.extend(char::from_u32(number));
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn write(all: &[(String, String, String)]) -> String {
    let (mut out, mut sections) = (String::new(), vec![]);
    for (section, ..) in all {
        if !sections.contains(&section) {
            sections.push(section);
        }
    }
    for section in sections {
        out += &format!("[{section}]\n");
        for (_, name, value) in all.iter().filter(|one| one.0 == *section) {
            let plain = value.chars().all(|c| c.is_alphanumeric() || "-_.+ ".contains(c)) && value.trim() == value;
            let value = if plain { value.clone() } else { format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r")) };
            out += &format!("{name}={value}\n");
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_of_qt_is_read_and_written() {
        let text = "[General]\nX=0\nflat-out=1\nhotkey=\"{\\\"code\\\": 64, \\\"key\\\": \\\"F6\\\", \\\"mods\\\": []}\"\nportal-token=a-b\n\n[Other]\nkey=1, 2\n";
        let all = read(text);
        assert_eq!(all.len(), 5);
        assert_eq!(all[2].2, r#"{"code": 64, "key": "F6", "mods": []}"#);
        assert_eq!(read(&write(&all)), all);
        assert_eq!(unquoted("\"\\x4e2d a\\\\b\""), "\u{4e2d} a\\b");
    }

    #[test]
    fn a_file_that_could_not_be_written_is_tried_again() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("tux-clicker-settings-{}", std::process::id()));
        std::fs::write(&folder, "in the way").unwrap();
        let path = folder.join("look.conf");
        let mut kept = Kept { path: path.clone(), all: vec![], changed: false, failed: None };
        kept.set("text-size", "24");
        kept.save();
        assert!(kept.changed && kept.failed.is_some());
        std::fs::remove_file(&folder).unwrap();
        kept.save();
        assert!(!path.exists(), "not at once, or it would try that ten times a second");
        kept.failed = Instant::now().checked_sub(AGAIN);
        kept.save();
        assert!(!kept.changed && kept.failed.is_none());
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
