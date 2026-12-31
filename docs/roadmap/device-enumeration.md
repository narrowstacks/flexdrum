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

## Done: reconnect after a lost connection (#199)

- The session remembers what it was connected to. When the scanner goes away (cable, power) it
  looks for it every 2 s (`flextight::discover`, INQUIRY only) and connects again once two polls
  in a row find it: the same device id, or the only scanner with its name, since a power cycle
  can change the id. The simulator is checked every 200 ms. `flexdrum-session/src/session.rs` `Watch`.
- A sense error that needs a power cycle (FPGA, flash, firmware checksum) closes the connection
  too; the scanner is still there, so it is only taken back after it has been seen gone and back.
- A scanner that stopped answering is not probed again by itself: Reconnect (toolbar, beside the
  device buttons) connects when the user has turned it off and on.
- The toolbar shows Reconnect whenever a lost connection has not come back; the status line
  says "Reconnected to ..." and to retry the failed jobs.
- When the loss cut off work with the film holder pulled in, the new connection first sends STOP,
  so the holder comes back out (robust-transport.md).

### Decisions

- No automatic probing after a timeout: on Windows scsiscan cannot cancel a command the scanner
  never answers (windows-backend.md), so each probe of a still-hung scanner could leave another
  command stuck in the driver. Reconnect is one click after the power cycle.
- Two polls 2 s apart before connecting a real scanner: after power on the 848 can drop off the
  bus once more before `\\.\Scanner0` is usable (windows-backend.md).
- No automatic batch resume after reconnecting: the user checks the film and holder first and
  presses Retry failed.

## How to test

- Unit: device list diffing; simulator appears as a pseudo-device.
- Simulator: a fake enumerator that adds/removes devices on a schedule; offscreen UI `expect`s the
  list updates.

## Acceptance criteria

- Launch shows the UI immediately; a plugged-in scanner appears within 3 s and unplugging is
  reported without freezing.
