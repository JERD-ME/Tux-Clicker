//! The desktop portal, for Wayland desktops such as GNOME and KDE Plasma: the desktop itself asks the user whether this app may click, and which key starts it.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use crate::base::{Halt, Res, failed, hold, refused};
use crate::bus::{Bus, member};
use crate::clicks::{Mouse, Turns};
use crate::codes::is_key;
use crate::ei::Line;
use crate::hotkey::Stroke;

pub const APP: &str = "tux-clicker"; // also the name of the menu entry, which GNOME wants to see before it lets an app choose a key
const NAME: &str = "org.freedesktop.portal.Desktop";
const PLACE: &str = "/org/freedesktop/portal/desktop";
const CLICKS: &str = "org.freedesktop.portal.RemoteDesktop";
const KEYS: &str = "org.freedesktop.portal.GlobalShortcuts";
const FILES: &str = "org.freedesktop.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SESSION: &str = "org.freedesktop.portal.Session";
const KEYBOARD: u32 = 1;
const POINTER: u32 = 2;
const PATIENCE: Duration = Duration::from_secs(180); // that the user has to answer the desktop's question
const SEARCH: Duration = Duration::from_secs(3600); // and to choose a file

type Options<'a> = HashMap<&'a str, Value<'a>>;
type Answers = HashMap<String, OwnedValue>;
type Shortcuts = Vec<(String, Answers)>;

struct Portal {
    bus: Bus,
    name_error: String,
}

fn token() -> String {
    static NUMBER: AtomicU32 = AtomicU32::new(1);
    format!("tuxclicker{}_{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed))
}

fn text_of(value: Option<&OwnedValue>) -> String {
    value.and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default()
}

fn number_of(value: Option<&OwnedValue>) -> u32 {
    value.and_then(|v| v.downcast_ref::<u32>().ok()).unwrap_or(0)
}

impl Portal {
    fn new() -> Res<Portal> {
        let bus = Bus::new()?;
        // who we are. Older portals don't have this, and find it out by themselves or not at all
        let name = bus.call(NAME, PLACE, "org.freedesktop.host.portal.Registry", "Register", &(APP, Options::new()));
        Ok(Portal { bus, name_error: name.err().map(|e| e.to_string()).unwrap_or_default() })
    }

    /// A number that says what this desktop offers, or 0 if it doesn't have it.
    fn value(&self, interface: &str, name: &str) -> u32 {
        let answer = self.bus.call(NAME, PLACE, "org.freedesktop.DBus.Properties", "Get", &(interface, name));
        answer.ok().and_then(|m| m.body().deserialize::<OwnedValue>().ok()).map_or(0, |v| number_of(Some(&v)))
    }

    /// Calls something that the user may have to answer in a window of the desktop, and waits for that. before: what stands before the options.
    fn ask(&self, interface: &str, method: &str, before: Before, options: Options) -> Res<Answers> {
        match self.wait(interface, method, before, options, PATIENCE)? {
            Some((0, results)) => Ok(results),
            Some((1, _)) => refused("The answer to the desktop's question was no."),
            Some(_) => refused("The desktop ended this without an answer."),
            None => refused("Nobody answered the desktop's question."),
        }
    }

    /// The number of the answer, where 0 is a yes, and what came with it. None: there was none in that time.
    fn wait(&self, interface: &str, method: &str, before: Before, mut options: Options, patience: Duration) -> Res<Option<(u32, Answers)>> {
        let token = token();
        let sender = self.bus.line.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
        let path = format!("{PLACE}/request/{sender}/{token}");
        self.bus.listen(&format!("type='signal',interface='{REQUEST}',member='Response',path='{path}'"))?;
        options.insert("handle_token", token.into());
        match before {
            Before::Nothing => self.bus.call(NAME, PLACE, interface, method, &options)?,
            Before::Session(session) => self.bus.call(NAME, PLACE, interface, method, &(session, options))?,
            Before::SessionAndWindow(session) => self.bus.call(NAME, PLACE, interface, method, &(session, "", options))?,
            Before::Keys(session, keys) => self.bus.call(NAME, PLACE, interface, method, &(session, keys, "", options))?,
            Before::Window(window, title) => self.bus.call(NAME, PLACE, interface, method, &(window, title, options))?,
        };
        let end = Instant::now() + patience;
        loop {
            let Some(answer) = self.bus.next(Some(end.saturating_duration_since(Instant::now())))? else { return Ok(None) };
            if member(&answer) == "Response" && answer.header().path().is_some_and(|p| p.as_str() == path) {
                return Ok(Some(answer.body().deserialize()?));
            }
        }
    }

    fn session(&self, interface: &str) -> Res<ObjectPath<'static>> {
        let got = self.ask(interface, "CreateSession", Before::Nothing, Options::from([("session_handle_token", token().into())]))?;
        let path = text_of(got.get("session_handle"));
        self.bus.listen(&format!("type='signal',interface='{SESSION}',member='Closed',path='{path}'"))?;
        Ok(ObjectPath::try_from(path)?)
    }
}

