# Scanner health dashboard (Proposed)

Status: Proposed | Size: M | Group: Scanning and hardware
Depends on: scan-provenance-metadata, library-management, hardware-bring-up-848

## Goal

Track the 848's condition over months and years from data every scan already produces, and warn
before it shows in pictures: a dimming light source, rising dark noise, new defect columns, or a
drifting focus or calibration.

## Background

- Provenance records integration time, shutter, white target, calibration reuse and age, firmware
  and serial per scan (`crates/flexdrum-imaging/src/provenance.rs`). Dark std dev, gains and focus
  offset are listed follow-ups (`scan-provenance-metadata.md`).
- Calibration computes gains as `T*10000/white[i]` per CCD pixel
  (`docs/re/scanner-lifecycle.md` §4.5, confirmed); with auto exposure the firmware sets the
  integration time (§4.4, inferred). A weaker light needs a longer integration time or higher
  gains for the same white level, so both trend upward as the light ages (inferred).
- FlexColor's CCD calibration of pixel irregularities (FC-MNT-03) is a manual maintenance step with
  no history kept (`docs/flexcolor-feature-parity.md`).
- `scanner-state-backup.md` already snapshots per-unit flash data on connect, keeping a new copy when it changes.

## Implementation ideas

- Health table in the library (`crates/flexdrum-library`): one row per calibration, keyed by serial:
  time, take, integration time, shutter, mean and spread of gains per channel, dark mean and std
  dev per channel, count of pixels whose gain or dark level is an outlier (candidate defect
  columns), focus offset when autofocus exists.
- A Scanner health sheet (Scanner menu): small line charts per metric over time, the latest values
  against the first month's baseline, and plain-language notes ("light output down about 18 %
  since March: integration time rising").
- Warnings with thresholds learned from the unit's own baseline, not fixed numbers: new outlier
  pixels, dark noise past the baseline by a margin, a jump in gains between two consecutive
  calibrations (dust on the light path or the calibration target).
- Export the table as CSV; `flexctl health` prints the summary for a serial.

## Open questions and risks

- What counts as normal drift for this scanner is unknown until there is a few months of data; ship
  with charts first and add warnings once the owner's baseline exists.
- Temperature affects dark noise; record it if the scanner reports one (mode pages are not mapped).
- The light source type and its aging curve are not documented in `docs/re`; keep wording to the
  measured symptom.

## How to test

- Unit: health rows from simulator calibrations; trend and outlier detection on synthetic series
  (slow drift, a step, a new hot column).
- Simulator: an aging option in `Sim848` that lowers light output and adds a defect column over
  simulated sessions.

## Acceptance criteria

- After the simulated aging run the sheet shows the trend and names the new defect column, and the
  same data from 50 normal sessions raises no warning.
