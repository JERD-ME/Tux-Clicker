//! The welcome screen and the page Settings on a real X server: the languages, the updates, the app menu, the settings in a file, the logs and the licenses.
//! It takes openssl for a stand-in of GitHub on this PC. Nothing is asked on the internet.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::appimage::hash;
use crate::github::{FILES, GitHub, certificate, release, with};
use crate::screen::{key, pause, until};
use crate::stage::{Stage, TITLE, count};
use crate::{Res, fail, version};

pub type Picture = Vec<[u8; 3]>;

const PAGE: &str = "https://github.com/JERD-ME/Tux-Clicker/releases";
const SETTINGS: [&str; 3] = ["ctrl+Tab"; 3]; // from the page Clicker, where Start has the focus
// So many steps back from Start
const LICENSES: usize = 1;
const TOUR: usize = 2;
const LOGS: usize = 3;
const LOAD: usize = 4;
const SAVE: usize = 5;
const MENU: usize = 6;
const DAILY: usize = 7;
const CHECK: usize = 8;
const SOUNDS: usize = 9;
const LEFT: u32 = 1;
const RIGHT: u32 = 3;

/// With a copy of the file, because the updates replace it.
fn stage(file: &Path) -> Res<Stage> {
    let mut stage = Stage::new(file)?;
    let own = stage.home.join("App Images/Tux Clicker.AppImage");
    fs::create_dir_all(stage.home.join("App Images"))?;
    fs::copy(file, &own)?;
    stage.file = own;
    Ok(stage)
}

pub fn work(file: &Path, wanted: &[&str]) -> Res<()> {
    let stage = stage(file)?;
    let parts: [(&str, fn(&mut Stage) -> Res<()>); 7] = [
        ("welcome", welcome),
        ("languages", languages),
        ("logs", logs),
        ("menu", menu),
        ("updates", updates),
        ("file", settings_file),
        ("offline", offline),
    ];
    stage.play(&parts, wanted)
}

/// Opens the page Settings, and goes so many steps back from Start.
fn settings_at(s: &Stage, steps: usize) -> Res<()> {
    s.keys(SETTINGS.into_iter().chain(std::iter::repeat_n("shift+Tab", steps)))
}

/// What the middle of the window looks like. The header moves, so it isn't a part of this.
fn inside(s: &Stage) -> Res<Picture> {
    let (left, top, wide, high) = s.place()?;
    s.screen.picture((left + 210, top + 150, wide - 260, high - 260))
}

/// How much of two pictures isn't the same, from 0 to 1.
pub fn differ(a: &Picture, b: &Picture) -> f64 {
    let parts = a.as_flattened().iter().zip(b.as_flattened());
    parts.filter(|(a, b)| a.abs_diff(**b) > 40).count() as f64 / a.as_flattened().len() as f64
}

fn is(s: &Stage, name: &str, value: &str) -> bool {
    s.looks().get(name).is_some_and(|there| there == value)
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).map_or(0, |about| about.permissions().mode() & 0o777)
}

/// The same without what shows above and below a large box in front.
fn in_front(s: &Stage) -> Res<Picture> {
    let (left, top, wide, high) = s.place()?;
    s.screen.picture((left + 210, top + 190, wide - 260, high - 400))
}

fn welcome(s: &mut Stage) -> Res<()> {
    s.look(&[("welcomed", "no")])?;
    s.start(&[("milliseconds", "100")])?;
    let first = in_front(s)?;
    let (got, _) = s.run_for(1.0)?;
    let both = count(&got, LEFT);
    s.expect("the hotkey works while the welcome screen is open", (8..13).contains(&both.0), both);
    let kept = s.looks();
    s.expect("it is in English at first", kept.get("language").is_none_or(|one| one == "en"), &kept);
    let mut pages = vec![first.clone()];
    for _ in 0..2 {
        s.keys(["Return"])?;
        pages.push(in_front(s)?);
    }
    let others = pages.iter().enumerate().all(|(n, a)| pages[..n].iter().all(|b| differ(a, b) > 0.005));
    s.expect("it has three pages", others, pages.iter().map(|b| differ(&pages[0], b)).collect::<Vec<_>>());
    s.keys(["Return"])?;
    let after = in_front(s)?;
    s.end();
    let kept = s.looks();
    s.expect("and is remembered as seen", is(s, "welcomed", "yes"), &kept);
    s.start(&[])?;
    s.screen.front(TITLE)?;
    let now = in_front(s)?;
    s.expect("it doesn't come again", differ(&after, &now) < 0.005 && differ(&first, &now) > 0.005, (differ(&after, &now), differ(&first, &now))); // the page says which key was heard
    settings_at(s, TOUR)?;
    s.keys(["space"])?;
    let now = in_front(s)?;
    s.expect("until the button in the settings is pressed", differ(&first, &now) < 0.005, differ(&first, &now));
    s.keys(["Escape"])
}

