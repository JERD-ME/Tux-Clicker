//! KDE Plasma's own shortcuts, the way KDE's programs use them. Plasma gives the key at once, without a question, and shows it in its System Settings,
//! where the user can choose another one. That is why this comes before the desktop portal there.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::base::{Res, failed, hold};
use crate::bus::{Bus, member};
use crate::codes::{ALT, CTRL, Mods, SHIFT, SUPER};
use crate::hotkey::{Hotkey, KEYPAD, Stroke};

const NAME: &str = "org.kde.kglobalaccel";
const PLACE: &str = "/kglobalaccel";
const INTERFACE: &str = "org.kde.KGlobalAccel";
const COMPONENT: &str = "org.kde.kglobalaccel.Component";
const APP: &str = "tux-clicker";
const SWITCH: &str = "profile-"; // and the number of the profile
const MODS: [(Mods, i32); 4] = [(SHIFT, 0x0200_0000), (CTRL, 0x0400_0000), (ALT, 0x0800_0000), (SUPER, 0x1000_0000)];
const PRESENT: u32 = 2; // it is to work from now on
const FORCE: u32 = 4; // with this key, not with the one of last time
const HELD: Duration = Duration::from_millis(700); // a key that is held comes again and again, the first time after at most so long

/// How Qt counts the keys. KDE wants up to four of them, one after the other.
type Keys = Vec<(Vec<i32>,)>;

/// Something that a key does: the app, what it does, and the same two in words for the user.
#[derive(Clone)]
pub struct Action([String; 4]);

impl Action {
    pub fn toggle() -> Action {
        Action([APP, "toggle", "Tux Clicker", "Start and stop clicking"].map(String::from))
    }

    /// Switches to the profile with this number.
    pub fn switch(number: u32, name: &str) -> Action {
        Action([APP.into(), format!("{SWITCH}{number}"), "Tux Clicker".into(), format!("Switch to the profile {name}")])
    }

    fn is(&self, owner: &[String]) -> bool {
        owner.len() >= 2 && owner[..2] == self.0[..2]
    }
}

const NAMED: [(&str, i32); 21] = [
    ("Esc", 0),
    ("Tab", 1),
    ("Backspace", 3),
    ("Return", 4),
    ("Enter", 5),
    ("Ins", 6),
    ("Del", 7),
    ("Pause", 8),
    ("Print", 9),
    ("SysReq", 0xa),
    ("Home", 0x10),
    ("End", 0x11),
    ("Left", 0x12),
    ("Up", 0x13),
    ("Right", 0x14),
    ("Down", 0x15),
    ("PgUp", 0x16),
    ("PgDown", 0x17),
    ("CapsLock", 0x24),
    ("ScrollLock", 0x26),
    ("Menu", 0x55),
];
const OTHERS: [(&str, i32); 13] = [
    ("Back", 0x61),
    ("Forward", 0x62),
    ("Refresh", 0x64),
    ("AudioLowerVolume", 0x70),
    ("AudioMute", 0x71),
    ("AudioRaiseVolume", 0x72),
    ("AudioPlay", 0x80),
    ("AudioStop", 0x81),
    ("AudioPrev", 0x82),
    ("AudioNext", 0x83),
    ("HomePage", 0x90),
    ("Search", 0x92),
    ("Calculator", 0xcb),
];

const SPECIAL: i32 = 0x0100_0000;
const PAD: i32 = 0x2000_0000;

fn bits(mods: Mods) -> i32 {
    MODS.iter().filter(|(one, _)| mods.has(*one)).map(|(_, bit)| bit).sum()
}

/// The number of the same key while these are held down as well, or nothing where that isn't sure: Shift makes another sign of some keys.
fn beside(number: i32, mods: Mods) -> Option<i32> {
    let sign = number & 0x01ff_ffff;
    let fine = !mods.has(SHIFT) || sign >= SPECIAL || sign == 0x20 || number & PAD != 0 || char::from_u32(sign as u32).is_some_and(char::is_alphabetic);
    fine.then_some(number | bits(mods))
}

