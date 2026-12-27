//! The texts of the app in other languages. The code holds the English ones: tr() looks for another, and gives the English one when there is none.
//!
//! The translations are in languages/*.po, a format that every translation program knows, and become a part of the program. `cargo xtask translate` puts new texts there.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const FILES: [(&str, &str); 4] = [
    ("de", include_str!("../languages/de.po")),
    ("es", include_str!("../languages/es.po")),
    ("fr", include_str!("../languages/fr.po")),
    ("pt_BR", include_str!("../languages/pt_BR.po")),
];

/// The English text, and its translation or the forms for one and for several.
type Texts = HashMap<String, Vec<String>>;

pub struct Language {
    pub code: &'static str,
    /// In the language itself.
    pub name: String,
    /// By a person who speaks it.
    pub reviewed: bool,
    /// Whether 0 counts as one, as in French.
    none_is_one: bool,
    texts: Texts,
}

/// Its place among the languages. 0: English.
static NOW: AtomicUsize = AtomicUsize::new(0);

/// Looks for the translation of a text that stands here. With values, it fills them in: tr!("{n} of {all}", n = 1, all = 4).
#[macro_export]
macro_rules! tr {
    ($text:literal) => { $crate::words::tr($text) };
    ($text:literal, $($name:ident = $value:expr),+ $(,)?) => { $crate::words::fill($crate::words::tr($text), &[$((stringify!($name), &$value.to_string())),+]) };
}

/// For what is counted: the text for one, that for several, and the number, which is {n}.
#[macro_export]
macro_rules! trn {
    ($one:literal, $several:literal, $n:expr) => { $crate::words::counted($one, $several, $n) };
}

/// A text that is looked up later, when it shows.
#[macro_export]
macro_rules! later {
    ($text:literal) => { $text };
}

/// A text with values that is looked up when it shows, such as an error.
#[macro_export]
macro_rules! say {
    ($text:literal, $($name:ident = $value:expr),+ $(,)?) => { $crate::words::Words::new($text, vec![$((stringify!($name), $value.to_string())),+]) };
}

/// Like println!, which would end the app as soon as nobody reads that any more, such as after the terminal was closed.
#[macro_export]
macro_rules! print_out {
    ($($words:tt)*) => { let _ = std::io::Write::write_fmt(&mut std::io::stdout(), format_args!("{}\n", format_args!($($words)*))); };
}

/// The same for what went wrong.
#[macro_export]
macro_rules! print_error {
    ($($words:tt)*) => { let _ = std::io::Write::write_fmt(&mut std::io::stderr(), format_args!("{}\n", format_args!($($words)*))); };
}

/// Something to tell the user. It is kept in English and shown in their language, so the reports stay readable for whoever helps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    text: Cow<'static, str>,
    values: Vec<(&'static str, String)>,
}

impl Words {
    pub fn new(text: &'static str, values: Vec<(&'static str, String)>) -> Words {
        Words { text: text.into(), values }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Words::default();
    }

    fn filled(&self, text: &str) -> String {
        fill(text, &self.values.iter().map(|(name, value)| (*name, value.as_str())).collect::<Vec<_>>())
    }

    pub fn english(&self) -> String {
        self.filled(&self.text)
    }
}

impl fmt::Display for Words {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.filled(tr(&self.text)))
    }
}

impl From<&'static str> for Words {
    fn from(text: &'static str) -> Words {
        Words { text: text.into(), values: vec![] }
    }
}

/// What the system says, in whatever language it does.
impl From<String> for Words {
    fn from(text: String) -> Words {
        Words { text: text.into(), values: vec![] }
    }
}

// ---- the files ----

/// The text between the quotes of a line.
fn unquoted(line: &str) -> String {
    let inside = line.trim().strip_prefix('"').and_then(|l| l.strip_suffix('"')).unwrap_or("");
    let (mut out, mut rest) = (String::new(), inside.chars());
    while let Some(c) = rest.next() {
        match (c, if c == '\\' { rest.next() } else { None }) {
            ('\\', Some('n')) => out.push('\n'),
            ('\\', Some('t')) => out.push('\t'),
            ('\\', Some(other)) => out.push(other),
            _ => out.push(c),
        }
    }
    out
}

/// The head and the texts of a file. What is marked as unsure or not translated yet is left out.
fn read(file: &str) -> (String, Texts) {
    let (mut head, mut texts) = (String::new(), Texts::new());
    for block in file.split("\n\n") {
        let mut parts: Vec<(&str, String)> = vec![];
        for line in block.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
            if line.starts_with('"') {
                if let Some(last) = parts.last_mut() {
                    last.1 += &unquoted(line);
                }
            } else if let Some((name, text)) = line.split_once(' ') {
                parts.push((name, unquoted(text)));
            }
        }
        let Some(text) = parts.iter().find(|p| p.0 == "msgid").map(|p| p.1.clone()) else { continue };
        let forms: Vec<String> = parts.into_iter().filter(|p| p.0.starts_with("msgstr")).map(|p| p.1).collect();
        if text.is_empty() {
            head = forms.concat();
        } else if !forms.is_empty() && forms.iter().all(|f| !f.is_empty()) && !block.lines().any(|l| l.starts_with("#,") && l.contains("fuzzy")) {
            texts.insert(text, forms);
        }
    }
    (head, texts)
}