fn languages(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.start(&[])?;
    settings_at(s, 0)?;
    let english = inside(s)?;
    let mut seen = vec![english.clone()];
    for code in ["de", "es", "fr", "pt_BR"] {
        s.end();
        s.look(&[("language", code)])?;
        s.start(&[])?;
        settings_at(s, 0)?;
        let now = inside(s)?;
        s.expect(format!("the page is in another language: {code}"), seen.iter().all(|other| differ(&now, other) > 0.01), "");
        seen.push(now);
    }
    s.end();
    let (help, report) = (s.said("--help"), s.said("--check"));
    s.expect("the command line is too", help.contains("mostrar a versão"), &help);
    s.expect("what a report says stays in English", report.contains("Session:") && report.contains(&format!("Processor: {}\n", processors(s)?.0)), &report);
    s.look(&[])?;
    s.start(&[])?;
    settings_at(s, SOUNDS)?;
    s.keys(["shift+Tab", "Right"])?; // to the languages
    let now = inside(s)?;
    s.expect("another one is there at once, without a new start", is(s, "language", "de") && differ(&english, &now) > 0.01, differ(&english, &now));
    let log = s.log();
    s.expect("the log stays in English", log.contains("was opened") && !log.contains("wurde"), &log);
    Ok(())
}

fn logs(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    s.forget_notes();
    s.start(&[("milliseconds", "50")])?;
    s.leave()?;
    s.run_for(0.5)?;
    let log = s.log();
    s.expect("the log says what heard the hotkey, and which clicks were made", ["The hotkey was heard: X11", "Clicks begin: Left button, every 0.05 s", "Clicks end: "].iter().all(|words| log.contains(words)), &log);
    let modes = (mode(&s.log_file()), mode(&s.logs()));
    s.expect("only the user can read it", modes == (0o600, 0o700), modes);
    settings_at(s, LOGS)?;
    s.keys(["space"])?;
    let opened = s.opened();
    s.expect("the button opens their folder", opened == [s.logs().display().to_string()], &opened);
    let before = inside(s)?;
    s.keys(["Tab", "Tab", "space"])?; // over the welcome screen
    let own = inside(s)?;
    s.expect("the license of the app shows", differ(&before, &own) > 0.02, differ(&before, &own));
    s.keys(["shift+Tab", "Right"])?;
    let parts = inside(s)?;
    s.expect("and those of its parts", differ(&own, &parts) > 0.02, differ(&own, &parts));
    s.keys(["Escape"])?;
    let now = inside(s)?;
    s.expect("Esc closes them", differ(&parts, &now) > 0.02, differ(&parts, &now));
    s.keys(["space"])?;
    let now = inside(s)?;
    s.expect("and the button that opened them has the keyboard again", differ(&own, &now) < 0.002, differ(&own, &now));
    s.keys(["Escape"])?;
    s.end();
    s.start(&[])?;
    settings_at(s, LICENSES)?;
    s.keys(["space"])?;
    let now = inside(s)?;
    s.expect("the last button is that of the licenses", differ(&own, &now) < 0.002, differ(&own, &now));
    Ok(())
}

// ---- the app menu ----

