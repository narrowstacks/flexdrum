#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt: the license notices of everything that Flexdrum ships or
offers as a download. The app (About > All Licenses), `flexctl licenses` and the release packages
all use that one file.

  tools/gen-licenses.py           write the file
  tools/gen-licenses.py --check   fail if a Rust crate in the release builds is not in the file

Run it after a change to Cargo.lock that adds a crate, or to packaging/licenses/ (the notices of
what is not a crate: copy the license file of the exact release that ships). The check compares
names only, so a version bump alone does not fail it. Standard library only.
"""

import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"
PACKAGES = ["flexdrum", "flexctl", "flexdrum-host", "flexdrum-quicklook"]
TARGETS = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
]
RULE = "=" * 78

# What is not a Rust crate: name, address, license, what it is for, file with the notice.
COMPONENTS = [
    ("film-dust", "https://github.com/gradusnikov/film-dust", "MIT",
     "The AI dust detector, an optional download. Flexdrum does not contain it. Its training\n"
     "data builds on: D. Ivanova, J. Williamson, P. Henderson, \"Simulating analogue film damage\n"
     "to analyse and improve artefact restoration on high-resolution scans\", Computer Graphics\n"
     "Forum 42(2), 2023, https://doi.org/10.1111/cgf.14749",
     "packaging/licenses/film-dust.txt"),
    ("Deep Image Orientation", "https://github.com/duartebarbosadev/deep-image-orientation-detection",
     "MIT", "The network for automatic rotation, an optional download. Flexdrum does not contain it.",
     "packaging/licenses/deep-image-orientation.txt"),
    ("Sparkle", "https://sparkle-project.org", "MIT, with parts under other licenses",
     "Updates on macOS.", "packaging/licenses/sparkle.txt"),
    ("WinSparkle", "https://winsparkle.org", "MIT", "Updates on Windows.",
     "packaging/licenses/winsparkle.txt"),
    ("AppImage runtime", "https://github.com/AppImage/type2-runtime",
     "MIT, with parts under other licenses", "Starts the Linux AppImage.",
     "packaging/licenses/appimage-runtime.txt"),
    ("Rust standard library", "https://github.com/rust-lang/rust", "MIT OR Apache-2.0",
     "Part of each program.", "packaging/licenses/rust.txt"),
    ("Lucide", "https://lucide.dev", "ISC and MIT", "The icons.", "packaging/licenses/lucide.txt"),
    ("Inter", "https://rsms.me/inter/", "SIL Open Font License 1.1",
     "The text on contact sheets.", "crates/flexdrum-imaging/data/fonts/Inter-OFL.txt"),
    ("IBM Plex Sans", "https://github.com/IBM/plex", "SIL Open Font License 1.1",
     "The text of the app on Linux, when the system has no font for it.",
     "crates/flexdrum/assets/fonts/OFL.txt"),
    ("Color themes", "https://github.com/narrowstacks/flexdrum/blob/main/docs/theming.md", "MIT",
     "The included themes.", "crates/flexdrum/assets/themes/LICENSES.md"),
]

# A crate's license files, best first: with a choice of licenses, the first one that is there.
CHOICE = ["mit", "bsd", "isc", "zlib", "0bsd", "bsl|boost", "unicode", "mpl", "cc0", "unlicense", "apache"]
IS_LICENSE = re.compile(r"(?i)^(licen[sc]e|copying|copyright|unlicense|notice|patents|ofl|third[-_ ]?party)([-_. ].*)?$")
SOURCE_CODE = {".rs", ".svg", ".c", ".h", ".cc", ".html", ".py"}
# Files with a license under another name.
MORE_FILES = {"freetype-sys": ["freetype2/docs/FTL.TXT"]}
# Folders of a crate that do not go into the program.
NOT_SHIPPED = {"tests", "test", "examples", "benches", "debian", "bazel", "target",
               "html5lib-tests", "xml5lib-tests"}


def release_crates():
    """The crates.io packages in the release programs, by (name, version)."""
    cmd = ["cargo", "tree", "--locked", "-e", "normal", "--prefix", "none", "-f", "{p}"]
    cmd += [a for t in TARGETS for a in ("--target", t)] + [a for p in PACKAGES for a in ("-p", p)]
    lines = subprocess.run(cmd, cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout
    # Our own crates show their folder after the version.
    found = re.findall(r"^(\S+) v(\S+)(?: \(proc-macro\))?(?: \(\*\))?$", lines, re.M)
    if len(found) < 100:
        sys.exit("error: could not read the output of cargo tree")
    return set(found)


def pick(files, expression):
    """The files to show of a crate's own license files."""
    if " AND " in expression or len(files) < 2:
        return files
    for kind in CHOICE:
        got = [f for f in files if re.search(kind, f.name, re.I)]
        if got:
            # The Apache license asks for the notice file too.
            notice = [f for f in files if f.name.lower().startswith("notice")]
            return got + (notice if kind == "apache" else [])
    return files


