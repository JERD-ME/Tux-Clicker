//! The whole app on a real X server: do the clicks arrive, and does everything stop them that should?

use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

use rustix::process::Signal;
use serde_json::json;

use crate::Res;
use crate::screen::{Arrived, Screen, key, pause};
use crate::settings_test::{Picture, differ};
use crate::stage::{Stage, TITLE, count, late, speed, times};

const LEFT: u32 = 1; // as X11 counts
const MIDDLE: u32 = 2;
const RIGHT: u32 = 3;
const BACK: u32 = 8;
const E: u32 = key(18);
const F: u32 = key(33);
const W: u32 = key(17);
const SHIFT: u32 = key(42);

pub fn work(file: &Path, wanted: &[&str]) -> Res<()> {
    let parts: [(&str, fn(&mut Stage) -> Res<()>); 15] = [
        ("hotkey", hotkey),
        ("speed", speeds),
        ("kinds", kinds),
        ("keys", keys),
        ("hotkeys", hotkeys),
        ("turns", turns),
        ("sequence", sequence),
        ("hold", while_held),
        ("down", held_down),
        ("bursts", bursts),
        ("profiles", all_profiles),
        ("penguin", penguin),
        ("twice", twice),
        ("looks", looks),
        ("words", words),
    ];
    Stage::new(file)?.play(&parts, wanted)
}

/// A value of the settings that is a text of its own.
fn text(value: serde_json::Value) -> String {
    json!(value.to_string()).to_string()
}

fn press(code: u32, name: &str) -> String {
    text(json!({"code": code, "name": name}))
}

fn hotkey(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.start(&[("milliseconds", "100")])?;
    let t = Instant::now();
    let (got, _) = s.run_for(2.0)?;
    let both = count(&got, LEFT);
    s.expect("the hotkey starts and stops, about 10 clicks a second", (18..=22).contains(&both.0) && both.0 == both.1, both);
    let gaps: Vec<f64> = times(&got).windows(2).map(|two| two[1] - two[0]).collect();
    s.expect("evenly", gaps.iter().all(|gap| (0.08..0.12).contains(gap)), &gaps);
    pause(0.5);
    let later = s.receiver.since(t);
    s.expect("nothing comes after the stop", later.iter().filter(|one| one.what == LEFT).count() == both.0 + both.1, later.len());
    s.screen.hold("F6", true)?;
    pause(0.8);
    s.screen.hold("F6", false)?;
    let more = count(&s.receiver.since(t), LEFT);
    s.expect("holding the hotkey counts once", more.0 > both.0 + 4, more);
    let done = s.tell("--stop");
    s.expect("--stop from another start of the app", done, "");
    let after = Instant::now();
    pause(0.4);
    let got = s.receiver.since(after);
    s.expect("and it is quiet", got.is_empty(), got.len());
    let done = s.tell("--stop") && s.receiver.since(after).is_empty();
    s.expect("--stop again changes nothing", done, "");
    let done = s.tell("--start");
    pause(0.5);
    let got = s.receiver.since(after);
    s.expect("--start", done && got.len() > 5, got.len());

    let (left, top, wide, high) = s.place()?;
    s.screen.point(left + 300, top + 8)?;
    pause(0.3);
    let t = Instant::now();
    pause(0.5);
    let got = s.receiver.since(t);
    s.expect("no clicks while the pointer is over the app", got.is_empty(), got.len());
    s.leave()?;
    pause(0.3);
    let got = s.receiver.since(t);
    s.expect("they go on when it leaves", got.len() > 2, got.len());
    let button = (left + wide - 60, top + high - 35);
    s.screen.point(button.0, button.1)?;
    pause(0.3);
    s.screen.click()?;
    pause(0.2);
    let t = Instant::now();
    s.leave()?;
    pause(0.5);
    let got = s.receiver.since(t);
    s.expect("Stop can be pressed by hand", got.is_empty(), got.len());
    s.screen.point(button.0, button.1)?;
    s.screen.click()?;
    s.leave()?;
    pause(1.5);
    let early = s.receiver.since(t).len();
    pause(2.5);
    let got = s.receiver.since(t).len();
    s.expect("Start waits, and then clicks", early == 0 && got > 5, (early, got));
    s.end();
    let both = count(&s.receiver.since(t), LEFT);
    s.expect("the end of the app leaves no button down", both.0 == both.1, both);
    Ok(())
}

