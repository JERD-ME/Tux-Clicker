//! Is there a newer version on GitHub? Asks when the button in Settings is pressed, and by itself at most once a day while the window is open, unless the
//! user turned that off. Also gets the file of a release, which renew.rs puts in the place of this one. Sends nothing about the user or the PC.

use std::env::consts::ARCH;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ring::digest::{Context, SHA256};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use serde_json::Value;
use ureq::tls::{Certificate, RootCerts, TlsConfig};

use crate::VERSION;
use crate::base::{Res, failed};
use crate::settings::Kept;
use crate::words::Words;

pub const PAGE: &str = "https://github.com/JERD-ME/Tux-Clicker/releases";
// all of them, because "the latest" leaves out what is marked as a pre-release
const ASK: &str = "https://api.github.com/repos/JERD-ME/Tux-Clicker/releases?per_page=50";
/// Where the files of our releases are. GitHub sends us on from there to the place that has them.
const FILES: &str = "https://github.com/JERD-ME/Tux-Clicker/releases/download/";
const LARGEST: u64 = 200 << 20;

// where distros keep the certificates that a secure connection is checked with. Without them, those that are a part of this program do it
const CERTIFICATES: [&str; 6] = [
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/var/lib/ca-certificates/ca-bundle.pem",
    "/etc/ssl/cert.pem",
];

const ANSWER: Duration = Duration::from_secs(15);
const DOWNLOAD: Duration = Duration::from_secs(900);

pub type Number = [u32; 3];

/// What GitHub said.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// There is this version, and the page to get it from.
    Newer(Release),
    /// There is nothing newer, and what to say about that.
    Nothing(Words),
    /// GitHub couldn't be asked, or gave no real answer. true: it was reached.
    Trouble(Words, bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// Such as 1.2.
    pub version: String,
    /// Such as 2026-12-31.
    pub day: String,
    pub page: String,
    /// Not there if it was found on another day, or if the release has none that can be checked.
    pub file: Option<Asset>,
}

/// The AppImage of a release.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    url: String,
    size: u64,
    /// What GitHub worked out from the file when it was uploaded.
    sha256: String,
}

impl Answer {
    pub fn words(&self) -> Words {
        match self {
            Answer::Newer(release) => release.words(),
            Answer::Nothing(words) | Answer::Trouble(words, _) => words.clone(),
        }
    }
}

impl Release {
    pub fn words(&self) -> Words {
        say!("Version {new} is there, from {day}. You have {version}.", new = self.version, day = self.day, version = VERSION)
    }
}

/// The three numbers of a version such as v1.2, 1.2.0 or 1.2-beta. 1.01 is 1.0.1, so it is older than 1.1.
pub fn number(name: &str) -> Option<Number> {
    let name = name.trim().trim_start_matches(['v', 'V']);
    let digits = name.split(|c: char| !c.is_ascii_digit() && c != '.').next()?;
    let parts: Vec<&str> = digits.split('.').collect();
    let all = match parts[..] {
        [a] => [a, "0", "0"],
        [a, b] if b.len() == 2 && b.starts_with('0') => [a, "0", b],
        [a, b] => [a, b, "0"],
        [a, b, c] => [a, b, c],
        _ => return None,
    };
    let [a, b, c] = all.map(|part| part.parse().ok());
    Some([a?, b?, c?])
}

/// As main.rs shows the own one.
fn written(number: Number) -> String {
    match number {
        [a, b, 0] => format!("{a}.{b}"),
        [a, 0, c @ 1..=9] => format!("{a}.0{c}"),
        [a, b, c] => format!("{a}.{b}.{c}"),
    }
}

/// The AppImage for a processor such as x86_64 or aarch64. GitHub changes some letters of a name, and a browser adds a number to a second copy.
fn is_for(processor: &str, name: &str) -> bool {
    name.strip_prefix("Tux_Clicker-").is_some_and(|rest| rest.starts_with(processor) && rest.ends_with(".AppImage"))
}

/// The AppImage among the files of a release that is for this PC.
fn asset(release: &Value) -> Option<Asset> {
    release["assets"].as_array()?.iter().find_map(|one| {
        let (name, url, size, sha256) = (one["name"].as_str()?, one["browser_download_url"].as_str()?, one["size"].as_u64()?, one["digest"].as_str()?.strip_prefix("sha256:")?);
        let ours = is_for(ARCH, name) && one["state"] == "uploaded" && url.starts_with(FILES);
        let whole = (1..=LARGEST).contains(&size) && sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
        (ours && whole).then(|| Asset { url: url.into(), size, sha256: sha256.to_ascii_lowercase() })
    })
}

