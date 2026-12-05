# Background device enumeration

Status: done (follow-ups listed) | Size: M | Group: UI and workflow
Depends on: robust-transport (disconnect detection); windows-backend and linux-support for parity

Implemented (2026-12-05): background scanner enumeration (Find Scanners), device list, simulator option.

## Goal

Find scanners without blocking the UI, show them as they appear and disappear (hot-plug), and
connect automatically to the only scanner present.

## Background

- FlexColor matched IOKit services by SCSITask category and vendor strings `Imacon`, `Hasselbl`,
  `ColrCrsp`, `LEICA` (`docs/re/scsi-commands.md` §2).
- Transport API: `flextight_transport::enumerate()` per OS (`crates/flextight-transport/src/lib.rs`);
  Windows is a stub.
- Implementation: `FindScanners` action, `devices` list, `set_devices`, `find_scanners`.

## Follow-ups

- Run `enumerate()` on a background thread at launch and on demand; never on the UI thread.
- Hot-plug: macOS `IOServiceAddMatchingNotification` for SCSITask devices; Linux udev monitor on
  the `scsi_generic` subsystem; Windows `RegisterDeviceNotification`/CM notifications. Fall back to
  polling every few seconds where notifications are unavailable.
- Holder insertion detection (FlexColor only read the code at preview time, `frames-and-holders.md`
  §4): poll scanner status while idle (cheap) and read the strip when the status changes, if the
  hardware reports insertion (unknown; verify on hardware).

## How to test

- Unit: device list diffing; simulator appears as a pseudo-device.
- Simulator: a fake enumerator that adds/removes devices on a schedule; offscreen UI `expect`s the
  list updates.

## Acceptance criteria

- Launch shows the UI immediately; a plugged-in scanner appears within 3 s and unplugging is
  reported without freezing.