fn speeds(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.start(&[("milliseconds", "5"), ("button", "273"), ("ends", "1"), ("count", "300")])?;
    let t = Instant::now();
    s.tell("--start");
    pause(2.2);
    let got = s.receiver.since(t);
    s.expect("300 right clicks, and then it stops by itself", count(&got, RIGHT) == (300, 300), count(&got, RIGHT));
    s.expect(format!("{:.0} a second arrive where 200 are asked for", speed(&got)), (180.0..210.0).contains(&speed(&got)), "");

    s.start(&[("milliseconds", "1"), ("ends", "1"), ("count", "2000")])?;
    let t = Instant::now();
    s.tell("--start");
    pause(3.5);
    let got = s.receiver.since(t);
    let n = count(&got, LEFT).0;
    s.expect(format!("1000 a second: {n} of 2000 arrive, {:.0} a second", speed(&got)), n >= 1900, n); // window managers that look at clicks swallow a few

    // times that are no whole number of milliseconds have to add up
    for (rate, least, most) in [("7", 28, 29), ("30", 118, 122), ("300", 1140, 1220), ("5000", 3400, 4060)] {
        s.start(&[("by-rate", "1"), ("rate", rate)])?;
        let (got, _) = s.run_for(4.0)?;
        let both = count(&got, LEFT);
        s.expect(format!("{rate} per second: {} clicks in 4 s", both.0), (least..=most).contains(&both.0) && both.0 == both.1, both);
    }

    s.start(&[("flat-out", "1")])?;
    let (got, stopped) = s.run_for(2.0)?;
    let both = count(&got, LEFT);
    s.expect(format!("as fast as possible: {} clicks arrive, {:.0} a second", both.0, speed(&got)), speed(&got) > 500.0 && both.0 == both.1, both);
    s.expect(format!("the hotkey still stops them: the last one comes {:.0} ms after it", late(&got, stopped)), late(&got, stopped) < 100.0, "");
    let (left, top, wide, high) = s.place()?;
    s.screen.point(left + 100, top + 205)?; // to the page Test pad
    s.screen.click()?;
    s.screen.point(left + wide / 2, top + high / 2)?;
    pause(0.5);
    s.screen.key("F6")?;
    pause(2.0);
    let t = Instant::now();
    s.screen.key("F6")?;
    let done = s.tell("--stop");
    s.expect("on its own test pad too", done && t.elapsed().as_secs_f64() < 0.6, t.elapsed());
    s.leave()?;

    s.start(&[("flat-out", "1")])?;
    let frozen = Screen::frozen(TITLE)?;
    for _ in 0..200 {
        // so that much is waiting for it
        s.screen.point(left + 300, top + 300)?;
        s.leave()?;
    }
    let (got, _) = s.run_for(3.0)?;
    let both = count(&got, LEFT);
    s.expect(format!("another program that is frozen holds them up for a moment only: {} arrive", both.0), both.0 > 500 && both.0 == both.1, both);
    drop(frozen);
    Ok(())
}

fn kinds(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.start(&[("milliseconds", "200"), ("double", "1"), ("ends", "1"), ("count", "4"), ("button", "274")])?;
    let t = Instant::now();
    s.tell("--start");
    pause(1.5);
    let both = count(&s.receiver.since(t), MIDDLE);
    s.expect("4 double clicks with the middle button", both == (8, 8), both);

    s.start(&[("milliseconds", "100"), ("place", "1"), ("X", "33"), ("Y", "44"), ("ends", "1"), ("count", "5")])?;
    s.screen.point(100, 100)?;
    let t = Instant::now();
    s.tell("--start");
    pause(1.0);
    let got = s.receiver.since(t);
    s.expect("a fixed spot", got.len() == 10 && got.iter().all(|one| one.at == (33, 44)), &got);

    s.start(&[("milliseconds", "10"), ("ends", "1"), ("count", "50"), ("button", "0"), ("press", &press(0x113, "Back button"))])?;
    s.leave()?;
    let t = Instant::now();
    s.tell("--start");
    pause(1.0);
    let both = count(&s.receiver.since(t), BACK);
    s.expect("a button on the side of the mouse", both == (50, 50), both);
    Ok(())
}

fn keys(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    let e = press(18, "E");
    s.start(&[("milliseconds", "10"), ("ends", "1"), ("count", "200"), ("button", "0"), ("press", &e)])?;
    s.screen.front("receiver")?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(2.6);
    let both = count(&s.receiver.since(t), E);
    s.expect("the E key 200 times, 100 a second", both == (200, 200), both);

    s.start(&[("milliseconds", "10"), ("ends", "1"), ("count", "5"), ("button", "0"), ("press", &e)])?;
    s.screen.front("receiver")?;
    let mut all = vec![];
    for _ in 0..30 {
        let t = Instant::now();
        s.screen.key("F6")?;
        pause(0.12);
        all.push(count(&s.receiver.since(t), E));
    }
    s.expect("5 times the E key after each of 30 hotkeys, the first one included", all.iter().all(|both| *both == (5, 5)), &all);

    s.start(&[("milliseconds", "4"), ("button", "0"), ("press", &e)])?;
    s.screen.front("receiver")?;
    let mut all = vec![];
    for n in 0..60 {
        let t = Instant::now();
        s.screen.key("F6")?;
        pause(0.08 + f64::from(n) * 0.0003);
        s.screen.key("F6")?;
        pause(0.05);
        let got: Vec<Arrived> = s.receiver.since(t).into_iter().filter(|one| one.what == E).collect();
        all.push((got.len(), got.last().is_some_and(|last| !last.down)));
    }
    s.expect("after 60 stops by the hotkey, no key stays down", all.iter().all(|(all, up)| *all > 10 && *up), &all);

    s.start(&[("flat-out", "1"), ("button", "0"), ("press", &e)])?;
    s.screen.front("receiver")?;
    let (got, stopped) = s.run_for(1.5)?;
    let got: Vec<Arrived> = got.into_iter().filter(|one| one.what == E).collect();
    let both = count(&got, E);
    s.expect(format!("a key as fast as possible: {:.0} a second", speed(&got)), both.0 > 700 && both.0 == both.1, both);
    s.expect(format!("the hotkey stops it: the last one comes {:.0} ms after it", late(&got, stopped)), late(&got, stopped) < 100.0, "");
    s.screen.front(TITLE)?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(0.6);
    s.tell("--stop");
    let both = count(&s.receiver.since(t), E);
    s.expect("no keys while the app itself is in front", both.0 == 0, both);
    Ok(())
}