fn menu(s: &mut Stage) -> Res<()> {
    let entry = s.home.join(".local/share/applications/tux-clicker.desktop");
    let icon = s.home.join(".local/share/icons/hicolor/scalable/apps/tux-clicker.svg");
    let there = || fs::read_to_string(&entry).unwrap_or_default();
    let out = |s: &Stage| s.kept().get("app-menu").is_some_and(|value| value == "no");
    s.look(&[])?;
    s.start(&[])?;
    s.expect("nothing is in the app menu that the user didn't put there", !entry.exists() && !icon.exists(), there());
    settings_at(s, MENU)?;
    s.keys(["space"])?;
    let starts = format!("\nExec=\"{}\"\n", s.file.display());
    s.expect("the app is added to the app menu", there().contains(&starts) && !there().contains("NoDisplay") && icon.exists(), there());
    s.keys(["space"])?; // the keyboard is on the button that removes it now
    s.expect("and removed", !entry.exists() && !icon.exists(), there());
    pause(1.5);
    let kept = s.kept();
    s.expect("which is remembered", out(s), &kept);
    s.start(&[("app-menu", "no")])?;
    s.expect("it stays away after a new start", !entry.exists() && !icon.exists(), there());
    settings_at(s, MENU)?;
    s.keys(["space"])?;
    pause(1.5);
    let kept = s.kept();
    s.expect("until the user adds it again", there().contains(&starts) && !there().contains("NoDisplay") && !out(s), &kept);

    let right = fs::read(&icon)?;
    fs::write(&icon, "<svg/>")?;
    s.start(&[])?;
    s.expect("its icon is always that of the app", fs::read(&icon)? == right, "");

    // the desktop has allowed something, which belongs to the entry
    s.start(&[("milliseconds", "100"), ("portal-token", "a")])?;
    settings_at(s, MENU)?;
    s.keys(["space"])?;
    s.expect("where the desktop needs the entry, it stays, but no menu shows it", there().contains(&starts) && there().ends_with("\nNoDisplay=true\n") && icon.exists(), there());
    s.screen.front("receiver")?;
    s.leave()?;
    let (got, _) = s.run_for(1.0)?;
    let both = count(&got, LEFT);
    s.expect("the hotkey works without the app in the menu", (8..13).contains(&both.0), both);
    s.start(&[("portal-token", "a"), ("app-menu", "no")])?;
    s.expect("nothing brings it back at the next start", there().ends_with("\nNoDisplay=true\n"), there());
    settings_at(s, MENU)?;
    s.keys(["space"])?;
    s.expect("but the button does", there().contains(&starts) && !there().contains("NoDisplay"), there());
    fs::write(&entry, there().replace("Tux Clicker.AppImage", "Older.AppImage"))?;
    s.start(&[])?;
    settings_at(s, MENU + 1)?; // both can be used
    s.keys(["space"])?;
    s.expect("an entry for another file is brought up to date", there().contains(&starts), there());
    s.keys(["space"])?;
    s.expect("and can be removed, too", !entry.exists() && !icon.exists(), there());
    Ok(())
}

// ---- the updates ----

/// The processor that this file is for, and one that it isn't for.
fn processors(s: &Stage) -> Res<(&'static str, &'static str)> {
    match fs::read(&s.file)?.get(18) {
        Some(62) => Ok(("x86_64", "aarch64")),
        Some(183) => Ok(("aarch64", "x86_64")),
        _ => fail("This is no program for x86_64 or aarch64."),
    }
}

fn since_1970() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

/// What the updates are tested with.
struct Updates {
    github: GitHub,
    original: Vec<u8>,
    version: String,
    processor: &'static str,
    other: &'static str,
}

impl Updates {
    fn new(s: &mut Stage) -> Res<Updates> {
        let github = GitHub::open(&s.home)?;
        s.env.insert("HTTPS_PROXY", Some(github.proxy.clone().into()));
        s.env.insert("SSL_CERT_FILE", Some(s.home.join("root.pem").into()));
        let (processor, other) = processors(s)?;
        let version = s.said("--version").split_whitespace().nth(2).unwrap_or_default().to_string();
        Ok(Updates { github, original: fs::read(&s.file)?, version, processor, other })
    }

    fn own(&self) -> Value {
        release(PAGE, &format!("v{}", self.version), json!({}))
    }

    /// What the log says after the button was pressed.
    fn ask(&self, s: &Stage, code: u16, body: &Value) -> Res<String> {
        self.github.say(code, body);
        self.press(s)
    }

