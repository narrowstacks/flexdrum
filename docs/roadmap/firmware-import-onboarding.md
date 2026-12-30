# Firmware import during onboarding

Status: done (follow-ups listed) | Size: M | Group: Scanning and hardware
Depends on: nothing for the import itself; hardware-bring-up-848 to prove the imported set loads

Implemented (2026-12-05): `flextight::firmware::import` (pure Rust: the Mac and Windows
`.zip` downloads, the bare Windows installer and `.mpkg` (bundle or flat xar), installed folders), SHA-256 table plus structural
checks, storage with a manifest, `flexctl firmware import|show`, the first-run "Scanner Firmware"
sheet, the Scanner firmware rows in Settings > Scanning, and the real-scanner gate.

## Goal

On first launch (and from Settings later) walk the user through getting the scanner firmware
without the app ever redistributing Hasselblad files: link to Hasselblad's own FlexColor download
page, let the user pick the installer they downloaded (Mac or Windows), extract only the firmware
files from it, verify them, and store them in the app's support folder. Scanning a real scanner
stays disabled until a verified set is present; the simulator works without one.

## Background

- The driver needs `OSCode.BIN`, `P3Main.bit` and `P3CCD.bit` for the 848 (`949Main.bit` /
  `949CCD.bit` for the 949, X1 and X5), read from `Resources/Firmware/` in the Mac app
  (docs/re/scanner-lifecycle.md, section 1.1; `crates/flextight/src/firmware.rs`).
- **Platform does not matter for the 848 files (confirmed).** The Mac FlexColor 4.8 bundle and the
  Windows installer ship byte-identical `oscode.bin`, `p3main.bit`, `p3ccd.bit` and
  `osloader.bin` (same SHA-1 and size). So the user may import either installer, whatever OS
  they run the app on. Do not ask them to fetch the "matching" one.
- The sets are not identical overall: the Mac bundle also carries `949main.BIT` / `949ccd.BIT`,
  `oscode184.bin`, and `OSCodeCCIxzeed.bin` only as `.cpgz` archives, while the Windows set has
  extra files (`fwcode.bin`, `pgacode*.bin`, `CC3250*.bin`, ...) for other models. Each installer
  must be checked per scanner model, not assumed complete.
- File names differ in case between installers (`oscode.bin` vs `OSCode.BIN`, `ccd.BIT`), so
  matching must be case-insensitive.
- `tools/re/extract.sh` already unpacks both installers for RE work. The import should reuse that
  knowledge in Rust (no shelling out to `pkgutil`/`7z` at runtime on Windows/Linux).

## What was built

- **Inputs**: Hasselblad serves both downloads as a `.zip`. Accepted, with the platform found
  from the contents, never the file name:
  1. the Windows `.zip` as downloaded (`fc4891win/SetupFlexColor4891.exe` inside);
  2. the bare Windows installer: `SetupFlexColor4891.exe` (a WinZip self-extractor holding
     `fc/FlexColor_v4891_Installer.exe`) or that inner Advanced Installer exe (an MSZIP CAB
     appended to the PE);
  3. the Mac `.zip` as downloaded (`FlexColor 4.8.13 Installer.mpkg` inside);
  4. the bare `.mpkg`: the real 4.8.13 one is a bundle (a directory tree whose
     `Contents/Packages/*.pkg/Contents/Archive.pax.gz` is gzip'd odc cpio). Inside a zip it is
     read in place from the zip entries, no temp folder. Flat (xar) `.mpkg`/`.pkg` packages are
     read too: TOC, then each component's `Payload` as gzip'd or pbzx (chunked xz) cpio;
  5. an installed `FlexColor.app` or Windows `FlexColor` program folder.
  All in pure Rust (`zip`, `cab`, `flate2`, `lzma-rust2`), no external tools on any OS. The
  owner's real `flexcolor-4.8.13-installer.zip` and `flexcolor-windows.zip`, the unzipped
  `SetupFlexColor4891.exe`, the inner installer exe and the bundle `.mpkg` all give the identical,
  verified set. No flat `.mpkg` from Hasselblad was available, so that path is covered by
  synthetic tests only. The file picker accepts files and folders (GPUI's picker has no type
  filter, and a bundle `.mpkg` is a folder); anything else is refused with a reason.
- Only `OSCode.BIN`, `P3Main.bit` and `P3CCD.bit` are taken, matched by name case-insensitively
  (`oscode184.bin`, `949main.BIT`, the Windows `main.BIT`/`ccd.BIT`, which are the 949 files,
  and AppleDouble `._` files are ignored). Disk images, flat `.pkg` and `.msi` files are
  recognised and refused with a hint.
- **Verification**: `KNOWN` holds the SHA-256 of the three 4.8 files (the only facts from the
  installers in the repo). Structural checks: OS code 131072 bytes with a `Flextight 848`
  version; FPGA files with the Xilinx header, the expected design and part (`p3main.ncd` on
  `2s100fg256`, `x3-ccd.ncd` on `2s50tq144`), a nonzero version byte, a bitstream length that
  matches the header and the sync word. Known files are "Verified"; valid unknown ones are
  "Checked (not a known release)" with a warning; OS code older than R185 adds a warning; damaged
  files are refused. With several candidates, known beats unknown, then the newest version.
- **Storage**: `Firmware/848/` in the app's config folder (Application Support/Flexdrum on
  macOS, `$FLEXDRUM_CONFIG_DIR` when set) with `manifest.json` (source, origin path inside it,
  size, SHA-256, version, known release, warnings). Written to a temp folder and renamed into
  place. On launch the files are hashed again against the manifest; a changed file counts as no
  firmware. `import::load_microcode` gives the driver the file that an older scanner takes at power-on.