def license_files(folder, expression):
    def is_license(f):
        return f.is_file() and IS_LICENSE.match(f.name) and f.suffix not in SOURCE_CODE
    files = sorted(f for f in folder.iterdir() if is_license(f))
    # Notices of code that the crate took over: they count whatever license is picked.
    others = [f for f in files if re.search(r"third.?party", f.name, re.I)]
    own = pick([f for f in files if f not in others], expression) + others
    # C libraries and data that a crate carries, each with its own license.
    inside = defaultdict(list)
    for f in sorted(folder.rglob("*")):
        parts = f.relative_to(folder).parts[:-1]
        if not parts or NOT_SHIPPED & set(parts):
            continue
        if parts[-1].lower() in {"licenses", ".licenses"} and f.is_file():
            own.append(f)
        elif is_license(f):
            inside[f.parent].append(f)
    for files in inside.values():
        patents = [f for f in files if f.name.lower().startswith("patents")]
        bsd = [f for f in files if "bsd" in f.name.lower()]
        own += (bsd or [f for f in files if f not in patents]) + patents
    return own


def only_apache(text, at):
    """Whether a file with the Apache terms (from `at`) has no other license or notice."""
    end = text.find("END OF TERMS AND CONDITIONS", at)
    before = [line for line in text[:at].split("\n") if line.strip()]
    after = text[end:] if end >= 0 else ""
    last = after.rfind("limitations under the License.")
    rest = after[last:].split("License.", 1)[-1] if last >= 0 else ""
    # Above the terms: the title, its address and perhaps the holder and the short grant.
    return len(before) <= 16 and not rest.strip() and not re.search(
        r"Permission is hereby|Redistribution and use|\bMIT\b|\bBSD\b", text[:at] + after)


def split_notice(text):
    """(copyright lines at the top, the rest), so that crates with the same license share it."""
    text = "\n".join(line.rstrip() for line in text.replace("\r\n", "\n").split("\n")).strip()
    at = text.find("TERMS AND CONDITIONS FOR USE, REPRODUCTION")
    if at >= 0 and only_apache(text, at):
        # The full Apache text, with the holder's line above it or in the appendix.
        holders = [line.strip() for line in text.split("\n")
                   if re.match(r"\s*Copyright\b.*\d{4}", line) and not re.search(r"[\[{]", line)]
        return holders, "Apache License 2.0"
    # Below the first lines (a title, "All rights reserved"), a copyright line is part of the text.
    holders, body = [], []
    for line in text.split("\n"):
        top = sum(1 for b in body if b.strip()) < 3
        if top and re.match(r"\s*(Copyright\b|\([cC]\)|©)", line):
            holders.append(line.strip())
        else:
            body.append(line)
    return holders, "\n".join(body).strip()


def crates_part(crates):
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout)
    texts, listing, apache = {}, {}, None
    for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if (p["name"], p["version"]) not in crates or not p["source"]:
            continue
        name = p["name"]
        expression = (p["license"] or "see its license file").replace("/", " OR ").replace("  ", " ")
        listing[name] = expression
        folder = Path(p["manifest_path"]).parent
        files = license_files(folder, expression) + [folder / f for f in MORE_FILES.get(name, [])]
        if not files:
            who = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"]) or f"the {name} authors"
            texts.setdefault(f"no file {expression}", [
                f"These crates have no license file. Their license is {expression}.\n"
                "The texts of these licenses are in other parts of this file.", {}])[1][name] = [who]
        for f in files:
            text = f.read_text(encoding="utf-8", errors="replace")
            holders, body = split_notice(text)
            if body == "Apache License 2.0" and apache is None and not holders:
                apache = text.strip("\n")
            key = re.sub(r"\W+", " ", body).lower().strip()
            who = texts.setdefault(key, [body, {}])[1].setdefault(name, [])
            who += [h for h in holders if h not in who]
    out = ["RUST CRATES", "", "The source code of each crate is at https://crates.io/crates/<name>.", ""]
    out += [f"  {name}: {expression}" for name, expression in listing.items()]
    for body, users in sorted(texts.values(), key=lambda t: (-len(t[1]), t[0])):
        out += ["", RULE, ""]
        for name, holders in users.items():
            out += [f"  {name}"] + [f"      {h}" for h in holders]
        out += ["", body if body != "Apache License 2.0" else apache]
    return out


def main():
    crates = release_crates()
    if sys.argv[1:] == ["--check"]:
        listed = set(re.findall(r"^  (\S+): ", OUT.read_text(encoding="utf-8"), re.M))
        missing = sorted({n for n, _ in crates} - listed)
        if missing:
            sys.exit(f"{OUT.name} does not have: {', '.join(missing)}\nRun tools/gen-licenses.py.")
        return
    if sys.argv[1:]:
        sys.exit(__doc__)
    out = [
        "THIRD-PARTY LICENSES",
        "",
        "Flexdrum is free software under the GNU General Public License, version 3 or later:",
        "https://github.com/narrowstacks/flexdrum/blob/main/LICENSE",
        "",
        "Flexdrum uses the work of other people. This file has their names and licenses.",
        "JPEG export is based in part on the work of the Independent JPEG Group.",
        "Portions of this software are copyright The FreeType Project (https://freetype.org).",
        "",
        "Written by tools/gen-licenses.py. Do not edit it by hand.",
    ]
    for name, url, license_name, what, notice in COMPONENTS:
        text = (ROOT / notice).read_text(encoding="utf-8").strip("\n")
        out += ["", RULE, "", name.upper(), "", what, url, f"License: {license_name}", "", text]
    out += ["", RULE, ""] + crates_part(crates)
    text = "\n".join(line.rstrip() for line in "\n".join(out).split("\n")) + "\n"
    # The house style has no em dash (tools/check-em-dash.sh).
    OUT.write_text(text.replace("\u2014", "-"), encoding="utf-8")
    print(f"{OUT.name}: {len(crates)} crates, {len(text) // 1024} KB")


if __name__ == "__main__":
    main()
