#!/usr/bin/env python3
# Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
"""Brings the files in languages/ up to date with the texts in the code, and shows how far each one is. The way it works is that of Tux Crew.

    python3 translate.py            update every language
    python3 translate.py --check    only say whether every language has every text

Only the standard library is needed. The files are ordinary .po files, which Poedit, Lokalize or Weblate can open.
In the code, a text to translate stands in tr!, trn!, say! or later!, or is what failed() or refused() says."""
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
FILES = HERE / "languages"
TEXT = r'"((?:[^"\\]|\\.)*)"'
CALL = re.compile(rf"\b(trn!|tr!|say!|later!|failed|refused)\(\s*{TEXT}(?:\s*,\s*{TEXT})?")
ESCAPES = {"n": "\n", "t": "\t"}


def plain(text):
    return re.sub(r"\\(.)", lambda m: ESCAPES.get(m[1], m[1]), text)


def quoted(text):
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n").replace("\t", "\\t") + '"'


def collect():
    """English text -> the form for several, and where it is used."""
    found = {}
    for path in sorted((HERE / "src").rglob("*.rs")):
        code = "\n".join(line for line in path.read_text(encoding="utf-8").split("#[cfg(test)]\nmod tests")[0].splitlines() if not line.strip().startswith("//"))
        for kind, one, several in CALL.findall(code):
            if one and plain(one) not in found:
                found[plain(one)] = plain(several) if kind == "trn!" else "", str(path.relative_to(HERE))
    return found


def read(path):
    """The head of a file, and for each text the remarks of the translator and the forms."""
    head, done = "", {}
    for block in re.split(r"\n\s*\n", path.read_text(encoding="utf-8").strip()):
        parts, key = {}, ""
        for line in block.splitlines():
            if m := re.fullmatch(r'(msgid|msgid_plural|msgstr(?:\[\d\])?)?\s*"(.*)"\s*', line):
                key = m[1] or key
                parts[key] = parts.get(key, "") + plain(m[2])
        if parts.get("msgid") == "":
            head = block
        elif "msgid" in parts:
            remarks = [line for line in block.splitlines() if line.startswith("#") and not line.startswith("#:")]
            done[parts["msgid"]] = remarks, [parts[k] for k in sorted(parts) if k.startswith("msgstr")]
    return head, done


def written(head, texts, done):
    out = [head]
    for text, (several, where) in texts.items():
        remarks, forms = done.get(text, ([], []))
        rows = [*remarks, f"#: {where}", f"msgid {quoted(text)}"]
        if several:
            rows += [f"msgid_plural {quoted(several)}"] + [f"msgstr[{n}] {quoted(form)}" for n, form in enumerate([*forms, "", ""][:2])]
        else:
            rows.append(f"msgstr {quoted(forms[0] if len(forms) == 1 else '')}")
        out.append("\n".join(rows))
    return "\n\n".join(out) + "\n"


def main():
    texts, bad = collect(), []
    for path in sorted(FILES.glob("*.po")):
        head, done = read(path)
        new = written(head, texts, done)
        if "--check" not in sys.argv:
            path.write_text(new, encoding="utf-8")
        elif new != path.read_text(encoding="utf-8"):
            bad.append(f"{path.name} is out of date: run python3 translate.py")
        ready = sum(text in done and all(done[text][1]) and not any("fuzzy" in r for r in done[text][0]) for text in texts)
        print(f"{path.stem}: {ready} of {len(texts)}")
        if ready < len(texts):
            bad.append(f"{path.name} lacks {len(texts) - ready}")
    sys.exit("\n".join(bad) if bad and "--check" in sys.argv else 0)


main()
