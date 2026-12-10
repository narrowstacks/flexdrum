#!/usr/bin/env python3
"""Signs the standalone flexctl zips and writes flexctl.json, which `flexctl self-update` and the
install scripts (packaging/install/) read through releases/latest/download. See
docs/releasing.md.

  tools/release/flexctl.py --version 0.2.0 dist/flexctl-0.2.0-*.zip

Each build script leaves a zip holding only the binary (flexctl-<version>-<platform>.zip, with
platform one of macos, windows-x64, windows-arm64, linux-x86_64, linux-aarch64). This adds
flexctl.sig, the binary's Ed25519 signature made with the appcasts' key and sign_update (see
appcast.py for where the key comes from), rewrites the zip in place, and lists every zip with
its size and SHA-256 in flexctl.json, one platform per line so a shell script can read it.
Standard library only; runs on a Mac.
"""

import argparse
import hashlib
import json
import re
import subprocess
import tempfile
import zipfile
from pathlib import Path

from appcast import sign

NAME = re.compile(r"flexctl-(?P<version>[^-]+(?:-[a-z]+\.\d+)?)-(?P<platform>macos|windows-x64|windows-arm64|linux-x86_64|linux-aarch64)\.zip")


def sign_zip(tool, path):
    """Adds flexctl.sig next to the binary, keeping the binary's entry (and its Unix mode)."""
    with zipfile.ZipFile(path) as z:
        entries = [i for i in z.infolist() if Path(i.filename).name in ("flexctl", "flexctl.exe")]
        if len(entries) != 1:
            raise SystemExit(f"{path}: expected one flexctl binary, found {len(entries)}")
        info = entries[0]
        data = z.read(info)
    with tempfile.TemporaryDirectory() as tmp:
        binary = Path(tmp) / Path(info.filename).name
        binary.write_bytes(data)
        signature = sign(tool, binary)
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(info, data)
        sig = zipfile.ZipInfo("flexctl.sig", date_time=info.date_time)
        sig.external_attr = 0o100644 << 16
        z.writestr(sig, signature + "\n", zipfile.ZIP_DEFLATED)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--version", required=True)
    ap.add_argument("--sign-update", help="Sparkle's sign_update (default: tools/release/fetch-sparkle.sh)")
    ap.add_argument("--out-dir", default="dist")
    ap.add_argument("zips", nargs="+")
    a = ap.parse_args()

    tool = a.sign_update or subprocess.run(
        [str(Path(__file__).with_name("fetch-sparkle.sh"))], check=True, capture_output=True, text=True
    ).stdout.strip() + "/bin/sign_update"

    files = {}
    for z in map(Path, a.zips):
        m = NAME.fullmatch(z.name)
        if not m or m["version"] != a.version:
            raise SystemExit(f"{z.name}: expected flexctl-{a.version}-<platform>.zip")
        sign_zip(tool, z)
        data = z.read_bytes()
        files[m["platform"]] = {"name": z.name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}

    lines = [f'    {json.dumps(p)}: {json.dumps(f)}' for p, f in sorted(files.items())]
    text = '{\n  "version": %s,\n  "files": {\n%s\n  }\n}\n' % (json.dumps(a.version), ",\n".join(lines))
    json.loads(text)
    out = Path(a.out_dir) / "flexctl.json"
    out.write_text(text)
    print(out)


if __name__ == "__main__":
    main()
