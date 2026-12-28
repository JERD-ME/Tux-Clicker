//! What the user's own desktop looks like, as far as an app can find out: light or dark, its colors, its font, and whether things may move.
//!
//! KDE Plasma: from its files. The colors are written there, or only the name of a scheme. GNOME and its relatives, Xfce and others: whether it is dark
//! and the accent come from the portal, which is the way that is meant for apps, and the rest from the settings and the theme of the desktop. LXQt: from
//! its file. A desktop that says nothing gets neutral light colors.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zbus::zvariant::{OwnedValue, Value};

use crate::base::{Msg, Post, Res};
use crate::bus::Bus;
use crate::settings::{folder, home, read};

const PORTAL: (&str, &str, &str) = ("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings");
const PATIENCE: Duration = Duration::from_secs(2);
// what GNOME shows for the names in its settings
const ACCENTS: [(&str, u32); 9] = [
    ("blue", 0x3584e4),
    ("teal", 0x2190a4),
    ("green", 0x3a944a),
    ("yellow", 0xc88800),
    ("orange", 0xed5b00),
    ("red", 0xe62d42),
    ("pink", 0xd56199),
    ("purple", 0x9141ac),
    ("slate", 0x6f8396),
];

/// The colors of a theme that words can be read on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub window: u32,
    pub words: u32,
    pub base: u32,
    pub text: u32,
    pub accent: Option<u32>,
}

/// A font on this system: the file, and which one of those in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub path: PathBuf,
    pub index: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Desk {
    pub dark: bool,
    pub accent: Option<u32>,
    pub colors: Option<Colors>,
    /// The usual letters, and the heavier ones for titles.
    pub fonts: Vec<Place>,
    /// 0: not known.
    pub points: f64,
    /// Whoever uses it wants no animations.
    pub still: bool,
}

// ---- colors ----

