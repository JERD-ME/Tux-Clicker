# Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
"""The welcome screen and the page SETTINGS on a real X server: the languages, the updates, the settings in a file, the logs and the licenses.

    DISPLAY=:51 python tests/settings_test.py dist/Tux_Clicker-x86_64.AppImage

What it needs is in app.py, and openssl for a stand-in of GitHub on this PC. Nothing is asked on the internet."""
import hashlib
import json
import shutil
import socket
import ssl
import stat
import subprocess
import threading
import time

from app import clicks, command, count, end, env, expect, finish, front, home, keys, look, looks, opened, place, receive, running, said, settings, start, tell, x

app = home / "App Images/Tux Clicker.AppImage"  # a copy, because the updates replace it
app.parent.mkdir()
shutil.copy(command[0], app)
original = app.read_bytes()
command[0] = str(app)
VERSION = said("--version").split()[2]
PROCESSOR, OTHER = {62: ("x86_64", "aarch64"), 183: ("aarch64", "x86_64")}[original[18]]    # the one that this file is for, and one that it isn't for

SETTINGS = ["ctrl+Tab"] * 3                     # from the page CLICKER, where START has the focus
LICENSES, LOGS, LOAD, SAVE, MENU, DAILY, CHECK, TOUR, SOUNDS = (["shift+Tab"] * n for n in range(1, 10))     # from START back to these
PAGE = "https://github.com/JERD-ME/Tux-Clicker/releases"
logs = home / "state/tux-clicker/logs"


def log():
    """The newest one."""
    return max(logs.iterdir()).read_text()


def inside():
    """What the middle of the window looks like. The header moves, so it isn't a part of this."""
    left, top, wide, high = place()
    return subprocess.run(["import", "-window", "root", "-crop", f"{wide - 260}x{high - 260}+{left + 210}+{top + 150}", "-depth", "8", "rgb:-"], capture_output=True, check=True).stdout


def differ(a, b):
    """How much of two pictures isn't the same, from 0 to 1."""
    return sum(abs(p - q) > 40 for p, q in zip(a, b)) / len(a)


# ---- a stand-in for GitHub, behind a proxy ----

def certificate(name, *more):
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2", "-keyout", home / f"{name}.key", "-out", home / f"{name}.pem", *more],
                   check=True, capture_output=True)


certificate("root", "-subj", "/CN=Test root")
certificate("site", "-subj", "/CN=api.github.com", "-CA", home / "root.pem", "-CAkey", home / "root.key", "-addext", "subjectAltName=DNS:api.github.com,DNS:github.com,DNS:files.example.org",
            "-addext", "basicConstraints=critical,CA:FALSE")
answer = [200, []]                              # what it says
file = [b"", "https://files.example.org/x", None]       # what it sends as the file of a release, where from, and after how many bytes the connection breaks
asked = []                                      # what it was asked
door = socket.create_server(("127.0.0.1", 0))
secure = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
secure.load_cert_chain(home / "site.pem", home / "site.key")


def heads(stream):
    text = b""
    while b"\r\n\r\n" not in text and (more := stream.recv(4096)):
        text += more
    return text.decode()


def serve():
    while True:
        client, _ = door.accept()
        try:
            wanted = heads(client).split()[:2]
            client.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
            with secure.wrap_socket(client, server_side=True) as stream:
                asked.append((*wanted, heads(stream)))
                code, more, body = answer[0], "", json.dumps(answer[1]).encode()
                if wanted[1] == "github.com:443":
                    code, more, body = 302, f"Location: {file[1]}\r\n", b""
                elif wanted[1] != "api.github.com:443":
                    code, body = 200, file[0]
                sent = body if wanted[1] != "files.example.org:443" else body[:file[2]]
                stream.sendall(f"HTTP/1.1 {code} X\r\n{more}Content-Length: {len(body)}\r\nConnection: close\r\n\r\n".encode() + sent)
        except OSError:                         # it didn't like the certificate
            client.close()


