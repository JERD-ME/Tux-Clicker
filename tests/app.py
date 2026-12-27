# Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
"""What the tests of the whole app share: they start it on the X server of DISPLAY with settings of its own, and press keys and buttons.

It needs xdotool, ImageMagick, PySide6 for the window that gets the clicks, and an empty desktop of at least 1280 x 900 with a window manager."""
import atexit
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

here = Path(__file__).resolve().parent
command = [str(Path(sys.argv[1]).resolve())]
home = Path(tempfile.mkdtemp())
runtime = home / "run"
runtime.mkdir(mode=0o700)
env = {**os.environ, "HOME": str(home), "XDG_CONFIG_HOME": str(home / "config"), "XDG_STATE_HOME": str(home / "state"), "XDG_RUNTIME_DIR": str(runtime)}
env.pop("WAYLAND_DISPLAY", None)
heard = home / "heard"                          # a player for sounds that only writes down which ones it gets
opened = home / "opened"                        # and a program that opens things, which does the same
(home / "bin").mkdir()
(home / "bin/paplay").write_text(f'#!/bin/sh\nhead -c 4 "$1" | grep -q RIFF && basename "$1" .wav >>"{heard}"\n')
(home / "bin/xdg-open").write_text(f'#!/bin/sh\necho "$1" >>"{opened}"\n')
for program in ("paplay", "xdg-open"):
    (home / "bin" / program).chmod(0o755)
env["PATH"] = f"{home / 'bin'}:{env['PATH']}"
clicked = home / "clicks.json"
bad = 0
process = None
started = []


@atexit.register
def clear_up():
    """A test that breaks off leaves nothing open that would disturb the next one."""
    for one in started:
        if one.poll() is None:
            one.kill()


def expect(what, ok, more=""):
    global bad
    bad += not ok
    print(("PASS  " if ok else "FAIL  ") + what, "" if ok else more, flush=True)


def finish():
    print("nothing failed" if not bad else f"{bad} failed")
    sys.exit(bool(bad))


def look(**values):
    file = home / "config/tux-clicker/look.conf"
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text("[General]\n" + "".join(f"{k}={v}\n" for k, v in ({"startup-screen": "no", "welcomed": "yes", "updates-daily": "no"} | values).items()))


def looks():
    return dict(line.split("=", 1) for line in (home / "config/tux-clicker/look.conf").read_text().splitlines() if "=" in line)


def tones():
    return [line.rsplit("-", 1)[1] for line in heard.read_text().split()] if heard.exists() else []


def settings(**values):
    base = dict(hours=0, minutes=0, seconds=0, milliseconds=100, vary=0, count=100, button=272, double=0, ends=0, place=0, X=0, Y=0)
    file = home / "config/tux-clicker/clicks.conf"
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text("[General]\n" + "".join(f"{k}={v}\n" for k, v in (base | values).items()))


# By number: with a name, xdotool holds Alt as well where the layout has something else for Alt with these keys
F_KEYS = {f"F{n}": 66 + n for n in range(1, 11)}


def x(*words):
    return subprocess.run(["xdotool", *(str(F_KEYS.get(word, word)) for word in words)], check=True, capture_output=True, text=True).stdout


def start(wait=1.0, **values):
    global process
    settings(**values)
    process = subprocess.Popen(command, env=env)
    started.append(process)
    for _ in range(100):
        # xdotool gives up when any window closes while it looks
        if (runtime / "tux-clicker.socket").exists() and subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "^Tux Clicker$"], capture_output=True).stdout:
            break
        time.sleep(0.1)
    time.sleep(wait)


def running():
    return process.poll() is None


def end():
    process.terminate()
    process.wait(10)


def tell(wish):
    return subprocess.run([*command, wish], env=env).returncode


def said(*wishes):
    return subprocess.run([*command, *wishes], env=env, capture_output=True, text=True).stdout


def receive():
    """A window in the corner that writes down the clicks that it gets."""
    window = subprocess.Popen([sys.executable, here / "receiver.py", clicked, "0", "0", "160", "120"])
    started.append(window)
    for _ in range(300):
        if clicked.exists():
            break
        time.sleep(0.1)
    time.sleep(1.5)
    return window


def clicks(since=0.0):
    time.sleep(0.25)
    return [e for e in json.loads(clicked.read_text()) if e[0] >= since]


def count(events, button=1):
    return sum(1 for e in events if e[1] == button and e[2]), sum(1 for e in events if e[1] == button and not e[2])


def front(name):
    x("windowactivate", "--sync", x("search", "--onlyvisible", "--name", name).split()[0])
    time.sleep(0.4)


def place():
    """Where the window is, and its size."""
    window = x("search", "--onlyvisible", "--name", "^Tux Clicker$").split()[0]
    return tuple(int(line.split("=")[1]) for line in x("getwindowgeometry", "--shell", window).splitlines()[1:5])


def keys(*symbols):
    """Presses them in the window of the app."""
    front("^Tux Clicker$")
    for symbol in symbols:
        x("key", symbol)
        time.sleep(0.15)
    time.sleep(0.3)
