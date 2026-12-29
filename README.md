# Tux Clicker

<img src="assets/icon.svg" width="128" align="right" alt="Tux with a mouse pointer">

An auto clicker for Linux desktops, on X11 and Wayland, in one file (an AppImage). It is written in Rust. It has the colors, light or dark, and the font of your desktop. Tux shows whether it is on: he is calm while it is off, and angry while it clicks.

- You type **how many clicks per second** you want, or the time between two of them, from 1 ms up. They come evenly or varied at random. Or it clicks **as fast as possible**
- It presses any mouse button, side buttons included, or any key of the keyboard. You choose it by pressing it
- Or a **sequence** of up to 20 of them in turn, each with its own time until the next one if you like. As fast as possible, that is as fast as one alone
- Or it **holds them down**, one or several at once, such as to mine or to walk
- Until you stop it, after a number of clicks, or after a time. It can also click in **bursts**, such as 10 times, then a pause of 5 seconds, and so on
- Any key as the hotkey that starts and stops it, whichever window is in front. It is F6 until you choose another. If you like, it clicks only **while you hold the hotkey down**
- Or it clicks only **while you hold down a mouse button**, the left one included. Let go, and it stops
- **Profiles** keep your choices under a name, such as one for each game. Each one can have a hotkey of its own
- A test pad that counts what arrives
- It never clicks on its own window, except on the test pad
- In English, Deutsch, Español, Français and Português (Brasil)

**This is version 1.1.2.**

![The page Clicker, with everything that can be chosen for the clicks](assets/window.png)

## Start it

