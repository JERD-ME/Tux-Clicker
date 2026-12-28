//! What the project needs beside the app: `cargo xtask` says what there is.

mod appimage;
mod distros;
mod github;
mod licenses;
mod screen;
mod settings_test;
mod stage;
mod translate;
mod x11_test;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const HELP: &str = "\
cargo xtask build [x86_64] [aarch64]         makes dist/Tux_Clicker-<processor>.AppImage for these, or for that of this PC
cargo xtask translate [--check]              puts new texts of the code into languages/, or only says what is missing there
cargo xtask licenses [--check]               writes assets/licenses.txt, or only says whether it is up to date
cargo xtask test-x11 <AppImage> [part]...    the clicks, the hotkey, the looks and the sounds, on the X server of DISPLAY
cargo xtask test-settings <AppImage> [part]...    the welcome screen, the languages, the updates and all else on the page Settings
cargo xtask test-update <AppImage> <AppImage>    whether the first one updates itself to the second one, which was made from this source
cargo xtask test-distros <image>...          the AppImage in dist/, or that of APPIMAGE_FILE, in containers of distros";

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn fail<T>(why: impl Into<String>) -> Res<T> {
    Err(why.into().into())
}

/// The folder of the project.
fn here() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask is in the folder of the project")
}

/// What a program says, if it ends well.
fn said(command: &mut Command) -> Res<String> {
    let done = command.output().map_err(|e| format!("{}: {e}", command.get_program().display()))?;
    if !done.status.success() {
        return fail(format!("{command:?} failed: {}", String::from_utf8_lossy(&done.stderr).trim()));
    }
    Ok(String::from_utf8(done.stdout)?)
}

/// Runs a program that speaks for itself.
fn run(command: &mut Command) -> Res<()> {
    let end = command.status().map_err(|e| format!("{}: {e}", command.get_program().display()))?;
    if end.success() { Ok(()) } else { fail(format!("{} failed: {end}", command.get_program().display())) }
}

/// The version of the app as Cargo has it, which is also the name of its release, and as it is shown: 1.0.1 and 1.01.
fn version() -> Res<(String, String)> {
    let about = std::fs::read_to_string(here().join("Cargo.toml"))?;
    let whole = about.lines().find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"')).ok_or("Cargo.toml has no version")?;
    Ok(match whole.split('.').collect::<Vec<_>>()[..] {
        [a, b, "0"] => (format!("{a}.{b}"), format!("{a}.{b}")),
        [a, "0", c] if c.len() == 1 => (whole.into(), format!("{a}.0{c}")),
        _ => (whole.into(), whole.into()),
    })
}

fn cargo() -> Command {
    let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo.current_dir(here());
    cargo
}

fn work() -> Res<()> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let file = |name: &str| std::fs::canonicalize(PathBuf::from(name)).map_err(|e| format!("{name}: {e}"));
    match words[..] {
        ["build", ref processors @ ..] => appimage::build(processors),
        ["translate"] => translate::work(false),
        ["translate", "--check"] => translate::work(true),
        ["licenses"] => licenses::work(false),
        ["licenses", "--check"] => licenses::work(true),
        ["test-x11", name, ref parts @ ..] => x11_test::work(&file(name)?, parts),
        ["test-settings", name, ref parts @ ..] => settings_test::work(&file(name)?, parts),
        ["test-update", from, to] => settings_test::update(&file(from)?, &file(to)?),
        ["test-distros", ref images @ ..] if !images.is_empty() => distros::work(images),
        _ => fail(HELP),
    }
}

fn main() -> ExitCode {
    // the tests put this program in the place of others, and start it under their names
    if let Some(end) = stage::stand_in() {
        return end;
    }
    match work() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