    fn press(&self, s: &Stage) -> Res<String> {
        let many = || s.log().matches("Asked GitHub").count();
        let before = many();
        s.keys(["space"])?;
        until(4.0, || many() > before);
        Ok(s.log().lines().rfind(|line| line.contains("Asked GitHub")).unwrap_or_default().to_string())
    }

    /// A release with this file for this processor, and before it one for another.
    fn offer(&self, version: &str, body: Vec<u8>, more: Value) {
        let asset = |processor: &str, sum: String| {
            let name = format!("Tux_Clicker-{processor}.AppImage");
            json!({"browser_download_url": format!("{PAGE}/download/{version}/{name}"), "name": name, "state": "uploaded", "size": body.len(), "digest": format!("sha256:{sum}")})
        };
        let assets = json!([{"name": "SHA256SUMS"}, asset(self.other, "0".repeat(64)), with(asset(self.processor, hash(&body)), more)]);
        self.github.say(200, &json!([release(PAGE, version, json!({"assets": assets}))]));
        self.github.answers().file = body;
    }

    /// Whether the file is still the one that it was, and alone in its folder.
    fn untouched(&self, s: &Stage) -> bool {
        fs::read(&s.file).is_ok_and(|there| there == self.original) && neighbours(s) == 1
    }

    fn restore(&self, s: &Stage) -> Res<()> {
        fs::remove_file(&s.file)?;
        fs::write(&s.file, &self.original)?;
        fs::set_permissions(&s.file, fs::Permissions::from_mode(0o755))?;
        Ok(())
    }
}

fn neighbours(s: &Stage) -> usize {
    s.file.parent().and_then(|folder| fs::read_dir(folder).ok()).map_or(0, |all| all.count())
}

/// Something that says it is this version of the app, and otherwise only writes down that it was started.
fn program(s: &Stage, version: &str, more: &str) -> Vec<u8> {
    format!("#!/bin/sh\n[ \"$1\" = --version ] && echo 'Tux Clicker {version}' && exit\necho {version} >>'{}'\n{more}", started(s).display()).into_bytes()
}

fn started(s: &Stage) -> PathBuf {
    s.home.join("started")
}

/// Presses "Update now", and gives what the log says about the end of that.
fn renew(s: &Stage) -> Res<String> {
    let since = s.log().len();
    s.keys(["space"])?;
    Ok(s.wait_for(&["couldn't be put", "is in the place of this one, and", "has no file"], since))
}

fn updates(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    let u = Updates::new(s)?;
    questions(s, &u)?;
    installing(s, &u)?;
    by_itself(s, &u)
}