1. Download the file for your processor from the [releases](https://github.com/JERD-ME/Tux-Clicker/releases):

   | Processor | `uname -m` says | File |
   |---|---|---|
   | Intel or AMD, 64-bit, as in most PCs | `x86_64` | `Tux_Clicker-x86_64.AppImage` |
   | ARM, 64-bit, as in a Raspberry Pi 4 or 5, or a Mac with Asahi Linux | `aarch64` | `Tux_Clicker-aarch64.AppImage` |

2. `chmod +x Tux_Clicker-*.AppImage`
3. Double-click it, or start it in a terminal, such as `./Tux_Clicker-x86_64.AppImage`. Don't use `sudo`.

Both files do the same. They need nothing else: no FUSE and no libraries. So they also run on Alpine, NixOS and CentOS 7. "Exec format error" means that the file is for the other processor. There is no file for other processors, such as 32-bit ones.

Only one window opens at a time. If you start another file of the app, such as a newer one, it takes the place of the open one.

On X11 it can click right away. On Wayland a program needs permission to click and to listen for a hotkey, so the app asks for what is missing when it starts for the first time. What happens then depends on the desktop, see below.

## Settings

| Setting | |
|---|---|
| Text size | Five sizes, on top of the one of your desktop. The colors, light or dark, the font and the window frame are those of your desktop, and the app follows them when you change them |
| Language | English at first. The other four were translated by a program, and nobody who speaks them has checked them yet |
| Sounds | On at first. Short soft notes when the clicks begin, end or fail, and when a hotkey switches the profile. They need `paplay`, `pw-play` or `aplay`, which most desktops have |
| Update by itself | On at first. Once a day while the app is open, it asks GitHub for a newer version and installs it, see below. Turned off, it only looks when you press "Check for updates", and installs when you press "Update now" |
| App menu | One button adds Tux Clicker to the menu of your desktop, or updates the entry when the file has moved. The other one removes it, and it stays away until you add it again. The hotkey works either way |
| Save and load the settings | In a file that you choose, for another PC or for later: what you chose on this page and on the page Clicker with all profiles, and the hotkey. What the desktop allowed on this PC isn't in it |
| Logs | A button opens their folder, see below |
| Show the welcome screen again | The three pages that come at the first start |
| Licenses and bundled components | The license of Tux Clicker, and the parts inside with theirs |

These are the files that it writes:

- `~/.config/tux-clicker/`: what you choose, the settings of before when you load others, and the newest report
- `~/.local/state/tux-clicker/logs/`: one file for each time the app was open. It says which ways to click and to listen were in use, when the clicks began and ended and how many there were, and what failed. It doesn't say which keys you typed. The newest 60 stay. They are in English, for bug reports
- `~/.local/share/applications/` and `~/.local/share/icons/`: only the entry in the app menu. Some desktops pass the hotkey on only to an app that has one. There it stays when you remove the app from the menu, but no menu shows it
- Its own file, when it updates itself

## Updates

The app gets the public list of releases from `api.github.com`. If there is a newer one, it downloads the AppImage of that release for your processor from GitHub and puts it in the place of its own file, with the same name. The open window goes on as before. The new version is used from the next start, or at once with the button "Restart now".

- Before the old file is replaced, the new one has to have the SHA-256 checksum that GitHub shows for it, and has to start on your PC. Otherwise the old one stays, and Settings says why.
- An older version is never installed.
- The app has to be in a folder where you may change files, such as one in your home folder. It never asks for a password for this.
- The checksum shows that the file is the one that was uploaded to this project. The files aren't signed beyond that.

The app uses the internet for nothing else. It tells GitHub nothing about you or your PC but what every connection does, such as your internet address. The first question comes after the welcome screen, where you can turn the updates off.

## How the hotkey is heard

The app listens on several ways at once, and a press counts once on however many it arrives:

1. **The desktop's own shortcuts**, on KDE Plasma and GNOME, or the usual way of X11.
2. **X11 listening:** hears the key in passing. On X11 that works in every window, on Wayland while a program made for X11 is in front, as many games are. It also works while such a program keeps the keyboard for itself.
3. **The keyboards themselves**, as far as the system lets you read them, or all of them with your password.

The page Clicker shows below the hotkey which ways are listening, and which one heard it last.

## Clicks only while a mouse button is held down

Choose "Only while I hold down a mouse button" under "When" on the page Clicker, and which button: left, middle, right, back or forward. Start or the hotkey switches this on and off. While it is on:

- Hold the button down in any window, and the clicks go on until you let go of it. The time between two clicks, the number of times and all else on the page count for each hold.
- "Start to click after" says how long the button has to be down before the clicks begin, 50 ms unless you change it. A shorter press stays an ordinary click. With less time it starts sooner, but at a high speed an ordinary click can turn into several, because you hold it down for a moment as well. If that happens, take 100 or 150 ms.
- If the app clicks with the button that you hold, your own press counts as the first click. So the time can't be less than 20 ms, because many games overlook a shorter click.
- In the window of the app, the button does what it always does, except on the test pad. So you can always press Stop.
- If the app clicks with the same button that you hold, nothing can be dragged with it in other windows. Moving the mouse, the wheel and the other buttons work as always.
- If it presses something else, the program below the pointer gets your press as well.

On X11 this works at once. No Wayland desktop tells a program about a held button, so there the app has to read the mouse itself, which needs your password once each time the app is opened. It looks only at the chosen button and keeps nothing.

Desktops count a button that you hold and that the app clicks as one button that stays down, so none of the clicks would arrive. For as long as you hold it, the app therefore takes the mouse for itself and hands everything else on. When you let go, or the app ends for whatever reason, the desktop has the mouse back. On a touchpad, the pointer stays where it is while the button is held.

## Clicks only while the hotkey is held down

For this the app has to hear when you let go of the key. It does on X11, on KDE Plasma 6, on GNOME, and wherever it reads the keyboards themselves. A shortcut of your own for `--toggle` can't tell it. KDE Plasma says that some key was let go, but not which one:

- If you let go of another key while you hold the hotkey, such as one to walk with, the clicks end.
- The app can't press keys this way, only mouse buttons, because KDE would take its keys for the hotkey.

"Read the keyboard too" on the page Clicker avoids both. It needs your password each time the app is opened. The app says so at the top as soon as you choose this on KDE.

## Profiles

A profile keeps everything on the page Clicker but the hotkey, which is the same for all. "New profile" makes one that begins with the choices of now, up to 20 in all. You can switch on the page, with a hotkey of its own, or with `--profile NAME`. Clicks that are going on end then.

The hotkeys of profiles work at once on X11 and KDE Plasma. On other desktops they take "Read the keyboard too", or a shortcut of your own with `--profile NAME`. The page shows the whole command.

## If the hotkey does nothing

- **In every window but the app's own:** the app says so at the top, with a button "Set up". GNOME asks in a window of its own whether the app may have the key. If you closed that window or said no, "Set up" asks again. If that doesn't help, "Use my password instead" reads the keyboard without asking the desktop.
- **In one window only:** some windows for Wayland keep every key for themselves, such as remote desktops and virtual machines, and then no desktop passes the hotkey on. Press "Read the keyboard too" below the hotkey. This is the only way that works everywhere, and it needs your password each time the app is opened.

"Copy a report" on the page System copies what the app found on your PC and what heard the hotkey, for a bug report. The app also keeps the newest one in `~/.config/tux-clicker/report.txt`. It is sent nowhere.

## What works where

| Desktop | Clicks | Hotkey |
|---|---|---|
| Any on X11 | At once | At once |
| GNOME on Wayland | Through the desktop. It asks once: switch on "Allow Remote Interaction", then press Share | GNOME asks once for each key you choose |
| KDE Plasma on Wayland | Through the desktop, which asks once. At once where Steam is installed | At once |
| Sway, labwc and others built on wlroots | At once, with a virtual pointer | With your password, or your own shortcuts for `--toggle` and `--profile NAME` |
| Other Wayland desktops, and older GNOME and KDE | With your password: a virtual mouse in the kernel | With your password, or your own shortcuts for `--toggle` and `--profile NAME` |

- **With your password** means the administrator's password, each time the app is opened. The app then opens `/dev/uinput`, the keyboards or the mice, whichever it needs, and gives the permission back at once. It reads the keyboards only to look for the hotkey, the mice only for the button that you hold, and keeps nothing.
- **Keys** go to the window that is in front, clicks to the one below the pointer.
- **Ctrl, Shift, Alt or Super alone** as the hotkey needs your password on GNOME and KDE. Their own way doesn't take one.
- **A sequence:** each one is let go before the next is pressed. A time is from one press to the next, and each press counts as one. The hotkey can't be a part of it.
- **What is held down** is let go when you stop, when its time is over, when the app ends, and while you use the window of the app.
- **While a mouse button is held** works at once on X11, and with your password on every Wayland desktop.
- **A letter as a hotkey** can't be typed in other programs while the app is open. The app says so when you choose one.
- **A fixed spot** on the screen only works on X11. Wayland tells no program where the pointer is.
- **Your own shortcut:** every desktop can start the AppImage with `--toggle` through a key. The page System shows the whole command. `--start`, `--stop` and `--profile NAME` are there too. The window has to be open.
- **Where Steam is installed**, its rules open the kernel's virtual mouse to you, so the app needs no permission for clicks.
- `--check` says what the app found on your system.

## As fast as possible

This has no fixed limit, while a number of clicks per second that you type ends at 1,000. The app makes as many clicks as the desktop and the program below the pointer can take, and holds back when they fall behind. Without that, the clicks would pile up and go on for many seconds after you stop them.

Clicks per second that arrived in a small test program, on a cloud computer with 4 cores:

| Desktop | Clicks per second |
|---|---|
| Sway | 45,000 |
| GNOME, Wayland | 27,000 |
| X11 with Openbox | 1,100 |

- KDE was only measured in virtual machines, which are much slower than a PC: 1,000 to 2,000.
- Real programs are slower. One that needs 0.2 ms for a click got 3,000 to 5,000 per second, one that needs 2 ms got 500. **Many games count only one or two clicks per frame**, whatever arrives.
- The virtual mouse stops at 4,000 clicks or 1,000 keys per second, because the kernel drops what is beyond that. In the slow virtual machines, up to 8% of the fastest clicks still got lost on this way.
- Where the app can't see whether programs keep up, it stays at 1,000 per second.
- The hotkey works at full speed. The last click came at most 0.15 s after it on a computer with nothing else to do. Qt programs on Wayland can go on for about a second, because they put clicks aside themselves.

Many online games and websites forbid auto clickers. Whether you may use one there is for you to check.

## Build it

`cargo xtask build` makes the file for the processor of this PC, and `cargo xtask build x86_64 aarch64` makes both, in `dist/`. Each is one static program that is its own AppImage, so nothing is unpacked or mounted when it starts. The tools for that and the tests are written in Rust as well, in `xtask/`. The build needs `mksquashfs`, a C compiler for the PC itself, and Rust with the target of each processor:

| For | Target | C compiler |
|---|---|---|
| x86_64 | `x86_64-unknown-linux-musl` | `musl-gcc` |
| aarch64 | `aarch64-unknown-linux-musl` | `aarch64-linux-gnu-gcc` |

The file for another processor than your own also takes `qemu-user-static`, because the program packs itself.

`cargo test` runs the tests of the parts, on ARM with `--target aarch64-unknown-linux-musl`. `cargo test -p xtask --target host-tuple` runs those of the tools. These work with the finished file:

- `DISPLAY=:50 cargo xtask test-x11 dist/Tux_Clicker-x86_64.AppImage`: the whole app on an X server such as Xvfb, with a window manager such as Openbox
- `DISPLAY=:51 cargo xtask test-settings dist/Tux_Clicker-x86_64.AppImage`: the welcome screen, the languages, the app menu, the updates, the settings in a file, the logs and the licenses. It needs `openssl`
- `DISPLAY=:52 cargo xtask test-update old.AppImage dist/Tux_Clicker-x86_64.AppImage`: whether another version updates itself to this one. It needs `openssl`
- `cargo xtask test-distros debian:13 alpine:3.23`: in containers of distros. It needs `docker` and `Xvfb`

`cargo xtask` alone says what else there is.

## Translate it

The texts of each language are in `languages/`, as `.po` files that Poedit, Lokalize or Weblate can open. If you speak one of them, corrections are welcome. When all of a file is checked, set `X-Reviewed: yes` at its beginning, and the app no longer says that a program translated it.

After a change of a text in the code, `cargo xtask translate` brings the files up to date and says how much is missing. For another language, copy the head of a file, and add it to `FILES` in `src/words.rs`.

## Report a problem

Open an [issue](https://github.com/JERD-ME/Tux-Clicker/issues), and put in what "Copy a report" on the page System copies. For a hole in the security, see [SECURITY.md](SECURITY.md).

## License and thanks

Free software under the GNU General Public License, version 3 or any later version, see [LICENSE](LICENSE). The parts inside and their licenses are in the app, under Settings.