/// How bright a color is to the eye, from 0 to 1.
pub fn light_of(color: u32) -> f64 {
    let part = |shift: u32| {
        let c = (color >> shift & 0xff) as f64 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
}

/// 1 is none, 21 is black on white. Text needs 4.5.
pub fn contrast(one: u32, two: u32) -> f64 {
    let (a, b) = (light_of(one), light_of(two));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// "#3584e4" or "#fff".
fn hex(text: &str) -> Option<u32> {
    let digits = text.trim().strip_prefix('#')?;
    match digits.len() {
        6 => u32::from_str_radix(digits, 16).ok(),
        3 => u32::from_str_radix(&digits.chars().flat_map(|c| [c, c]).collect::<String>(), 16).ok(),
        _ => None,
    }
}

/// "239,240,241", as KDE writes it.
fn decimal(text: &str) -> Option<u32> {
    let parts: Vec<u32> = text.split(',').take(3).map_while(|p| p.trim().parse::<u8>().ok()).map(u32::from).collect();
    (parts.len() == 3).then(|| parts[0] << 16 | parts[1] << 8 | parts[2])
}

/// The colors of a theme, if they are all there and words can be read on them. Words are written on the window and on boxes, so boxes get the color of the
/// window where the one is dark and the other is light.
fn whole(window: Option<u32>, words: Option<u32>, base: Option<u32>, text: Option<u32>, accent: Option<u32>) -> Option<Colors> {
    let (window, words) = (window?, words?);
    let base = base.unwrap_or(window);
    let text = [text, Some(words)].into_iter().flatten().find(|c| contrast(*c, base) >= 4.5)?;
    if contrast(window, words) < 4.5 {
        return None;
    }
    let (base, text) = if contrast(words, base) < 4.5 { (window, words) } else { (base, text) };
    Some(Colors { window, words, base, text, accent })
}

// ---- files and programs ----

/// What a program prints, if it ends well and in time.
pub fn run(mut command: Command, patience: Duration) -> Option<String> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let end = Instant::now() + patience;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return status.success().then_some(out);
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn answer(words: &[&str]) -> String {
    let mut command = Command::new(words[0]);
    command.args(&words[1..]);
    run(command, PATIENCE).unwrap_or_default().trim().trim_matches(['\'', '"']).into()
}

/// What the files say under their headings. The first that has something wins.
#[derive(Default)]
struct Sections(HashMap<(String, String), String>);

impl Sections {
    fn of(files: &[PathBuf]) -> Sections {
        let mut all = HashMap::new();
        for (section, name, value) in files.iter().filter_map(|f| std::fs::read(f).ok()).flat_map(|text| read(&String::from_utf8_lossy(&text))) {
            let name = name.split('[').next().unwrap_or_default().trim().to_string();
            all.entry((section, name)).or_insert(value);
        }
        Sections(all)
    }

    /// A file of settings as KDE and GTK write it: what the user chose, then what comes with the desktop.
    fn file(name: &str) -> Sections {
        let own = folder("XDG_CONFIG_HOME", ".config");
        Sections::of(&[own.join(name), own.join("kdedefaults").join(name), Path::new("/etc/xdg").join(name)])
    }

    fn get(&self, section: &str, name: &str) -> &str {
        self.0.get(&(section.into(), name.into())).map_or("", String::as_str)
    }
}

/// Folders for themes and the like: the user's own, then those of the system.
fn shared(what: &str) -> Vec<PathBuf> {
    let system = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let own = folder("XDG_DATA_HOME", ".local/share");
    std::iter::once(own).chain(system.split(':').filter(|p| p.starts_with('/')).map(PathBuf::from)).map(|p| p.join(what)).collect()
}

fn of_kde(settings: &Sections) -> Option<Colors> {
    let colors = |s: &Sections| {
        let one = |part: &str, name: &str| decimal(s.get(&format!("Colors:{part}"), name));
        whole(one("Window", "BackgroundNormal"), one("Window", "ForegroundNormal"), one("View", "BackgroundNormal"), one("View", "ForegroundNormal"), one("Selection", "BackgroundNormal"))
    };
    // what was never changed isn't in any file
    let name = Some(settings.get("General", "ColorScheme")).filter(|n| !n.is_empty()).unwrap_or("BreezeLight");
    colors(settings).or_else(|| {
        let files: Vec<PathBuf> = shared("color-schemes").iter().map(|place| place.join(format!("{name}.colors"))).collect();
        if name.contains('/') { None } else { colors(&Sections::of(&files)) }
    })
}

/// The colors that a style sheet of GTK gives names to.
fn of_css(css: &str) -> Option<Colors> {
    let mut found = HashMap::new();
    for line in css.split(';') {
        if let Some((_, rest)) = line.rsplit_once("@define-color")
            && let Some((name, value)) = rest.trim().split_once(char::is_whitespace)
            && let Some(color) = hex(value)
        {
            found.insert(name.to_string(), color);
        }
    }
    let one = |name: &str| found.get(name).copied();
    whole(one("theme_bg_color"), one("theme_fg_color"), one("theme_base_color"), one("theme_text_color"), one("theme_selected_bg_color"))
}

/// The colors in the files of a GTK theme. The one that GTK brings along has none.
fn of_theme(name: &str, dark: Option<bool>) -> Option<Colors> {
    if name.is_empty() || name.starts_with('.') || name.contains('/') {
        return None;
    }
    let files: &[&str] = if dark == Some(true) { &["gtk-dark.css", "gtk.css"] } else { &["gtk.css"] };
    let places: Vec<PathBuf> = std::iter::once(home().join(".themes")).chain(shared("themes")).collect();
    files.iter().flat_map(|file| places.iter().map(move |place| place.join(name).join("gtk-3.0").join(file))).find_map(|path| {
        let colors = of_css(&String::from_utf8_lossy(&std::fs::read(path).ok()?))?;
        dark.is_none_or(|dark| dark == is_dark(&colors)).then_some(colors)
    })
}

fn is_dark(colors: &Colors) -> bool {
    light_of(colors.window) < light_of(colors.words)
}

// ---- the portal ----

/// What the portal says about the look. None: nothing, or there is nobody to ask.
struct Portal(Option<Bus>);

impl Portal {
    /// Older portals only know the second way to ask.
    fn ask(&self, key: &str) -> Option<OwnedValue> {
        let bus = self.0.as_ref()?;
        ["ReadOne", "Read"].iter().find_map(|method| bus.call(PORTAL.0, PORTAL.1, PORTAL.2, method, &("org.freedesktop.appearance", key)).ok()?.body().deserialize::<OwnedValue>().ok())
    }

    fn dark(&self) -> Option<bool> {
        let value = self.ask("color-scheme")?;
        match inside(&value) {
            Value::U32(1) => Some(true),
            Value::U32(2) => Some(false),
            _ => None,
        }
    }

    fn still(&self) -> bool {
        self.ask("reduced-motion").is_some_and(|value| matches!(inside(&value), Value::U32(1)))
    }

    fn accent(&self) -> Option<u32> {
        let value = self.ask("accent-color")?;
        let Value::Structure(parts) = inside(&value) else { return None };
        let parts: Vec<f64> = parts.fields().iter().filter_map(|v| if let Value::F64(n) = v { Some(*n) } else { None }).filter(|n| (0.0..=1.0).contains(n)).collect();
        (parts.len() == 3).then(|| parts.iter().fold(0, |all, n| all << 8 | (n * 255.0).round() as u32))
    }
}

/// The older way packs the answer twice.
fn inside<'v>(value: &'v Value<'v>) -> &'v Value<'v> {
    let mut value = value;
    while let Value::Value(inner) = value {
        value = inner;
    }
    value
}

// ---- the font ----

/// The name and the size of "Ubuntu,11,-1,5", as Qt writes it, or of "Cantarell Bold 11", as GTK does.
fn letters(value: &str) -> (String, f64) {
    const WEIGHTS: [&str; 20] = [
        "thin", "light", "book", "regular", "medium", "bold", "semibold", "demibold", "extrabold", "ultrabold", "heavy", "black", "normal", "roman", "oblique", "italic", "condensed", "expanded", "semilight", "extralight",
    ];
    let value = value.trim().trim_matches(['\'', '"']);
    let fits = |points: f64| if (5.0..=72.0).contains(&points) { points } else { 0.0 };
    let mut parts = value.split(',');
    if let (Some(name), Some(Ok(points))) = (parts.next(), parts.next().map(|n| n.trim().parse::<f64>())) {
        return (name.trim().into(), fits(points));
    }
    let mut words: Vec<&str> = value.split_whitespace().take_while(|w| !w.starts_with(['@', '#'])).collect();
    let points = words.last().and_then(|w| w.parse::<f64>().ok());
    if points.is_some() {
        words.pop();
    }
    while words.len() > 1 && WEIGHTS.contains(&words[words.len() - 1].to_lowercase().replace('-', "").as_str()) {
        words.pop();
    }
    (words.join(" ").split(',').next().unwrap_or_default().trim().into(), fits(points.unwrap_or(0.0)))
}

/// Where the letters of this name are. Systems without the program for that are searched for a few usual ones.
fn places(name: &str) -> Vec<Place> {
    let name: String = name.chars().filter(|c| !matches!(c, ':' | '-' | '\\' | ',' | '=')).collect();
    let find = |weight: u32| {
        let said = answer(&["fc-match", "-f", "%{file}\n%{index}", &format!("{}:slant=0:weight={weight}", if name.is_empty() { "sans-serif" } else { &name })]);
        let (path, index) = said.split_once('\n')?;
        // the upper half of the number is a weight that has a name in a font with all weights
        (path.starts_with('/')).then(|| Place { path: path.into(), index: index.parse::<u32>().unwrap_or(0) & 0xffff })
    };
    if let (Some(usual), Some(heavy)) = (find(80), find(180)) {
        return vec![usual, heavy];
    }
    for (usual, heavy) in [("NotoSans-Regular", "NotoSans-Bold"), ("DejaVuSans", "DejaVuSans-Bold"), ("LiberationSans-Regular", "LiberationSans-Bold")] {
        let look = |name: &str| shared("fonts").iter().find_map(|place| search(place, &format!("{name}.ttf"), 5)).map(|path| Place { path, index: 0 });
        if let Some(usual) = look(usual) {
            return vec![usual.clone(), look(heavy).unwrap_or(usual)];
        }
    }
    vec![]
}

fn search(place: &Path, name: &str, deep: u8) -> Option<PathBuf> {
    let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) = std::fs::read_dir(place).ok()?.flatten().map(|e| e.path()).partition(|p| p.is_dir());
    files.into_iter().find(|p| p.file_name().is_some_and(|n| n == name)).or_else(|| if deep > 0 { folders.iter().find_map(|f| search(f, name, deep - 1)) } else { None })
}

