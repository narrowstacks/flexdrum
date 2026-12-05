# Calibration reuse and black-offset refresh (done-partly)

Status: done-partly (hardware verification pending) | Size: S | Group: Scanning and hardware
Depends on: hardware-bring-up-848

## Goal

Match FlexColor's calibration caching so batches are faster, and fix a likely drift bug: the
Flexdrum driver refreshes the ADC black offset only once per session.

## Background

- FlexColor skips dark/white calibration when `ReuseBlackAndWhite` holds: same model, take, dpi,
  adaptive light, a known integration time, and no black-offset recalibration since
  (`docs/re/scanner-lifecycle.md` §4.1). For the 848 a match always skips calibration.
- `UpdateBlackOffset` re-runs the firmware ADC offset calibration on a timer with back-off of 1,
  2, 4, 8, then 15 minutes, and that invalidates the cached white/dark (§4.2).
- `crates/flextight/src/scanner.rs` `scan()` calibrates dark and white on every scan and sets
  `black_offset_checked` once per session, never again. Over a long batch the ADC offset can
  drift with temperature (inferred; FlexColor's timer suggests Imacon saw drift).

## Implementation ideas

- `CalibrationCache { key: (take, dpi_rounded, transmissive, adaptive), dark, white, gains,
  integration, shutter, taken_at }` in `Scanner`.
- Black offset: port the timer schedule exactly; on refresh, drop the cache.
- Reuse in batches: the batch runner sorts jobs by calibration key where order does not matter
  (same frame, same dpi) so consecutive jobs reuse it.
- Option "Calibrate every scan" for users who prefer it (default off once verified).

## Open questions and risks

- Reuse saves roughly 230 lines of reads per scan (50 white + 180 dark, plus exposure); the real
  time saved is unknown until measured on hardware.
- Lamp warm-up: the 848 has no lamp calibration (§4.4), so reuse across a cold start may be off;
  invalidate the cache after idle periods (for example 10 minutes).

## How to test

- Unit: cache key matching; timer schedule (inject a clock).
- Simulator: opcode log shows calibration once for a 6-crop batch at one dpi, and again after a
  simulated 2-minute gap.
- Hardware: dark level stability over a 30-minute batch with and without the refresh.

## Acceptance criteria

- Batch of identical jobs calibrates once (plus timer refreshes); results match per-scan
  calibration within noise.
- Black offset refresh follows FlexColor's 1/2/4/8/15 minute schedule.

## Implementation status

Done (`crates/flextight/src/calib_cache.rs`, `scanner.rs`, tests in `sim.rs`):

- Single-entry calibration cache keyed by take, window resolution, transmissive and adaptive
  (always 0: adaptive light is not applied yet). Dark and white averages plus integration and
  shutter are cached; gains are rebuilt per scan so the white target can change.
- Dropped on a black-offset refresh and after an idle gap (`CalPolicy::idle_limit`, default 10
  minutes, measured from last use).
- Black-offset refresh on FlexColor's schedule (first scan, then 1, 2, 4, 8, 15, 15 ... minutes),
  checked every scan; mainboard offsets of 0x800 also force it. Clock is injectable
  (`Scanner::set_clock`).
- `Scanner::cal_policy.calibrate_every_scan` (default false = FlexColor reuse).

Follow-ups:

- Hardware: measure time saved, dark stability over a 30-minute batch, and whether the 10 minute
  idle limit is right for a cold lamp.
- Batch runner does not yet order jobs by calibration key; not changed here.
- Done: Settings has a Scanner section with "Calibrate before every scan" and "Recalibrate after
  idle" (minutes, 1 to 120, default 10). Both are sent to the scanner thread as
  `Command::SetCalPolicy` at startup and on every change, and apply to the next scan.
