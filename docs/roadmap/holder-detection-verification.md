# Holder detection: verify on hardware

Status: planned | Size: S | Group: Holders and frames
Depends on: hardware-bring-up-848

## Goal

Confirm that `Scanner::detect_holder` reads real holder code strips reliably, including the
drum-move retries, and that empty-drum and unknown-code outcomes are reported correctly.

## Background

- FlexColor reads one full-width line in frame-id mode (`ScanMode(2,0,1)`), decodes the green
  channel, and on failure moves the drum 2500 steps and retries, at offsets 0, 2500, 5000 and 7500
  (`docs/re/frames-and-holders.md` §2.1 to §2.3).
- Our implementation (`crates/flextight/src/scanner.rs` `detect_holder`) uses motor 8 with option
  3 and absolute targets `drum_start + 2500 * attempt`. Its own comment says those absolute targets
  are inferred, not hardware-verified. It also fixes take 2 and estimates white from the 99th
  percentile of the line, where FlexColor calibrates a frame-id white level first
  (`UpdateFrameIDWhiteLevel`).
- That 848 holders carry the strip at all is inferred (every 848 holder has an 848-masked code in
  the table).

## Implementation ideas

- Add `flexctl holder --dump` that saves the raw green line of each attempt as CSV plus the decode
  result, so failures can be replayed offline through `holders::decode_strip`.
- If the absolute drum targets are wrong, switch to relative moves or to FlexColor's exact call
  (check `ScanFrameID` 0x3a50ac for the motor and option bytes on the i386 build again).
- Port `UpdateFrameIDWhiteLevel` if the percentile white is unstable on dense holders.
- Store each dumped line as a fixture in `crates/flextight/tests/fixtures/holder-*.csv` (no
  serial numbers in them) and add decode tests.

## Progress

- `Scanner::detect_holder_reads` returns every line read; `flexctl bringup run` saves each read's
  green line as CSV with its white level and result (`holders/NN-label-readK.csv`), the dump this
  item asked for (#204). Fixtures and decode tests follow from the first session's files.

## Open questions and risks

- The strip might not lie on the first line for every holder; the retry offsets exist for that.
- Reversed-bit alias codes (`frames-and-holders.md` §1.3) suggest holders can be inserted either
  way; test both orientations where physically possible.

## How to test

- Offline: decode tests on recorded lines; simulator with `FLEXDRUM_SIM_HOLDER` set to every
  standard code, to an unknown code, and to empty.
- Hardware: every holder the owner has, inserted 5 times each, plus empty drum; record attempts
  needed. Run once with the preview window open in the app (UI path) and once via `flexctl`.

## Acceptance criteria

- 100 % correct detection over 5 insertions per available holder, at most 2 attempts typical.
- Empty drum reports "No holder" without moving the drum more than FlexColor does.
- Fixtures for each holder are committed and decode in unit tests.
