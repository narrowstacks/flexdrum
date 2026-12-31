# Windows backend and app

Status: in progress (`flexctl` scans on Windows 10 x86_64; the page 0x20 wait checked on the 848, #310) | Size: L | Group: Platform and distribution
Depends on: hardware-bring-up-848 (protocol confirmed on one OS first)

## Goal

Scan with the 848 on Windows 10/11 (x86_64 and arm64), using the same driver and app.

## Progress

- 2026-12-05: `windows.rs` implemented: opens `\\.\ScannerN` (tries 0..31) and sends
  `IOCTL_SCSISCAN_CMD` (0x190012) directly from the 64-bit process. Confirmed against the
  FlexColor 4.8.9.1 binaries: `HasDeviceLink64.dll` opens `\\.\Scanner%d` and uses the same
  IOCTL; 32-bit FlexColor needs that 64-bit helper (`HasDeviceLinkMFC64.exe`) because the request
  carries user-mode pointers. FlexColor never sends `IOCTL_SCSISCAN_SET_TIMEOUT`, so neither do we
  yet; long commands may need it.
- Tested on Windows 10 x86_64, VIA 1394 OHCI card, 848 (firmware R185) bound to `scsiscan` by
  Hasselblad's INF: `flexctl list` and `flexctl info [--firmware]` (INQUIRY and MODE SENSE
  only) work. Nothing that moves the scanner or writes to it has been run yet.
