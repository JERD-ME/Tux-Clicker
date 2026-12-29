//! What the tests of the whole app share: they start it on the X server of DISPLAY with settings of its own, and press keys and buttons.
//!
//! That takes an empty desktop of at least 1280 x 900 with a window manager, such as Xvfb with openbox.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::{Debug, Display};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use crate::screen::{Arrived, Receiver, Screen, pause, until};
use crate::{Res, fail};

pub const TITLE: &str = "Tux Clicker";
const PLAYER: &str = "paplay";
const OPENER: &str = "xdg-open";
const NOTES: &str = "XTASK_NOTES"; // where the two write down what they get
const OURS: [&str; 11] = ["WAYLAND_DISPLAY", "XDG_DATA_HOME", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy", "NO_PROXY", "no_proxy", "SSL_CERT_FILE"];

/// Instead of a player for sounds and of the program that opens things, the app finds this program under their names. It only writes down what it gets.
pub fn stand_in() -> Option<ExitCode> {
    let name = std::env::args_os().next().map(PathBuf::from)?.file_name()?.to_str()?.to_string();
    if name != PLAYER && name != OPENER {
        return None;
    }
    let note = || -> Res<()> {
        let what = std::env::args().nth(1).ok_or("nothing to open")?;
        let mut start = [0; 4];
        if name == PLAYER {
            fs::File::open(&what)?.read_exact(&mut start)?;
        }
        if name == OPENER || start == *b"RIFF" {
            let folder = std::env::var_os(NOTES).ok_or("no folder for the notes")?;
            writeln!(fs::OpenOptions::new().append(true).create(true).open(Path::new(&folder).join(&name))?, "{what}")?;
        }
        Ok(())
    };
    Some(if note().is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

pub type Values<'a> = &'a [(&'a str, &'a str)];

/// The app with a home of its own, and the screen that it is on.
pub struct Stage {
    pub file: PathBuf,
    pub home: PathBuf,
    pub screen: Screen,
    pub receiver: Receiver,
    /// What the app finds in its environment. None: nothing of that name.
    pub env: BTreeMap<&'static str, Option<OsString>>,
    app: Option<Child>,
    failed: Vec<String>,
}

impl Stage {
    pub fn new(file: &Path) -> Res<Stage> {
        let home = std::env::temp_dir().join(format!("tux-clicker-test-{}", std::process::id()));
        for folder in ["bin", "run", "config/tux-clicker"] {
            fs::create_dir_all(home.join(folder))?;
        }
        rustix::fs::chmod(home.join("run"), rustix::fs::Mode::from_raw_mode(0o700))?;
        for name in [PLAYER, OPENER] {
            std::os::unix::fs::symlink(std::env::current_exe()?, home.join("bin").join(name))?;
        }
        let path = std::env::join_paths(std::iter::once(home.join("bin")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())))?;
        let mut env: BTreeMap<_, _> = OURS.map(|name| (name, None)).into();
        env.extend([("HOME", ""), ("XDG_CONFIG_HOME", "config"), ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "run"), (NOTES, "")].map(|(name, folder)| (name, Some(home.join(folder).into_os_string()))));
        env.insert("PATH", Some(path));
        let stage = Stage { file: file.into(), screen: Screen::open(None)?, receiver: Receiver::open(None, (0, 0, 160, 120))?, home, env, app: None, failed: vec![] };
        stage.screen.point(80, 60)?;
        Ok(stage)
    }

    // ---- results ----

    /// more: what to know about it if it isn't so.
    pub fn expect(&mut self, what: impl Display, fine: bool, more: impl Debug) {
        if fine {
            println!("PASS  {what}");
        } else {
            println!("FAIL  {what}  {more:?}");
            self.failed.push(what.to_string());
        }
    }

    /// Runs these parts of a test, or only those that are asked for.
    pub fn play(mut self, parts: &[(&str, fn(&mut Stage) -> Res<()>)], wanted: &[&str]) -> Res<()> {
        if let Some(other) = wanted.iter().find(|name| parts.iter().all(|part| part.0 != **name)) {
            return fail(format!("There is no part {other}. These are there: {}", parts.iter().map(|part| part.0).collect::<Vec<_>>().join(", ")));
        }
        for (name, part) in parts.iter().filter(|part| wanted.is_empty() || wanted.contains(&part.0)) {
            println!("---- {name} ----");
            if let Err(e) = part(&mut self) {
                self.expect(format!("the part {name} gets to its end"), false, e.to_string());
            }
            self.end();
        }
        if !self.failed.is_empty() {
            return fail(format!("{} failed, see {}", self.failed.len(), self.home.display()));
        }
        fs::remove_dir_all(&self.home)?;
        println!("nothing failed");
        Ok(())
    }

    // ---- files of the app ----

    fn conf(&self, name: &str) -> PathBuf {
        self.home.join("config/tux-clicker").join(name)
    }

    fn write(&self, name: &str, base: Values, values: Values) -> Res<()> {
        let all: BTreeMap<&str, &str> = base.iter().chain(values).copied().collect();
        fs::write(self.conf(name), all.iter().fold("[General]\n".to_string(), |text, (name, value)| format!("{text}{name}={value}\n")))?;
        Ok(())
    }

    /// The settings of the look, for the next start.
    pub fn look(&self, values: Values) -> Res<()> {
        self.write("look.conf", &[("welcomed", "yes"), ("updates-daily", "no")], values)
    }

    /// The same for the clicks.
    pub fn settings(&self, values: Values) -> Res<()> {
        let base = [("milliseconds", "100"), ("hours", "0"), ("minutes", "0"), ("seconds", "0"), ("vary", "0"), ("count", "100"), ("button", "272"), ("double", "0"), ("ends", "0"), ("place", "0"), ("X", "0"), ("Y", "0")];
        self.write("clicks.conf", &base, values)
    }

    fn read(&self, name: &str) -> BTreeMap<String, String> {
        let text = fs::read_to_string(self.conf(name)).unwrap_or_default();
        text.lines().filter_map(|line| line.split_once('=')).map(|(name, value)| (name.into(), value.into())).collect()
    }

    /// What the app has kept.
    pub fn looks(&self) -> BTreeMap<String, String> {
        self.read("look.conf")
    }

    pub fn kept(&self) -> BTreeMap<String, String> {
        self.read("clicks.conf")
    }

    pub fn logs(&self) -> PathBuf {
        self.home.join("state/tux-clicker/logs")
    }

    /// The newest one.
    pub fn log_file(&self) -> PathBuf {
        fs::read_dir(self.logs()).ok().and_then(|all| all.flatten().map(|one| one.path()).max()).unwrap_or_default()
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.log_file()).unwrap_or_default()
    }

    /// Until the log has one of these after so many letters. Gives that line, or all of it.
    pub fn wait_for(&self, words: &[&str], since: usize) -> String {
        let line = || self.log().get(since..).and_then(|new| new.lines().find(|line| words.iter().any(|word| line.contains(word))).map(String::from));
        until(6.0, || line().is_some());
        line().unwrap_or_else(|| self.log())
    }

    fn notes(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.home.join(name)).unwrap_or_default().lines().map(String::from).collect()
    }

    /// Which sounds were played, such as "on".
    pub fn tones(&self) -> Vec<String> {
        self.notes(PLAYER).iter().map(|file| file.trim_end_matches(".wav").rsplit('-').next().unwrap_or_default().to_string()).collect()
    }

    /// What was opened.
    pub fn opened(&self) -> Vec<String> {
        self.notes(OPENER)
    }

    pub fn forget_notes(&self) {
        pause(0.2); // a sound that has just begun is written down a moment later
        for name in [PLAYER, OPENER] {
            let _ = fs::remove_file(self.home.join(name));
        }
    }

    // ---- the app itself ----

    /// The command that starts it, as somebody types it.
    pub fn command(&self, words: &[&str]) -> Command {
        let mut command = Command::new(&self.file);
        command.args(words);
        for (name, value) in &self.env {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
    }

    /// With these settings, and until its window has been there for so long.
    pub fn start_for(&mut self, seconds: f64, values: Values) -> Res<()> {
        self.end();
        self.settings(values)?;
        self.app = Some(self.command(&[]).spawn()?);
        if !until(10.0, || self.home.join("run/tux-clicker.socket").exists() && self.screen.window(TITLE).is_some()) {
            return fail("The window of the app doesn't show.");
        }
        pause(seconds);
        Ok(())
    }

    pub fn start(&mut self, values: Values) -> Res<()> {
        self.start_for(1.0, values)
    }

    pub fn running(&mut self) -> bool {
        self.app.as_mut().is_some_and(|app| matches!(app.try_wait(), Ok(None)))
    }

    pub fn signal(&self, signal: Signal) -> Res<()> {
        let app = self.app.as_ref().ok_or("The app isn't open.")?;
        Ok(kill_process(Pid::from_child(app), signal)?)
    }

    /// Ends it the way the system does when the user logs out.
    pub fn end(&mut self) {
        let Some(mut app) = self.app.take() else { return };
        let _ = kill_process(Pid::from_child(&app), Signal::TERM);
        let end = Instant::now() + Duration::from_secs(10);
        while matches!(app.try_wait(), Ok(None)) {
            if Instant::now() > end {
                self.expect("the app ends when it is told to", false, "it doesn't");
                let _ = app.kill();
            }
            pause(0.01);
        }
    }

    /// Tells the open app something, such as --stop. Says whether that worked.
    pub fn tell(&self, wish: &str) -> bool {
        self.command(&[wish]).status().is_ok_and(|end| end.success())
    }

    /// What it writes to a terminal.
    pub fn said(&self, wish: &str) -> String {
        self.command(&[wish]).stderr(Stdio::null()).output().map(|done| String::from_utf8_lossy(&done.stdout).into_owned()).unwrap_or_default()
    }

    // ---- keys, clicks and the window ----

    /// Presses them in the window of the app.
    pub fn keys<'k>(&self, keys: impl IntoIterator<Item = &'k str>) -> Res<()> {
        self.screen.front(TITLE)?;
        for key in keys {
            self.screen.key(key)?;
            pause(0.15);
        }
        pause(0.3);
        Ok(())
    }

    /// Presses the hotkey F6, and again after so many seconds. Gives what arrived meanwhile, and when the second one was pressed.
    pub fn run_for(&self, seconds: f64) -> Res<(Vec<Arrived>, Instant)> {
        let from = Instant::now();
        self.screen.key("F6")?;
        pause(seconds);
        let stopped = Instant::now();
        self.screen.key("F6")?;
        pause(0.3);
        Ok((self.receiver.since(from), stopped))
    }

    pub fn place(&self) -> Res<(i32, i32, i32, i32)> {
        self.screen.place(TITLE)
    }

    /// The pointer goes to the receiver, away from the app.
    pub fn leave(&self) -> Res<()> {
        self.screen.point(80, 60)
    }
}