/// English first, and the others by their names.
pub fn languages() -> &'static [Language] {
    static ALL: OnceLock<Vec<Language>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut others: Vec<Language> = FILES
            .iter()
            .map(|(code, file)| {
                let (head, texts) = read(file);
                let entry = |name: &str| head.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(": ")).unwrap_or_default().to_string();
                Language { code, name: entry("Language-Name"), reviewed: entry("X-Reviewed") == "yes", none_is_one: entry("Plural-Forms").contains("n > 1"), texts }
            })
            .collect();
        others.sort_by(|a, b| a.name.cmp(&b.name));
        others.insert(0, Language { code: "en", name: "English".into(), reviewed: true, none_is_one: false, texts: Texts::new() });
        others
    })
}

/// The place of the language that is in use.
pub fn now() -> usize {
    NOW.load(Relaxed)
}

/// Everything that shows is written in this language from now on. One that isn't there is taken for English.
pub fn choose(code: &str) {
    NOW.store(languages().iter().position(|one| one.code == code).unwrap_or(0), Relaxed);
}

fn language() -> &'static Language {
    &languages()[now()]
}

// ---- looking up ----

impl Language {
    fn tr<'a>(&'a self, text: &'a str) -> &'a str {
        self.texts.get(text).map_or(text, |forms| &forms[0])
    }

    fn counted(&self, one: &str, several: &str, n: u64) -> String {
        let is_one = n == 1 || n == 0 && self.none_is_one;
        let text = self.texts.get(one).and_then(|forms| forms.get(!is_one as usize)).map_or(if is_one { one } else { several }, String::as_str);
        fill(text, &[("n", &self.thousands(n))])
    }

    /// Such as 1,234,567 in English.
    fn thousands(&self, n: u64) -> String {
        let sign = match self.code {
            "en" => ',',
            "fr" => '\u{a0}',
            _ => '.',
        };
        let digits = n.to_string();
        let mut out = String::new();
        for (place, digit) in digits.chars().enumerate() {
            if place > 0 && (digits.len() - place).is_multiple_of(3) {
                out.push(sign);
            }
            out.push(digit);
        }
        out
    }

    fn decimal(&self, number: String) -> String {
        if self.code == "en" { number } else { number.replace('.', ",") }
    }
}

pub fn tr(text: &str) -> &str {
    language().tr(text)
}

pub fn counted(one: &str, several: &str, n: u64) -> String {
    language().counted(one, several, n)
}

pub fn thousands(n: u64) -> String {
    language().thousands(n)
}

/// Such as 2.5, which is 2,5 in most languages.
pub fn decimal(number: String) -> String {
    language().decimal(number)
}

/// Puts the values in the places of their names, such as {name}.
pub fn fill(text: &str, values: &[(&str, &str)]) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, after)) = rest.split_once('{') {
        out += before;
        match after.split_once('}').and_then(|(name, end)| Some((values.iter().find(|v| v.0 == name)?.1, end))) {
            Some((value, end)) => {
                out += value;
                rest = end;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::font_has;

    fn names(text: &str) -> Vec<&str> {
        let mut all: Vec<&str> = text.split('{').skip(1).filter_map(|part| Some(part.split_once('}')?.0)).collect();
        all.sort();
        all.dedup();
        all
    }

    fn of(code: &str) -> &'static Language {
        languages().iter().find(|one| one.code == code).unwrap()
    }

    #[test]
    fn every_translation_has_the_places_and_letters_that_it_needs() {
        assert_eq!(languages().iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["English", "Deutsch", "Español", "Français", "Português (Brasil)"]);
        let all = of("de").texts.len();
        assert!(all > 200, "{all}");
        for one in &languages()[1..] {
            assert_eq!(one.texts.len(), all, "{} lacks something", one.code);
            for (english, forms) in &one.texts {
                for form in forms {
                    assert_eq!(names(form), names(english), "{}: {english}", one.code);
                    assert!(form.chars().chain(form.to_uppercase().chars()).all(|c| c == '\n' || font_has(c)), "{}: the font lacks a letter of {form}", one.code);
                    assert_eq!((form.starts_with(' '), form.ends_with(' ')), (english.starts_with(' '), english.ends_with(' ')), "{}: {english}", one.code);
                }
            }
        }
    }

    #[test]
    fn values_are_filled_in_once() {
        assert_eq!(fill("{a} and {b}, {a} {c} {", &[("a", "{b}"), ("b", "2")]), "{b} and 2, {b} {c} {");
        assert_eq!(tr!("{n} of {all}", n = 1, all = "x"), "1 of x");
    }

    #[test]
    fn numbers_are_written_as_the_language_does() {
        assert_eq!([0, 999, 1000, 1234567].map(|n| of("en").thousands(n)), ["0", "999", "1,000", "1,234,567"]);
        assert_eq!(["de", "fr", "pt_BR"].map(|code| of(code).thousands(12345)), ["12.345", "12\u{a0}345", "12.345"]);
        assert_eq!((of("en").decimal("2.5".into()), of("es").decimal("2.5".into())), ("2.5".into(), "2,5".into()));
        assert_eq!([0, 1, 2].map(|n| of("en").counted("{n} thing", "{n} things", n)), ["0 things", "1 thing", "2 things"]);
        assert!(of("fr").none_is_one && of("pt_BR").none_is_one && !of("de").none_is_one && !of("es").none_is_one);
    }

    #[test]
    fn an_error_is_kept_in_english() {
        let words = say!("KDE Plasma can't listen for {key}.", key = "F6");
        assert_eq!((words.english().as_str(), of("de").tr(&words.text) == words.text), ("KDE Plasma can't listen for F6.", false));
        assert!(Words::default().is_empty() && Words::from("a {b}").to_string() == "a {b}");
    }
}