fn questions(s: &mut Stage, u: &Updates) -> Res<()> {
    s.start(&[])?;
    let asked = u.github.asked(0);
    s.expect("turned off, the app asks nobody by itself", asked.is_empty(), &asked);
    settings_at(s, CHECK)?;
    for (what, code, body, answer) in [
        ("no release", 200, json!([]), "No release was found"),
        ("a project that isn't public", 404, json!({"message": "Not Found"}), "No release was found"),
        ("a problem of GitHub", 502, json!([]), "GitHub has a problem (error 502)"),
        ("too many questions", 403, json!([]), "doesn't answer more questions"),
        ("something else than a list", 200, json!("<html>"), "couldn't be read"),
        ("the same version", 200, json!([u.own(), release(PAGE, "v0.5.0", json!({}))]), &format!("You have the newest version, {}, from 2027-01-02", u.version)),
    ] {
        let said = u.ask(s, code, &body)?;
        s.expect(what, said.contains(answer), &said);
    }
    let kept = s.looks();
    s.expect("nothing is kept of that", kept.get("updates-found").is_none_or(String::is_empty), &kept);
    let said = u.ask(s, 200, &json!([u.own(), release(PAGE, "v7.1", json!({"prerelease": true}))]))?;
    s.expect("a pre-release isn't for everybody", said.contains(&format!("You have the newest version, {},", u.version)), &said);
    let said = u.ask(s, 200, &json!([u.own(), release(PAGE, "v7.1", json!({})), release(PAGE, "v7.2", json!({"draft": true}))]))?;
    s.expect("a newer version", said.contains(&format!("Version 7.1 is there, from 2027-01-02. You have {}.", u.version)), &said);
    let last = u.github.answers().asked.last().cloned().ok_or("nobody was asked")?;
    let mut lines = last.head.split("\r\n");
    s.expect("it asks GitHub and nobody else", last.server == "api.github.com:443" && lines.next() == Some("GET /repos/JERD-ME/Tux-Clicker/releases?per_page=50 HTTP/1.1"), &last);
    let fine = lines.filter_map(|line| line.split_once(':')).all(|(name, value)| match name.to_lowercase().as_str() {
        "host" | "accept" | "accept-encoding" => true,
        "user-agent" => value.trim().starts_with("Tux-Clicker"),
        _ => false,
    });
    s.expect("and says nothing about the user or the PC", fine, &last);
    s.forget_notes();
    s.keys(["Tab", "Tab", "space"])?; // over "Update now"
    let opened = s.opened();
    s.expect("the button opens the page of the new version", opened == [format!("{PAGE}/tag/v7.1")], &opened);
    s.keys(["shift+Tab", "shift+Tab"])?;
    let said = u.ask(s, 200, &json!([release(PAGE, "v7.1", json!({"html_url": "https://example.com/"}))]))?;
    s.expect("a page elsewhere isn't opened", said.contains("Version 7.1"), &said);
    s.forget_notes();
    s.keys(["Tab", "Tab", "space"])?;
    let opened = s.opened();
    s.expect("but the one of the project", opened == [PAGE], &opened);
    let asked = u.github.asked(0);
    s.expect("nothing is installed without being asked to", u.untouched(s) && asked.iter().all(|one| one == "api.github.com:443"), &asked);
    s.keys(["shift+Tab"]) // to "Update now"
}

/// The focus is on "Update now".
fn installing(s: &mut Stage, u: &Updates) -> Res<()> {
    let elsewhere = format!("https://github.com/somebody/else/releases/download/7.1/Tux_Clicker-{}.AppImage", u.processor);
    let [seven, eight, nine] = ["7.1", "7.2", "7.3"].map(|version| program(s, version, ""));
    let long = [&seven[..], &[b'#'; 200_000]].concat();
    let nothing = json!({});
    let none = "no file that the app can check";
    let foreign = "isn't the file of the release";
    let cases: [(&str, Option<(&[u8], Value)>, &str); 10] = [
        ("a release without a file", None, none),
        ("one that GitHub has no checksum for", Some((&seven, json!({"digest": null}))), none),
        ("one that is only there for another processor", Some((&seven, json!({"name": "SHA512SUMS"}))), none),
        ("one of another project", Some((&seven, json!({"browser_download_url": elsewhere}))), none),
        ("a file that isn't the one that was uploaded", Some((&seven, nothing.clone())), foreign),
        ("one that is longer than it should be", Some((&seven, json!({"size": 20}))), foreign),
        ("a connection that breaks", Some((&long, nothing.clone())), "The download was cut off"),
        ("a file of another version", Some((&eight, nothing.clone())), "doesn't start on this PC"),
        ("a file that doesn't run", Some((b"\x7fELF nothing that runs", nothing.clone())), "doesn't start on this PC"),
        ("a way without encryption", Some((&seven, nothing.clone())), "couldn't be put"),
    ];
    for (n, (what, offered, answer)) in cases.into_iter().enumerate() {
        if let Some((body, more)) = offered {
            u.offer("7.1", body.to_vec(), more);
        }
        {
            let mut all = u.github.answers();
            match n {
                4 => all.file.clone_from(&nine),
                6 => all.most = 90_000,
                9 => all.place = format!("http://{FILES}/x"),
                _ => {}
            }
        }
        let said = renew(s)?;
        let mut all = u.github.answers();
        (all.most, all.place) = (usize::MAX, format!("https://{FILES}/x"));
        drop(all);
        s.expect(what, said.contains(answer) && u.untouched(s), &said);
    }
    s.expect("none of them was started", !started(s).exists(), "");

    fs::set_permissions(&s.file, fs::Permissions::from_mode(0o750))?;
    let said = renew(s)?;
    let there = |s: &Stage, body: &[u8]| fs::read(&s.file).is_ok_and(|there| there == body);
    s.expect("the right one is installed", said.contains("Version 7.1 is in the place") && there(s, &seven) && mode(&s.file) == 0o750, &said);
    let (runs, many) = (s.running(), neighbours(s));
    s.expect("the open window goes on", runs && many == 1, many);
    s.leave()?;
    let (got, _) = s.run_for(0.6)?;
    let both = count(&got, LEFT);
    s.expect("and its hotkey works", both.0 > 3, both);
    let short = program(s, "7.2", "exit 1");
    u.offer("7.2", short.clone(), json!({}));
    s.keys(["shift+Tab"])?;
    u.press(s)?;
    let since = s.log().len();
    s.keys(["Tab", "Tab", "space"])?; // over "Restart now"
    let said = s.wait_for(&["7.2 is in the place", "couldn't be put"], since);
    s.expect("one that is newer still replaces that", said.contains("7.2 is in the place") && there(s, &short), &said);
    s.keys(["shift+Tab", "Tab", "space"])?;
    pause(0.5);
    let began = fs::read_to_string(started(s)).unwrap_or_default();
    s.expect("the button starts the new one", began == "7.2\n", &began);
    let runs = s.running();
    s.expect("and without that taking over, this window stays", runs, "");

    // the same file, but let it look like somebody else's
    let (mine, copy) = (program(s, "7.0", ""), s.file.with_file_name("other"));
    fs::write(&s.file, &mine)?;
    fs::copy(&s.file, &copy)?;
    fs::rename(&copy, &s.file)?;
    u.offer("7.3", nine, json!({}));
    s.keys(["shift+Tab"])?;
    u.press(s)?;
    let since = s.log().len();
    s.keys(["Tab", "Tab", "space"])?;
    let said = s.wait_for(&["There is another file", "7.3 is in the place"], since);
    s.expect("a file that somebody else has put there stays", said.contains("There is another file now") && there(s, &mine), &said);
    s.end();
    u.restore(s)
}