/// Whether this is a page of this project's releases.
fn ours(page: &str) -> bool {
    page.strip_prefix(PAGE).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The newest one. A pre-release only counts for somebody who has one. That is every version that begins with 0.
fn newest(all: &[Value], own: Number) -> Option<(Number, Release)> {
    let read = |one: &Value| -> Option<(Number, Release)> {
        let (tag, day, page) = (one["tag_name"].as_str()?, one["published_at"].as_str()?.get(..10)?, one["html_url"].as_str().unwrap_or(PAGE));
        let wanted = one["draft"] != true && (one["prerelease"] != true || own[0] == 0) && day.bytes().all(|b| b.is_ascii_digit() || b == b'-');
        let page = if ours(page) { page } else { PAGE }; // it is opened, so nothing else will do
        let number = number(tag).filter(|_| wanted)?;
        Some((number, Release { version: written(number), day: day.into(), page: page.into(), file: asset(one) }))
    };
    all.iter().filter_map(read).max_by_key(|one| one.0)
}

fn compare(answer: &Value) -> Answer {
    let Some(all) = answer.as_array() else { return Answer::Trouble(later!("The answer couldn't be read. If this network has a sign-in page, sign in first.").into(), true) };
    let own = number(VERSION).unwrap_or_default();
    match newest(all, own) {
        None => none_there(),
        Some((there, release)) if there > own => Answer::Newer(release),
        Some((there, release)) if there == own => Answer::Nothing(say!("You have the newest version, {version}, from {day}.", version = VERSION, day = release.day)),
        Some((_, release)) => Answer::Nothing(say!("Your version, {version}, is newer than the newest release. That is {new}, from {day}.", version = VERSION, new = release.version, day = release.day)),
    }
}

fn none_there() -> Answer {
    Answer::Nothing(later!("No release was found. Either none has been published yet, or the project's page isn't public at the moment.").into())
}

/// The certificates of this system, or nothing.
fn certificates() -> Option<Vec<Certificate<'static>>> {
    let own = std::env::var("SSL_CERT_FILE").unwrap_or_default();
    let read = |path: &str| -> Option<Vec<Certificate<'static>>> {
        let all: Vec<_> = CertificateDer::pem_file_iter(Path::new(path)).ok()?.flatten().map(|one| Certificate::from_der(&one).to_owned()).collect();
        (!all.is_empty()).then_some(all)
    };
    std::iter::once(own.as_str()).chain(CERTIFICATES).filter(|path| !path.is_empty()).find_map(read)
}

#[expect(deprecated, reason = "ring can't do the newest key exchange. It is only needed for secrets, and all of this is public. The other one is much larger")]
fn agent(patience: Duration) -> ureq::Agent {
    let roots = certificates().map_or(RootCerts::WebPki, |all| RootCerts::Specific(Arc::new(all)));
    let tls = TlsConfig::builder().root_certs(roots).unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider())).build();
    let config = ureq::Agent::config_builder().tls_config(tls).https_only(true).timeout_connect(Some(ANSWER)).timeout_recv_response(Some(ANSWER)).timeout_global(Some(patience));
    config.user_agent("Tux-Clicker").build().new_agent()
}

/// Asks, which can take some seconds.
pub fn ask() -> Answer {
    let answer = agent(ANSWER).get(ASK).header("Accept", "application/vnd.github+json").call().and_then(|mut answer| answer.body_mut().with_config().limit(4_000_000).read_to_vec());
    match answer {
        Ok(bytes) => compare(&serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(ureq::Error::StatusCode(404)) => none_there(),
        Err(e) => {
            let (words, reached) = trouble(&e);
            Answer::Trouble(words, reached)
        }
    }
}

/// How many bytes of the file have come.
static HERE: AtomicU64 = AtomicU64::new(0);

/// How much of it has come, of 100.
pub fn progress(file: &Asset) -> u64 {
    (HERE.load(Relaxed) * 100 / file.size).min(100)
}

/// Gets the file of a release. It is the one that was uploaded, or this fails.
pub fn fetch(file: &Asset, to: &mut impl Write) -> Res<()> {
    HERE.store(0, Relaxed);
    let mut answer = match agent(DOWNLOAD).get(&file.url).call() {
        Ok(answer) => answer,
        Err(e) => return failed(trouble(&e).0),
    };
    let mut from = answer.body_mut().with_config().limit(file.size + 1).reader();
    let (mut sum, mut room, mut come) = (Context::new(&SHA256), vec![0; 1 << 16], 0);
    loop {
        let n = match from.read(&mut room) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return failed(say!("The download was cut off: {e}", e = e)),
        };
        come += n as u64;
        if come > file.size {
            break;
        }
        sum.update(&room[..n]);
        to.write_all(&room[..n])?;
        HERE.store(come, Relaxed);
    }
    let sum: String = sum.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if come != file.size || sum != file.sha256 {
        return failed("What came isn't the file of the release, so it was thrown away.");
    }
    Ok(())
}

