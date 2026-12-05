# Firmware import during onboarding

Status: Proposed | Size: M | Group: Scanning and hardware
Depends on: nothing for the import itself; hardware-bring-up-848 to prove the imported set loads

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
- `tools/extract.sh` already unpacks both installers for RE work. The import should reuse that
  knowledge in Rust (no shelling out to `pkgutil`/`7z` at runtime on Windows/Linux).

## Implementation ideas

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