fn by_itself(s: &mut Stage, u: &Updates) -> Res<()> {
    let many = |u: &Updates| u.github.asked(0).len();
    s.look(&[])?;
    u.github.say(200, &json!([]));
    let before = many(u);
    s.start(&[])?;
    settings_at(s, DAILY)?;
    s.keys(["space"])?;
    pause(1.0);
    s.expect("once it is turned on, it asks at once", is(s, "updates-daily", "yes") && many(u) == before + 1 && u.untouched(s), many(u) - before);
    s.end();

    s.look(&[("updates-daily", ""), ("welcomed", "no")])?;
    let new = program(s, "7.4", "");
    u.offer("7.4", new.clone(), json!({}));
    let before = many(u);
    s.start_for(2.0, &[])?;
    s.expect("nobody is asked before the welcome screen has shown the choice", many(u) == before, u.github.asked(before));
    s.keys(["Escape"])?;
    let said = s.wait_for(&["7.4 is in the place", "couldn't be put"], 0);
    s.expect("then it updates by itself, from the start on", said.contains("7.4 is in the place") && fs::read(&s.file)? == new, &said);
    let asked = u.github.asked(before);
    s.expect("with one question and one download", asked == ["api.github.com:443", "github.com:443", &format!("{FILES}:443")], &asked);
    s.end();
    u.restore(s)?;

    u.offer("0.5", program(s, "0.5", ""), json!({}));
    s.look(&[("updates-daily", "yes")])?;
    let before = many(u);
    s.start_for(2.0, &[])?;
    let log = s.log();
    s.expect("an older version is never installed", many(u) == before + 1 && u.untouched(s), &log);
    s.start_for(2.0, &[])?;
    s.expect("it doesn't ask again on the same day", many(u) == before + 1, many(u) - before);
    s.end();

    u.offer("7.5", program(s, "7.6", ""), json!({}));
    s.look(&[("updates-daily", "yes"), ("updates-asked", &since_1970().to_string()), ("updates-found", &format!("7.5 2027-01-02 {PAGE}/tag/7.5"))])?;
    s.start_for(2.0, &[])?;
    let said = s.wait_for(&["doesn't start on this PC"], 0);
    s.expect("one that is known but not installed yet is tried again at the next start", said.contains("doesn't start on this PC") && u.untouched(s), &said);
    Ok(())
}