fn hotkeys(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    for (code, name, pressed, mods) in [(30, "A", "a", &[][..]), (57, "Space", "space", &[]), (76, "Num 5", "Num 5", &[]), (1, "Esc", "Escape", &[]), (97, "Right Ctrl", "Right Ctrl", &[]), (119, "Pause", "Pause", &[]), (16, "Q", "ctrl+q", &["Ctrl"])] {
        s.start(&[("milliseconds", "20"), ("hotkey", &text(json!({"code": code, "key": name, "mods": mods, "sign": name})))])?;
        s.leave()?;
        let t = Instant::now();
        s.screen.key(pressed)?;
        pause(0.5);
        s.screen.key(pressed)?;
        let middle = Instant::now();
        pause(0.4);
        let got: Vec<Arrived> = s.receiver.since(t).into_iter().filter(|one| one.what == LEFT).collect();
        let n = count(&got, LEFT).0;
        s.expect(format!("{} as the hotkey", mods.iter().copied().chain([name]).collect::<Vec<_>>().join("+")), (16..35).contains(&n) && late(&got, middle) < 100.0, n);
    }

    // another one, which takes F6 first
    let own = s.home.join("other");
    std::fs::create_dir_all(&own)?;
    rustix::fs::chmod(&own, rustix::fs::Mode::from_raw_mode(0o700))?;
    let mut thief = s.command(&[]).envs(["HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"].map(|name| (name, &own))).spawn()?;
    pause(1.0);
    s.start(&[("milliseconds", "100"), ("button", "273")])?;
    let runs = s.running();
    s.expect("a hotkey that another program has doesn't end the app", runs, "");
    s.leave()?;
    let (got, _) = s.run_for(1.5)?;
    let both = count(&got, RIGHT);
    s.expect("and it is heard all the same", (13..18).contains(&both.0), both);
    thief.kill()?;
    thief.wait()?;

    let keeper = Screen::keeper()?;
    s.start(&[("milliseconds", "100")])?;
    s.leave()?;
    let (got, _) = s.run_for(1.5)?;
    let both = count(&got, LEFT);
    s.expect("the hotkey works while another window keeps the keyboard", (13..18).contains(&both.0), both);
    pause(5.5);
    let report = std::fs::read_to_string(s.home.join("config/tux-clicker/report.txt"))?;
    s.expect("the report says how it was heard", report.contains("hotkey F6: X11, X11 listening") && report.contains("Heard:     X11 listening 2"), &report);
    drop(keeper);
    Ok(())
}

/// How often each of two arrived, and whether they came in turn, each one let go before the next. That is for what came until this moment: the hotkey that
/// ends it keeps the keyboard for a moment, and a key that is pressed meanwhile doesn't get through.
fn in_turn(all: &[Arrived], first: u32, second: u32, end: Instant) -> ([usize; 2], bool) {
    let order = all.iter().filter(|one| one.when < end && (one.what == first || one.what == second)).map(|one| (one.what, one.down));
    let right = order.enumerate().all(|(n, one)| one == (if n / 2 % 2 == 0 { first } else { second }, n % 2 == 0));
    ([first, second].map(|what| count(all, what).0), right)
}