/// The numbers of this key, or nothing where that isn't sure.
fn numbers(key: &Hotkey) -> Vec<i32> {
    if key.lone() {
        return vec![];
    }
    let mods = bits(key.mods);
    let mut letters = key.key.chars();
    let found = if let Some((_, sign, _)) = KEYPAD.iter().find(|(code, ..)| *code == key.code) {
        // with Num Lock a digit, and without it something else
        let without = match *sign {
            "7" => 0x10,
            "8" => 0x13,
            "9" => 0x16,
            "4" => 0x12,
            "5" => 0xb,
            "6" => 0x14,
            "1" => 0x11,
            "2" => 0x15,
            "3" => 0x17,
            "0" => 6,
            "." => 7,
            "Enter" => return vec![(SPECIAL + 5) | PAD | mods],
            other => return vec![other.as_bytes()[0] as i32 | PAD | mods],
        };
        vec![sign.as_bytes()[0] as i32 | PAD, (SPECIAL + without) | PAD]
    } else if key.key == "Space" {
        vec![0x20]
    } else if let Some((_, n)) = NAMED.iter().chain(&OTHERS).find(|(name, _)| *name == key.key) {
        vec![SPECIAL + n]
    } else if let Some(n) = key.key.strip_prefix('F').and_then(|n| n.parse::<i32>().ok()).filter(|n| (1..=35).contains(n)) {
        vec![SPECIAL + 0x2f + n]
    } else if let (Some(one), None) = (letters.next(), letters.next()) {
        if key.mods.has(SHIFT) && !one.is_alphabetic() {
            return vec![]; // Shift makes another sign of it, and which one depends on the layout
        }
        vec![one.to_uppercase().next().unwrap_or(one) as i32]
    } else {
        vec![]
    };
    found.into_iter().map(|n| n | mods).collect()
}

/// What we call the key with this number, for one that was chosen in the System Settings.
fn name_of(number: i32) -> String {
    let (key, pad) = (number & 0x01ff_ffff, number & 0x2000_0000 != 0);
    let name = match key {
        0x20 => "Space".into(),
        0x0100_0030..=0x0100_0052 => format!("F{}", key - 0x0100_002f),
        0x0100_0000.. => NAMED.iter().chain(&OTHERS).find(|(_, n)| n + 0x0100_0000 == key).map_or("another key".into(), |(name, _)| name.to_string()),
        _ => char::from_u32(key as u32).map_or("another key".into(), |c| c.to_string()),
    };
    let mods = [(0x0400_0000, "Ctrl+"), (0x0200_0000, "Shift+"), (0x0800_0000, "Alt+"), (0x1000_0000, "Super+")];
    mods.iter().filter(|(bit, _)| number & bit != 0).map(|(_, name)| *name).collect::<String>() + if pad { "Num " } else { "" } + &name
}

fn sequences(numbers: &[i32]) -> Keys {
    numbers.iter().map(|n| (vec![*n, 0, 0, 0],)).collect()
}

/// The portal has the key under names of its own, such as "toggle-f6". Plasma remembers those for good, and after the next login it gives the key to them,
/// although nobody listens there. The same goes for the keys of profiles that are gone. switches: the numbers of those that are there.
fn forget_leftovers(bus: &Bus, switches: &[u32]) {
    type Known = Vec<(String, String, String, String, String, String, Vec<i32>, Vec<i32>)>;
    let all = || -> Res<Known> {
        let path: zbus::zvariant::OwnedObjectPath = bus.call(NAME, PLACE, INTERFACE, "getComponent", &APP)?.body().deserialize()?;
        Ok(bus.call(NAME, path.as_str(), COMPONENT, "allShortcutInfos", &())?.body().deserialize()?)
    };
    // an error: Plasma doesn't know us yet
    let gone = |name: &str| name.starts_with("toggle-") || name.strip_prefix(SWITCH).is_some_and(|number| number.parse().map_or(true, |number| !switches.contains(&number)));
    for (name, ..) in all().unwrap_or_default().iter().filter(|one| gone(&one.0)) {
        let _ = bus.call(NAME, PLACE, INTERFACE, "unregister", &(APP, name.as_str()));
    }
}

/// Whether Plasma's shortcuts are there.
pub fn offers() -> bool {
    Bus::new().is_ok_and(|bus| bus.has(NAME))
}

pub struct KdeKey {
    bus: Arc<Bus>,
    action: Action,
    words: Arc<Mutex<String>>,
    /// The key as Plasma has it now. The user may have chosen another one in the System Settings.
    now: Arc<Mutex<Vec<i32>>>,
    /// It is listened for with more modifiers just now.
    more: Arc<AtomicBool>,
    /// Whether Plasma tells when a key is let go. Older ones don't.
    pub tells_up: bool,
}