/// Whether the app in the first file updates itself to the one in the second, which is a release with the version of this source.
pub fn update(from: &Path, to: &Path) -> Res<()> {
    let stage = stage(from)?;
    fs::copy(to, stage.home.join("new"))?;
    stage.play(&[("update", to_the_new_one)], &[])
}

fn to_the_new_one(s: &mut Stage) -> Res<()> {
    let u = Updates::new(s)?;
    let (new, (number, shown)) = (fs::read(s.home.join("new"))?, version()?);
    u.offer(&number, new.clone(), json!({}));
    s.look(&[("updates-daily", "yes")])?;
    s.start_for(3.0, &[])?;
    let said = s.wait_for(&["is in the place of this one, and", "couldn't be put", "You have the newest", "Your version"], 0);
    s.expect(format!("{} takes {number}", u.version), said.contains("is in the place") && fs::read(&s.file)? == new, &said);
    settings_at(s, 1)?; // to the button in the header, which says "Restart into version ..."
    s.keys(["space"])?;
    let opened = || s.log().contains(&format!("Tux Clicker {shown} was opened"));
    until(10.0, opened);
    pause(1.5);
    let (log, ended, about) = (s.log(), !s.running(), s.said("--version"));
    s.expect("the new one takes the place of the open window", ended && log.contains(&format!("Tux Clicker {shown} was opened")), &log);
    s.expect("and says its version", about.trim() == format!("Tux Clicker {shown}"), &about);
    s.expect("it knows that it is the newest one", !log.contains("is there, from") && !log.contains("downloaded"), &log);
    s.end();
    end_others(s);

    for next in later(&number) {
        let one = program(s, &next, "");
        u.offer(&next, one.clone(), json!({}));
        fs::write(&s.file, &new)?;
        s.look(&[("updates-daily", "yes")])?;
        s.start(&[])?;
        let said = s.wait_for(&["is in the place of this one, and", "couldn't be put", "You have the newest", "Your version"], 0);
        s.expect(format!("it takes {next} after that"), said.contains("is in the place") && fs::read(&s.file)? == one, &said);
        s.end();
    }
    Ok(())
}

/// The next small version, and the next larger one.
fn later(number: &str) -> Vec<String> {
    let mut parts = number.split('.').map(|part| part.parse().unwrap_or(0));
    let [a, b, c]: [u32; 3] = [(); 3].map(|()| parts.next().unwrap_or(0));
    vec![format!("{a}.{b}.{}", c + 1), format!("{a}.{}", b + 1)]
}

/// Ends the windows that this test hasn't started itself: a file that was installed starts by itself.
fn end_others(s: &Stage) {
    let ours = |id: &str| fs::read_link(format!("/proc/{id}/exe")).is_ok_and(|file| file == s.file);
    for id in fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|one| one.file_name().into_string().ok()).filter(|id| ours(id)) {
        if let Some(id) = id.parse().ok().and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process(id, rustix::process::Signal::TERM);
        }
    }
    until(5.0, || s.screen.window(TITLE).is_none());
}

// ---- the settings in a file ----