fn turns(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.start(&[("milliseconds", "5"), ("alternate", "1"), ("ends", "1"), ("count", "301")])?;
    s.leave()?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(2.0);
    let got = s.receiver.since(t);
    let both = in_turn(&got, LEFT, RIGHT, Instant::now());
    s.expect("left and right in turn, unless another one was chosen: 301 clicks, and then it stops", both == ([151, 150], true), both);
    s.expect(format!("{:.0} a second arrive where 200 are asked for", speed(&got)), (180.0..210.0).contains(&speed(&got)), "");

    s.start(&[("flat-out", "1"), ("alternate", "1"), ("button", "273"), ("second-button", "272")])?;
    let (got, stopped) = s.run_for(2.0)?;
    let got: Vec<Arrived> = got.into_iter().filter(|one| one.what < 1000).collect(); // the window also gets the end of the hotkey, when the app has let go of the keyboard
    let both = in_turn(&got, RIGHT, LEFT, stopped);
    s.expect(format!("right and left as fast as possible: {} arrive in turn, {:.0} a second", both.0[0] + both.0[1], speed(&got)), both.0[0] + both.0[1] > 1000 && both.1 && got.len().is_multiple_of(2), (both, got.len()));
    s.expect(format!("the hotkey still stops them: the last one comes {:.0} ms after it", late(&got, stopped)), late(&got, stopped) < 100.0, "");

    let (e, f) = (press(18, "E"), press(33, "F"));
    let letters = [("alternate", "1"), ("button", "0"), ("press", &e), ("second-button", "0"), ("second-press", &f)];
    s.start(&[&[("flat-out", "1")], &letters[..]].concat())?;
    s.screen.front("receiver")?;
    let (got, stopped) = s.run_for(1.5)?;
    let both = in_turn(&got, E, F, stopped);
    s.expect(format!("two keys as fast as possible: {:?} arrive in turn", both.0), both.0[0] + both.0[1] > 1000 && both.1, (both, &got[..6.min(got.len())]));

    for (speed, name) in [(("milliseconds", "2"), "every 2 ms"), (("flat-out", "1"), "as fast as possible")] {
        s.start(&[&letters[..], &[speed, ("button", "272")]].concat())?;
        s.screen.front("receiver")?;
        s.leave()?;
        let (got, stopped) = s.run_for(1.5)?;
        let both = in_turn(&got, LEFT, F, stopped);
        s.expect(format!("a button and a key in turn, {name}: {:?} arrive", both.0), both.0[0] + both.0[1] > 600 && both.1, (both, &got[..8.min(got.len())]));
    }
    s.screen.front(TITLE)?;
    s.leave()?;
    let t = Instant::now();
    s.tell("--start");
    pause(0.5);
    let got = s.receiver.since(t);
    s.expect("neither of them while the app itself is in front", got.is_empty(), got.len());
    s.tell("--stop");
    s.screen.front("receiver")?;
    let (left, top, ..) = s.place()?;
    s.screen.point(left + 300, top + 8)?;
    let t = Instant::now();
    s.tell("--start");
    pause(0.5);
    let got = s.receiver.since(t);
    s.expect("nor while the pointer is over the app", got.is_empty(), got.len());
    s.tell("--stop");
    s.leave()
}

/// The settings of a sequence: codes, names, and milliseconds until the next one.
fn steps(all: &[(u32, &str, u32)]) -> String {
    text(all.iter().map(|(code, name, wait)| json!({"code": code, "name": name, "wait": wait})).collect())
}

fn sequence(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    let all = steps(&[(18, "E", 0), (272, "Left button", 150), (33, "F", 50), (18, "E", 0)]);
    s.start(&[("milliseconds", "20"), ("alternate", "1"), ("sequence", &all), ("ends", "1"), ("count", "40")])?;
    s.screen.front("receiver")?;
    s.leave()?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(3.2);
    let got: Vec<Arrived> = s.receiver.since(t).into_iter().filter(|one| [E, F, LEFT].contains(&one.what)).collect();
    let order: Vec<(u32, bool)> = got.iter().map(|one| (one.what, one.down)).collect();
    let wanted: Vec<(u32, bool)> = (0..10).flat_map(|_| [E, LEFT, F, E]).flat_map(|what| [(what, true), (what, false)]).collect();
    s.expect("ten rounds of E, left, F, E, each let go before the next", order == wanted, &order);
    let when = times(&got);
    let gaps: Vec<f64> = when.windows(2).map(|two| two[1] - two[0]).collect();
    let right = gaps.iter().enumerate().all(|(n, gap)| (gap - [0.02, 0.15, 0.05, 0.02][n % 4]).abs() < 0.015);
    s.expect("each waits for its own time, or for that of all", right, &gaps);

    let all = steps(&[(18, "E", 0), (33, "F", 200)]);
    s.start(&[("flat-out", "1"), ("alternate", "1"), ("sequence", &all)])?;
    s.screen.front("receiver")?;
    let (got, stopped) = s.run_for(1.5)?;
    let both = in_turn(&got, E, F, stopped);
    s.expect("a time of its own holds up the fastest clicks too", (7..=9).contains(&both.0[0]) && both.1, both);
    Ok(())
}