enum Before<'a> {
    Nothing,
    Session(&'a ObjectPath<'a>),
    SessionAndWindow(&'a ObjectPath<'a>),
    Keys(&'a ObjectPath<'a>, Vec<(String, Options<'a>)>),
    /// The one that the question belongs to, and what is asked.
    Window(&'a str, &'a str),
}

/// Whether this desktop's portal can click, and whether it has keys for the whole desktop.
pub fn offers() -> (bool, bool) {
    Portal::new().map_or((false, false), |p| (p.value(CLICKS, "AvailableDeviceTypes") & POINTER != 0, p.value(KEYS, "version") > 0))
}

/// What the portal says about itself, for a bug report.
pub fn report() -> String {
    match Portal::new() {
        Err(e) => e.to_string(),
        Ok(p) => format!(
            "clicks: version {}, devices {}; hotkey: version {}; app name: {}",
            p.value(CLICKS, "version"),
            p.value(CLICKS, "AvailableDeviceTypes"),
            p.value(KEYS, "version"),
            if p.name_error.is_empty() { "taken" } else { &p.name_error }
        ),
    }
}

/// The file that such an address means, or nothing if it isn't one on this PC.
fn file_of(address: &str) -> Option<PathBuf> {
    let mut rest = address.strip_prefix("file://")?.bytes();
    let mut path = vec![];
    while let Some(byte) = rest.next() {
        let digit = |b: Option<u8>| char::from(b?).to_digit(16);
        path.push(if byte == b'%' { (digit(rest.next())? * 16 + digit(rest.next())?) as u8 } else { byte });
    }
    (path.first() == Some(&b'/') && !path.contains(&0)).then(|| std::ffi::OsString::from_vec(path).into())
}

/// Lets the user choose a file in a window of the desktop, which starts with this folder. None: they closed it. new: the name for a file that is to be
/// made. The desktop asks by itself before one is replaced. window: ours, as the portal calls it.
pub fn choose_file(window: &str, title: &str, new: Option<&str>, folder: &Path) -> Res<Option<PathBuf>> {
    let portal = Portal::new()?;
    let place = [folder.as_os_str().as_bytes(), b"\0"].concat();
    let kinds = vec![(tr!("Settings"), vec![(0u32, "*.json")]), (tr!("All files"), vec![(0u32, "*")])];
    let mut options = Options::from([("current_folder", Value::from(place))]);
    match new {
        Some(name) => options.insert("current_name", name.into()),
        None => options.insert("filters", kinds.into()),
    };
    let answer = portal.wait(FILES, if new.is_some() { "SaveFile" } else { "OpenFile" }, Before::Window(window, title), options, SEARCH)?;
    let Some((0, mut results)) = answer else { return Ok(None) };
    let all: Vec<String> = results.remove("uris").and_then(|uris| uris.try_into().ok()).unwrap_or_default();
    all.first().and_then(|one| file_of(one)).map(Some).map_or_else(|| failed("The desktop gave no file."), Ok)
}

/// Mouse and keyboard at once, because the desktop asks only one question for both.
pub struct PortalMouse {
    portal: Portal,
    session: ObjectPath<'static>,
    allowed: u32,
    line: Option<Line>,
}

impl PortalMouse {
    /// token: what the desktop gave us last time, so that it needn't ask again. remember: gets the one for next time.
    pub fn new(token: &str, remember: impl FnOnce(&str)) -> Res<PortalMouse> {
        let portal = Portal::new()?;
        let there = portal.value(CLICKS, "AvailableDeviceTypes");
        if there & POINTER == 0 {
            return failed("The portal of this desktop can't click.");
        }
        let session = portal.session(CLICKS)?;
        let version = portal.value(CLICKS, "version");
        let mut options = Options::from([("types", (there & (POINTER | KEYBOARD)).into())]);
        if version >= 2 {
            options.insert("persist_mode", 2u32.into());
            if !token.is_empty() {
                options.insert("restore_token", token.into());
            }
        }
        portal.ask(CLICKS, "SelectDevices", Before::Session(&session), options)?;
        let got = portal.ask(CLICKS, "Start", Before::SessionAndWindow(&session), Options::new())?;
        let allowed = number_of(got.get("devices"));
        if allowed & POINTER == 0 {
            return refused("The mouse wasn't allowed.");
        }
        remember(&text_of(got.get("restore_token")));
        let mut new = PortalMouse { portal, session, allowed, line: None };
        if version >= 2 {
            new.line = new.direct()?;
        }
        Ok(new)
    }

    /// The fast way, which newer desktops have. After asking for it, the portal takes no more clicks itself.
    fn direct(&self) -> Res<Option<Line>> {
        let Ok(answer) = self.portal.bus.call(NAME, PLACE, CLICKS, "ConnectToEIS", &(&self.session, Options::new())) else { return Ok(None) };
        let wire: zbus::zvariant::OwnedFd = answer.body().deserialize()?;
        Ok(Some(Line::new(UnixStream::from(OwnedFd::from(wire)))?))
    }
}

impl Mouse for PortalMouse {
    fn fastest(&self) -> f64 {
        if self.line.is_some() { 0.001 } else { 0.004 } // without the direct line, every click goes through three other programs
    }

    fn beat(&self) -> f64 {
        0.017 // GNOME looks at its clicks once for every picture on the screen
    }

    fn prepare(&mut self, turns: &Turns) -> bool {
        !turns.has_key() || self.allowed & KEYBOARD != 0 && self.line.as_mut().is_none_or(|line| line.has_keys())
    }

    fn button(&mut self, code: u16, down: bool) -> Res<()> {
        if let Some(line) = &mut self.line {
            return line.button(code, down);
        }
        // The answer matters. The portal hands every call to another thread, so a click sent before the last one is through can overtake it and get lost
        let method = if is_key(code) { "NotifyKeyboardKeycode" } else { "NotifyPointerButton" };
        match self.portal.bus.call(NAME, PLACE, CLICKS, method, &(&self.session, Options::new(), code as i32, down as u32)) {
            Ok(_) => Ok(()),
            Err(e) => failed(say!("The desktop refused a click: {e}", e = e)),
        }
    }

    fn burst(&mut self, codes: &[u16], halt: &Halt) -> Res<u32> {
        if let Some(line) = &mut self.line {
            return line.burst(codes);
        }
        for (made, &code) in codes.iter().enumerate() {
            if halt.is_set() {
                return Ok(made as u32);
            }
            self.button(code, true)?;
            self.button(code, false)?;
        }
        Ok(codes.len() as u32)
    }
}

/// A key that the desktop itself listens for.
pub struct PortalKey {
    portal: Arc<Portal>,
    words: Arc<Mutex<String>>,
}

fn learn(shortcuts: &Shortcuts) -> String {
    let words = shortcuts.first().map(|(_, about)| text_of(about.get("trigger_description"))).unwrap_or_default();
    words.strip_prefix("Press ").map(String::from).unwrap_or(words) // GNOME says "Press F6"
}

impl PortalKey {
    /// trigger: such as CTRL+F6. The desktop shows it to the user, who can choose another one there. changed: they did so later.
    /// turn: another number makes it another wish, which the desktop hasn't heard yet.
    pub fn new(trigger: &str, turn: i64, heard: impl Fn(Stroke) + Send + 'static, lost: impl Fn() + Send + 'static, changed: impl Fn() + Send + 'static) -> Res<PortalKey> {
        let portal = Arc::new(Portal::new()?);
        let session = portal.session(KEYS)?;
        for news in ["Activated", "Deactivated", "ShortcutsChanged"] {
            portal.bus.listen(&format!("type='signal',interface='{KEYS}',member='{news}',path='{PLACE}'"))?;
        }
        portal.bus.listen(&format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{NAME}'"))?;
        let id = format!("toggle-{}{}", trigger.to_lowercase().replace('+', "-"), if turn > 0 { format!("-{turn}") } else { String::new() });
        let key = (id, Options::from([("description", "Start and stop clicking".into()), ("preferred_trigger", trigger.into())]));
        let got = portal.ask(KEYS, "BindShortcuts", Before::Keys(&session, vec![key]), Options::new())?;
        let shortcuts: Shortcuts = got.get("shortcuts").and_then(|v| v.try_clone().ok()).and_then(|v| v.try_into().ok()).unwrap_or_default();
        if shortcuts.is_empty() {
            return refused("The desktop bound no key.");
        }
        let words = Arc::new(Mutex::new(learn(&shortcuts)));
        let (there, said) = (portal.clone(), words.clone());
        std::thread::Builder::new().name("hotkey".into()).spawn(move || {
            while let Ok(Some(news)) = there.bus.next(None) {
                match member(&news).as_str() {
                    "Activated" => heard(Stroke::Down),
                    "Deactivated" => heard(Stroke::Up),
                    "ShortcutsChanged" => {
                        if let Ok((_, shortcuts)) = news.body().deserialize::<(ObjectPath, Shortcuts)>() {
                            *hold(&said) = learn(&shortcuts);
                            changed();
                        }
                    }
                    "Closed" | "NameOwnerChanged" => break, // a portal that was started again knows nothing of us
                    _ => {}
                }
            }
            lost();
        })?;
        Ok(PortalKey { portal, words })
    }

    /// What the desktop calls the key. Nothing: it has our wish, but no key for it yet.
    pub fn words(&self) -> String {
        hold(&self.words).clone()
    }
}

impl Drop for PortalKey {
    fn drop(&mut self) {
        let _ = self.portal.bus.line.clone().close(); // it ends the thread, which holds the rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_files_are_understood() {
        assert_eq!(file_of("file:///home/a/My%20%C3%BC%25.json"), Some("/home/a/My ü%.json".into()));
        for wrong in ["https://example.org/x", "file://host/x", "file:///a%0", "file:///a%zz", "file:///a%00", "/home/a", ""] {
            assert_eq!(file_of(wrong), None, "{wrong}");
        }
    }
}
