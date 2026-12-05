# Scanner state backup on first connect (Proposed)

Status: Proposed | Size: S | Group: Scanning and hardware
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