fn while_held(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.forget_notes();
    s.start(&[("milliseconds", "50"), ("while-down", "1")])?;
    s.screen.front("receiver")?;
    s.leave()?;
    let hold = |s: &Stage, seconds: f64| -> Res<(Vec<Arrived>, Instant)> {
        let from = Instant::now();
        s.screen.hold("F6", true)?;
        pause(seconds);
        let end = Instant::now();
        s.screen.hold("F6", false)?;
        pause(0.4);
        Ok((s.receiver.since(from), end))
    };
    // longer than it takes until a held key repeats
    let (got, end) = hold(s, 1.5)?;
    let both = count(&got, LEFT);
    s.expect("clicks come while the hotkey is held", (28..=32).contains(&both.0) && both.0 == both.1, both);
    let clicks: Vec<Arrived> = got.into_iter().filter(|one| one.what == LEFT).collect();
    s.expect(format!("and end when it is let go: the last one comes {:.0} ms after it", late(&clicks, end)), late(&clicks, end) < 60.0, "");
    let mut all = vec![];
    for _ in 0..20 {
        let (got, end) = hold(s, 0.12)?;
        let both = count(&got, LEFT);
        all.push((both, late(&got.into_iter().filter(|one| one.what == LEFT).collect::<Vec<_>>(), end) < 60.0));
    }
    s.expect("the same twenty times, each for a moment", all.iter().all(|(both, soon)| (2..=4).contains(&both.0) && both.0 == both.1 && *soon), &all);
    pause(0.5);
    let tones = s.tones();
    s.expect("without a sound each time", tones.is_empty(), &tones);

    let other = |s: &Stage| -> Res<usize> {
        let t = Instant::now();
        s.screen.hold("F6", true)?;
        pause(0.3);
        s.screen.key("w")?;
        s.screen.hold("shift", true)?;
        pause(0.3);
        s.screen.hold("shift", false)?;
        pause(0.3);
        s.screen.hold("F6", false)?;
        pause(0.3);
        Ok(count(&s.receiver.since(t), LEFT).0)
    };
    let n = other(s)?;
    s.expect("other keys that are pressed meanwhile change nothing", (17..=20).contains(&n), n);

    // the hotkey keeps the keyboard for a moment each time that it repeats
    let e = press(18, "E");
    for (speed, most) in [(("milliseconds", "10"), 150), (("milliseconds", "2"), 750), (("flat-out", "1"), 1_000_000)] {
        s.start(&[speed, ("while-down", "1"), ("button", "0"), ("press", &e)])?;
        s.screen.front("receiver")?;
        let (got, end) = hold(s, 1.5)?;
        let keys: Vec<Arrived> = got.into_iter().filter(|one| one.what == E).collect();
        let both = count(&keys, E);
        let least = if most > 10_000 { 700 } else { most * 9 / 10 };
        s.expect(format!("a key while the hotkey is held, {} {}: {} arrive", speed.0, speed.1, both.0), (least..=most + 3).contains(&both.0) && both.0 == both.1, both);
        s.expect(format!("the last one comes {:.0} ms after it was let go", late(&keys, end)), late(&keys, end) < 80.0, "");
    }

    let own = text(json!({"code": 16, "key": "Q", "mods": ["Ctrl"], "sign": "Q"}));
    s.start(&[("milliseconds", "20"), ("while-down", "1"), ("hotkey", &own)])?;
    s.screen.front("receiver")?;
    for first in ["q", "ctrl"] {
        let t = Instant::now();
        s.screen.hold("ctrl", true)?;
        s.screen.hold("q", true)?;
        pause(0.5);
        let end = Instant::now();
        s.screen.hold(first, false)?;
        pause(0.4);
        s.screen.hold(if first == "q" { "ctrl" } else { "q" }, false)?;
        pause(0.3);
        let got: Vec<Arrived> = s.receiver.since(t).into_iter().filter(|one| one.what == LEFT).collect();
        let n = count(&got, LEFT).0;
        s.expect(format!("Ctrl+Q ends when {first} is let go first: {n} clicks"), (20..=28).contains(&n) && (first == "ctrl" || late(&got, end) < 60.0) || first == "ctrl" && (20..=48).contains(&n), (n, late(&got, end)));
    }
    Ok(())
}