fn read_keys(m: &zbus::Message) -> Res<Vec<i32>> {
    Ok(m.body().deserialize::<Keys>()?.iter().filter_map(|k| k.0.first().copied()).filter(|n| *n != 0).collect())
}

fn set_keys(bus: &Bus, action: &Action, keys: &[i32], flags: u32) -> Res<Vec<i32>> {
    read_keys(&bus.call(NAME, PLACE, INTERFACE, "setShortcutKeys", &(action.0.as_slice(), sequences(keys), flags))?)
}

impl KdeKey {
    /// keep: it had this key last time already, so another one that was chosen in the System Settings meanwhile stays.
    /// switches: the numbers of all profiles that have a key.
    pub fn new(key: &Hotkey, action: Action, switches: &[u32], keep: bool, heard: impl Fn(Stroke) + Send + 'static, lost: impl Fn() + Send + 'static, changed: impl Fn() + Send + 'static) -> Res<KdeKey> {
        let wanted = numbers(key);
        if wanted.is_empty() {
            return failed(say!("KDE Plasma can't listen for {key}.", key = key.shown()));
        }
        let bus = Arc::new(Bus::new()?);
        forget_leftovers(&bus, switches);
        let owner = |number: i32| -> Vec<String> {
            let answer = bus.call(NAME, PLACE, INTERFACE, "actionList", &((vec![number, 0, 0, 0],),));
            answer.ok().and_then(|m| m.body().deserialize().ok()).unwrap_or_default()
        };
        if !keep {
            for number in &wanted {
                // when two want the same key, Plasma gives it to the first one, and says nothing
                let owner = owner(*number);
                if owner.len() >= 4 && owner[0] != APP {
                    return failed(say!("KDE Plasma uses {key} for something else: {program}, {action}. Choose another key, or change that one in the System Settings under Shortcuts.", key = key.shown(), program = owner[2], action = owner[3]));
                }
            }
        }
        bus.call(NAME, PLACE, INTERFACE, "doRegister", &action.0.as_slice())?;
        let mut got = vec![];
        if keep {
            got = set_keys(&bus, &action, &wanted, PRESENT)?;
        }
        if got.is_empty() {
            got = set_keys(&bus, &action, &wanted, PRESENT | FORCE)?;
        }
        if got.is_empty() {
            return failed("KDE Plasma didn't take the key.");
        }
        // Plasma can say that we have a key, and still give it to somebody else
        if let Some(other) = got.iter().map(|n| owner(*n)).find(|o| o.len() >= 4 && !action.is(o)) {
            return failed(say!("KDE Plasma gives {key} to something else: {program}, {action}. Choose another key, or change that one in the System Settings under Shortcuts.", key = key.shown(), program = other[2], action = other[3]));
        }
        let path: zbus::zvariant::OwnedObjectPath = bus.call(NAME, PLACE, INTERFACE, "getComponent", &APP)?.body().deserialize()?;
        let about = bus.call(NAME, path.as_str(), "org.freedesktop.DBus.Introspectable", "Introspect", &());
        let tells_up = about.is_ok_and(|m| m.body().deserialize::<String>().is_ok_and(|text| text.contains("globalShortcutReleased")));
        bus.listen(&format!("type='signal',sender='{NAME}',interface='{COMPONENT}',path='{}'", path.as_str()))?;
        bus.listen(&format!("type='signal',sender='{NAME}',interface='{INTERFACE}',member='yourShortcutsChanged',path='{PLACE}'"))?;
        bus.listen(&format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{NAME}'"))?;
        let own = key.to_string();
        let say = move |got: &[i32]| match got.first() {
            Some(n) if wanted.contains(n) => own.clone(),
            Some(n) => name_of(*n),
            None => String::new(),
        };
        let (words, now, more) = (Arc::new(Mutex::new(say(&got))), Arc::new(Mutex::new(got)), Arc::new(AtomicBool::new(false)));
        let (there, said, keys, busy, ours) = (bus.clone(), words.clone(), now.clone(), more.clone(), action.clone());
        std::thread::Builder::new().name("hotkey".into()).spawn(move || {
            let mut down: Option<Instant> = None;
            while let Ok(Some(news)) = there.next(None) {
                let is_ours = || news.body().deserialize::<(String, String, i64)>().is_ok_and(|(_, action, _)| action == ours.0[1]);
                match member(&news).as_str() {
                    "globalShortcutPressed" if is_ours() => {
                        if down.is_none_or(|then| then.elapsed() > HELD) {
                            heard(Stroke::Down);
                        }
                        down = Some(Instant::now());
                    }
                    // Plasma says that it was let go whenever any other key is. If it comes again after that, it is still down
                    "globalShortcutRepeated" if is_ours() => {
                        if down.is_none() {
                            heard(Stroke::Still);
                        }
                        down = Some(Instant::now());
                    }
                    "globalShortcutReleased" if is_ours() => {
                        down = None;
                        heard(Stroke::Up);
                    }
                    "yourShortcutsChanged" => {
                        if let Ok((action, got)) = news.body().deserialize::<(Vec<String>, Keys)>()
                            && ours.is(&action)
                            && !busy.load(SeqCst)
                        {
                            let got: Vec<i32> = got.iter().filter_map(|k| k.0.first().copied()).filter(|n| *n != 0).collect();
                            *hold(&said) = say(&got);
                            *hold(&keys) = got;
                            changed();
                        }
                    }
                    "NameOwnerChanged" => break, // Plasma was started again, and knows nothing of us
                    _ => {}
                }
            }
            lost();
        })?;
        Ok(KdeKey { bus, action, words, now, more, tells_up })
    }

    /// Nothing: the key was taken away in the System Settings.
    pub fn words(&self) -> String {
        hold(&self.words).clone()
    }

    /// Listens for the key also while the app itself holds these down. No: that isn't possible with this key.
    pub fn beside(&self, mods: Mods) -> bool {
        let now = hold(&self.now).clone();
        let Some(more) = now.iter().map(|n| beside(*n, mods)).collect::<Option<Vec<i32>>>() else { return false };
        let all: Vec<i32> = now.iter().copied().chain(more.into_iter().filter(|n| !now.contains(n))).collect();
        self.more.store(true, SeqCst);
        let done = set_keys(&self.bus, &self.action, &all, PRESENT | FORCE).is_ok_and(|got| all.iter().all(|n| got.contains(n)));
        if !done {
            self.alone();
        }
        done
    }

    /// Listens for the key alone again.
    pub fn alone(&self) {
        if self.more.load(SeqCst) {
            let now = hold(&self.now).clone();
            let _ = set_keys(&self.bus, &self.action, &now, PRESENT | FORCE);
            self.more.store(false, SeqCst);
        }
    }

    /// Plasma need not remember it any more.
    pub fn forget(&self) {
        let _ = self.bus.call(NAME, PLACE, INTERFACE, "unregister", &(APP, self.action.0[1].as_str()));
    }
}

impl Drop for KdeKey {
    fn drop(&mut self) {
        self.alone();
        let _ = self.bus.call(NAME, PLACE, INTERFACE, "setInactive", &self.action.0.as_slice()); // the other programs get the key again
        let _ = self.bus.line.clone().close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::XKB;
    use crate::codes::Mods;

    fn key(code: u16, name: &str, mods: Mods) -> Hotkey {
        Hotkey { code, key: name.into(), mods, sign: String::new() }
    }

    #[test]
    fn keys_have_the_numbers_of_qt() {
        assert_eq!(numbers(&Hotkey::default()), [0x0100_0035]);
        assert_eq!(numbers(&key(16, "Q", CTRL)), [0x0400_0051]);
        assert_eq!(numbers(&key(76, "Num 5", Mods(0))), [0x2000_0035, 0x2100_000b]);
        assert_eq!(numbers(&key(119, "Pause", Mods(0))), [0x0100_0008]);
        assert!(numbers(&key(3, "2", SHIFT)).is_empty() && numbers(&key(97, "Right Ctrl", Mods(0))).is_empty());
        assert_eq!([0x0500_0035, 0x51, 0x2000_0035, 0x0100_0008].map(name_of), ["Ctrl+F6", "Q", "Num 5", "Pause"]);
        assert!(NAMED.iter().all(|(name, _)| XKB.iter().any(|x| x.1 == *name)));
    }

    #[test]
    fn a_key_is_heard_beside_those_that_the_app_holds_down() {
        assert_eq!([0x0100_0035, 0x20, 0x51].map(|n| beside(n, SHIFT)), [Some(0x0300_0035), Some(0x0200_0020), Some(0x0200_0051)]);
        assert_eq!((beside(0x32, SHIFT), beside(0x32, CTRL)), (None, Some(0x0400_0032)));
        assert_eq!(beside(0x0500_0035, CTRL), Some(0x0500_0035), "it has that already");
    }
}