/// What to say about it, and whether GitHub was reached.
fn trouble(e: &ureq::Error) -> (Words, bool) {
    match e {
        ureq::Error::StatusCode(403 | 429) => (later!("GitHub doesn't answer more questions from your network right now. Try again later.").into(), true),
        ureq::Error::StatusCode(code) => (say!("GitHub has a problem (error {code}). Try again later.", code = code), true),
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => (later!("A secure connection to GitHub couldn't be made. Check the PC's date and time, and whether this network has a sign-in page.").into(), false),
        ureq::Error::Io(e) if e.get_ref().is_some_and(|inside| inside.is::<rustls::Error>()) => {
            (later!("A secure connection to GitHub couldn't be made. Check the PC's date and time, and whether this network has a sign-in page.").into(), false)
        }
        _ => (later!("GitHub couldn't be reached. Is the PC online?").into(), false),
    }
}

// ---- by itself ----

const ASKED: &str = "updates-asked";
const FOUND: &str = "updates-found";
const DAY: i64 = 24 * 3600;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64)
}

/// Whether a day has gone by since GitHub was asked last.
pub fn due(kept: &Kept, now: i64) -> bool {
    let asked = kept.number(ASKED, 0);
    !(now - DAY < asked && asked <= now) // one in the future comes from a wrong clock
}

/// Keeps the answer for the next start. Where GitHub couldn't be reached, it is asked again soon.
pub fn remember(kept: &mut Kept, answer: &Answer, now: i64) {
    if !matches!(answer, Answer::Trouble(_, false)) {
        kept.set(ASKED, now);
    }
    match answer {
        Answer::Newer(one) => kept.set(FOUND, format!("{} {} {}", one.version, one.day, one.page)),
        Answer::Nothing(_) => kept.set(FOUND, ""),
        Answer::Trouble(..) => {}
    }
}