fn held_down(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.start(&[("held", "1")])?;
    s.screen.front("receiver")?;
    s.leave()?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(0.8);
    let first = count(&s.receiver.since(t), LEFT);
    s.screen.key("F6")?;
    pause(0.3);
    let both = count(&s.receiver.since(t), LEFT);
    s.expect("the left button goes down once, stays there, and is let go at the end", (first, both) == ((1, 0), (1, 1)), (first, both));

    let t = Instant::now();
    s.tell("--start");
    pause(0.4);
    let down = count(&s.receiver.since(t), LEFT);
    s.end();
    pause(0.2);
    let both = count(&s.receiver.since(t), LEFT);
    s.expect("also when the app ends", (down, both) == ((1, 0), (1, 1)), (down, both));

    let w = press(17, "W");
    s.start(&[("held", "1"), ("button", "0"), ("press", &w), ("ends", "2"), ("end-hours", "0"), ("end-minutes", "0"), ("end-seconds", "2")])?;
    s.screen.front("receiver")?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(1.2);
    let some = count(&s.receiver.since(t), W);
    pause(1.5);
    let got: Vec<Arrived> = s.receiver.since(t).into_iter().filter(|one| one.what == W).collect();
    let end = got.last().map(|last| (last.down, last.when.duration_since(t).as_secs_f64()));
    s.expect("a key is held for 2 seconds, and repeats as if a hand held it", some.0 > 3 && end.is_some_and(|(down, at)| !down && (1.9..2.2).contains(&at)), (some, end));

    let all = steps(&[(42, "Left Shift", 0), (17, "W", 0), (272, "Left button", 0)]);
    s.start(&[("held", "1"), ("alternate", "1"), ("sequence", &all)])?;
    s.screen.front("receiver")?;
    s.leave()?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(0.4);
    let got = s.receiver.since(t);
    let down = [SHIFT, W, LEFT].map(|what| got.iter().any(|one| one.what == what && one.down));
    let stopped = Instant::now();
    s.screen.key("F6")?;
    pause(0.4);
    let got = s.receiver.since(t);
    let up = [SHIFT, W, LEFT].map(|what| got.iter().rfind(|one| one.what == what).is_some_and(|last| !last.down && last.when > stopped));
    s.expect("Shift, W and the left button at once, and F6 is heard all the same", down == [true; 3] && up == [true; 3], (down, up));

    s.screen.key("F6")?;
    pause(0.3);
    let mut down = vec![];
    for window in ["receiver", TITLE, "receiver"] {
        s.screen.front(window)?;
        pause(0.2);
        down.push((s.screen.is_down(42)?, s.screen.is_down(17)?));
    }
    s.expect("they are let go while the app is in front, and held again after that", down == [(true, true), (false, false), (true, true)], &down);
    s.tell("--stop");
    pause(0.2);
    let down = (s.screen.is_down(42)?, s.screen.is_down(17)?);
    s.expect("nothing stays down", down == (false, false), down);
    Ok(())
}

fn bursts(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    let rests = [("rests", "1"), ("rest-after", "10"), ("rest-seconds", "0"), ("rest-milliseconds", "400")];
    for speed in [("milliseconds", "20"), ("flat-out", "1")] {
        s.start(&[&rests[..], &[speed, ("ends", "1"), ("count", "35")]].concat())?;
        s.leave()?;
        let t = Instant::now();
        s.screen.key("F6")?;
        pause(3.0);
        let got = s.receiver.since(t);
        let both = count(&got, LEFT);
        let gaps: Vec<f64> = times(&got.into_iter().filter(|one| one.what == LEFT).collect::<Vec<_>>()).windows(2).map(|two| two[1] - two[0]).collect();
        let long: Vec<usize> = gaps.iter().enumerate().filter(|(_, gap)| **gap > 0.3).map(|(n, _)| n).collect();
        s.expect(format!("35 clicks with a pause after every 10, {} {}", speed.0, speed.1), both == (35, 35) && long == [9, 19, 29] && gaps.iter().all(|gap| *gap < 0.5), (both, &gaps));
    }
    s.start(&[("milliseconds", "20"), ("ends", "2"), ("end-hours", "0"), ("end-minutes", "0"), ("end-seconds", "1")])?;
    s.leave()?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(2.0);
    let both = count(&s.receiver.since(t), LEFT);
    s.expect("clicks for one second, and then they stop by themselves", (48..=52).contains(&both.0) && both.0 == both.1, both);
    let more = Instant::now();
    s.screen.key("F6")?;
    pause(0.5);
    let n = count(&s.receiver.since(more), LEFT).0;
    s.expect("the hotkey starts them again", n > 20, n);
    Ok(())
}

