//! The whole app on a real X server: do the clicks arrive, and does everything stop them that should?

use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

use rustix::process::Signal;
use serde_json::json;

use crate::Res;
use crate::screen::{Arrived, Screen, key, pause};
use crate::stage::{Stage, TITLE, count, late, speed, times};

const LEFT: u32 = 1; // as X11 counts
const MIDDLE: u32 = 2;
const RIGHT: u32 = 3;
const BACK: u32 = 8;
const E: u32 = key(18);
const F: u32 = key(33);

pub fn work(file: &Path, wanted: &[&str]) -> Res<()> {
    let parts: [(&str, fn(&mut Stage) -> Res<()>); 10] = [
        ("hotkey", hotkey),
        ("speed", speeds),
        ("kinds", kinds),
        ("keys", keys),
        ("hotkeys", hotkeys),
        ("turns", turns),
        ("start", start_screen),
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
    s.expect("STOP can be pressed by hand", got.is_empty(), got.len());
    s.screen.point(button.0, button.1)?;
    s.screen.click()?;
    s.leave()?;
    pause(1.5);
    let early = s.receiver.since(t).len();
    pause(2.5);
    let got = s.receiver.since(t).len();
    s.expect("START waits, and then clicks", early == 0 && got > 5, (early, got));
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

    s.start(&[("flat-out", "1")])?;
    let (got, stopped) = s.run_for(2.0)?;
    let both = count(&got, LEFT);
    s.expect(format!("as fast as possible: {} clicks arrive, {:.0} a second", both.0, speed(&got)), speed(&got) > 500.0 && both.0 == both.1, both);
    s.expect(format!("the hotkey still stops them: the last one comes {:.0} ms after it", late(&got, stopped)), late(&got, stopped) < 100.0, "");
    let (left, top, wide, high) = s.place()?;
    s.screen.point(left + 100, top + 205)?; // TEST PAD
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

/// The color at this place of the window.
fn color(s: &Stage, x: i32, y: i32) -> Res<[u8; 3]> {
    let (left, top, ..) = s.place()?;
    Ok(s.screen.picture((left + x, top + y, 1, 1))?[0])
}

/// How bright the start of the first line of the menu is, which is marked there.
fn chosen_row(s: &Stage) -> Res<u32> {
    Ok(color(s, 150, 194)?.map(u32::from).iter().sum())
}

fn start_screen(s: &mut Stage) -> Res<()> {
    s.look(&[("startup-screen", "yes")])?;
    s.forget_notes();
    s.start_for(0.2, &[("milliseconds", "50")])?;
    let bright = chosen_row(s)?;
    s.expect("the startup screen shows at the start", bright < 150, bright);
    pause(2.6);
    let bright = chosen_row(s)?;
    s.expect("and goes by itself", bright > 250, bright);
    s.run_for(0.6)?;
    pause(0.3);
    let tones = s.tones();
    s.expect("sounds at the start, and when the clicks begin and end", tones == ["start", "on", "off"], &tones);

    s.start_for(0.2, &[("milliseconds", "50")])?;
    let (left, top, wide, high) = s.place()?;
    s.screen.point(left + wide - 60, top + high - 35)?; // where START is below it
    let t = Instant::now();
    s.screen.click()?;
    s.screen.click()?;
    pause(0.4);
    let bright = chosen_row(s)?;
    s.expect("a click ends it", bright > 250, bright);
    s.leave()?;
    pause(3.3);
    let got = s.receiver.since(t);
    s.expect("and doesn't press the button below", got.is_empty(), got.len());

    s.start_for(0.2, &[("milliseconds", "50")])?;
    s.screen.front(TITLE)?;
    s.screen.key("space")?;
    pause(0.3);
    let bright = chosen_row(s)?;
    s.expect("a key ends it", bright > 250, bright);

    s.start_for(0.2, &[("milliseconds", "50")])?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(0.4);
    let (got, bright) = (s.receiver.since(t).len(), chosen_row(s)?);
    s.expect("the hotkey works during it, and ends it", got > 6 && bright > 250, (got, bright));
    Ok(())
}

fn looks(s: &mut Stage) -> Res<()> {
    const SETTINGS: [&str; 3] = ["ctrl+Tab"; 3]; // from the page CLICKER, where START has the focus
    let first = SETTINGS.into_iter().chain(["Tab", "Tab", "space"]); // the first box there: the retro look
    let is = |s: &Stage, name: &str, value: &str| s.looks().get(name).is_some_and(|there| there == value);
    s.look(&[("terminal-sounds", "no")])?;
    s.forget_notes();
    s.start(&[])?;
    s.keys(first)?;
    pause(1.7);
    let back = color(s, s.place()?.2 / 2, 60)?;
    s.expect("the look of the desktop: light, where it says nothing", back.iter().all(|part| *part > 200), back);
    let kept = s.looks();
    s.expect("it is remembered", is(s, "retro-look", "no"), &kept);
    s.screen.key("space")?;
    pause(0.5);
    let back = color(s, s.place()?.2 / 2, 60)?;
    s.expect("and back to the old screen", back.iter().all(|part| *part < 60) && is(s, "retro-look", "yes"), back);
    s.end();
    let tones = s.tones();
    s.expect("no sounds once they are turned off", tones.is_empty() && is(s, "terminal-sounds", "no"), &tones);

    s.look(&[("retro-look", "no"), ("sounds", "no")])?; // "sounds" is none of the settings of the app
    s.start(&[("milliseconds", "50")])?;
    s.leave()?;
    let (got, _) = s.run_for(0.5)?;
    let both = count(&got, LEFT);
    s.expect("the hotkey works in that look too", (8..13).contains(&both.0), both);
    pause(0.4);
    let tones = s.tones();
    s.expect("sounds, whatever an entry says that the app doesn't know", tones == ["start", "on", "off"], &tones);
    s.keys(SETTINGS.into_iter().chain(["shift+Tab"; 9]).chain(["space"]))?; // back from START to the box of the sounds
    s.end();
    s.forget_notes();
    s.start(&[])?;
    pause(0.4);
    let tones = s.tones();
    s.expect("turned off by hand, they stay off after a new start", is(s, "terminal-sounds", "no") && tones.is_empty(), &tones);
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
    s.expect("with no time between two clicks, the hotkey says why nothing starts", clicks == 0 && tones == ["start", "fail"] && log.contains(why), (&tones, &log));
    s.tell("--toggle");
    s.tell("--toggle");
    s.keys(["Escape"])?;
    pause(0.4);
    let (tones, log) = (s.tones(), s.log());
    s.expect("once, however often it is pressed", log.matches(why).count() == 1 && tones == ["start", "fail"], (&tones, &log));
    s.keys(["ctrl+Tab", "ctrl+Tab", "shift+Tab", "space"])?; // to the last button of the page SYSTEM
    let copied = s.screen.copied()?;
    s.expect("the command for a key of the desktop can be copied", copied == format!("\"{}\" --toggle", s.file.display()), &copied);
    s.end();

    let (_, version) = crate::version()?;
    let told = ["--version", "--help", "--check"].map(|wish| s.said(wish));
    s.expect("the app says its version", told[0].trim() == format!("Tux Clicker {version}") && told[1].contains("Tux Clicker") && told[2].contains("Clicks:"), &told);
    Ok(())
}
