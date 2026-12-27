//! Short sounds like those of an old terminal, as in Tux Crew. All of them are computed here, no recording is used. On until the user turns them off.

use std::f64::consts::TAU;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use crate::base::hold;
use crate::desk::run;
use crate::instance;

const RATE: u32 = 22050;
const LOUD: f64 = 0.12; // of full scale: quieter than speech
const DEEP: f64 = 0.22; // the same for a deep sound, which the ear hears as quieter
const PLAYERS: [&str; 3] = ["paplay", "pw-play", "aplay"]; // from the sound server that is there, else straight to the sound card

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    /// The app starts.
    Start,
    /// The clicks begin.
    On,
    /// They are over.
    Off,
    Fail,
}

/// From this pitch to that one in Hz, seconds, and how much of a square wave is in it. 0 Hz: a pause.
type Tone = (f64, f64, f64, f64);

impl Sound {
    fn tones(self) -> &'static [Tone] {
        match self {
            Sound::Start => &[(58.0, 58.0, 0.10, 0.2), (196.0, 392.0, 0.16, 0.5), (0.0, 0.0, 0.05, 0.0), (784.0, 784.0, 0.07, 0.6), (0.0, 0.0, 0.03, 0.0), (1047.0, 1047.0, 0.12, 0.6)],
            Sound::On => &[(659.0, 659.0, 0.07, 0.6), (0.0, 0.0, 0.03, 0.0), (988.0, 988.0, 0.10, 0.6)],
            Sound::Off => &[(988.0, 988.0, 0.07, 0.6), (0.0, 0.0, 0.03, 0.0), (659.0, 659.0, 0.14, 0.6)],
            Sound::Fail => &[(220.0, 220.0, 0.14, 0.9), (0.0, 0.0, 0.05, 0.0), (165.0, 165.0, 0.24, 0.9)],
        }
    }

    fn loud(self) -> f64 {
        if self == Sound::Fail { DEEP } else { LOUD }
    }

    fn name(self) -> &'static str {
        match self {
            Sound::Start => "start",
            Sound::On => "on",
            Sound::Off => "off",
            Sound::Fail => "fail",
        }
    }
}

fn samples(sound: Sound) -> Vec<i16> {
    let (mut out, mut turn) = (vec![], 0.0);
    for &(low, high, seconds, hard) in sound.tones() {
        let n = (RATE as f64 * seconds) as usize;
        for i in 0..n {
            turn += (low + (high - low) * i as f64 / n as f64) / RATE as f64;
            let sine = (TAU * turn).sin();
            let edge = (i as f64 / 60.0).min((n - i) as f64 / 200.0).min(1.0); // without it every tone would begin and end with a crack
            out.push(if low > 0.0 { (32767.0 * sound.loud() * edge * (sine * (1.0 - hard) + (4.0 * sine).tanh() * hard)) as i16 } else { 0 });
        }
    }
    out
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
        for sound in [Sound::Start, Sound::On, Sound::Off, Sound::Fail] {
            let all = samples(sound);
            assert!((0.1..0.7).contains(&(all.len() as f64 / RATE as f64)), "{sound:?}");
            let loudest = all.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!((2000..8000).contains(&loudest), "{sound:?} {loudest}");
            assert!(all[0].abs() < 100 && all[all.len() - 1].abs() < 100, "it would crack");
        }
        let mut turn = Turn { busy: false, next: None };
        assert!(turn.add(Sound::Start) && !turn.add(Sound::On) && turn.take() == Some(Sound::On));
        assert!(!turn.add(Sound::On) && !turn.add(Sound::Off) && turn.take() == Some(Sound::Off));
        assert!(turn.take().is_none() && turn.add(Sound::Fail));

        let file = wave(&[1, -2]);
        assert_eq!((file.len(), &file[36..40], &file[44..]), (48, b"data".as_slice(), [1, 0, 0xfe, 0xff].as_slice()));
    }
}