threading.Thread(target=serve, daemon=True).start()
for name in ("https_proxy", "HTTPS_PROXY", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy", "NO_PROXY", "no_proxy"):
    env.pop(name, None)
env["HTTPS_PROXY"] = f"http://127.0.0.1:{door.getsockname()[1]}"
env["SSL_CERT_FILE"] = str(home / "root.pem")


def release(tag, **more):
    return {"tag_name": tag, "published_at": "2027-01-02T03:04:05Z", "html_url": f"{PAGE}/tag/{tag}", "draft": False, "prerelease": False} | more


def program(version, more=""):
    """Something that says it is this version of the app, and otherwise only writes down that it was started."""
    return f"#!/bin/sh\n[ \"$1\" = --version ] && echo 'Tux Clicker {version}' && exit\necho {version} >>'{home}/started'\n{more}".encode()


def offer(version, body, **more):
    """A release with this file for this processor, and before it one for another."""
    file[0] = body
    asset = {"name": f"Tux_Clicker-{PROCESSOR}.AppImage", "state": "uploaded", "size": len(body), "digest": "sha256:" + hashlib.sha256(body).hexdigest(),
             "browser_download_url": f"{PAGE}/download/{version}/Tux_Clicker-{PROCESSOR}.AppImage"}
    other = asset | {name: asset[name].replace(PROCESSOR, OTHER) for name in ("name", "browser_download_url")} | {"digest": "sha256:" + "0" * 64}
    answer[:] = [200, [release(version, assets=[{"name": "SHA256SUMS"}, other, asset | more])]]


def wait_for(*words, since=0):
    """Until the log says one of these. Gives that line, or the whole log."""
    for _ in range(60):
        for line in log()[since:].splitlines():
            if any(w in line for w in words):
                return line
        time.sleep(0.1)
    return log()


def ask(code, body):
    """What the log says after the button was pressed."""
    answer[:] = [code, body]
    before = log().count("Asked GitHub")
    keys("space")
    for _ in range(40):
        if log().count("Asked GitHub") > before:
            break
        time.sleep(0.1)
    return [line for line in log().splitlines() if "Asked GitHub" in line][-1]


# ---- the welcome screen ----

receiver = receive()
x("mousemove", 80, 60)
look(welcomed="no")
start(milliseconds=100)
first = inside()
t = time.monotonic()
x("key", "F6")
time.sleep(1)
x("key", "F6")
expect("the hotkey works while the welcome screen is open", 7 < count(clicks(t))[0] < 13, count(clicks(t)))
expect("it is in English at first", looks().get("language", "en") == "en", looks())
pages = [first]
for _ in range(3):
    keys("Return")
    pages.append(inside())
expect("it has four pages", all(differ(a, b) > 0.005 for n, a in enumerate(pages) for b in pages[:n]), [differ(pages[0], b) for b in pages])
keys("Return")
after = inside()
end()
expect("and is remembered as seen", looks().get("welcomed") == "yes", looks())
start()
front("^Tux Clicker$")
expect("it doesn't come again", differ(after, inside()) < 0.005 < differ(first, inside()), (differ(after, inside()), differ(first, inside())))     # the page says which key was heard
keys(*SETTINGS, *TOUR, "space")
expect("until the button in the settings is pressed", differ(first, inside()) < 0.005, differ(first, inside()))
keys("Escape")
end()

# ---- the languages ----

start()
keys(*SETTINGS)
english = inside()
end()
seen = {}
for code in ("de", "es", "fr", "pt_BR"):
    look(language=code)
    start()
    keys(*SETTINGS)
    seen[code] = inside()
    end()
    expect(f"the page is in another language: {code}", all(differ(seen[code], other) > 0.01 for other in (english, *(seen[c] for c in seen if c != code))))
expect("the command line is too", "mostrar a versão" in said("--help"), said("--help"))
expect("what a report says stays in English", "Session:" in said("--check") and f"Processor: {PROCESSOR}\n" in said("--check"), said("--check"))
look()
start()
keys(*SETTINGS, *SOUNDS, *["shift+Tab"] * 2, "Right")               # over the startup screen to the languages
expect("another one is there at once, without a new start", looks()["language"] == "de" and differ(english, inside()) > 0.01, looks())
expect("the log stays in English", "was opened" in log() and "wurde" not in log(), log())
end()

# ---- the logs and the licenses ----

look()
opened.unlink(missing_ok=True)
start(milliseconds=50)
x("mousemove", 80, 60)
x("key", "F6")
time.sleep(0.5)
x("key", "F6")
time.sleep(0.3)
expect("the log says what heard the hotkey, and which clicks were made", all(words in log() for words in ("The hotkey was heard: X11", "Clicks begin: Left button, every 0.05 s", "Clicks end: ")), log())
expect("only the user can read it", stat.S_IMODE(max(logs.iterdir()).stat().st_mode) == 0o600 and stat.S_IMODE(logs.stat().st_mode) == 0o700)
keys(*SETTINGS, *LOGS, "space")
expect("the button opens their folder", opened.read_text().split() == [str(logs)], opened.read_text())
before = inside()
keys("Tab", "space")
own = inside()
expect("the license of the app shows", differ(before, own) > 0.02, differ(before, own))
keys("shift+Tab", "Right")
expect("and those of its parts", differ(own, inside()) > 0.02, differ(own, inside()))
parts = inside()
keys("Escape")
expect("Esc closes them", differ(parts, inside()) > 0.02)
keys("space")
expect("and the button that opened them has the keyboard again", differ(own, inside()) < 0.002, differ(own, inside()))
keys("Escape")
end()

# ---- the check for updates ----

expect("turned off, the app asks nobody by itself", not asked, asked)
start()
keys(*SETTINGS, *CHECK)
expect("no release", "No release was found" in ask(200, []), log())
expect("a project that isn't public", "No release was found" in ask(404, {"message": "Not Found"}), log())
expect("a problem of GitHub", "GitHub has a problem (error 502)" in ask(502, []), log())
expect("too many questions", "doesn't answer more questions" in ask(403, []), log())
expect("something else than a list", "couldn't be read" in ask(200, "<html>"), log())
expect("the same version", f"You have the newest version, {VERSION}, from 2027-01-02" in ask(200, [release(f"v{VERSION}"), release("v0.5.0")]), log())
expect("nothing is kept of that", "updates-found" not in looks() or not looks()["updates-found"], looks())
expect("a pre-release isn't for everybody", f"You have the newest version, {VERSION}," in ask(200, [release(f"v{VERSION}"), release("v7.1", prerelease=True)]), log())
expect("a newer version", f"Version 7.1 is there, from 2027-01-02. You have {VERSION}." in ask(200, [release(f"v{VERSION}"), release("v7.1"), release("v7.2", draft=True)]), log())
where, whom, question = asked[-1]
lines = question.split("\r\n")
expect("it asks GitHub and nobody else", where == "CONNECT" and whom == "api.github.com:443" and lines[0] == "GET /repos/JERD-ME/Tux-Clicker/releases?per_page=50 HTTP/1.1", (where, whom, question))
expect("and says nothing about the user or the PC", {line.split(":")[0].lower() for line in lines[1:] if line} <= {"host", "user-agent", "accept", "accept-encoding"} and "user-agent: Tux-Clicker" in question.replace("User-Agent", "user-agent"), question)
opened.unlink(missing_ok=True)
keys("Tab", "Tab", "space")                     # over "Update now"
expect("the button opens the page of the new version", opened.exists() and opened.read_text().split() == [f"{PAGE}/tag/v7.1"], opened.exists() and opened.read_text())
keys("shift+Tab", "shift+Tab")
expect("a page elsewhere isn't opened", "Version 7.1" in ask(200, [release("v7.1", html_url="https://example.com/")]), log())
opened.unlink(missing_ok=True)
keys("Tab", "Tab", "space")
expect("but the one of the project", opened.read_text().split() == [PAGE], opened.read_text())
expect("nothing is installed without being asked to", app.read_bytes() == original and {whom for _, whom, _ in asked} == {"api.github.com:443"})


def renew():
    """Presses "Update now", and gives what the log says about the end of that."""
    since = len(log())
    keys("space")
    return wait_for("couldn't be put", "is in the place of this one, and", "has no file", since=since)


def untouched():
    return app.read_bytes() == original and [f.name for f in app.parent.iterdir()] == [app.name]


keys("shift+Tab")                               # to "Update now"
expect("a release without a file", "no file that the app can check" in renew() and untouched(), log())
offer("7.1", program("7.1"), digest=None)
expect("one that GitHub has no checksum for", "no file that the app can check" in renew() and untouched(), log())
offer("7.1", program("7.1"), name="SHA512SUMS")
expect("one that is only there for another processor", "no file that the app can check" in renew() and untouched(), log())
offer("7.1", program("7.1"), browser_download_url=f"https://github.com/somebody/else/releases/download/7.1/Tux_Clicker-{PROCESSOR}.AppImage")
expect("one of another project", "no file that the app can check" in renew() and untouched(), log())
offer("7.1", program("7.1"))
file[0] = program("7.3")
expect("a file that isn't the one that was uploaded", "isn't the file of the release" in renew() and untouched(), log())
offer("7.1", program("7.1"), size=20)
expect("one that is longer than it should be", "isn't the file of the release" in renew() and untouched(), log())
offer("7.1", program("7.1") + b"#" * 200000)
file[2] = 90000
expect("a connection that breaks", "The download was cut off" in renew() and untouched(), log())
file[2] = None
offer("7.1", program("7.2"))
expect("a file of another version", "doesn't start on this PC" in renew() and untouched(), log())
offer("7.1", b"\x7fELF nothing that runs")
expect("a file that doesn't run", "doesn't start on this PC" in renew() and untouched(), log())
offer("7.1", program("7.1"))
file[1] = "http://files.example.org/x"
expect("a way without encryption", "couldn't be put" in renew() and untouched(), log())
file[1] = "https://files.example.org/x"
expect("none of them was started", not (home / "started").exists())
app.chmod(0o750)
expect("the right one is installed", "Version 7.1 is in the place" in renew() and app.read_bytes() == program("7.1") and stat.S_IMODE(app.stat().st_mode) == 0o750, log())
expect("the open window goes on", running() and [f.name for f in app.parent.iterdir()] == [app.name], list(app.parent.iterdir()))
t = time.monotonic()
x("key", "F6")
time.sleep(0.6)
x("key", "F6")
expect("and its hotkey works", count(clicks(t))[0] > 3, count(clicks(t)))
offer("7.2", program("7.2", "exit 1"))
keys("shift+Tab")
ask(*answer)
since = len(log())
keys("Tab", "Tab", "space")                     # over "Restart now"
expect("one that is newer still replaces that", "7.2 is in the place" in wait_for("7.2 is in the place", "couldn't be put", since=since) and app.read_bytes() == program("7.2", "exit 1"), log())
keys("shift+Tab", "Tab", "space")
time.sleep(0.5)
expect("the button starts the new one", (home / "started").exists() and (home / "started").read_text().split() == ["7.2"], log())
expect("and without that taking over, this window stays", running())
app.write_bytes(program("7.0"))                 # the same file, but let it look like somebody else's
other = app.with_name("other")
shutil.copy(app, other)
other.replace(app)
offer("7.3", program("7.3"))
keys("shift+Tab")
ask(*answer)
keys("Tab", "Tab", "space")
expect("a file that somebody else has put there stays", "There is another file now" in wait_for("There is another file", "7.3 is in the place") and app.read_bytes() == program("7.0"), log())
end()


def restore():
    app.unlink()
    app.write_bytes(original)
    app.chmod(0o755)


restore()
look()
answer[:] = [200, []]
many = len(asked)
start()
keys(*SETTINGS, *DAILY, "space")
time.sleep(1)
expect("once it is turned on, it asks at once", looks()["updates-daily"] == "yes" and len(asked) == many + 1 and untouched(), (looks(), len(asked) - many))
end()
restore()
look(**{"updates-daily": "", "welcomed": "no"})
offer("7.4", program("7.4"))
many = len(asked)
start(wait=2)
expect("nobody is asked before the welcome screen has shown the choice", len(asked) == many, asked[many:])
front("^Tux Clicker$")
keys("Escape")
expect("then it updates by itself, from the start on", "7.4 is in the place" in wait_for("7.4 is in the place", "couldn't be put") and app.read_bytes() == program("7.4"), log())
expect("with one question and one download", [whom for _, whom, _ in asked[many:]] == ["api.github.com:443", "github.com:443", "files.example.org:443"], asked[many:])
end()
restore()
offer("0.5", program("0.5"))
look(**{"updates-daily": "yes"})
many = len(asked)
start(wait=2)
expect("an older version is never installed", len(asked) == many + 1 and untouched(), log())
end()
start(wait=2)
expect("it doesn't ask again on the same day", len(asked) == many + 1, len(asked) - many)
end()
offer("7.5", program("7.6"))
look(**{"updates-daily": "yes", "updates-asked": int(time.time()), "updates-found": f"7.5 2027-01-02 {PAGE}/tag/7.5"})
start(wait=2)
expect("one that is known but not installed yet is tried again at the next start", "doesn't start on this PC" in wait_for("doesn't start on this PC") and untouched(), log())
end()

# ---- the settings in a file ----

saved, before = home / "tux-clicker-settings.json", home / "config/tux-clicker/settings-before.json"
F8 = '"{\\"code\\": 66, \\"key\\": \\"F8\\", \\"mods\\": [], \\"sign\\": \\"\\"}"'
look(colour="amber", language="es")
start(milliseconds=40, hotkey=F8, alternate=1, **{"second-button": 273, "portal-token": "secret"})
keys(*SETTINGS, *SAVE, "space")
time.sleep(0.5)
there = json.loads(saved.read_text())
expect("the settings are saved to a file", there["app"] == "Tux Clicker" and there["look"]["colour"] == "amber" and there["clicks"]["milliseconds"] == "40" and "F8" in there["clicks"]["hotkey"], there)
expect("without what is only for this PC", "secret" not in saved.read_text() and "welcomed" not in there["look"], there)
saved.write_text("mine")
keys("space")
time.sleep(0.5)
keys("Return")                                  # on "Cancel"
expect("a file that is there isn't replaced without a yes", saved.read_text() == "mine")
end()
start(milliseconds=40, hotkey=F8, alternate=1, **{"second-button": 273})
keys(*SETTINGS, *SAVE, "space")
time.sleep(0.5)
keys("Tab", "Return")
time.sleep(0.5)
expect("and with one it is", saved.read_text() != "mine" and json.loads(saved.read_text())["clicks"] == there["clicks"], saved.read_text())
end()
look(colour="blue", **{"terminal-sounds": "no"})
start(milliseconds=500, count=7, ends=1)
keys(*SETTINGS, *LOAD[:-1], "shift+Tab")
blue = inside()
keys("space")
time.sleep(0.5)
expect("nothing changes before the answer", looks()["colour"] == "blue", looks())
keys("Return")
time.sleep(0.5)
now = (home / "config/tux-clicker/clicks.conf").read_text()
expect("the settings of the file are there at once", looks()["colour"] == "amber" and looks()["language"] == "es" and "milliseconds=40" in now and "ends=0" in now and "alternate=1" in now and differ(blue, inside()) > 0.02, (looks(), now))
expect("what the file doesn't have is as at first", looks().get("terminal-sounds") in (None, "yes"), looks())
expect("those of before are kept", json.loads(before.read_text())["look"]["colour"] == "blue" and json.loads(before.read_text())["clicks"]["milliseconds"] == "500", before.read_text())
t = time.monotonic()
front("^receiver$")
x("key", "F8")
time.sleep(1)
x("key", "F8")
got = clicks(t)
expect("the hotkey, the time between two clicks and the two in turn too", all(8 < count(got, one)[0] < 15 for one in (1, 2)), [count(got, one) for one in (1, 2)])
saved.write_text('{"app": "Tux Crew"}')
front("^Tux Clicker$")
keys("space")
expect("another file changes nothing", "This isn't a file with the settings of this app" in wait_for("couldn't be loaded") and looks()["colour"] == "amber", log())
saved.unlink()
keys("space")
expect("and no file neither", "There is no file" in wait_for("There is no file"), log())
end()

look()
certificate("stranger", "-subj", "/CN=Somebody else")
env["SSL_CERT_FILE"] = str(home / "stranger.pem")                   # the only one that is trusted now
start()
keys(*SETTINGS, *CHECK)
expect("somebody who only says that they are GitHub", "A secure connection to GitHub couldn't be made" in ask(200, [release("v9.0")]), log())
end()
env["HTTPS_PROXY"] = "http://127.0.0.1:9"                           # where nobody is
start()
keys(*SETTINGS, *CHECK)
expect("without the internet", "GitHub couldn't be reached" in ask(200, []), log())
t = time.monotonic()
x("mousemove", 80, 60)
front("^receiver$")
x("key", "F6")
time.sleep(0.6)
expect("and the hotkey works all the same", tell("--stop") == 0 and count(clicks(t))[0] > 3, count(clicks(t)))
end()
receiver.kill()
finish()
