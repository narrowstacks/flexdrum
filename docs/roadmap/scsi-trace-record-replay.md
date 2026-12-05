# SCSI trace record and replay (Proposed)

Status: Proposed | Size: M | Group: Testing
Depends on: nothing to build; hardware-bring-up-848 to record real traces

## Goal

Record every command and data transfer with the real 848 once, then replay those traces in CI so
hardware behavior is tested forever without the scanner, and protocol regressions show up
immediately.

## Background

- The simulator "mirrors what the driver expects, so it cannot prove the driver matches a real
  scanner" (`crates/flextight/src/sim.rs` header).
- All transport goes through one trait, `ScsiDevice::execute(cdb, data, timeout)`
  (`crates/flextight-transport/src/lib.rs`), which makes recording and replay a thin wrapper.
- FlexColor itself had a `ReportCommands` debug key that logged each opcode
  (`docs/re/scsi-commands.md` §2) and `CScannerTIFF` to replay files through the scanner interface
  (`docs/re/scan-flow.md` §4.8).
- The scanner is not connected yet and hardware time will be scarce.

## Implementation ideas

- `RecordingDevice<D: ScsiDevice>`: logs `{t, cdb, direction, out_data, in_data, status, sense,
  duration}` to a compact file (CBOR or JSON lines with large payloads zstd-compressed alongside).
- `ReplayDevice`: serves recorded responses; strict mode fails on the first CDB mismatch, lenient
  mode matches by opcode and parameters for exploratory runs.
- `flexctl --record DIR` and an app preference to record a session.
- Redact the serial in recorded INQUIRY/Conf pages before committing traces (replace with a fixed
  fake serial consistently).
- Large image reads: keep only the first and last N lines in committed traces, or store
  low-resolution preview scans as the committed set and keep full scans out of the repo.
- Feed real recorded pages and lines back into `Sim848` defaults so the simulator becomes more
  realistic over time.

## Open questions and risks

- Timing-dependent behavior (busy polling) does not replay exactly; replay ignores timing and
  only checks order and content.

## How to test

- Unit: record against the simulator, replay, identical results.
- CI: replay committed hardware traces for connect, preview, holder detection and a small scan.

## Acceptance criteria

- After the first hardware session, CI replays real connect/preview/scan traces and fails on any
  CDB change not explained by an updated trace.