fn all_profiles(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    let key = |code: u32, name: &str| json!({"code": code, "key": name, "mods": [], "sign": name}).to_string();
    let all = text(json!([
        {"number": 1, "name": "Standard", "key": null, "set": {}},
        {"number": 2, "name": "Mining", "key": key(65, "F7"), "set": {"held": "1", "button": "273"}},
        {"number": 3, "name": "Farm", "key": key(66, "F8"), "set": {"milliseconds": "25", "button": "274"}},
    ]));
    s.start(&[("milliseconds", "50"), ("profiles", &all), ("profile", "1")])?;
    s.screen.front("receiver")?;
    s.leave()?;
    let both = |s: &Stage| -> Res<[(usize, usize); 3]> {
        let (got, _) = s.run_for(0.6)?;
        Ok([LEFT, MIDDLE, RIGHT].map(|what| count(&got, what)))
    };
    let first = both(s)?;
    s.screen.key("F8")?;
    pause(0.3);
    let farm = both(s)?;
    s.screen.key("F7")?;
    pause(0.3);
    let mining = both(s)?;
    s.expect("the key of a profile switches to it, while another window is in front", (11..=14).contains(&first[0].0) && (22..=27).contains(&farm[1].0) && mining == [(0, 0), (0, 0), (1, 1)], (first, farm, mining));

    let t = Instant::now();
    s.screen.key("F6")?;
    pause(0.4);
    s.screen.key("F8")?;
    pause(0.3);
    let got = s.receiver.since(t);
    let quiet = Instant::now();
    pause(0.4);
    let more = s.receiver.since(quiet).len();
    s.expect("it ends what is going on, and lets go", count(&got, RIGHT) == (1, 1) && count(&got, MIDDLE).0 == 0 && more == 0, (&got, more));

    let ok = s.command(&["--profile", "standard"]).status()?.success();
    pause(0.3);
    let named = both(s)?;
    s.expect("--profile does it by name", ok && (11..=14).contains(&named[0].0), named);
    let bad = s.command(&["--profile", "Nobody"]).stderr(Stdio::null()).status()?.success();
    s.expect("and says no to a name that isn't there", !bad, bad);

    let changed = both(s)?;
    s.end();
    let kept = s.kept();
    s.expect("the app remembers which one was in use", kept.get("profile").is_some_and(|one| one == "1") && kept.get("profiles").is_some_and(|all| all.contains("Mining") && all.contains("Farm")) && changed[0].0 > 5, &kept);

    // a new one, made by hand: its button is the first on the page
    s.start(&[("milliseconds", "50")])?;
    s.keys(["Tab", "Tab", "Tab", "space"])?; // over the menu and Start to the page
    for key in ["shift+a", "m"] {
        s.screen.key(key)?;
        pause(0.1);
    }
    s.keys(["Return"])?;
    s.end();
    let kept = s.kept();
    s.expect("a new one can be made with the keyboard", kept.get("profile").is_some_and(|one| one == "2") && kept.get("profiles").is_some_and(|all| all.contains("Am")), &kept);
    Ok(())
}

/// The picture of Tux next to the name.
fn tux(s: &Stage) -> Res<Picture> {
    let (left, top, ..) = s.place()?;
    s.screen.picture((left + 12, top + 12, 130, 100))
}

fn penguin(s: &mut Stage) -> Res<()> {
    type Way = fn(&Stage) -> Res<()>;
    let hotkey: Way = |s| s.screen.key("F6");
    let nothing: Way = |_| Ok(());
    let go: Way = |s| {
        let (left, top, wide, high) = s.place()?;
        s.screen.point(left + wide - 60, top + high - 35)?;
        pause(0.3); // over the window the clicks pause
        s.screen.click()?;
        s.leave()
    };
    let profiles = text(json!([{"number": 1, "name": "One"}, {"number": 2, "name": "Two", "set": {"milliseconds": "70"}}]));
    let ways: [(&str, &[(&str, &str)], Way, Way); 8] = [
        ("the hotkey", &[], hotkey, hotkey),
        ("a command", &[], |s| s.tell("--start").then_some(()).ok_or("--start fails".into()), |s| s.tell("--stop").then_some(()).ok_or("--stop fails".into())),
        ("the button", &[], go, go),
        ("a key that is held", &[("while-down", "1")], |s| s.screen.hold("F6", true), |s| s.screen.hold("F6", false)),
        ("holding down", &[("held", "1")], hotkey, hotkey),
        ("a number of clicks", &[("ends", "1"), ("count", "12")], hotkey, nothing),
        ("a time", &[("ends", "2"), ("end-seconds", "1"), ("end-minutes", "0")], hotkey, nothing),
        ("another profile", &[("profile", "1"), ("profiles", &profiles)], hotkey, |s| s.command(&["--profile", "Two"]).status()?.success().then_some(()).ok_or("--profile fails".into())),
    ];
    s.look(&[])?;
    for (name, settings, start, stop) in ways {
        s.start(settings)?;
        s.leave()?;
        let calm = tux(s)?;
        start(s)?;
        let mut angry = vec![];
        pause(0.2);
        for _ in 0..10 {
            pause(0.03); // he needs four times as long for once up and down
            angry.push(tux(s)?);
        }
        stop(s)?;
        pause(1.0);
        let after = tux(s)?;
        let parts: Vec<f64> = angry.iter().map(|one| differ(&calm, one)).collect();
        s.expect(format!("Tux is angry while it clicks, and calm before and after: {name}"), parts.iter().all(|part| *part > 0.05) && calm == after, (&parts, differ(&calm, &after)));
        let moves = angry.iter().any(|one| differ(&angry[0], one) > 0.02);
        s.expect("he hammers on his mouse, but not before the first click, nor while something is held down", moves != ["the button", "holding down"].contains(&name), moves);
    }
    Ok(())
}

