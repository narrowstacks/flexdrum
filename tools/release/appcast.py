#!/usr/bin/env python3
"""Writes one OS's appcast for this release: a one-item feed, signed with the update key, that
ships as a release asset. The apps read it through releases/latest/download, which always points
at the newest published release, so earlier items are not needed. Each OS has its own file, as
Sparkle recommends (appcast.xml for macOS, appcast-windows.xml, appcast-linux.xml). See
docs/releasing.md.

  tools/release/appcast.py macos --version 0.2.0 --build 412 dist/Flexdrum-0.2.0-macos.dmg
  tools/release/appcast.py windows --version 0.2.0 \\
      windows-x64=dist/Flexdrum-0.2.0-windows-x64-setup.exe \\
      windows-arm64=dist/Flexdrum-0.2.0-windows-arm64-setup.exe
  tools/release/appcast.py linux --version 0.2.0 \\
      linux-x86_64=dist/Flexdrum-0.2.0-linux-x86_64.AppImage

The update window's text is the version's CHANGELOG.md section (tools/release/notes.sh) as plain
text (tools/release/plain-notes.sh); a version without a section is refused.

The private key comes from SPARKLE_ED_PRIVATE_KEY, handed to Sparkle's sign_update on stdin;
without it sign_update reads it from the login keychain, account "flexdrum" (where
`generate_keys --account flexdrum` put it; the default account holds other apps' key).
sign_update is the pinned one tools/release/fetch-sparkle.sh downloads, so this runs on a Mac.
Standard library only.
"""

import argparse
import email.utils
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

SPARKLE = "http://www.andymatuschak.org/xml-namespaces/sparkle"
ET.register_namespace("sparkle", SPARKLE)
REPO = "https://github.com/narrowstacks/flexdrum"
FILES = {"macos": "appcast.xml", "windows": "appcast-windows.xml", "linux": "appcast-linux.xml"}
MIN_SYSTEM = {"macos": "11.0", "windows": "10.0.17763"}
# WinSparkle runs the Inno Setup installer with these: progress and errors only, no prompts; the
# app has already been asked to quit, and Inno closes it if it is still running.
KEYCHAIN_ACCOUNT = "flexdrum"
WINDOWS_ARGS = "/SILENT /SP- /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS"


def sparkle(tag):
    return f"{{{SPARKLE}}}{tag}"


def sign(tool, path):
    key = os.environ.get("SPARKLE_ED_PRIVATE_KEY")
    cmd = [tool, "-p", str(path)]
    cmd[1:1] = ["--ed-key-file", "-"] if key else ["--account", KEYCHAIN_ACCOUNT]
    out = subprocess.run(cmd, input=key, check=True, capture_output=True, text=True).stdout.strip()
    if not re.fullmatch(r"[A-Za-z0-9+/]{86}==", out):
        sys.exit(f"sign_update gave no EdDSA signature for {path}: {out!r}")
    return out


def release_notes(version):
    """The version's CHANGELOG.md section as plain text."""
    here = Path(__file__).parent
    md = subprocess.run([str(here / "notes.sh"), version], check=True, capture_output=True, text=True).stdout
    if not md.strip():
        sys.exit(f"CHANGELOG.md has no section for {version}")
    return subprocess.run([str(here / "plain-notes.sh")], input=md, check=True, capture_output=True,
                          text=True).stdout.strip()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("os", choices=sorted(FILES))
    ap.add_argument("--version", required=True)
    ap.add_argument("--build", help="macOS: the bundle version (commit count) Sparkle compares")
    ap.add_argument("--sign-update", help="Sparkle's sign_update (default: tools/release/fetch-sparkle.sh)")
    ap.add_argument("--out-dir", default="dist")
    ap.add_argument("artifacts", nargs="+", help="macos: the DMG; windows and linux: sparkle-os=path, "
                    "sparkle-os one of windows-x64, windows-arm64, linux-x86_64, linux-aarch64")
    a = ap.parse_args()
    if a.os == "macos" and not a.build:
        sys.exit("macos needs --build: Sparkle compares it with CFBundleVersion")

    tool = a.sign_update or subprocess.run(
        [str(Path(__file__).with_name("fetch-sparkle.sh"))], check=True, capture_output=True, text=True
    ).stdout.strip() + "/bin/sign_update"

    files = []
    for spec in a.artifacts:
        os_value, sep, path = spec.partition("=")
        if not sep:
            os_value, path = None, spec
        if a.os != "macos" and not (os_value or "").startswith(a.os + "-"):
            sys.exit(f"{spec!r}: expected {a.os}-<arch>=path")
        if not Path(path).is_file():
            sys.exit(f"{path}: no such file")
        files.append((os_value, Path(path)))

    tag = f"v{a.version}"
    rss = ET.Element("rss", {"version": "2.0"})
    channel = ET.SubElement(rss, "channel")
    ET.SubElement(channel, "title").text = "Flexdrum"
    ET.SubElement(channel, "link").text = REPO
    item = ET.SubElement(channel, "item")
    ET.SubElement(item, "title").text = f"Flexdrum {a.version}"
    ET.SubElement(item, "link").text = f"{REPO}/releases/tag/{tag}"
    ET.SubElement(item, "pubDate").text = email.utils.formatdate(usegmt=True)
    # The Mac compares the bundle version (a build number); Windows and Linux the version itself.
    ET.SubElement(item, sparkle("version")).text = a.build if a.os == "macos" else a.version
    ET.SubElement(item, sparkle("shortVersionString")).text = a.version
    ET.SubElement(item, sparkle("fullReleaseNotesLink")).text = f"{REPO}/releases/tag/{tag}"
    ET.SubElement(item, "description", {sparkle("format"): "plain-text"}).text = release_notes(a.version)
    if a.os in MIN_SYSTEM:
        ET.SubElement(item, sparkle("minimumSystemVersion")).text = MIN_SYSTEM[a.os]
    for os_value, path in files:
        attrs = {
            "url": f"{REPO}/releases/download/{tag}/{path.name}",
            "length": str(path.stat().st_size),
            "type": "application/octet-stream",
        }
        if os_value:
            attrs[sparkle("os")] = os_value
        if a.os == "windows":
            attrs[sparkle("installerArguments")] = WINDOWS_ARGS
        attrs[sparkle("edSignature")] = sign(tool, path)
        ET.SubElement(item, "enclosure", attrs)

    ET.indent(rss)
    out = Path(a.out_dir) / FILES[a.os]
    out.parent.mkdir(parents=True, exist_ok=True)
    ET.ElementTree(rss).write(out, encoding="utf-8", xml_declaration=True)
    print(out)


if __name__ == "__main__":
    main()
