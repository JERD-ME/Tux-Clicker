//! Makes the AppImages. Beside Rust with the target of each processor and a C compiler for it, that takes mksquashfs and readelf, and for the processor of
//! another PC also qemu-user-static, because the program packs itself.
//!
//! The program needs nothing of the system but the kernel and the desktop, not even a C library, so it runs on every distro. It is its own AppImage: a mark
//! at the beginning says so, and behind it is the usual package for tools that want to look inside.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Res, cargo, fail, here, licenses, run, said, translate};

const PROCESSORS: [&str; 2] = ["x86_64", "aarch64"];
const MARK: &[u8] = b"AI\x02"; // from the 9th byte on

pub fn build(wanted: &[&str]) -> Res<()> {
    let own = [std::env::consts::ARCH];
    let wanted = if wanted.is_empty() { &own } else { wanted };
    if let Some(other) = wanted.iter().find(|one| !PROCESSORS.contains(one)) {
        return fail(format!("There is no version for {other}, only for x86_64 and aarch64."));
    }
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    // the same code gives the same file, if it gets the same time
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() / 60 * 60;
    let time = std::env::var("SOURCE_DATE_EPOCH").unwrap_or_else(|_| now.to_string());

    licenses::work(true)?;
    translate::work(true)?;
    let targets = wanted.iter().flat_map(|one| ["--target".into(), format!("{one}-unknown-linux-musl")]);
    run(cargo().args(["build", "--release", "--locked"]).args(targets).env("SOURCE_DATE_EPOCH", &time))?;

    let folder = here().join("dist");
    fs::create_dir_all(&folder)?;
    let mut sums = String::new();
    for processor in wanted {
        let name = format!("Tux_Clicker-{processor}.AppImage");
        let whole = pack(processor, &folder.join(&name), &time)?;
        sums += &format!("{}  {name}\n", hash(&whole));
        println!("{name}: {} bytes", whole.len());
    }
    fs::write(folder.join("SHA256SUMS"), &sums)?;
    print!("{sums}");
    Ok(())
}

/// The checksum that everybody uses, in the usual letters.
pub fn hash(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A program for this processor, through an emulator where this PC has another one.
fn start(processor: &str, program: &Path) -> Command {
    if processor == std::env::consts::ARCH {
        return Command::new(program);
    }
    let mut command = Command::new(format!("qemu-{processor}-static"));
    command.arg(program);
    command
}

fn pack(processor: &str, file: &Path, time: &str) -> Res<Vec<u8>> {
    let program = here().join(format!("target/{processor}-unknown-linux-musl/release/tux-clicker"));
    let mut whole = fs::read(&program)?;
    if said(start(processor, &program).arg("--appimage-offset"))?.trim() != whole.len().to_string() {
        return fail("The list of sections isn't the last part of the program, so nobody would find the package.");
    }
    if said(Command::new("readelf").arg("-d").arg(&program).env("LC_ALL", "C"))?.contains("NEEDED") {
        return fail("The program needs libraries of the system.");
    }
    // ARM systems have memory pages of 4, 16 or 64 KB, and one that is laid out for smaller ones than those of the system doesn't start there
    let parts = said(Command::new("readelf").arg("-lW").arg(&program).env("LC_ALL", "C"))?;
    if processor == "aarch64" && parts.lines().any(|line| line.trim_start().starts_with("LOAD") && !line.ends_with("0x10000")) {
        return fail("The program isn't laid out for memory pages of 64 KB.");
    }

    let work = here().join("target/package").join(processor);
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir_all(&work)?;
    said(start(processor, &program).arg("--appimage-extract").current_dir(&work))?;
    let package = work.join("package");
    let how = ["-root-owned", "-noappend", "-comp", "gzip", "-b", "1M", "-no-xattrs", "-quiet", "-no-progress"];
    run(Command::new("mksquashfs").arg(work.join("squashfs-root")).arg(&package).args(how).env("SOURCE_DATE_EPOCH", time))?;
    whole.extend(fs::read(&package)?);
    whole[8..8 + MARK.len()].copy_from_slice(MARK);

    let new = file.with_extension("new");
    fs::write(&new, &whole)?;
    fs::set_permissions(&new, fs::Permissions::from_mode(0o755))?;
    fs::rename(&new, file)?;
    run(start(processor, file).arg("--version"))?;
    Ok(whole)
}
