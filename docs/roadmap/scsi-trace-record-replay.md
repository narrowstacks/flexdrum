# SCSI trace record and replay

Status: done-partly (record, replay, redaction, `ReplaySource` and real 848 traces landed; a committed preview trace is left) | Size: M | Group: Testing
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

## Decisions

- Format: JSON lines (`trace.jsonl`), one object per command (time, CDB, direction, data out,
  reply or failure, duration) plus step notes; replies over 512 bytes go to `trace.bin` and the
  line holds the offset. Written and flushed per command, so a hang keeps everything before it.
  No compression: random access for replay matters more, and raw sensor data packs poorly.
- Replay is strict on CDB and data out, and serves the recorded failures too. Its clock reads the
  recorded time of the next command, so time-based driver logic (calibration reuse, black-offset
  timer) decides as it did in the session; waits do not sleep.
- Commands the read-only recorder refused are recorded and skipped on replay (they never reached
  the scanner).
- Redaction replaces the serial number and board ids (from the Conf page) with same-length
  placeholders, in text, in hex replies (at byte boundaries) and in binary files.

## Done

- `flextight::trace`: `Recorder` (shared handles, optional read-only guard that refuses flash,
  NVRAM, mode page and firmware writes), `Replay` (device and clock), `load`, `payload`.
- `flextight::bringup::replay` reruns a recorded bring-up session and reports the first
  differing command and any step whose result changed; `redact` makes fixtures.
- Tests: record and replay of short, long (blob) and failed commands; a synthetic bundle from the
  simulator replays command for command; a changed operator answer is reported as a mismatch; a
  redacted bundle has no serial and still replays (#204).
- `flextight::discovery::ReplaySource` lists a recording (a `--record` folder or a bundle) as a
  scanner `discover` finds; each open plays it from the start through `Replay`, with the
  recording's clock. `bringup::redact` (and `flexctl bringup fixture`) also finds the serial and
  board ids in the trace's own Conf replies, so `--record` folders redact too (#74).
- Real traces: `tests/fixtures/848-r185-holder` (bring-up: connect, usage, state, holder read)
  and `tests/fixtures/848-r185-scan` (a 157 x 157 px scan at 800 dpi, found through
  `ReplaySource` and scanned again command for command by `tests/replay_scan.rs`).

- The app records too: Settings > Developer > Recording (`Command::SetRecordings`,
  `Candidate::open_recorded`), from the next connection on, one folder for each connection in
  `Recordings/` in the config folder. Off at each start of the app.
- `trace::thin` (`flexctl bringup fixture --thin`) makes a preview small enough to commit: every
  command stays, but image reads in the middle of a preview or scan answer with the lines of the
  first reads. Calibration, focus and holder reads keep their data, because the driver decides
  from them.

## Follow-ups

- Commit a real preview trace: one from the 848 was recorded on 2026-12-18 (74 MB), on the
  Windows PC. Thin it, then replay it as `tests/replay_scan.rs` does.
- Feed recorded pages and lines back into the simulator's defaults.
