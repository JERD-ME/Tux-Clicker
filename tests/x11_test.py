# Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
"""The whole app on a real X server, such as Xvfb with a window manager: do the clicks arrive, and does everything stop them that should?

    DISPLAY=:50 python tests/x11_test.py dist/Tux_Clicker-x86_64.AppImage

What it needs is in app.py."""
import json
import os
import re
import signal
import subprocess
import sys
import time
from itertools import pairwise

from app import clicks, command, count, end, env, expect, finish, front, heard, here, home, keys, look, looks, place, receive, running, said, start, started, tell, tones, x

receiver = receive()
look()
start(milliseconds=100)
x("mousemove", 80, 60)
t = time.monotonic()
x("key", "F6")
time.sleep(2)
x("key", "F6")
got = clicks(t)
expect("the hotkey starts and stops, about 10 clicks a second", 18 <= count(got)[0] <= 22 and count(got)[0] == count(got)[1], count(got))
times = [e[0] for e in got if e[2]]
expect("evenly", all(0.08 < b - a < 0.12 for a, b in pairwise(times)), [round(b - a, 3) for a, b in pairwise(times)])
time.sleep(0.5)
expect("nothing comes after the stop", len(clicks(t)) == len(got))
x("keydown", "F6")
time.sleep(0.8)
x("keyup", "F6")
expect("holding the hotkey counts once", count(clicks(t))[0] > count(got)[0])
before = time.monotonic()
expect("--stop from another start of the app", tell("--stop") == 0)
after = time.monotonic()
time.sleep(0.4)
expect("and it is quiet", not clicks(after), len(clicks(after)))
expect("--stop again changes nothing", tell("--stop") == 0 and not clicks(after))
expect("--start", tell("--start") == 0 and time.sleep(0.5) is None and len(clicks(after)) > 5)
left, top, wide, high = place()
x("mousemove", left + 300, top + 8)
time.sleep(0.3)
t = time.monotonic()
time.sleep(0.5)
expect("no clicks while the pointer is over the app", not clicks(t))
x("mousemove", 80, 60)
time.sleep(0.3)
expect("they go on when it leaves", len(clicks(t)) > 2)
x("mousemove", left + wide - 60, top + high - 35)
time.sleep(0.3)
x("click", 1)
time.sleep(0.2)
t = time.monotonic()
x("mousemove", 80, 60)
time.sleep(0.5)
expect("STOP can be pressed by hand", not clicks(t))
x("mousemove", left + wide - 60, top + high - 35)
x("click", 1)
x("mousemove", 80, 60)
time.sleep(1.5)
early = len(clicks(t))
time.sleep(2.5)
expect("START waits, and then clicks", not early and len(clicks(t)) > 5, (early, len(clicks(t))))
end()
got = clicks(t)
expect("the end of the app leaves no button down", count(got)[0] == count(got)[1], count(got))

start(milliseconds=5, button=273, ends=1, count=300)
t = time.monotonic()
tell("--start")
time.sleep(2.2)
got = clicks(t)
expect("300 right clicks, and then it stops by itself", count(got, 2) == (300, 300), count(got, 2))
times = [e[0] for e in got if e[2]]
expect(f"{299 / (times[-1] - times[0]):.0f} a second arrive where 200 are asked for", 180 < 299 / (times[-1] - times[0]) < 210)
end()

start(milliseconds=1, ends=1, count=2000)
t = time.monotonic()
tell("--start")
time.sleep(3.5)
got = clicks(t)
times = [e[0] for e in got if e[2]]
expect(f"1000 a second: {len(times)} of 2000 arrive, {(len(times) - 1) / (times[-1] - times[0]):.0f} a second", len(times) >= 1900, len(times))       # window managers that look at clicks swallow a few
end()

