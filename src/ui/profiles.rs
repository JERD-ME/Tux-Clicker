//! The choices for the clicks under a name, one for each game or program. The settings always hold those of the profile that is in use, and the others wait
//! in a list.

use serde_json::{Map, Value, json};

use crate::hotkey::Hotkey;
use crate::settings::Kept;

pub const MOST: usize = 20;
pub const LONGEST_NAME: usize = 30; // letters

/// The settings that belong to a profile. The hotkey that starts and stops is the same for all.
pub const PLAN: [&str; 31] = [
    "hours",
    "minutes",
    "seconds",
    "milliseconds",
    "by-rate",
    "rate",
    "vary",
    "flat-out",
    "button",
    "press",
    "alternate",
    "sequence",
    "double",
    "held",
    "ends",
    "count",
    "end-hours",
    "end-minutes",
    "end-seconds",
    "rests",
    "rest-after",
    "rest-seconds",
    "rest-milliseconds",
    "while-down",
    "hold-button",
    "hold-delay",
    "place",
    "X",
    "Y",
    "second-button", // these two only in settings without a sequence
    "second-press",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// It stays the same for as long as the profile is there.
    pub number: u32,
    pub name: String,
    /// The key that switches to it, in any window.
    pub key: Option<Hotkey>,
    /// Names and values out of the settings. Empty for the one in use.
    set: Vec<(String, String)>,
}

/// There is always at least one, and one of them is in use.
#[derive(Clone, Debug, PartialEq)]
pub struct Profiles {
    pub all: Vec<Profile>,
    pub now: u32,
}

/// Without what can't be seen or is too long.
pub fn fitting(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    name.trim().chars().take(LONGEST_NAME).collect::<String>().trim_end().into()
}

impl Profiles {
    pub fn load(kept: &Kept) -> Profiles {
        let one = |d: &Value| -> Option<Profile> {
            let (number, name) = (u32::try_from(d["number"].as_u64()?).ok()?, fitting(d["name"].as_str()?));
            let set = d["set"].as_object().map(|set| PLAN.iter().filter_map(|name| Some((name.to_string(), set.get(*name)?.as_str()?.to_string()))).collect());
            (number > 0 && number < u32::MAX && !name.is_empty()).then(|| Profile { number, name, key: d["key"].as_str().and_then(Hotkey::read), set: set.unwrap_or_default() })
        };
        let read: Value = serde_json::from_str(kept.get("profiles")).unwrap_or_default();
        let mut all: Vec<Profile> = vec![];
        for new in read.as_array().into_iter().flatten().filter_map(one) {
            if all.len() < MOST && all.iter().all(|old| old.number != new.number) {
                all.push(new);
            }
        }
        if all.is_empty() {
            all.push(Self::usual());
        }
        // each key does one thing
        let mut taken = vec![Hotkey::load(kept.get("hotkey"))];
        for one in &mut all {
            one.key = one.key.take().filter(|key| taken.iter().all(|other| !other.same(key)));
            taken.extend(one.key.clone());
        }
        let now = kept.number("profile", 0);
        let now = all.iter().find(|one| i64::from(one.number) == now).unwrap_or(&all[0]).number;
        Profiles { all, now }
    }

    /// The one that is there before the user has made any.
    fn usual() -> Profile {
        Profile { number: 1, name: tr!("Standard").into(), key: None, set: vec![] }
    }

    /// Whether the user has made some, or given the first one a name or a key.
    pub fn are_used(&self) -> bool {
        self.all.len() > 1 || self.all[0] != Self::usual()
    }

    pub fn save(&self, kept: &mut Kept) {
        if !self.are_used() {
            kept.forget("profiles");
            kept.forget("profile");
            return;
        }
        let one = |p: &Profile| {
            let set: Map<String, Value> = p.set.iter().map(|(name, value)| (name.clone(), value.as_str().into())).collect();
            json!({"number": p.number, "name": p.name, "key": p.key.as_ref().map(Hotkey::dump), "set": set})
        };
        kept.set("profiles", self.all.iter().map(one).collect::<Value>());
        kept.set("profile", self.now);
    }

    pub fn get(&self, number: u32) -> Option<&Profile> {
        self.all.iter().find(|one| one.number == number)
    }

    pub fn get_mut(&mut self, number: u32) -> Option<&mut Profile> {
        self.all.iter_mut().find(|one| one.number == number)
    }

    /// The one in use.
    pub fn current(&self) -> &Profile {
        self.get(self.now).unwrap_or(&self.all[0])
    }

    /// The one with this name, however it is written.
    pub fn find(&self, name: &str) -> Option<u32> {
        let same = |one: &&Profile| one.name.to_lowercase() == name.trim().to_lowercase();
        self.all.iter().find(|one| one.name == name).or_else(|| self.all.iter().find(same)).map(|one| one.number)
    }

    /// A name that none of them has yet.
    pub fn free_name(&self) -> String {
        (2..).map(|n| tr!("Profile {n}", n = n)).find(|name| self.find(name).is_none()).unwrap_or_default()
    }

    /// Puts the settings of this one in the place of those of now, which are kept in the list. No: there is no such profile, or it is in use already.
    pub fn switch(&mut self, to: u32, kept: &mut Kept) -> bool {
        if to == self.now || self.get(to).is_none() {
            return false;
        }
        let set = PLAN.iter().filter(|name| !kept.get(name).is_empty()).map(|name| (name.to_string(), kept.get(name).to_string())).collect();
        let now = self.now;
        if let Some(old) = self.get_mut(now) {
            old.set = set;
        }
        self.now = to;
        let new = self.get_mut(to).map(|one| std::mem::take(&mut one.set)).unwrap_or_default();
        for name in PLAN {
            match new.iter().find(|one| one.0 == name) {
                Some((_, value)) => kept.set(name, value),
                None => kept.forget(name),
            }
        }
        true
    }