- First scan attempt (60x60, 800 dpi, negative): data-out buffers must be writable
  (METHOD_OUT_DIRECT locks them for writing; a constant `&[0, 0]` failed with error 998), so the
  backend copies them. Auto-exposure, white and dark reads then worked, but after "dark
  calibration out of range, retrying" (`scan_mode(0, 3)`) the next READ(10) never completed.
  scsiscan applied no timeout: the blocking DeviceIoControl hung the process beyond
  `Stop-Process -Force`, and a second process queued behind it. Commands now use overlapped I/O
  with the caller's timeout and CancelIoEx; if the driver will not give a canceled command back,
  the device is marked wedged and the error says to power-cycle the scanner. Second attempt, after
  a power cycle and with that build: it wedged again, and the process could not be killed, so
  scsiscan does not cancel an outstanding command. A command the scanner never answers needs a
  scanner power cycle on Windows. The timeout itself fired as designed ("command 28 timed out
  after 10s"); the process then sat in exit until the scanner was switched off. Both attempts
  stalled at the same point: dark out of range → `F0 00 01 00 01 01` (`scan_mode(0, 3)`) →
  first READ(10) never answered. Third attempt logged the dark values: min 3784, max 4584 over
  the whole line (limit 800), i.e. "too bright" everywhere, not a light leak at the edges. Either
  the lamp is not off after `scan_mode(0, 2)` (its meaning is inferred) or the dark read is set up
  wrongly; capturing FlexColor's own command sequence on this machine is the way to settle it.
  For flag 2 FlexColor also moves the drum (`MoveMotor(1, 0, 5)`) before the `scan_mode(0, 3)`
  retry, which we skip and which may be why that READ never completes. After power-on the
  scanner can drop off and rejoin the FireWire bus once before `\\.\Scanner0` is usable.
  FlexColor 4.8.9.1 on the same machine, right after a power cycle, previewed the loaded 120
  negative in about 9 s, so the hardware, FireWire card and scsiscan path are fine and the fault
  is in our calibration sequence. FlexColor's own debug log (DebugDlg.dll, "Debug Log Consol",
  level "SCSI/FW commands") is not reachable from its menus or accelerator tables. 32-bit
  FlexColor hands commands to `HasDeviceLinkMFC64.exe` through named shared memory; that helper
  makes the actual `DeviceIoControl` calls, so hooking `DeviceIoControl` in the helper is the
  practical way to record FlexColor's command sequence. Done with `tools/re/scsiscan-trace`
  (below); its capture of one FlexColor preview showed the dark-calibration bug: after
  `scan_mode(0, 2)` the scanner is busy (DF `08 01`) for ~0.8 s and FlexColor waits for idle
  before reading, while we read at once and got lit lines. `scan_mode` now waits for idle after
  switching too. Still different from FlexColor: during the scan it reads mode page 0x20 (lines
  buffered) before each 20-line READ, where we read and retry on "not ready". Open: why the dark retry read never delivers (FlexColor moves
  the drum before retrying when the dark is too bright, max > 800; we don't).
- First full scan on Windows with that fix (`flexctl scan --frame 60x60 --film negative`,
  800 dpi): auto-exposure, white and dark calibration passed first time (no out-of-range
  retry), the scan ran in about 16 s, and the 1998 x 2031 px 3F file and TIFF are correct (a
  positive, sensibly coloured image of the loaded 120 negative). The page 0x20 difference above
  did not cause trouble at 800 dpi; untested at higher resolutions.
- The app needs an 8 MB main-thread stack on Windows (`.cargo/config.toml`); debug builds log a
  harmless DXGI `0x887A002D` without the optional Graphics Tools feature.
- 2026-12-07 (#205): the two protocol differences from FlexColor's trace are closed, behind the
  simulator and unverified on the scanner:
  - Before each image READ the driver reads Mainboard page 0x20, as FlexColor does, and holds
    the READ until its buffer-lines counter (read as lines scanned since SCAN) shows the lines
    are there, so a READ is not left outstanding on a scanner that has nothing to send. The
    counter's meaning is inferred from `BufferFreeSpace`; if it reads as something else (more
    lines than the window has left, fewer than already read), the page is refused, or it does
    not get there within the READ's busy deadline, the driver logs a warning and goes back to
    the old "line not ready" retry for the rest of the connection. Each reading is logged on the
    SCSI trace target (`buffer lines N (read R, want W)`).
  - When the dark read is too bright (max > 800) the driver moves the drum home first, E0 with
    motor 8 (FlexColor's motor 1 on the 848), option 5, target 0, waits for ready, then sends
    `scan_mode(0, 3)` and reads dark again, as `StartScanCalibrate` does. Too dark (min < 3)
    retries without the move, as FlexColor.
  - A wedged scsiscan handle now fails every later command as a timeout, so the app treats it
    as "stopped responding" (no probing, power-cycle message) whatever command hits it.
  - App on Windows: Settings > Developer diagnostics show the Windows version and build
    (`RtlGetVersion`), the performance overlay shows the working set, and Open in default app
    uses Explorer instead of `cmd /c start` (which read `&` in a path as shell syntax).
  - Traces recorded before this change no longer replay command for command: scans now send a
    MODE SENSE before every image READ, and a bright dark adds the drum move.

- 2026-12-10: release packaging. `tools/release/windows.ps1` builds an Inno Setup installer per
  architecture (x64, arm64) with WinSparkle for updates, signed with a .pfx or Azure Artifact
  Signing when set up. Not yet run on Windows. See `docs/releasing.md`.

## Scanner driver (#635)

The firmware import keeps Hasselblad's driver package from the FlexColor download
(`flextight::firmware::driver`), and **Add driver** or `flexctl firmware add-driver` registers it
with `pnputil /add-driver <inf> /install` as an administrator (`flextight_transport::driver`).
From the files of FlexColor 4.8.9.1:

- The signed package is `HASSELBLAD.INF` with `hasselblad_amd64.cat`, also on 64-bit Windows.
  `HASSELBLAD_64BIT.INF` is older and names no catalog, so Windows does not accept it.
- Hasselblad signed the catalog (SHA-1, for Windows XP to 7), not Microsoft, so Windows also asks
  whether to trust Hasselblad.
- The INF binds the scanner to `scsiscan.sys` through `sti.inf`. It also copies `scsiscan.sys`,
  and takes it from Windows' own files (`LayoutFile`).
- It names no scanner for ARM64, so Flexdrum does not offer it there.

Windows keeps the INF of an added package as `C:\Windows\INF\oem<n>.inf`. The app offers the driver
only when none of those names a Flextight for 64-bit Windows.

To check on a PC that never had FlexColor, with a scanner: whether Windows 10 and 11 still accept
the package, what the two questions look like, that a scanner that is already on appears without a
restart, and that a refusal gives the message for it. The exit code of `pnputil` after "Don't
install" is not known: the code takes `0xE0000242` and `0xE0000243` for it, and shows any other as a
failure with its number. Windows logs what it did in `C:\Windows\INF\setupapi.dev.log`.

## Decisions

- Buffer lines are read as a 16-bit count of lines scanned since SCAN: `BufferFreeSpace`
  subtracts the lines already taken from it. Only that reading is used to hold a READ, and any
  sign that it is wrong turns the wait off rather than failing the scan, since it is unverified.
- A MODE SENSE that fails with a sense error or bad data turns the wait off; one that times out
  or finds the scanner gone ends the scan (a READ would not fare better), and BUSY is waited out.
- The drum move uses option 5 and target 0 exactly as FlexColor (`MoveMotor(1, 0, 5)`, also used
  by `SecureForTransport`); what option 5 does (home or reference run) is inferred.
- A second out-of-range dark still fails the scan (FlexColor only alerts); unchanged.

## Robust transport on Windows

scsiscan cannot cancel an outstanding command, so a command the scanner never answers needs a
scanner power cycle. What keeps that from getting worse:

- Only answers that say the scanner did nothing are retried (BUSY, a busy DF poll, a "line not
  ready" READ); a timeout is never resent.
- After a timeout the scan sends STOP once and does not poll for ready. On a wedged handle STOP
  fails at once without reaching the driver.
- The app closes the connection on "stopped responding" and never probes it (#222); the user
  power-cycles and clicks Reconnect.
- The new page reads are short read-only commands sent while the scanner is answering, and they
  shorten how long a READ can sit waiting for lines.

## Checked from macOS

- `cargo clippy --target x86_64-pc-windows-msvc --all-targets -- -D warnings` is clean for
  `flextight-transport`, `flextight` and `fff-format` (also `aarch64-pc-windows-msvc`).
- `flexctl`, `flexdrum-imaging`, `flexdrum-library` and the app cannot be checked from a Mac:
  lcms2, libwebp and SQLite are C and need the MSVC headers, and GPUI's build script needs the
  Windows resource compiler. Their Windows code was reviewed by reading. The app's
  `platform/windows.rs` (minus the GPUI type) and `platform/disk.rs` were checked in a scratch
  crate against windows-sys 0.61.2 for x86_64-pc-windows-msvc.
- Checked on Windows 10 (#244): the accent color (DWM's `AccentColor`), moving a file on a
  local drive to the Recycle Bin (and refusing a network path), and posting a notification
  (a tray icon's balloon, shown as a toast). Not checked yet: a click on that notification
  opening its job, the display profile and refresh rate on a calibrated or high-refresh
  monitor, the done sound (PowerShell `SystemSounds`), reveal in Explorer (GPUI).

## Windows test checklist (next session on the PC)

Build (PowerShell). Install first, once per PC:

- Visual Studio Build Tools with the "Desktop development with C++" workload.
- CMake on `PATH`, for libjxl (`jxl-sys`): `winget install Kitware.CMake`, or use the Build
  Tools' own copy, which only the "Developer PowerShell for VS" puts on `PATH`. In a plain
  PowerShell: `$env:PATH += ";C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin"`.
- libclang, for bindgen: `winget install LLVM.LLVM`. bindgen looks in `C:\Program Files\LLVM`;
  if it still says "Unable to find libclang", set `$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"`.

The first release build takes about 7 minutes (checked 2026-12-18 on the Windows 10 PC).

```powershell
git fetch; git checkout main; git pull      # or the PR branch before it merges
cargo build --release -p flexctl -p flexdrum
cargo test -p flextight -p flextight-transport
```

Close FlexColor and `HasDeviceLinkMFC64.exe` first; power the scanner on and wait until it is
ready. If anything hangs, switch the scanner off and on before the next step.

1. Transport: `.\target\release\flexctl.exe list` and `.\target\release\flexctl.exe info`.
2. 800 dpi scan with the driver log (the "buffer lines" lines are the new page reads):
   ```powershell
   $env:RUST_LOG = "flextight=debug"
   .\target\release\flexctl.exe scan --frame 60x60 --dpi 800 --film negative -o t800.fff --export t800.tif 2> scan800.log
   ```
   Expect the same result as on 2026-12-05 (about 16 s, a correct positive). In the log: one
   `buffer lines` line before each 20-line READ, the count rising, and no "not waiting on them"
   warning. Note the first few values after SCAN.
3. Higher resolutions, same command with `--dpi 1600` (`t1600`) and `--dpi 3200` (`t3200`,
   native for 60x60; add `--crop 1,1,2,2` to keep it short). Note time, any "line not ready"
   retries or warnings, and whether the image is complete.
4. Dark calibration: if a log shows "dark calibration out of range (too bright ...), retrying",
   check that an E0 command and a ready wait come right before the retry and that the scan goes
   on. Do not provoke it.
5. App: `.\target\release\flexdrum.exe`. Preview and scan the loaded negative; Settings >
   Developer: turn on the log file and SCSI trace, then Copy diagnostics (expect "Windows 10
   (build ...)" as the OS) and Show log. Performance overlay on Full: resident memory shows a
   value. Open a saved scan in its default app from the file actions; a folder name with `&` in
   it is a good test. Finish a batch with the done sound on.
6. Errors and reconnect: the #222 checklist in #146 (unplug mid-preview, power cycle, batch
   interrupted, quit guard).

Send back: `scan800.log` and the 1600/3200 logs, the times, the diagnostics text, the app log
(`%APPDATA%\Flexdrum\Logs\flexdrum.log`), and anything that hung (which step, which command in
the log, whether a power cycle released it).

## Background

- Windows FlexColor 4.8.9.1 talks to `\\.\ScannerN` (still-image class driver `scsiscan.sys`)
  with `DeviceIoControl` (`crates/flextight-transport/src/windows.rs` comment; installer under
  `vendor/win`).
- The app crates have no OS-specific code
  (`main.rs`: "Nothing in the app is OS specific"); `rust-toolchain.toml` already lists the
  Windows MSVC targets.
- FireWire on Windows: Microsoft's 1394 stack (1394ohci.sys) is still shipped but SBP-2 support
  for scanners depends on the still-image driver binding; current PCs need a PCIe FireWire card
  (inferred; verify on a real machine).

## Implementation ideas

- `windows.rs`: enumerate with SetupAPI over `GUID_DEVINTERFACE_IMAGE` (still image) and also try
  `IOCTL_SCSI_PASS_THROUGH_DIRECT` on the device handle; send CDBs with
  `IOCTL_SCSI_PASS_THROUGH_DIRECT` (or scsiscan's `IOCTL_SCSISCAN_CMD` if pass-through is refused).
  Check the Windows FlexColor binary in `vendor/win` to see which IOCTL it uses (decompile it
  with the existing `tools/re/decompile.sh` flow) and copy the approach, not code.
- Use the `windows` crate (Microsoft's bindings).
- Driver install: done in #635, see below.
- App: build with `cargo build --target x86_64-pc-windows-msvc`; package as MSIX or a zip; file
  association for `.fff`.
- CI: build and run unit tests and the simulator on a GitHub Actions Windows runner; offscreen UI
  harness needs a GPU path for GPUI on Windows (check whether `VisualTestAppContext` works there).

## Open questions and risks

- No Windows machine with FireWire is available yet; transport can only be tested against the
  simulator until then.
- `scsiscan.sys` may limit transfer sizes; READ block sizing (`docs/re/scsi-commands.md` §2,
  MaxBlockSize 0x1F4000) may need to shrink.

## How to test

- CI: unit tests and simulator flows on Windows.
- Hardware: the bring-up stages from `hardware-bring-up-848.md` on Windows.

## Acceptance criteria

- `flexctl` and the app preview and scan with the 848 on Windows 11 x86_64; CI builds both
  Windows targets.

## Tracing FlexColor on Windows

`tools/re/scsiscan-trace` (Windows only, its own Cargo package) records every scsiscan command a
running program sends. Start FlexColor, then:

```powershell
cd tools/re/scsiscan-trace
cargo build --release
.\target\release\scsiscan-trace.exe        # attaches to HasDeviceLinkMFC64.exe
```

Preview or scan in FlexColor; each command's CDB, direction, data-out bytes, SRB status, sense and
the start of any data read go to `target/release/scsiscan-trace.log`. It patches import tables in
the helper's memory only and is gone when FlexColor quits; nothing on disk changes. Traces are
derived from FlexColor's behaviour, so keep them in the git-ignored `re/traces/`.