fn settings_file(s: &mut Stage) -> Res<()> {
    let (saved, before) = (s.home.join("tux-clicker-settings.json"), s.home.join("config/tux-clicker/settings-before.json"));
    let read = |path: &Path| -> Value { serde_json::from_slice(&fs::read(path).unwrap_or_default()).unwrap_or_default() };
    let hotkey = json!(json!({"code": 66, "key": "F8", "mods": [], "sign": ""}).to_string()).to_string();
    let own = [("milliseconds", "40"), ("hotkey", &hotkey), ("alternate", "1"), ("second-button", "273"), ("portal-token", "secret"), ("app-menu", "no")];
    s.look(&[("text-size", "24"), ("language", "es")])?;
    s.start(&own)?;
    settings_at(s, SAVE)?;
    s.keys(["space"])?;
    pause(0.5);
    let there = read(&saved);
    let (look, clicks) = (&there["look"], &there["clicks"]);
    s.expect("the settings are saved to a file", there["app"] == "Tux Clicker" && look["text-size"] == "24" && clicks["milliseconds"] == "40" && clicks["hotkey"].to_string().contains("F8"), &there);
    s.expect("without what is only for this PC", look.get("welcomed").is_none() && clicks.get("portal-token").is_none() && clicks.get("app-menu").is_none(), &there);
    fs::write(&saved, "mine")?;
    s.keys(["space"])?;
    pause(0.5);
    s.keys(["Return"])?; // on "Cancel"
    s.expect("a file that is there isn't replaced without a yes", fs::read(&saved)? == b"mine", "");
    s.start(&own)?;
    settings_at(s, SAVE)?;
    s.keys(["space"])?;
    pause(0.5);
    s.keys(["Tab", "Return"])?;
    pause(0.5);
    s.expect("and with one it is", read(&saved)["clicks"] == *clicks, read(&saved));
    s.end();

    s.look(&[("text-size", "16"), ("sounds", "no")])?;
    s.start(&[("milliseconds", "500"), ("count", "7"), ("ends", "1")])?;
    settings_at(s, LOAD)?;
    let small = inside(s)?;
    s.keys(["space"])?;
    pause(0.5);
    s.expect("nothing changes before the answer", is(s, "text-size", "16"), "");
    s.keys(["Return"])?;
    pause(0.5);
    let (looks, kept, now) = (s.looks(), s.kept(), inside(s)?);
    let same = [("milliseconds", "40"), ("ends", "0"), ("alternate", "1")].iter().all(|(name, value)| kept.get(*name).is_some_and(|there| there == value));
    s.expect("the settings of the file are there at once", is(s, "text-size", "24") && is(s, "language", "es") && same && differ(&small, &now) > 0.02, (&looks, &kept));
    s.expect("what the file doesn't have is as at first", looks.get("sounds").is_none_or(|value| value == "yes"), &looks);
    let old = read(&before);
    s.expect("those of before are kept", old["look"]["text-size"] == "16" && old["clicks"]["milliseconds"] == "500", &old);
    s.screen.front("receiver")?;
    s.leave()?;
    let t = Instant::now();
    s.screen.key("F8")?;
    pause(1.0);
    s.screen.key("F8")?;
    let got = s.receiver.since(t);
    let both = [LEFT, RIGHT, key(66)].map(|one| count(&got, one).0);
    s.expect("the hotkey, the time between two clicks and the two in turn too", both[..2].iter().all(|n| (9..15).contains(n)), both);
    fs::write(&saved, "{\"app\": \"Tux Crew\"}")?;
    s.keys(["space"])?;
    let said = s.wait_for(&["couldn't be loaded"], 0);
    s.expect("another file changes nothing", said.contains("This isn't a file with the settings of this app") && is(s, "text-size", "24"), &said);
    fs::remove_file(&saved)?;
    s.keys(["space"])?;
    let said = s.wait_for(&["There is no file"], 0);
    s.expect("and no file neither", said.contains("There is no file"), &said);
    Ok(())
}

fn offline(s: &mut Stage) -> Res<()> {
    s.look(&[])?;
    let u = Updates::new(s)?;
    certificate(&s.home, "stranger", &["-subj", "/CN=Somebody else"])?;
    s.env.insert("SSL_CERT_FILE", Some(s.home.join("stranger.pem").into())); // the only one that is trusted now
    s.start(&[])?;
    settings_at(s, CHECK)?;
    let said = u.ask(s, 200, &json!([release(PAGE, "v9.0", json!({}))]))?;
    s.expect("somebody who only says that they are GitHub", said.contains("A secure connection to GitHub couldn't be made"), &said);
    s.end();
    s.env.insert("HTTPS_PROXY", Some("http://127.0.0.1:9".into())); // where nobody is
    s.start(&[])?;
    settings_at(s, CHECK)?;
    let said = u.ask(s, 200, &json!([]))?;
    s.expect("without the internet", said.contains("GitHub couldn't be reached"), &said);
    s.leave()?;
    s.screen.front("receiver")?;
    let t = Instant::now();
    s.screen.key("F6")?;
    pause(0.6);
    let done = s.tell("--stop");
    let both = count(&s.receiver.since(t), LEFT);
    s.expect("and the hotkey works all the same", done && both.0 > 3, both);
    Ok(())
}
