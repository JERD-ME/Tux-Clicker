//! One password, for what the system lets only the administrator open: the virtual mouse, the keyboards for the hotkey, and the mice for a
//! button that is held down.
//!
//! The files are lent, not given away: a small script makes them ours, we open them, and it gives them back at once. What is open stays open until
//! the app ends. Nothing on the system is changed for longer than that moment, and nothing of this app runs as the administrator.

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};

use crate::base::{Res, failed, refused, unhindered};

const SCRIPT: &str = r#"
PATH=/usr/sbin:/usr/bin:/sbin:/bin:/run/current-system/sw/bin:/run/current-system/profile/sbin:/run/current-system/profile/bin
uid=$1; shift
case $uid in ""|*[!0-9]*) exit 2;; esac
if [ ! -e /dev/uinput ]; then
  modprobe uinput 2>/dev/null
  udevadm settle -t 3 2>/dev/null
fi
saved=""
back() {
  printf '%s' "$saved" | while read -r file owner mode; do chown "$owner" "$file"; chmod "$mode" "$file"; done
  saved=""
}
trap back EXIT
trap 'exit 1' HUP INT TERM
for file in "$@"; do
  case $file in /dev/uinput|/dev/input/event[0-9]*) ;; *) continue;; esac
  case ${file#/dev/} in *..*|input/*/*) continue;; esac
  [ -c "$file" ] && [ ! -L "$file" ] || continue
  now=$(stat -c '%u:%g %a' "$file") || continue
  saved="$saved$file $now
"
  chown "$uid" "$file" && chmod u+rw "$file"
done
echo READY
read -r _
exit 0
"#;

pub fn possible() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|folder| rustix::fs::access(folder.join("pkexec"), rustix::fs::Access::EXEC_OK).is_ok())
}

/// Asks for the password, calls use_them while the files are ours, and gives them back.
pub fn borrow<T>(files: &[String], use_them: impl FnOnce() -> T) -> Res<T> {
    if !possible() {
        return failed("This system has no pkexec, the program that asks for the administrator's password.");
    }
    let user = rustix::process::getuid().as_raw().to_string();
    let mut helper = unhindered(&mut Command::new("pkexec"))
        .args(["--disable-internal-agent", "/bin/sh", "-c", SCRIPT, "tux-clicker", &user])
        .args(files)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut line = String::new();
    if let Some(out) = helper.stdout.take() {
        let _ = BufReader::new(out).read_line(&mut line);
    }
    let result = if line.trim() == "READY" {
        Ok(use_them())
    } else {
        let mut said = String::new();
        if let Some(mut err) = helper.stderr.take() {
            let _ = err.read_to_string(&mut said);
        }
        match helper.wait().ok().and_then(|end| end.code()) {
            Some(126) => refused("The password window was closed."),
            Some(127) if said.to_lowercase().contains("agent") => failed("No program of this desktop can ask for the administrator's password."),
            _ => {
                let start = said.trim_end().char_indices().rev().nth(199).map_or(0, |(at, _)| at);
                if said.trim().is_empty() { refused("The system didn't allow it.") } else { refused(say!("The system didn't allow it. {e}", e = &said.trim_end()[start..])) }
            }
        }
    };
    drop(helper.stdin.take()); // that is the sign to give everything back
    let _ = helper.wait();
    result
}
