//! The app is its own AppImage: one program that needs nothing of the system, with the usual package behind it for tools that want to look inside, such as
//! AppImageLauncher or Gear Lever. So it needs neither FUSE nor a place to unpack itself. This answers what people and tools ask every AppImage.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::{FileExt, OpenOptionsExt, symlink};
use std::path::Path;

const DESKTOP: &str = concat!("[Desktop Entry]\nType=Application\nName=Tux Clicker\nComment=Auto clicker for X11 and Wayland\nExec=AppRun\nIcon=tux-clicker\nTerminal=false\nCategories=Utility;\nX-AppImage-Version=", env!("CARGO_PKG_VERSION"), "\n");

fn itself() -> io::Result<File> {
    File::open("/proc/self/exe")
}

/// Whether this program is a finished AppImage, which has a mark at its beginning.
pub fn is_one() -> bool {
    let mut mark = [0u8; 3];
    itself().and_then(|f| f.read_exact_at(&mut mark, 8)).is_ok() && mark == *b"AI\x02"
}

/// Where the program ends and the package begins.
fn size() -> io::Result<u64> {
    let mut head = [0u8; 64];
    itself()?.read_exact_at(&mut head, 0)?;
    let at = |from: usize, size: usize| head[from..from + size].iter().rev().fold(0u64, |n, b| n << 8 | *b as u64);
    Ok(at(40, 8) + at(58, 2) * at(60, 2)) // the list of sections is the last part of a program
}

/// Makes the folder that the package holds. The build uses this too, so both are the same.
fn extract(folder: &Path) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let mut program = vec![];
    itself()?.take(size()?).read_to_end(&mut program)?;
    program[8..11].fill(0); // unpacked, it is a plain program
    let _ = std::fs::remove_file(folder.join("AppRun"));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o755).open(folder.join("AppRun"))?;
    io::Write::write_all(&mut file, &program)?;
    std::fs::write(folder.join("tux-clicker.desktop"), DESKTOP)?;
    std::fs::write(folder.join("tux-clicker.svg"), crate::menu_entry::ICON)?;
    std::fs::write(folder.join("LICENSE"), include_str!("../LICENSE"))?;
    let _ = std::fs::remove_file(folder.join(".DirIcon"));
    symlink("tux-clicker.svg", folder.join(".DirIcon"))
}

/// Handles one of the usual options of AppImages. Says how the program ends then.
pub fn option(options: &[String]) -> Option<i32> {
    let result = match options.first()?.as_str() {
        "--appimage-extract" => extract(Path::new("squashfs-root")).map(|()| { print_out!("squashfs-root"); }),
        "--appimage-offset" => size().map(|n| { print_out!("{n}"); }),
        "--appimage-version" => {
            print_out!("{}, an AppImage of type 2 that is its own runtime", crate::title());
            Ok(())
        }
        "--appimage-help" => {
            print_out!("--appimage-extract   unpack it to the folder squashfs-root\n--appimage-offset    say where the package begins\n--appimage-version   say what this is");
            Ok(())
        }
        _ => return None,
    };
    if let Err(e) = &result {
        print_error!("{}", tr!("That didn't work: {e}", e = e));
    }
    Some(result.is_err() as i32)
}