// ---- all of it ----

/// Asks the desktop. It can take a moment, so this isn't for the thread of the window.
pub fn ask() -> Desk {
    let names: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().split(':').map(String::from).collect();
    let is = |name: &str| names.iter().any(|n| n == name);
    let gnome = ["GNOME", "UNITY", "BUDGIE", "PANTHEON", "COSMIC", "DEEPIN", "DDE", "UKUI", "X-CINNAMON", "MATE"].iter().any(|n| is(n));
    let schema = if is("X-CINNAMON") { "org.cinnamon.desktop.interface" } else if is("MATE") { "org.mate.interface" } else { "org.gnome.desktop.interface" };
    let setting = |key: &str| answer(&["gsettings", "get", schema, key]);
    let gtk = Sections::file("gtk-3.0/settings.ini");
    let of_gtk = |key: &str, name: &str, xfce: &str| {
        if is("XFCE") {
            return answer(&["xfconf-query", "-c", "xsettings", "-p", xfce]);
        }
        let file = gtk.get("Settings", name).to_string();
        if !gnome && !file.is_empty() {
            return file;
        }
        Some(setting(key)).filter(|s| !s.is_empty()).unwrap_or(file)
    };

    let kde = if is("KDE") { Sections::file("kdeglobals") } else { Sections::default() };
    let lxqt = if is("LXQT") { Sections::file("lxqt/lxqt.conf") } else { Sections::default() };
    let own = |name: &str| hex(lxqt.get("Palette", name));
    let mut colors = whole(own("window_color"), own("window_text_color"), own("base_color"), own("text_color"), own("highlight_color")).or_else(|| if is("KDE") { of_kde(&kde) } else { None });
    let (mut dark, mut accent, mut still) = (None, None, false);
    if colors.is_none() {
        let portal = Portal(Bus::patient(PATIENCE).ok());
        (dark, accent, still) = (portal.dark(), portal.accent(), portal.still());
        let name = of_gtk("gtk-theme", "gtk-theme-name", "/Net/ThemeName");
        if dark.is_none() && gnome {
            dark = match setting("color-scheme").as_str() {
                "prefer-dark" => Some(true),
                "prefer-light" => Some(false),
                _ => None,
            };
        }
        let lower = name.to_lowercase();
        if dark.is_none() && lower.contains("dark") && !lower.contains("darker") {
            dark = Some(true);
        }
        colors = of_theme(name.split(':').next().unwrap_or_default(), dark);
        if accent.is_none() && gnome {
            let said = setting("accent-color");
            accent = ACCENTS.iter().find(|a| a.0 == said).map(|a| a.1);
        }
    }

    still |= if is("KDE") {
        kde.get("KDE", "AnimationDurationFactor").parse() == Ok(0.0)
    } else {
        matches!(of_gtk("enable-animations", "gtk-enable-animations", "/Gtk/EnableAnimations").as_str(), "false" | "0")
    };

    let kde_font = if is("KDE") { Some(kde.get("General", "font")).filter(|f| !f.is_empty()).unwrap_or("Noto Sans,10") } else { "" };
    let said = [lxqt.get("Qt", "font"), kde_font].into_iter().find(|f| !f.is_empty()).map_or_else(|| of_gtk("font-name", "gtk-font-name", "/Gtk/FontName"), String::from);
    let (name, points) = letters(&said);
    // X11 has one number for the size of everything. Elsewhere GNOME keeps that of the letters for itself
    let larger = if gnome && crate::system::wayland() { setting("text-scaling-factor").parse::<f64>().unwrap_or(1.0).clamp(0.5, 3.0) } else { 1.0 };
    Desk { dark: colors.as_ref().map_or(dark == Some(true), is_dark), accent: accent.or(colors.and_then(|c| c.accent)), colors, fonts: places(&name), points: points * larger, still }
}

