# Linux transport and app

Status: done-partly | Size: M | Group: Platform and distribution
Depends on: hardware-bring-up-848

## Progress

- 2026-12-10: `tools/release/linux.sh` builds an AppImage and a `.deb` (with the udev rule,
  `packaging/linux/60-flexdrum.rules`); the app checks `appcast-linux.xml` for new versions. See
  `docs/releasing.md`.
- 2026-12-11: CI builds and tests the workspace on Linux (#434), and a dry run of the Release
  workflow built the AppImage and `.deb` for x86_64 and aarch64. Windows and Linux get a menu bar
  above the toolbar (#449). Still open: a scan with the 848 on Linux and a check of the app on
  Wayland and X11.

## Goal

Scan with the 848 on Linux (x86_64 and arm64) and ship the app there.

## Background

- Transport: SG_IO backend exists (`crates/flextight-transport/src/linux.rs`). Linux still has
  FireWire SBP-2 (`firewire-sbp2`), which exposes the scanner as a SCSI device with an `sg` node
  (inferred for this scanner; verify).
- App: GPUI supports Linux (Wayland and X11); not built or tested yet here. Toolchain targets are
  listed in `rust-toolchain.toml`.

## Implementation ideas

- Permissions: a udev rule giving the user access to the scanner's `sg` node (match vendor
  "Imacon"), documented and shipped in packaging.
- Packaging: AppImage or Flatpak (Flatpak needs device access to `/dev/sg*`; AppImage is simpler).
- CI: build, unit tests and simulator on Linux runners; try the offscreen UI harness under a
  headless GPU (lavapipe) if GPUI's test context supports it.
- Linux is also the fallback for hardware bring-up if macOS FireWire is troublesome.

## Open questions and risks

- Kernel FireWire maintenance is minimal; check that current distributions still build
  `firewire-sbp2`.

## How to test

- CI unit tests; simulator flows; hardware stages on a Linux machine with a FireWire card.

## Acceptance criteria

- Preview and scan work on a current Ubuntu LTS with the 848; the app runs on Wayland and X11.
