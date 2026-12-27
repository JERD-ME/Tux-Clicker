# Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
"""Writes assets/licenses.txt, which the app shows: the licenses of everything in the program. To be run after a change of Cargo.lock.

    python3 packaging/licenses.py [--check]

--check: only say whether the file is up to date. It needs cargo with the source of all crates, and the documentation of Rust and musl."""
import json
import re
import subprocess
import sys
from pathlib import Path

here = Path(__file__).resolve().parent.parent
LINE = "=" * 78
TARGET = "x86_64-unknown-linux-musl"
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def run(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True, cwd=here).stdout


def in_program():
    """The crates whose code is in the program, not those that only help to build it."""
    data = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET))
    crates = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    todo, found = [data["resolve"]["root"]], set()
    while todo:
        one = todo.pop()
        if one in found or any("proc-macro" in t["kind"] for t in crates[one]["targets"]):
            continue
        found.add(one)
        todo += [d["pkg"] for d in nodes[one]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    found.discard(data["resolve"]["root"])
    return sorted((crates[c] for c in found), key=lambda c: (c["name"], c["version"]))


def texts(crate):
    """The text of its license. Where there is a choice, that is the MIT license."""
    folder = Path(crate["manifest_path"]).parent
    files = [f for f in sorted(folder.rglob("*")) if f.is_file() and re.match(r"(un)?licen[sc]e|copying|copyright|notice", f.name, re.I) and f.suffix not in (".rs", ".html", ".py")]
    choice = "MIT" in crate["license"] and " AND " not in crate["license"]
    if choice and (mit := [f for f in files if "mit" in f.name.lower()]):
        files = [f for f in files if f in mit or re.match("copyright|notice", f.name, re.I)]
    if not files:
        assert choice, crate["name"]
        files = [folder / "none"]
        return ["The MIT License\n\nCopyright (c) " + (", ".join(re.sub(r"\s*<.*?>", "", a) for a in crate["authors"]) or f"the authors of {crate['name']}") + "\n\n" + MIT]
    return [f.read_text(encoding="utf-8", errors="replace").strip() for f in files]


def main():
    crates = in_program()
    components = [("VT323 (font)", "OFL-1.1"), (run("rustc", "--version").split(" (")[0].replace("rustc", "Rust standard library"), "MIT OR Apache-2.0"), ("musl (C library)", "MIT and others")]
    components += [(f"{c['name']} {c['version']}", c["license"].replace("/", " OR ")) for c in crates]
    parts = [("Tux Clicker: GNU General Public License, version 3 or any later version", (here / "LICENSE").read_text()),
             ("Bundled components", "\n".join(f"{name}: {license}" for name, license in components)),
             ("The font VT323: SIL Open Font License", (here / "assets/fonts/OFL.txt").read_text())]
    rust = Path(run("rustc", "--print", "sysroot").strip()) / "share/doc"
    parts.append(("The standard library of Rust: MIT License", (rust / "cargo/LICENSE-MIT").read_text()))
    parts.append(("The C library musl: MIT License and others", Path("/usr/share/doc/musl/copyright").read_text()))
    same = {}
    for crate in crates:
        for text in texts(crate):
            key = re.sub(r"\W+", " ", text).lower()
            same.setdefault(key, (text, []))[1].append(f"{crate['name']} {crate['version']}")
    parts += [("The Rust " + ("crates " if len(names) > 1 else "crate ") + ", ".join(names), text) for text, names in same.values()]
    whole = "\n\n".join(f"{LINE}\n{name}\n{LINE}\n\n" + "\n".join(line.rstrip() for line in text.replace("\t", "    ").replace("\f", "").strip().splitlines()) for name, text in parts) + "\n"
    file = here / "assets/licenses.txt"
    if "--check" in sys.argv:
        sys.exit(0 if file.read_text(encoding="utf-8") == whole else "assets/licenses.txt is out of date: run python3 packaging/licenses.py")
    file.write_text(whole, encoding="utf-8")
    print(f"{len(parts)} licenses, {len(whole):,} letters")


main()