/// A newer version that was found before, as long as it still is one.
pub fn known(kept: &Kept) -> Option<Release> {
    let mut parts = kept.get(FOUND).split(' ');
    let (version, day, page) = (parts.next()?, parts.next()?, parts.next()?);
    let newer = number(version)? > number(VERSION)? && ours(page);
    newer.then(|| Release { version: version.into(), day: day.into(), page: page.into(), file: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::hold;
    use serde_json::json;

    fn release(tag: &str, prerelease: bool) -> Value {
        json!({"tag_name": tag, "draft": false, "prerelease": prerelease, "published_at": "2026-12-31T10:00:00Z", "html_url": format!("{PAGE}/tag/{tag}")})
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(["v0.50", "0.50.0", "0.51-beta.2", "V1", "1.2.3", "preview", "1.2.3.4", ""].map(number), [Some([0, 50, 0]), Some([0, 50, 0]), Some([0, 51, 0]), Some([1, 0, 0]), Some([1, 2, 3]), None, None, None]);
        assert_eq!(["1.01", "1.0.1", "v1.09", "1.00", "1.10", "1.0.10"].map(number), [[1, 0, 1], [1, 0, 1], [1, 0, 9], [1, 0, 0], [1, 10, 0], [1, 0, 10]].map(Some));
        assert!(["1.0", "1.01", "1.02", "1.0.10", "1.1", "1.1.1", "1.2", "1.10", "2.0"].is_sorted_by_key(|name| number(name)));
        assert!(number("0.100") > number("0.51") && number("1.0") > number("0.100"));
        assert_eq!([[0, 50, 0], [0, 50, 1], [1, 0, 1], [1, 0, 10], [1, 1, 0]].map(written), ["0.50", "0.50.1", "1.01", "1.0.10", "1.1"]);
        assert_eq!(number(VERSION), number(env!("CARGO_PKG_VERSION")));
        assert_eq!(number(VERSION).map(written).as_deref(), Some(VERSION));
    }

    #[test]
    fn a_pre_release_counts_before_1_0_and_not_after_it() {
        let all = [release("v0.51", true), release("v0.59", true), release("notes", false), release("v0.52", false)];
        assert_eq!(newest(&all, [0, 50, 0]).unwrap().1.version, "0.59");
        assert_eq!(newest(&all, [1, 0, 0]).unwrap().1.version, "0.52");
        let mut draft = release("v3.0", false);
        draft["draft"] = true.into();
        let mut elsewhere = release("v2.0", false);
        elsewhere["html_url"] = format!("{PAGE}.example.org/").into();
        assert_eq!(newest(&[draft, elsewhere], [0, 50, 0]).unwrap().1, Release { version: "2.0".into(), day: "2026-12-31".into(), page: PAGE.into(), file: None });
    }

    #[test]
    fn only_a_file_that_can_be_checked_is_taken() {
        let url = format!("{FILES}v0.51/Tux_Clicker-{ARCH}.AppImage");
        let good = json!({"name": format!("Tux_Clicker-{ARCH}.AppImage"), "state": "uploaded", "size": 5, "digest": format!("sha256:{}", "Ab".repeat(32)), "browser_download_url": url});
        let taken = |changes: Value| {
            let mut one = good.clone();
            changes.as_object().unwrap().iter().for_each(|(name, value)| one[name] = value.clone());
            asset(&json!({"assets": [{"name": "SHA256SUMS"}, one]}))
        };
        assert_eq!(taken(json!({})), Some(Asset { url: url.clone(), size: 5, sha256: "ab".repeat(32) }));
        for wrong in [
            json!({"name": "Tux_Clicker-another.AppImage"}),
            json!({"state": "starter"}),
            json!({"size": 0}),
            json!({"size": LARGEST + 1}),
            json!({"digest": null}),
            json!({"digest": "sha256:ab"}),
            json!({"digest": format!("sha512:{}", "ab".repeat(32))}),
            json!({"browser_download_url": url.replace("JERD-ME", "somebody")}),
            json!({"browser_download_url": url.replace("https:", "http:")}),
        ] {
            assert_eq!(taken(wrong.clone()), None, "{wrong}");
        }
        assert_eq!(asset(&json!({})), None);
    }

    #[test]
    fn each_processor_gets_its_own_file() {
        let names = ["SHA256SUMS", "Tux_Clicker-aarch64.AppImage", "Tux_Clicker-x86_64.AppImage"];
        for (processor, own) in [("aarch64", 1), ("x86_64", 2)] {
            assert_eq!(names.map(|name| is_for(processor, name)), [0, 1, 2].map(|n| n == own));
            assert!(is_for(processor, &format!("Tux_Clicker-{processor}.1.AppImage")));
            assert!(!is_for(processor, &format!("Tux_Clicker-{processor}.AppImage.zsync")));
        }
    }

    #[test]
    fn every_answer_is_understood() {
        assert!(matches!(compare(&json!([release("v999.0", true)])), Answer::Nothing(_)) == (number(VERSION).unwrap()[0] > 0));
        assert!(matches!(compare(&json!([release("v999.0", false)])), Answer::Newer(_)));
        assert!(matches!(compare(&json!([release(VERSION, false)])), Answer::Nothing(w) if w.english().starts_with("You have the newest version")));
        assert!(matches!(compare(&json!([release("0.0.1", false)])), Answer::Nothing(w) if w.english().starts_with("Your version")));
        assert!(matches!(compare(&json!([])), Answer::Nothing(w) if w.english().starts_with("No release was found")));
        assert!(matches!(compare(&json!({"message": "x"})), Answer::Trouble(..)) && matches!(compare(&Value::Null), Answer::Trouble(..)));
    }

    #[test]
    fn it_asks_once_a_day_and_remembers_what_it_found() {
        let kept = Kept::open("no-such-file-for-the-tests");
        let mut kept = hold(&kept);
        assert!(due(&kept, 1_000_000) && known(&kept).is_none());
        let new = Release { version: "999.0".into(), day: "2026-12-31".into(), page: format!("{PAGE}/tag/v999.0"), file: None };
        remember(&mut kept, &Answer::Newer(new.clone()), 1_000_000);
        assert!(!due(&kept, 1_000_000 + DAY - 1) && due(&kept, 1_000_000 + DAY) && due(&kept, 999_999));
        assert_eq!(known(&kept), Some(new));
        remember(&mut kept, &Answer::Trouble("x".into(), false), 2_000_000);
        assert!(due(&kept, 2_000_000) && known(&kept).is_some());
        remember(&mut kept, &Answer::Nothing("x".into()), 2_000_000);
        assert!(!due(&kept, 2_000_001) && known(&kept).is_none());
        for old in ["0.0.1 2020-01-01 https://github.com/JERD-ME/Tux-Clicker/releases/x", "999.0 2020-01-01 https://example.org/"] {
            kept.set(FOUND, old);
            assert_eq!(known(&kept), None);
        }
    }
}
