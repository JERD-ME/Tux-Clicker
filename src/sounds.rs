//! Short, soft notes that say when the clicks begin and end, for whoever looks at another window. All of them are computed here, no recording is used.
//! On until the user turns them off.

use std::f64::consts::TAU;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use crate::base::hold;
use crate::desk::run;
use crate::instance;

const RATE: u32 = 44100;
const LOUD: f64 = 0.16; // of full scale: quieter than speech
const RISE: f64 = 0.006; // seconds until a note is at its loudest. Without it, it would begin with a crack
const PLAYERS: [&str; 3] = ["paplay", "pw-play", "aplay"]; // from the sound server that is there, else straight to the sound card

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    /// The clicks begin.
    On,
    /// They are over.
    Off,
    /// The hotkey of a profile switched to it.
    Switch,
    Fail,
}

impl Sound {
    /// Two notes, one after the other: the pitch in Hz, and when each begins, in seconds. Then how long the last one lasts.
    fn notes(self) -> ([(f64, f64); 2], f64) {
        match self {
            Sound::On => ([(587.3, 0.0), (880.0, 0.09)], 0.26),
            Sound::Off => ([(880.0, 0.0), (587.3, 0.09)], 0.26),
            Sound::Switch => ([(784.0, 0.0), (784.0, 0.1)], 0.16),
            Sound::Fail => ([(329.6, 0.0), (246.9, 0.15)], 0.36),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Sound::On => "on",
            Sound::Off => "off",
            Sound::Switch => "switch",
            Sound::Fail => "fail",
        }
    }
}

/// A note as of a bell bar, this long after it was struck. It has died away after so many seconds.
fn note(pitch: f64, after: f64, long: f64) -> f64 {
    if !(0.0..long).contains(&after) {
        return 0.0;
    }
    let turn = TAU * pitch * after;
    let shape = (after / RISE).min(1.0) * (-4.0 * after / long).exp() * (1.0 - after / long);
    shape * (turn.sin() + 0.25 * (2.0 * turn).sin() * (-8.0 * after / long).exp())
}

fn samples(sound: Sound) -> Vec<i16> {
    let (notes, long) = sound.notes();
    let end = notes[1].1 + long;
    (0..(RATE as f64 * end) as usize)
        .map(|n| {
            let time = n as f64 / RATE as f64;
            let all: f64 = notes.iter().map(|(pitch, start)| note(*pitch, time - start, long)).sum();
            (32767.0 * LOUD * all) as i16
        })
        .collect()
}

/// A WAV file: one channel, 16 bits.
fn wave(samples: &[i16]) -> Vec<u8> {
    let long = samples.len() as u32 * 2;
    let mut out = vec![];
    out.extend(b"RIFF");
    out.extend((36 + long).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(long.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

/// The players take files. It stays in the folder that the system empties when the user logs out.
fn file(sound: Sound) -> std::io::Result<PathBuf> {
    let path = instance::folder()?.join(format!("tux-clicker-{}.wav", sound.name()));
    let wave = wave(&samples(sound));
    if std::fs::read(&path).ok().as_ref() != Some(&wave) {
        let part = path.with_extension("part");
        std::fs::write(&part, wave)?;
        std::fs::rename(&part, &path)?;
    }
    Ok(path)
}

fn players() -> impl Iterator<Item = &'static str> {
    let places: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    PLAYERS.into_iter().filter(move |name| places.iter().any(|place| place.join(name).is_file()))
}

/// Whether this system has a program that plays sounds.
pub fn possible() -> bool {
    players().next().is_some()
}

fn play_file(path: &Path) -> bool {
    players().any(|player| {
        let mut command = Command::new(player);
        if player == "aplay" {
            command.arg("-q");
        }
        command.arg(path).stderr(Stdio::null());
        run(command, Duration::from_secs(10)).is_some()
    })
}

/// Whose turn it is. Two sounds at once would be a muddle, so one waits for the other.
struct Turn {
    busy: bool,
    /// Only the newest one waits: what the others had to say is over by then.
    next: Option<Sound>,
}

impl Turn {
    /// Says whether somebody has to begin to play.
    fn add(&mut self, sound: Sound) -> bool {
        self.next = Some(sound);
        !std::mem::replace(&mut self.busy, true)
    }

    fn take(&mut self) -> Option<Sound> {
        self.busy = self.next.is_some();
        self.next.take()
    }
}

static TURN: Mutex<Turn> = Mutex::new(Turn { busy: false, next: None });

/// Returns at once. A PC without sound stays silent.
pub fn play(sound: Sound) {
    if !hold(&TURN).add(sound) {
        return;
    }
    let work = || {
        loop {
            let next = hold(&TURN).take(); // on a line of its own, or it would be held while the sound plays
            let Some(sound) = next else { return };
            if let Ok(path) = file(sound) {
                play_file(&path);
            }
        }
    };
    if std::thread::Builder::new().name("sound".into()).spawn(work).is_err() {
        hold(&TURN).busy = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sounds_are_short_and_quiet_and_wait_for_each_other() {
        for sound in [Sound::On, Sound::Off, Sound::Switch, Sound::Fail] {
            let all = samples(sound);
            assert!((0.1..0.6).contains(&(all.len() as f64 / RATE as f64)), "{sound:?}");
            let loudest = all.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!((2000..8000).contains(&loudest), "{sound:?} {loudest}");
            assert!(all[0].abs() < 100 && all[all.len() - 1].abs() < 100, "it would crack");
        }
        let mut turn = Turn { busy: false, next: None };
        assert!(turn.add(Sound::Switch) && !turn.add(Sound::On) && turn.take() == Some(Sound::On));
        assert!(!turn.add(Sound::On) && !turn.add(Sound::Off) && turn.take() == Some(Sound::Off));
        assert!(turn.take().is_none() && turn.add(Sound::Fail));

        let file = wave(&[1, -2]);
        assert_eq!((file.len(), &file[36..40], &file[44..]), (48, b"data".as_slice(), [1, 0, 0xfe, 0xff].as_slice()));
    }
}
