//! Only one window at a time. A second start hands its wish to the first one, such as --toggle, and ends. A start of another file of the app takes its place.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, flock};

use crate::BUILD;
use crate::base::{Msg, Post};
use crate::settings::folder as folder_of;

const WISHES: [&str; 5] = ["show", "toggle", "start", "stop", "profile"];
const PATIENCE: Duration = Duration::from_secs(3);

/// Private to the user: other accounts must not be able to talk to the window.
pub fn folder() -> io::Result<PathBuf> {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        && std::fs::metadata(&runtime).is_ok_and(|m| m.is_dir() && m.uid() == rustix::process::getuid().as_raw())
    {
        return Ok(runtime);
    }
    let path = folder_of("XDG_STATE_HOME", ".local/state").join("tux-clicker");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&path)?;
    Ok(path)
}

fn ask(words: &str) -> io::Result<(String, UnixStream)> {
    let mut line = UnixStream::connect(folder()?.join("tux-clicker.socket"))?;
    line.set_read_timeout(Some(PATIENCE))?;
    line.write_all(words.as_bytes())?;
    line.shutdown(Shutdown::Write)?;
    let mut answer = String::new();
    line.read_to_string(&mut answer)?; // one that takes too long hasn't said anything about itself
    Ok((answer, line))
}

/// Hands over a wish, and the permission to come to the front (Wayland). Says whether it was heard.
pub fn call_first(wish: &str) -> bool {
    let token: String = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default().chars().take(500).collect();
    ask(format!("{wish} {token}").trim()).is_ok_and(|(answer, _)| answer == "ok")
}

/// Wants the profile with this name. No: there is none. None: nobody heard it.
pub fn call_profile(name: &str) -> Option<bool> {
    let name: String = name.chars().take(100).collect();
    match ask(format!("profile {name}").trim()).ok()?.0.as_str() {
        "ok" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

/// Holds a lock file for as long as the window lives. The system drops the lock when the app ends, also after a crash.
pub struct Only {
    lock: Option<File>,
}

impl Only {
    /// None: another window is open. Where that can't be found out, this one is taken for the first.
    pub fn first() -> Option<Only> {
        let file = folder().and_then(|f| OpenOptions::new().append(true).create(true).open(f.join("tux-clicker.lock")));
        match file {
            Ok(file) => match flock(&file, FlockOperation::NonBlockingLockExclusive) {
                Err(rustix::io::Errno::WOULDBLOCK) => None,
                _ => Some(Only { lock: Some(file) }),
            },
            Err(_) => Some(Only { lock: None }),
        }
    }

    /// Ends the open window if it is of another build, and takes its place. Otherwise an old one would come to the front when a new one is started,
    /// and nobody would notice.
    pub fn replace() -> Option<Only> {
        let mut end = Instant::now() + Duration::from_secs(10);
        let (build, line) = loop {
            match ask("version") {
                Ok(answer) => break answer,
                Err(_) if Instant::now() > end => return None,
                Err(_) => std::thread::sleep(Duration::from_millis(100)), // it is just starting, or just ending
            }
            if let Some(only) = Only::first() {
                return Some(only);
            }
        };
        if build == BUILD {
            return None;
        }
        let other = rustix::net::sockopt::socket_peercred(&line).ok()?;
        if other.uid != rustix::process::getuid() {
            return None;
        }
        rustix::process::kill_process(other.pid, rustix::process::Signal::TERM).ok()?; // it lets go of the mouse button first
        end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            if let Some(only) = Only::first() {
                return Some(only);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// Hands what other starts want to the window.
    pub fn listen(&self, post: Post) -> io::Result<()> {
        if self.lock.is_none() {
            return Ok(());
        }
        let path = folder()?.join("tux-clicker.socket");
        let _ = std::fs::remove_file(&path);
        let door = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        std::thread::Builder::new().name("door".into()).spawn(move || {
            for caller in door.incoming() {
                match caller {
                    Ok(caller) => _ = answer(caller, &post),
                    Err(_) => std::thread::sleep(Duration::from_millis(100)), // such as too many open files, which can last
                }
            }
        })?;
        Ok(())
    }
}

fn answer(mut caller: UnixStream, post: &Post) -> io::Result<()> {
    caller.set_read_timeout(Some(PATIENCE))?;
    let mut words = String::new();
    (&caller).take(600).read_to_string(&mut words)?;
    let (wish, rest) = words.split_once(' ').unwrap_or((&words, ""));
    if wish == "version" {
        return caller.write_all(BUILD.as_bytes());
    }
    if WISHES.contains(&wish) {
        let (done, heard) = channel();
        post.send(Msg::Call(wish.into(), rest.into(), done)); // so that --stop ends when the clicks have
        if let Ok(done) = heard.recv_timeout(PATIENCE) {
            caller.write_all(if done { b"ok" } else { b"no" })?;
        }
    }
    Ok(())
}
