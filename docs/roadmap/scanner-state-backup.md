# Scanner state backup on first connect

Status: done-partly (kit, `flexctl` and the app on connect; the fixed-white buffers are left out) | Size: S | Group: Scanning and hardware
Depends on: hardware-bring-up-848

## Goal

Keep a read-only snapshot of each scanner's per-unit data (focus points, CCD center, defect
columns, board IDs, firmware versions, fixed white) so nothing unique to the unit is ever lost.

## Background

- Per-unit optical calibration lives in scanner flash mode pages (Focus, CCD, Conf), written only
  by service calibration (`docs/re/scanner-lifecycle.md` §2.5, §4.8, §4.9).
- If both flash reads fail and the user confirms a dialog, FlexColor writes **default** motor
  positions into flash (§2.5 step 6). A unit that hit that path once has lost its factory focus
  data. The notes already say Flexdrum must never do this.
- Fixed white for reflective frames is also stored in flash buffers 0x81/0x82 and a text file in
  the device folder (§4.6).
- The 848 is long out of production; service is scarce (inferred).

## Implementation ideas

- On first connect per serial, read every page with every select value the driver knows and the
  fixed-white buffers, and write `~/Library/Application Support/Flexdrum/scanners/<serial>/
  state-<date>.json` (parsed fields plus raw hex).
- On later connects, diff against the last snapshot and log changes (firmware updated, positions
  changed).
- `flexctl state dump|diff` for the same from the CLI.
- No restore command: restoring means writing flash, which stays out of scope. The file is for
  diagnosis and for a service technician.

## Open questions and risks

- Some reads may have side effects on unusual firmware; only use page reads already exercised by
  the normal connect path plus documented READ BUFFER addresses.
- The files contain the serial number; keep them out of logs shared publicly.

## How to test

- Simulator: snapshot is written on first connect, not rewritten on the second, diff reports a
  changed page after the simulator's page content is altered.
- Hardware: snapshot of the owner's unit; compare focus points with the values the driver uses.

## Acceptance criteria

- One snapshot per scanner serial exists after first connect, containing every page the driver
  parses; no write command appears in the trace.

## Decisions

- Which reads: the (page, select) pairs FlexColor reads when it connects and before a scan
  (ScannerStatus, ExtConf, CCD and Focus user and factory copies, Registry, Conf, Drum live and
  factory, Mainboard). The other pages and selects are an opt-in probe, since FlexColor is not
  known to read them.
- Fixed-white buffers 0x81/0x82 are left out: they are read with a READ(10) whose fields are not
  pinned down, and a READ the scanner never answers wedges scsiscan on Windows. Reflective only,
  so nothing film scanning needs.
- Store: `Scanners/<serial>/state-<date>.json` in the config folder (`ConfigDir::scanners`), the
  first snapshot always, later ones only when something differs from the newest (live
  ScannerStatus and Mainboard values are ignored, they change with every scan).

## Done

- `flextight::state`: `capture` (raw hex plus parsed fields and the derived optical
  calibration), `diff`, `store`. Simulator tests: every parsed page is in the snapshot; a second
  identical snapshot is not stored; a changed Focus page is reported and stored.
- `flexctl bringup run` writes `state.json` into its bundle and keeps the copy per serial;
  `flexctl bringup state-diff` compares two snapshots (#204).
- The app backs up on every connect to a real scanner (`state::back_up`, the same
  `state::keep` as `flexctl bringup`) and logs what changed since the last backup. ExtConf's CCD
  and outside temperatures are not compared: they move with every connect, and counting them
  would keep a new snapshot each time. Settings > Developer > Scanner state reveals the
  folder (#242). Checked on an 848: a second bring-up an hour after the first kept nothing new.

## Follow-ups

- Fixed-white buffers once their READ is confirmed against a FlexColor trace. Reflective only;
  needs a FlexColor trace of a reflective scan, since a wrong guess wedges scsiscan.