    /// Another one with the same settings, which is in use from now on.
    pub fn add(&mut self, name: String, kept: &mut Kept) {
        if self.all.len() >= MOST {
            return;
        }
        let number = self.all.iter().map(|one| one.number).max().unwrap_or(0) + 1;
        let set = PLAN.iter().filter(|name| !kept.get(name).is_empty()).map(|name| (name.to_string(), kept.get(name).to_string())).collect();
        self.all.push(Profile { number, name, key: None, set });
        self.switch(number, kept);
    }

    /// If it is in use, the one before it takes its place. The last one stays.
    pub fn remove(&mut self, number: u32, kept: &mut Kept) {
        let Some(place) = self.all.iter().position(|one| one.number == number).filter(|_| self.all.len() > 1) else { return };
        if number == self.now {
            let next = self.all[if place > 0 { place - 1 } else { 1 }].number;
            self.switch(next, kept);
        }
        self.all.remove(place);
    }

    /// What the other profiles press: the name of the first one that presses this key.
    pub fn presses(&self, code: u16, taken: &[u16]) -> Option<&str> {
        let presses = |one: &&Profile| {
            let kept = Kept::of(&one.set);
            super::slots::Slots::load(&kept, taken).outputs().iter().any(|press| press.code == code)
        };
        self.all.iter().filter(|one| one.number != self.now).find(presses).map(|one| one.name.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_profile_keeps_its_own_settings() {
        let mut kept = Kept::of(&[]);
        kept.set("milliseconds", 50);
        kept.set("hotkey", Hotkey::default().dump());
        let mut all = Profiles::load(&kept);
        assert_eq!((all.all.len(), all.current().name.as_str()), (1, "Standard"));
        all.save(&mut kept);
        assert!(kept.get("profiles").is_empty(), "nobody has asked for profiles yet");
        all.add("Mining".into(), &mut kept);
        assert_eq!((kept.get("milliseconds"), all.now), ("50", 2), "it begins as a copy");
        kept.set("milliseconds", 7);
        kept.set("held", 1);
        assert!(all.switch(1, &mut kept) && !all.switch(1, &mut kept) && !all.switch(9, &mut kept));
        assert_eq!((kept.get("milliseconds"), kept.get("held"), Hotkey::load(kept.get("hotkey"))), ("50", "", Hotkey::default()));
        all.get_mut(2).unwrap().key = Some(Hotkey { code: 65, key: "F7".into(), ..Hotkey::default() });
        all.save(&mut kept);
        let mut again = Profiles::load(&kept);
        assert_eq!(again, all);
        assert_eq!((again.find("mining "), again.find("other")), (Some(2), None));
        again.switch(2, &mut kept);
        assert_eq!((kept.get("milliseconds"), kept.get("held")), ("7", "1"));
        again.remove(2, &mut kept);
        assert_eq!((again.now, again.all.len(), kept.get("milliseconds")), (1, 1, "50"));
        again.remove(1, &mut kept);
        assert_eq!(again.all.len(), 1);
    }

    #[test]
    fn a_key_does_only_one_thing() {
        let key = |code: u16| Some(Hotkey { code, key: format!("Key {code}"), ..Hotkey::default() });
        let one = |number: u32, code: u16| Profile { number, name: format!("Number {number}"), key: key(code), set: vec![] };
        let mut kept = Kept::of(&[("hotkey".into(), key(30).unwrap().dump())]);
        Profiles { all: vec![one(1, 30), one(2, 31), one(3, 31), one(4, 32)], now: 1 }.save(&mut kept);
        assert_eq!(Profiles::load(&kept).all.into_iter().map(|one| one.key).collect::<Vec<_>>(), [None, key(31), None, key(32)]);
    }

    #[test]
    fn names_are_free_and_fit() {
        let mut kept = Kept::of(&[]);
        let mut all = Profiles::load(&kept);
        assert_eq!(all.free_name(), "Profile 2");
        for _ in 0..30 {
            let name = all.free_name();
            all.add(name, &mut kept);
        }
        assert_eq!((all.all.len(), all.current().name.as_str()), (MOST, "Profile 20"));
        assert_eq!(fitting("  a\nb\u{7} "), "ab");
        assert_eq!(fitting(&"é".repeat(99)).chars().count(), LONGEST_NAME);
    }

    #[test]
    fn nonsense_in_the_settings_does_no_harm() {
        let same = r#"{"number": 3, "name": "A", "set": {"hours": "2", "hotkey": "x"}}"#;
        for (text, count) in [("x".into(), 1), ("[1, {}]".into(), 1), (r#"[{"number": 0, "name": "A"}, {"number": 2, "name": " "}]"#.into(), 1), (format!("[{same}, {same}]"), 1)] {
            let mut kept = Kept::of(&[]);
            kept.set("profiles", text);
            kept.set("profile", 77);
            let all = Profiles::load(&kept);
            assert_eq!((all.all.len(), all.now), (count, all.all[0].number));
            assert!(all.all[0].set.iter().all(|(name, _)| name == "hours"));
        }
    }

    #[test]
    fn a_key_that_another_profile_presses_is_found() {
        let mut kept = Kept::of(&[]);
        let mut all = Profiles::load(&kept);
        kept.set("button", 0);
        kept.set("press", r#"{"code": 18, "name": "E"}"#);
        all.add("Other".into(), &mut kept);
        kept.forget("press");
        assert_eq!((all.presses(18, &[]), all.presses(19, &[])), (Some("Standard"), None));
    }
}