impl Drop for Stage {
    /// A test that breaks off leaves nothing open that would disturb the next one.
    fn drop(&mut self) {
        if let Some(app) = &mut self.app {
            let _ = app.kill();
            let _ = app.wait();
        }
    }
}

/// How often this arrived, down and up.
pub fn count(all: &[Arrived], what: u32) -> (usize, usize) {
    let some = |down: bool| all.iter().filter(|one| one.what == what && one.down == down).count();
    (some(true), some(false))
}

/// When every press came, in seconds since the first one.
pub fn times(all: &[Arrived]) -> Vec<f64> {
    let first = all.iter().find(|one| one.down).map(|one| one.when);
    all.iter().filter(|one| one.down).filter_map(|one| Some(one.when.duration_since(first?).as_secs_f64())).collect()
}

/// How many presses a second came.
pub fn speed(all: &[Arrived]) -> f64 {
    match times(all)[..] {
        [_, .., last] if last > 0.0 => (times(all).len() - 1) as f64 / last,
        _ => 0.0,
    }
}

/// How many milliseconds after this moment the last one came.
pub fn late(all: &[Arrived], moment: Instant) -> f64 {
    let Some(last) = all.last() else { return f64::MAX };
    (last.when.saturating_duration_since(moment).as_secs_f64() - moment.saturating_duration_since(last.when).as_secs_f64()) * 1000.0
}
