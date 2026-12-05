# Windows backend and app

Status: planned | Size: L | Group: Platform and distribution
Depends on: hardware-bring-up-848 (protocol confirmed on one OS first)

## Goal

Scan with the 848 on Windows 10/11 (x86_64 and arm64), using the same driver and app.

## Background

- Windows FlexColor 4.8.9.1 talks to `\\.\ScannerN` (still-image class driver `scsiscan.sys`)
  with `DeviceIoControl` (`crates/flextight-transport/src/windows.rs` comment; installer under
  `vendor/win`). The comment points to `docs/transport.md`, which does not exist yet.
- Transport is a stub returning `Unsupported`. The app crates have no OS-specific code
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
  with the existing `tools/decompile.sh` flow) and copy the approach, not code.
- Use the `windows` crate (Microsoft's bindings).
- Driver install: document using the INF from the FlexColor Windows installer (user-supplied, not
  redistributed) or Windows' generic still-image class.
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