fn looks(s: &mut Stage) -> Res<()> {
    const SETTINGS: [&str; 3] = ["ctrl+Tab"; 3]; // from the page Clicker, where Start has the focus
    let is = |s: &Stage, name: &str, value: &str| s.looks().get(name).is_some_and(|there| there == value);
    let bright = |s: &Stage| -> Res<u32> {
        let (left, top, wide, _) = s.place()?;
        Ok(s.screen.picture((left + wide - 30, top + 30, 1, 1))?[0].into_iter().map(u32::from).sum::<u32>() / 3)
    };
    s.look(&[("text-size", "28"), ("sounds", "no")])?;
    s.forget_notes();
    s.start(&[])?;
    let (light, large) = (bright(s)?, s.place()?);
    s.expect("light, where the desktop says nothing", light > 200, light);
    s.run_for(0.5)?;
    pause(0.4);
    let tones = s.tones();
    s.expect("no sounds once they are turned off", tones.is_empty(), &tones);
    s.keys(SETTINGS.into_iter().chain(["shift+Tab"; 9]).chain(["space"]))?; // back from Start to the box of the sounds
    s.end();
    let kept = s.looks();
    s.expect("they can be turned on", is(s, "sounds", "yes") && is(s, "text-size", "28"), &kept);
    s.forget_notes();

    let colors = s.home.join("config/kdeglobals");
    std::fs::write(&colors, "[Colors:Window]\nBackgroundNormal=32,35,38\nForegroundNormal=252,252,252\n[Colors:View]\nBackgroundNormal=20,22,24\nForegroundNormal=252,252,252\n")?;
    s.env.insert("XDG_CURRENT_DESKTOP", Some("KDE".into()));
    s.look(&[("retro-look", "no"), ("text-size", "32"), ("text-size-plain", "16"), ("terminal-sounds", "yes")])?; // names that other versions have
    s.start(&[("milliseconds", "50")])?;
    let (dark, small) = (bright(s)?, s.place()?);
    s.env.remove("XDG_CURRENT_DESKTOP");
    std::fs::remove_file(&colors)?;
    s.expect("dark on a dark desktop", dark < 50, dark);
    s.expect("the size of the text and of the window are the chosen ones", small.2 < large.2, (small, large));
    s.leave()?;
    let (got, _) = s.run_for(0.5)?;
    let both = count(&got, LEFT);
    s.expect("the hotkey works there too", (8..13).contains(&both.0), both);
    pause(0.4);
    let tones = s.tones();
    s.expect("sounds when the clicks begin and end", tones == ["on", "off"], &tones);
    s.keys(SETTINGS.into_iter().chain(["shift+Tab"; 9]).chain(["space"]))?;
    s.end();
    s.forget_notes();
    s.start(&[])?;
    s.run_for(0.5)?;
    pause(0.4);
    let (tones, kept) = (s.tones(), s.looks());
    let names: Vec<&str> = kept.keys().map(String::as_str).collect();
    s.expect("turned off by hand, they stay off after a new start", is(s, "sounds", "no") && tones.is_empty(), &tones);
    s.expect("only what this version has is kept", !names.iter().any(|name| ["retro-look", "text-size-plain", "terminal-sounds"].contains(name)) && is(s, "text-size", "16"), &kept);
    Ok(())
}

fn twice(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.start(&[])?;
    let end = s.command(&[]).stdout(Stdio::null()).status()?;
    let open = s.running();
    s.expect("a second start leaves it to the open window", end.success() && open, end);
    s.signal(Signal::STOP)?;
    let mut second = s.command(&[]).stdout(Stdio::null()).spawn()?;
    pause(4.0);
    s.signal(Signal::CONT)?;
    pause(4.0);
    let (end, open) = (second.try_wait()?, s.running());
    s.expect("also to one that needs seconds to answer", end.is_some_and(|end| end.success()) && open, end);
    if end.is_none() {
        second.kill()?;
        second.wait()?;
    }
    Ok(())
}

fn words(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.forget_notes();
    s.start(&[("milliseconds", "0")])?;
    s.leave()?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(0.6);
    let why = "The time between two clicks is 0";
    let (got, tones, log) = (s.receiver.since(t), s.tones(), s.log());
    let clicks = count(&got, LEFT).0;
    s.expect("with no time between two clicks, the hotkey says why nothing starts", clicks == 0 && tones == ["fail"] && log.contains(why), (&tones, &log));
    s.tell("--toggle");
    s.tell("--toggle");
    s.keys(["Escape"])?;
    pause(0.4);
    let (tones, log) = (s.tones(), s.log());
    s.expect("once, however often it is pressed", log.matches(why).count() == 1 && tones == ["fail"], (&tones, &log));
    s.keys(["ctrl+Tab", "ctrl+Tab", "shift+Tab", "space"])?; // to the last button of the page System
    let copied = s.screen.copied()?;
    s.expect("the command for a key of the desktop can be copied", copied == format!("\"{}\" --toggle", s.file.display()), &copied);
    s.end();

    let (_, version) = crate::version()?;
    let told = ["--version", "--help", "--check"].map(|wish| s.said(wish));
    s.expect("the app says its version", told[0].trim() == format!("Tux Clicker {version}") && told[1].contains("Tux Clicker") && told[2].contains("Clicks:"), &told);
    Ok(())
}