- **CLI**: `flexctl firmware import SOURCE [--root DIR] [--check]`, `flexctl firmware show`.
- **App** (`crates/flexdrum/src/workspace/firmware.rs`): the "Scanner Firmware" sheet opens once
  on the first launch without firmware (not under the UI harness unless the script sets
  `FLEXDRUM_SKIP_ONBOARDING=0`), and whenever a real scanner's Connect button is pressed without
  firmware. It links to Hasselblad's downloads page (one constant, `import::DOWNLOAD_PAGE`),
  imports through a file/folder picker in the background with progress, and shows the verified,
  checked or failed result. "Use simulator" connects the simulator and closes it; connecting the
  simulator any other way closes it too. Settings > Scanning shows the stored set with
  Re-import, Show in Finder and the download link. Preview and Scan stay disabled for a real
  scanner until a set is stored.
- Tests: unit tests with synthetic files (name matching, structural checks, choice and misses,
  manifest round trip and tamper check, every download shape built synthetically: Mac zip with a
  flat or bundle `.mpkg`, bare flat `.mpkg` with gzip and pbzx payloads, bundle `.mpkg` folder,
  bare Windows installer exe with a CAB, the self-extracting setup, and the Windows zip; xar TOC
  parsing; a damaged nested archive skipped; a refused disk image),
  a local-only test against the real downloads in `~/Downloads` and the extracted `vendor/`
  (`FLEXDRUM_VENDOR_DIR`) that skips when absent, and `tests/ui/firmware-onboarding.txt`
  (harness commands `firmware-fixture` and `import-firmware`).

## Follow-ups

- Load the stored set on connect (firmware check and FPGA/OS download) during hardware
  bring-up; until then the gate only decides whether a real scanner may connect. Mismatch
  handling (idea 5) belongs there too.
- `.dmg` reading; `.msi` with embedded CAB streams (needs a compound file reader such as the
  `cfb` crate); bzip2-encoded xar entries. Today these get a hint to open them and pick what is
  inside.
- Test a real flat `.mpkg` if Hasselblad ever ships one (only synthetic ones were tested).
- Other models: the 949, X1 and X5 sets (`949main.BIT`/`949ccd.BIT` on Mac, `main.BIT`/`ccd.BIT`
  on Windows, same bytes) and their OS code need their names and checks confirmed first.
- Check `DOWNLOAD_PAGE` at release time: Hasselblad's downloads portal lists FlexColor behind
  its filters; a deep link to the FlexColor entry would save a step.
- Add hashes of other FlexColor releases (older 4.x, R184) as they are seen.
- Cancel button for a long import (imports take about a second in a release build).

## Implementation ideas (as proposed)

1. **Onboarding step "Scanner firmware"**, shown when no verified set exists and a real scanner is
   chosen (not for the simulator):
   - A button opens Hasselblad's official FlexColor download page in the browser. Keep the URL in
     one constant and check it at release time, since vendor support pages move.
   - Short text: "Download FlexColor for Mac or Windows. Either works; your computer does not need
     to match."
   - "Import installer..." file picker accepting `.dmg`, `.mpkg`/`.pkg`, `.zip`, `.exe`/`.msi`, or
     an already-installed `FlexColor.app` / `FlexColor` program folder.
2. **Extraction** (new module `flextight::firmware::import`):
   - Mac: mount-free DMG read is hard; prefer accepting the installed `FlexColor.app` or the
     `.pkg` (xar + gzip/cpio payload, parseable in Rust), plus `.dmg` via `hdiutil` on macOS only.
   - Windows: the installer format (InstallShield or similar) decides the parser; start with
     "point at the installed FlexColor folder" which works on every OS (e.g. copied from a PC).
   - Match needed names case-insensitively; ignore everything else, so no Hasselblad UI, help or
     code is ever copied.
3. **Verification**: a table of known-good SHA-256 per file and version (848 set from FlexColor
   4.8; add others as they are seen). Check also the structural rules from firmware.rs: OS code
   size 131072 with the `Flextight 848` version string, FPGA version byte and sync word.
   Unknown-but-valid files are accepted with a warning; corrupt ones are refused.
4. **Storage**: `<app support>/Firmware/<model>/` with a small manifest (source installer name,
   hashes, version numbers). Settings > Scanner shows the imported set, its versions, "Re-import"
   and "Show in Finder/Explorer".
5. **Mismatch handling**: if the scanner reports a newer firmware than the imported set, never
   download older code over it; tell the user and keep using what the scanner runs. Never write
   flash (unchanged project rule).
6. **Multiple models**: the import records every recognised set in the installer, so one import
   covers an 848 today and a 949/X5 later.

## Risks

- Licensing: the app must not bundle or upload the files; the user downloads from Hasselblad and
  imports locally. State this in the onboarding text.
- Vendor page URL or installer format may change; the "installed folder" path is the fallback.
- Older FlexColor versions ship older firmware (e.g. `oscode184.bin` / R184). Prefer the newest
  known set and warn on older ones.

## Test plan

- Unit tests with synthetic files: case-insensitive matching, hash table hits and misses,
  structural checks, manifest round trip.
- Local-only test (git-ignored vendor/) importing both the Mac bundle and the Windows files and
  asserting the same 848 set results.
- UI script: onboarding step appears with a real-scanner choice and no firmware, is skipped for
  the simulator, and the import of a fixture folder enables scanning.

## Acceptance criteria

- A new user can go from the Hasselblad page to a verified firmware set in a few clicks, using
  either the Mac or the Windows download on any OS.
- No firmware ships with the app or ends up in the repo.
