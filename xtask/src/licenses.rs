//! Writes assets/licenses.txt, which the app shows: the licenses of everything in the program. To be run after a change of Cargo.lock. It needs the source of
//! all crates, which cargo has, and the documentation of Rust and musl.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::{Res, cargo, fail, here, said};

const TARGET: &str = "x86_64-unknown-linux-musl";
const MUSL: &str = "/usr/share/doc/musl/copyright";
const MIT: &str = r#"Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."#;

struct Crate {
    name: String,
    version: String,
    license: String,
    folder: PathBuf,
    authors: Vec<String>,
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// The crates whose code is in the program, not those that only help to build it.
fn in_program() -> Res<Vec<Crate>> {
    let data: Value = serde_json::from_str(&said(cargo().args(["metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET]))?)?;
    let one = |all: &Value, id: &Value| list(all).find(|one| one["id"] == *id).cloned().ok_or_else(|| format!("cargo says nothing about {id}"));
    let root = &data["resolve"]["root"];
    let (mut todo, mut seen, mut found) = (vec![root.clone()], HashSet::new(), vec![]);
    while let Some(id) = todo.pop() {
        let package = one(&data["packages"], &id)?;
        let helps = list(&package["targets"]).any(|target| list(&target["kind"]).any(|kind| kind == "proc-macro"));
        if helps || !seen.insert(id.to_string()) {
            continue;
        }
        let node = one(&data["resolve"]["nodes"], &id)?;
        todo.extend(list(&node["deps"]).filter(|needed| list(&needed["dep_kinds"]).any(|kind| kind["kind"].is_null())).map(|needed| needed["pkg"].clone()));
        if id != *root {
            let text = |name: &str| package[name].as_str().unwrap_or_default().to_string();
            let folder = Path::new(&text("manifest_path")).parent().unwrap_or(Path::new("")).to_path_buf();
            found.push(Crate { name: text("name"), version: text("version"), license: text("license"), folder, authors: list(&package["authors"]).filter_map(|a| Some(a.as_str()?.to_string())).collect() });
        }
    }
    found.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(found)
}

/// All files in a folder and below it, in their order.
fn files(folder: &Path) -> Res<Vec<PathBuf>> {
    let (mut all, mut todo) = (vec![], vec![folder.to_path_buf()]);
    while let Some(folder) = todo.pop() {
        for one in fs::read_dir(folder)? {
            let path = one?.path();
            if path.is_dir() { todo.push(path) } else { all.push(path) }
        }
    }
    all.sort();
    Ok(all)
}

fn begins(path: &Path, with: &[&str]) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    with.iter().any(|start| name.starts_with(start))
}

/// The text of its license. Where there is a choice, that is the MIT license.
fn texts(one: &Crate) -> Res<Vec<String>> {
    const NAMES: [&str; 7] = ["license", "licence", "unlicense", "unlicence", "copying", "copyright", "notice"];
    let code = |path: &Path| path.extension().is_some_and(|end| end == "rs" || end == "html" || end == "py");
    let mut found: Vec<PathBuf> = files(&one.folder)?.into_iter().filter(|path| begins(path, &NAMES) && !code(path)).collect();
    let choice = one.license.contains("MIT") && !one.license.contains(" AND ");
    let is_mit = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().to_lowercase().contains("mit");
    if choice && found.iter().any(|path| is_mit(path)) {
        found.retain(|path| is_mit(path) || begins(path, &["copyright", "notice"]));
    }
    if !found.is_empty() {
        return found.iter().map(|path| Ok(String::from_utf8_lossy(&fs::read(path)?).trim().to_string())).collect();
    }
    if !choice {
        return fail(format!("{} has no license in its folder", one.name));
    }
    // without the addresses
    let names: Vec<&str> = one.authors.iter().map(|author| author.split('<').next().unwrap_or_default().trim()).collect();
    let names = if names.is_empty() { format!("the authors of {}", one.name) } else { names.join(", ") };
    Ok(vec![format!("The MIT License\n\nCopyright (c) {names}\n\n{MIT}")])
}

/// The words alone, by which two texts are the same.
fn words(text: &str) -> String {
    text.split(|letter: char| !letter.is_alphanumeric() && letter != '_').filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase()
}

/// How a text stands in the file.
fn tidy(text: &str) -> String {
    text.replace('\t', "    ").replace('\u{c}', "").trim().lines().map(str::trim_end).collect::<Vec<_>>().join("\n")
}

pub fn work(only_check: bool) -> Res<()> {
    let crates = in_program()?;
    let version = said(Command::new("rustc").arg("--version").current_dir(here()))?;
    let version = version.split(" (").next().unwrap_or_default().replace("rustc", "Rust standard library");
    let mut components = vec!["Inter (font): OFL-1.1".to_string(), format!("{version}: MIT OR Apache-2.0"), "musl (C library): MIT and others".into()];
    components.extend(crates.iter().map(|one| format!("{} {}: {}", one.name, one.version, one.license.replace('/', " OR "))));
    let rust = PathBuf::from(said(Command::new("rustc").args(["--print", "sysroot"]).current_dir(here()))?.trim()).join("share/doc/cargo/LICENSE-MIT");
    let read = |path: &Path| fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()));
    let mut parts = vec![
        ("Tux Clicker: GNU General Public License, version 3 or any later version".to_string(), read(&here().join("LICENSE"))?),
        ("Bundled components".into(), components.join("\n")),
        ("The font Inter: SIL Open Font License".into(), read(&here().join("assets/fonts/OFL.txt"))?),
        ("The standard library of Rust: MIT License".into(), read(&rust)?),
        ("The C library musl: MIT License and others".into(), read(Path::new(MUSL))?),
    ];
    let mut same: Vec<(String, String, Vec<String>)> = vec![];
    for one in &crates {
        for text in texts(one)? {
            let (key, name) = (words(&text), format!("{} {}", one.name, one.version));
            match same.iter_mut().find(|other| other.0 == key) {
                Some(other) => other.2.push(name),
                None => same.push((key, text, vec![name])),
            }
        }
    }
    parts.extend(same.into_iter().map(|(_, text, names)| (format!("The Rust crate{} {}", if names.len() > 1 { "s" } else { "" }, names.join(", ")), text)));
    let line = "=".repeat(78);
    let whole = parts.iter().map(|(name, text)| format!("{line}\n{name}\n{line}\n\n{}", tidy(text))).collect::<Vec<_>>().join("\n\n") + "\n";
    let file = here().join("assets/licenses.txt");
    if only_check {
        return if fs::read_to_string(&file).is_ok_and(|there| there == whole) { Ok(()) } else { fail("assets/licenses.txt is out of date: run cargo xtask licenses") };
    }
    fs::write(&file, &whole)?;
    println!("{} licenses, {} letters", parts.len(), whole.chars().count());
    Ok(())
}
