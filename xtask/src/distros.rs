//! The finished AppImage in the containers of many distros. Each one gets an X server of this PC, where a window waits for the clicks. The container has only
//! its own few programs, no FUSE and no libraries for windows, so this shows that the AppImage needs none. It shows nothing about their kernels and
//! desktops. It takes docker and Xvfb.
//!
//! For the file of another processor, APPIMAGE_FILE says which one it is, and the kernel has to know an emulator for it that takes AppImages too: those of
//! the distros look at the bytes 8 to 10, where an AppImage has its mark.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use crate::screen::{Receiver, Screen, pause, until};
use crate::stage::{TITLE, count};
use crate::{Res, fail, here, said};

const FIRST: usize = 60; // the number of the first X server
const AT_ONCE: usize = 4;
const INSIDE: &str = "/Tux_Clicker.AppImage";

pub fn work(images: &[&str]) -> Res<()> {
    let file = std::env::var_os("APPIMAGE_FILE").map_or_else(|| here().join(format!("dist/Tux_Clicker-{}.AppImage", std::env::consts::ARCH)), PathBuf::from);
    let file = fs::canonicalize(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let platform = if fs::read(&file)?.get(18) == Some(&183) { "linux/arm64" } else { "linux/amd64" };
    let (todo, failed) = (Mutex::new(images.iter().enumerate()), Mutex::new(0));
    std::thread::scope(|all| {
        for _ in 0..AT_ONCE.min(images.len()) {
            all.spawn(|| {
                loop {
                    let next = todo.lock().map(|mut todo| todo.next());
                    let Ok(Some((n, image))) = next else { return };
                    match attempt(&file, platform, FIRST + n, image) {
                        Ok(said) => println!("PASS  {image} {said}"),
                        Err(e) => {
                            println!("FAIL  {image}: {e}");
                            if let Ok(mut failed) = failed.lock() {
                                *failed += 1;
                            }
                        }
                    }
                }
            });
        }
    });
    match failed.into_inner()? {
        0 => Ok(()),
        n => fail(format!("{n} failed")),
    }
}

/// What has to go away afterwards, whatever happened.
struct Open {
    server: Child,
    container: String,
    folder: PathBuf,
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", &self.container]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let _ = kill_process(Pid::from_child(&self.server), Signal::TERM); // so it takes its lock away
        let _ = self.server.wait();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn attempt(file: &Path, platform: &str, number: usize, image: &str) -> Res<String> {
    let (name, display) = (format!("tuxtest-{}-{number}", std::process::id()), format!(":{number}"));
    let folder = std::env::temp_dir().join(&name);
    let settings = folder.join(".config/tux-clicker");
    fs::create_dir_all(&settings)?;
    fs::write(settings.join("look.conf"), "[General]\nwelcomed=yes\nupdates-daily=no\n")?;
    fs::write(settings.join("clicks.conf"), "[General]\nmilliseconds=10\nends=1\ncount=100\n")?;
    // the user in the container is another one
    for path in [&folder, &folder.join(".config"), &settings, &settings.join("look.conf"), &settings.join("clicks.conf")] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o777))?;
    }
    let server = Command::new("Xvfb").args([&display, "-screen", "0", "1280x900x24", "-ac"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let open = Open { server, container: name, folder };
    let end = Instant::now() + Duration::from_secs(10);
    let screen = loop {
        match Screen::open(Some(&display)) {
            Ok(screen) => break screen, // this one is kept: an X server begins anew when nobody is left, and refuses who comes just then
            Err(e) if Instant::now() > end => return Err(e),
            Err(_) => pause(0.02),
        }
    };
    let receiver = Receiver::open(Some(&display), (1050, 700, 160, 120))?;
    screen.point(1130, 760)?;

    let mounts = [format!("{}:/h", open.folder.display()), "/tmp/.X11-unix:/tmp/.X11-unix".into(), format!("{}:{INSIDE}:ro", file.display())];
    let mut start = Command::new("docker");
    start.args(["run", "-d", "--platform", platform, "--name", &open.container, "--user", "1234:1234", "-e", "HOME=/h", "-e", &format!("DISPLAY={display}")]);
    start.args(mounts.iter().flat_map(|mount| ["-v", mount])).args(["--entrypoint", INSIDE, image]);
    said(&mut start)?;
    if !until(30.0, || screen.window(TITLE).is_some()) {
        let out = Command::new("docker").args(["logs", "--tail", "3", &open.container]).output()?;
        return fail(format!("no window. {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
    }
    pause(1.5);
    let inside = |wish: &str| said(Command::new("docker").args(["exec", &open.container, INSIDE, wish]));
    let report = inside("--check")?;
    let system = report.lines().find_map(|line| line.strip_prefix("System:")).unwrap_or("?").trim();
    let t = Instant::now();
    screen.key("F6")?;
    pause(2.0);
    let both = count(&receiver.since(t), 1);
    inside("--toggle")?;
    if both == (100, 100) { Ok(format!("({system}): the hotkey made 100 of 100 clicks")) } else { fail(format!("({system}): {} of 100 clicks came down, {} up", both.0, both.1)) }
}
