//! Brings the files in languages/ up to date with the texts in the code, and shows how far each one is. The way it works is that of Tux Crew.
//!
//! The files are ordinary .po files, which Poedit, Lokalize or Weblate can open. In the code, a text to translate stands in tr!, trn!, say! or later!, or
//! is what failed() or refused() says.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{Res, fail, here};

const CALLS: [&str; 6] = ["trn!(", "tr!(", "say!(", "later!(", "failed(", "refused("];

/// An English text, the form for several or nothing, and the file where it is used first.
struct Text {
    one: String,
    several: String,
    place: String,
}

/// What a file says about one text: the remarks of the translator, and the forms.
type Done = HashMap<String, (Vec<String>, Vec<String>)>;

/// \n is a new line, and so on.
fn plain(text: &str) -> String {
    let (mut out, mut letters) = (String::new(), text.chars());
    while let Some(letter) = letters.next() {
        out.push(match letter {
            '\\' => match letters.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                other => other.unwrap_or('\\'),
            },
            _ => letter,
        });
    }
    out
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t"))
}

/// The text in quotes at the beginning of this, as it is written, and what follows.
fn literal(code: &str) -> Option<(&str, &str)> {
    let inside = code.strip_prefix('"')?;
    let mut after = false; // after a backslash, which takes the next letter with it
    let end = inside.find(|letter| {
        let ends = letter == '"' && !after;
        after = letter == '\\' && !after;
        ends
    })?;
    Some((&inside[..end], &inside[end + 1..]))
}

/// All texts to translate in the code of one file, with the form for several.
fn texts(code: &str) -> Vec<(String, String)> {
    let code: String = code.split("#[cfg(test)]\nmod tests").next().unwrap_or_default().lines().filter(|line| !line.trim_start().starts_with("//")).map(|line| format!("{line}\n")).collect();
    let (mut found, mut rest, mut before) = (vec![], code.as_str(), ' ');
    while let Some(letter) = rest.chars().next() {
        let call = CALLS.iter().find(|call| rest.starts_with(**call)).filter(|_| !before.is_alphanumeric() && before != '_');
        if let Some((call, (one, after))) = call.and_then(|call| Some((*call, literal(rest[call.len()..].trim_start())?))) {
            let second = after.trim_start().strip_prefix(',').and_then(|after| literal(after.trim_start()));
            found.push((plain(one), if call == "trn!(" { plain(second.unwrap_or_default().0) } else { String::new() }));
            (rest, before) = (second.map_or(after, |(_, after)| after), '"');
        } else {
            (rest, before) = (&rest[letter.len_utf8()..], letter);
        }
    }
    found
}

fn sources(folder: &Path, all: &mut Vec<PathBuf>) -> Res<()> {
    for one in fs::read_dir(folder)? {
        let path = one?.path();
        if path.is_dir() {
            sources(&path, all)?;
        } else if path.extension().is_some_and(|end| end == "rs") {
            all.push(path);
        }
    }
    Ok(())
}

fn collect() -> Res<Vec<Text>> {
    let (mut files, mut all) = (vec![], Vec::<Text>::new());
    sources(&here().join("src"), &mut files)?;
    files.sort();
    for path in files {
        let place = path.strip_prefix(here())?.display().to_string();
        for (one, several) in texts(&fs::read_to_string(&path)?) {
            if !one.is_empty() && !all.iter().any(|text| text.one == one) {
                all.push(Text { one, several, place: place.clone() });
            }
        }
    }
    Ok(all)
}

/// The head of a file, and what it says about every text.
fn read(text: &str) -> (String, Done) {
    let (mut head, mut done) = (String::new(), Done::new());
    let mut blocks: Vec<Vec<&str>> = vec![vec![]];
    for line in text.trim().lines() {
        if line.trim().is_empty() {
            blocks.push(vec![]);
        } else if let Some(block) = blocks.last_mut() {
            block.push(line);
        }
    }
    for block in blocks.iter().filter(|block| !block.is_empty()) {
        let (mut parts, mut key) = (Vec::<(&str, String)>::new(), "");
        for line in block {
            let Some((name, text)) = line.trim_end().strip_suffix('"').and_then(|line| line.split_once('"')) else { continue };
            let name = name.trim_end();
            if !matches!(name, "" | "msgid" | "msgid_plural" | "msgstr") && !name.starts_with("msgstr[") {
                continue;
            }
            key = if name.is_empty() { key } else { name };
            match parts.iter_mut().find(|part| part.0 == key) {
                Some(part) => part.1 += &plain(text),
                None => parts.push((key, plain(text))),
            }
        }
        match parts.iter().find(|part| part.0 == "msgid").map(|part| part.1.clone()) {
            Some(text) if text.is_empty() => head = block.join("\n"),
            Some(text) => {
                let remarks = block.iter().filter(|line| line.starts_with('#') && !line.starts_with("#:")).map(|line| line.to_string()).collect();
                parts.sort();
                done.insert(text, (remarks, parts.into_iter().filter(|part| part.0.starts_with("msgstr")).map(|part| part.1).collect()));
            }
            None => {}
        }
    }
    (head, done)
}