/// Asks in a thread of its own, and tells the window.
pub fn ask_for(post: Post) {
    let _ = std::thread::Builder::new().name("desk".into()).spawn(move || post.send(Msg::Desk(Box::new(ask()))));
}

/// Tells the window whenever the desktop says that it has turned dark, light or into another color. Not every desktop says so.
pub fn watch(post: Post) {
    let _ = std::thread::Builder::new().name("look".into()).spawn(move || -> Res<()> {
        let bus = Bus::new()?;
        bus.listen(&format!("type='signal',interface='{}',member='SettingChanged',path='{}'", PORTAL.2, PORTAL.1))?;
        loop {
            bus.next(None)?;
            while bus.next(Some(Duration::from_millis(300)))?.is_some() {} // the desktop often says the same in several ways at once
            post.send(Msg::Desk(Box::new(ask())));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_of_every_desktop_are_read() {
        assert_eq!(letters("Noto Sans,10,-1,5,50,0,0,0,0,0"), ("Noto Sans".into(), 10.0));
        assert_eq!(letters("'Cantarell Bold 11'"), ("Cantarell".into(), 11.0));
        assert_eq!(letters("Adwaita Sans 11 @wght=500"), ("Adwaita Sans".into(), 11.0));
        assert_eq!(letters("Sans"), ("Sans".into(), 0.0));
        assert_eq!(letters(""), (String::new(), 0.0));
    }

    #[test]
    fn colors_of_every_desktop_are_read() {
        assert_eq!((hex("#3584e4"), hex("#fa0"), hex("red")), (Some(0x3584e4), Some(0xffaa00), None));
        assert_eq!((decimal("239,240,241"), decimal("1, 2"), decimal("1,2,300")), (Some(0xeff0f1), None, None));
        let css = "/* a */ @define-color theme_bg_color #353535;\n@define-color theme_fg_color #eee;\n@define-color theme_base_color #2d2d2d;@define-color other shade(#fff, 2);";
        let colors = of_css(css).unwrap();
        assert_eq!((colors.window, colors.words, colors.base, colors.text), (0x353535, 0xeeeeee, 0x2d2d2d, 0xeeeeee));
        assert!(is_dark(&colors));
        assert!(whole(Some(0x808080), Some(0x909090), None, None, None).is_none(), "nobody can read that");
        // a dark window with white boxes: words are written on both
        let mixed = whole(Some(0x202020), Some(0xffffff), Some(0xffffff), Some(0), None).unwrap();
        assert_eq!((mixed.base, mixed.text), (0x202020, 0xffffff));
    }

    #[test]
    fn a_program_that_hangs_is_ended() {
        let mut slow = Command::new("sleep");
        slow.arg("5");
        let start = Instant::now();
        assert!(run(slow, Duration::from_millis(50)).is_none() && start.elapsed() < Duration::from_secs(1));
        assert_eq!(answer(&["echo", "'a b'"]), "a b");
        assert_eq!(answer(&["no-such-program-here"]), "");
    }
}