start(**{"flat-out": 1})
x("mousemove", 80, 60)
t = time.monotonic()
x("key", "F6")
time.sleep(2)
x("key", "F6")
stopped = time.monotonic()
time.sleep(1)
got = clicks(t)
times = [e[0] for e in got if e[2]]
speed = (len(times) - 1) / (times[-1] - times[0])
expect(f"as fast as possible: {len(times)} clicks arrive, {speed:,.0f} a second", speed > 500 and count(got)[0] == count(got)[1], count(got))
expect(f"the hotkey still stops them: the last one comes {(times[-1] - stopped) * 1000:.0f} ms after it", times[-1] - stopped < 0.1)
left, top, wide, high = place()
x("mousemove", left + 100, top + 205)            # TEST PAD
x("click", 1)
x("mousemove", left + wide // 2, top + high // 2)
time.sleep(0.5)
x("key", "F6")
time.sleep(2)
t = time.monotonic()
x("key", "F6")
expect("on its own test pad too", tell("--stop") == 0 and time.monotonic() - t < 0.6, time.monotonic() - t)
time.sleep(0.5)
subprocess.run(["import", "-window", "root", os.environ.get("SHOT", str(home / "pad.png"))], check=False)
end()
x("mousemove", 80, 60)

start(**{"flat-out": 1})
other = subprocess.Popen(["xdotool", "search", "--onlyvisible", "--name", "^Tux Clicker$", "behave", "%@", "mouse-enter", "exec", "true"])
started.append(other)
time.sleep(0.5)
other.send_signal(signal.SIGSTOP)
x(*["mousemove", left + 300, top + 300, "mousemove", 80, 60] * 20)   # so that much is waiting for it
t = time.monotonic()
x("key", "F6")
time.sleep(3)
x("key", "F6")
got = clicks(t)
expect(f"another program that is frozen holds them up for a moment only: {count(got)[0]} arrive", count(got)[0] > 500 and count(got)[0] == count(got)[1], count(got))
other.kill()
end()

start(milliseconds=200, double=1, ends=1, count=4, button=274)
t = time.monotonic()
tell("--start")
time.sleep(1.5)
expect("4 double clicks with the middle button", count(clicks(t), 4) == (8, 8), count(clicks(t), 4))
end()

start(milliseconds=100, place=1, X=33, Y=44, ends=1, count=5)
x("mousemove", 100, 100)
t = time.monotonic()
tell("--start")
time.sleep(1)
got = clicks(t)
expect("a fixed spot", len(got) == 10 and all(e[3:] == [33, 44] for e in got), got[:2])
end()


def key(code, name, *mods):
    return json.dumps(json.dumps({"code": code, "key": name, "mods": mods, "sign": name}))


def pressed(got, code):
    return count(got, 1000 + code)


other = {"button": 0, "press": json.dumps(json.dumps({"code": 18, "name": "E"}))}
start(milliseconds=10, ends=1, count=200, **other)
front("^receiver$")
t = time.monotonic()
x("key", "F6")
time.sleep(2.6)
got = clicks(t)
expect("the E key 200 times, 100 a second", pressed(got, 18) == (200, 200), pressed(got, 18))
end()

start(**{"flat-out": 1}, **other)
front("^receiver$")
t = time.monotonic()
x("key", "F6")
time.sleep(1.5)
x("key", "F6")
stopped = time.monotonic()
time.sleep(0.7)
got = clicks(t)
expect(f"a key as fast as possible: {pressed(got, 18)[0] / 1.5:,.0f} a second", pressed(got, 18)[0] > 700 and pressed(got, 18)[0] == pressed(got, 18)[1], pressed(got, 18))
expect(f"the hotkey stops it: the last one comes {(got[-1][0] - stopped) * 1000:.0f} ms after it", got[-1][0] - stopped < 0.1)
front("^Tux Clicker$")
t = time.monotonic()
x("key", "F6")
time.sleep(0.6)
tell("--stop")
expect("no keys while the app itself is in front", not pressed(clicks(t), 18)[0], clicks(t)[:4])
end()

for code, name, symbol, mods in ((30, "A", "a", ()), (57, "Space", "space", ()), (76, "Num 5", "KP_5", ()), (1, "Esc", "Escape", ()), (97, "Right Ctrl", "105", ()), (119, "Pause", "Pause", ()), (16, "Q", "ctrl+q", ("Ctrl",))):
    start(milliseconds=20, hotkey=key(code, name, *mods))
    x("mousemove", 80, 60)
    t = time.monotonic()
    x("key", symbol)
    time.sleep(0.5)
    x("key", symbol)
    middle = time.monotonic()
    time.sleep(0.4)
    got = [e for e in clicks(t) if e[1] < 1000]
    expect(f"{'+'.join((*mods, name))} as the hotkey", 15 < count(got)[0] < 35 and got[-1][0] < middle + 0.1, count(got))
    end()

start(milliseconds=10, ends=1, count=50, button=0, press=json.dumps(json.dumps({"code": 0x113, "name": "Back button"})))
x("mousemove", 80, 60)
t = time.monotonic()
tell("--start")
time.sleep(1)
expect("a button on the side of the mouse", count(clicks(t), 8) == (50, 50), count(clicks(t), 8))
end()

(home / "other").mkdir(mode=0o700)
thief = subprocess.Popen(command, env={**env, "HOME": str(home / "other"), "XDG_CONFIG_HOME": str(home / "other"), "XDG_RUNTIME_DIR": str(home / "other")})       # it takes F6 first
time.sleep(1)
start(milliseconds=100, button=273)
expect("a hotkey that another program has doesn't end the app", running())
x("mousemove", 80, 60)
t = time.monotonic()
x("key", "F6")
time.sleep(1.5)
x("key", "F6")
time.sleep(0.5)
expect("and it is heard all the same", 12 < count(clicks(t), 2)[0] < 18, count(clicks(t), 2))
thief.kill()
end()

# ---- two in turn ----

def turns(got, *wanted):
    """How often each one arrived, and whether they came in turn, each one let go before the next."""
    order = [(e[1], e[2]) for e in got if e[1] in wanted]
    right = [(wanted[n // 2 % 2], 1 - n % 2) for n in range(len(order))]
    return [count(got, one)[0] for one in wanted], order == right


start(milliseconds=5, alternate=1, ends=1, count=301)
x("mousemove", 80, 60)
t = time.monotonic()
x("key", "F6")
time.sleep(2)
got = clicks(t)
expect("left and right in turn, unless another one was chosen: 301 clicks, and then it stops", turns(got, 1, 2) == ([151, 150], True), (turns(got, 1, 2), got[:6]))
times = [e[0] for e in got if e[2]]
expect(f"{300 / (times[-1] - times[0]):.0f} a second arrive where 200 are asked for", 180 < 300 / (times[-1] - times[0]) < 210)
end()

start(**{"flat-out": 1, "alternate": 1, "button": 273, "second-button": 272})
x("mousemove", 80, 60)
t = time.monotonic()
x("key", "F6")
time.sleep(2)
x("key", "F6")
stopped = time.monotonic()
time.sleep(1)
got = clicks(t)
times = [e[0] for e in got if e[2]]
got = [e for e in got if e[1] in (1, 2)]          # the window also gets the end of the hotkey, when the app has let go of the keyboard
expect(f"right and left as fast as possible: {len(times)} arrive in turn, {(len(times) - 1) / (times[-1] - times[0]):,.0f} a second", len(times) > 1000 and turns(got, 2, 1)[1] and len(got) % 2 == 0, (turns(got, 2, 1), len(got)))
expect(f"the hotkey still stops them: the last one comes {(times[-1] - stopped) * 1000:.0f} ms after it", times[-1] - stopped < 0.1)
end()

letters = {"alternate": 1, "button": 0, "press": json.dumps(json.dumps({"code": 18, "name": "E"})), "second-button": 0, "second-press": json.dumps(json.dumps({"code": 33, "name": "F"}))}
start(**{"flat-out": 1}, **letters)
front("^receiver$")
t = time.monotonic()
x("key", "F6")
time.sleep(1.5)
x("key", "F6")
time.sleep(0.7)
got = clicks(t)
expect(f"two keys as fast as possible: {turns(got, 1018, 1033)[0]} arrive in turn", sum(turns(got, 1018, 1033)[0]) > 1000 and turns(got, 1018, 1033)[1], (turns(got, 1018, 1033), got[:6]))
end()

for speed in ({"milliseconds": 2}, {"flat-out": 1}):
    start(**speed, **{**letters, "button": 272})
    front("^receiver$")
    x("mousemove", 80, 60)
    t = time.monotonic()
    x("key", "F6")
    time.sleep(1.5)
    x("key", "F6")
    time.sleep(0.7)
    got = clicks(t)
    expect(f"a button and a key in turn, {'as fast as possible' if 'flat-out' in speed else 'every 2 ms'}: {turns(got, 1, 1033)[0]} arrive", sum(turns(got, 1, 1033)[0]) > 600 and turns(got, 1, 1033)[1], (turns(got, 1, 1033), got[:8]))
    if "flat-out" in speed:
        front("^Tux Clicker$")
        x("mousemove", 80, 60)
        t = time.monotonic()
        tell("--start")
        time.sleep(0.5)
        expect("neither of them while the app itself is in front", not clicks(t), clicks(t)[:4])
        tell("--stop")
        front("^receiver$")
        left, top, wide, high = place()
        x("mousemove", left + 300, top + 8)
        t = time.monotonic()
        tell("--start")
        time.sleep(0.5)
        expect("nor while the pointer is over the app", not clicks(t), clicks(t)[:4])
        tell("--stop")
    end()

# as some games do: a window that keeps all keys for itself, so that nobody else can get F6 the usual way
keeper = subprocess.Popen([sys.executable, "-c", """
from PySide6.QtCore import QTimer
from PySide6.QtWidgets import QApplication, QWidget
app = QApplication([])
w = QWidget()
w.setGeometry(200, 0, 100, 60)
w.show()
QTimer.singleShot(700, lambda: print(w.windowHandle().setKeyboardGrabEnabled(True), flush=True))
app.exec()"""], stdout=subprocess.PIPE, text=True)
kept = keeper.stdout.readline().strip()
start(milliseconds=100)
x("mousemove", 80, 60)
t = time.monotonic()
x("key", "F6")
time.sleep(1.5)
x("key", "F6")
time.sleep(0.5)
got = clicks(t)
expect("the hotkey works while another window keeps the keyboard", kept == "True" and 12 < count(got)[0] < 18, (kept, count(got)))
time.sleep(5.5)
report = (home / "config/tux-clicker/report.txt").read_text()
expect("the report says how it was heard", "hotkey F6: X11, X11 listening" in report and "Heard:     X11 listening 2" in report, report)
keeper.kill()
end()

# ---- the startup screen, the sounds and the two looks ----

def color(px, py):
    """What is at this place of the window."""
    out = subprocess.run(["import", "-window", "root", "-crop", f"1x1+{left + px}+{top + py}", "-depth", "8", "rgb:-"], capture_output=True, check=True).stdout
    return tuple(out[:3])


def chosen_row():
    """Whether the first line of the menu is there, which is marked at the start."""
    return sum(color(150, 194))


look(**{"startup-screen": "yes"})
heard.unlink(missing_ok=True)
x("mousemove", 80, 60)
start(wait=0.2, milliseconds=50)
left, top, wide, high = place()
expect("the startup screen shows at the start", chosen_row() < 150, color(150, 194))
time.sleep(2.6)
expect("and goes by itself", chosen_row() > 250, color(150, 194))
x("key", "F6")
time.sleep(0.6)
x("key", "F6")
time.sleep(0.6)
expect("sounds at the start, and when the clicks begin and end", tones() == ["start", "on", "off"], tones())
end()

start(wait=0.2, milliseconds=50)
x("mousemove", left + wide - 60, top + high - 35)               # where START is below it
t = time.monotonic()
x("click", 1)
x("click", 1)
time.sleep(0.4)
expect("a click ends it", chosen_row() > 250, color(150, 194))
x("mousemove", 80, 60)
time.sleep(3.3)
expect("and doesn't press the button below", not clicks(t))
end()

start(wait=0.2, milliseconds=50)
front("^Tux Clicker$")
x("key", "space")
time.sleep(0.3)
expect("a key ends it", chosen_row() > 250, color(150, 194))
end()

start(wait=0.2, milliseconds=50)
t = time.monotonic()
x("key", "F6")
time.sleep(0.4)
expect("the hotkey works during it, and ends it", len(clicks(t)) > 6 and chosen_row() > 250, (len(clicks(t)), color(150, 194)))
end()

look(**{"terminal-sounds": "no"})
heard.unlink()
start()
keys("ctrl+Tab", "ctrl+Tab", "ctrl+Tab", "Tab", "Tab", "space")   # START, and then the first box on the page SETTINGS: the retro look
time.sleep(1.7)
left, top, wide, high = place()
expect("the look of the desktop: light, where it says nothing", min(color(wide // 2, 60)) > 200, color(wide // 2, 60))
expect("it is remembered", looks()["retro-look"] == "no", looks())
x("key", "space")
time.sleep(0.5)
left, top, wide, high = place()
expect("and back to the old screen", max(color(wide // 2, 60)) < 60 and looks()["retro-look"] == "yes", (color(wide // 2, 60), looks()))
end()
expect("no sounds once they are turned off", not tones() and looks()["terminal-sounds"] == "no", looks())

look(**{"retro-look": "no", "sounds": "no"})                      # "sounds" is none of the settings of the app
start(milliseconds=50)
x("mousemove", 80, 60)
t = time.monotonic()
x("key", "F6")
time.sleep(0.5)
x("key", "F6")
expect("the hotkey works in that look too", 7 < count(clicks(t))[0] < 13, count(clicks(t)))
time.sleep(0.4)
expect("sounds, whatever an entry says that the app doesn't know", tones() == ["start", "on", "off"], tones())
keys("ctrl+Tab", "ctrl+Tab", "ctrl+Tab", *["shift+Tab"] * 9, "space")   # back from START to the box of the sounds
end()
heard.unlink()
start()
time.sleep(0.4)
expect("turned off by hand, they stay off after a new start", looks()["terminal-sounds"] == "no" and not tones(), (looks(), tones()))
end()

look()
heard.unlink(missing_ok=True)
start(milliseconds=0)
x("mousemove", 80, 60)
t = time.monotonic()
x("key", "F6")
time.sleep(0.6)
log = max((home / "state/tux-clicker/logs").iterdir()).read_text()
expect("with no time between two clicks, the hotkey says why nothing starts", not clicks(t) and tones() == ["start", "fail"] and "The time between two clicks is 0" in log, (tones(), log))
tell("--toggle")
tell("--toggle")
keys("Escape")
time.sleep(0.4)
log = max((home / "state/tux-clicker/logs").iterdir()).read_text()
expect("once, however often it is pressed", log.count("The time between two clicks is 0") == 1 and tones() == ["start", "fail"], (tones(), log))
keys("ctrl+Tab", "ctrl+Tab", "shift+Tab", "space")     # to the last button of the page SYSTEM
copied = subprocess.run([sys.executable, "-c", "from PySide6.QtGui import QGuiApplication as App; app = App([]); print(app.clipboard().text())"], capture_output=True, text=True).stdout
expect("the command for a key of the desktop can be copied", copied == f'"{command[0]}" --toggle\n', copied)
end()
receiver.kill()

version = re.search(r'^version = "(\d+\.\d+)\.', (here.parent / "Cargo.toml").read_text(), re.MULTILINE)[1]
told = {wish: said(wish) for wish in ("--version", "--help", "--check", "--appimage-version")}
expect("the app says its version", told["--version"].startswith(f"Tux Clicker {version}") and "Tux Clicker" in told["--help"] and "Clicks:" in told["--check"], told)
finish()