fn written(head: &str, texts: &[Text], done: &Done) -> String {
    let mut out = head.to_string();
    for text in texts {
        let (remarks, forms) = done.get(&text.one).cloned().unwrap_or_default();
        out += "\n\n";
        for remark in remarks {
            out += &format!("{remark}\n");
        }
        out += &format!("#: {}\nmsgid {}\n", text.place, quoted(&text.one));
        out += &if text.several.is_empty() {
            format!("msgstr {}", quoted(if let [only] = &forms[..] { only } else { "" }))
        } else {
            let form = |n: usize| quoted(forms.get(n).map_or("", String::as_str));
            format!("msgid_plural {}\nmsgstr[0] {}\nmsgstr[1] {}", quoted(&text.several), form(0), form(1))
        };
    }
    out + "\n"
}

pub fn work(only_check: bool) -> Res<()> {
    let (texts, mut bad) = (collect()?, vec![]);
    let mut files: Vec<PathBuf> = fs::read_dir(here().join("languages"))?.flatten().map(|one| one.path()).filter(|path| path.extension().is_some_and(|end| end == "po")).collect();
    files.sort();
    for path in files {
        let name = path.file_stem().unwrap_or_default().display().to_string();
        let old = fs::read_to_string(&path)?;
        let (head, done) = read(&old);
        let new = written(&head, &texts, &done);
        if !only_check {
            fs::write(&path, new)?;
        } else if new != old {
            bad.push(format!("{name}.po is out of date: run cargo xtask translate"));
        }
        let ready = |text: &&Text| done.get(&text.one).is_some_and(|(remarks, forms)| forms.iter().all(|form| !form.is_empty()) && !remarks.iter().any(|remark| remark.contains("fuzzy")));
        let ready = texts.iter().filter(ready).count();
        println!("{name}: {ready} of {}", texts.len());
        if ready < texts.len() {
            bad.push(format!("{name}.po lacks {}", texts.len() - ready));
        }
    }
    if bad.is_empty() || !only_check { Ok(()) } else { fail(bad.join("\n")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_texts_in_the_code_are_found() {
        let code = r#"
            // tr!("not this")
            let a = tr!("one \"two\" {n}", n = 3);
            return failed(say!(
                "over two lines\n", e = 1));
            trn!("{n} click", "{n} clicks", 5); failed("no \\");  untr!("nor this"); refused(words); later!("key")
            #[cfg(test)]
"#;
        let both = |one: &str, several: &str| (one.to_string(), several.to_string());
        assert_eq!(texts(code), [both("one \"two\" {n}", ""), both("over two lines\n", ""), both("{n} click", "{n} clicks"), both("no \\", ""), both("key", "")]);
    }

    #[test]
    fn a_file_is_read_and_written_the_same() {
        let text = |one: &str, several: &str| Text { one: one.into(), several: several.into(), place: "src/a.rs".into() };
        let file = "msgid \"\"\nmsgstr \"\"\n\"Language: de\\n\"\n\n# a remark\n#: src/a.rs\nmsgid \"a \\\"b\\\"\"\nmsgstr \"c\\n\"\n\n#: src/a.rs\nmsgid \"{n} click\"\nmsgid_plural \"{n} clicks\"\nmsgstr[0] \"{n} Klick\"\nmsgstr[1] \"{n} Klicks\"\n";
        let (head, done) = read(file);
        assert_eq!(written(&head, &[text("a \"b\"", ""), text("{n} click", "{n} clicks")], &done), file);
        assert_eq!(done["a \"b\""], (vec!["# a remark".to_string()], vec!["c\n".to_string()]));
        assert!(written(&head, &[text("new", "")], &done).ends_with("\n\n#: src/a.rs\nmsgid \"new\"\nmsgstr \"\"\n"));
    }
}
