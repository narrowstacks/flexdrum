# Golden reference tests against FlexColor's own output (done-partly)

Status: done-partly | Size: M | Group: Testing
Depends on: nothing; tightens as unsharp-mask and icc-color-management land

## Goal

Measure, automatically and continuously, how closely the classic engine reproduces FlexColor, and
catch regressions in 3F reading/writing, using the owner's real FlexColor files.

## Background

- `docs/re/3f-format.md` §14: rendering IFD2 with the file's own setting reproduces IFD1 to a mean
  of 0.87 8-bit levels without USM; the residual turned out to be USM alone (0.03 after the port).
- The owner has untouched and Photoshop-resaved 3F scans (project note "Real 3F test files").
- These files are personal and large: they cannot go in the repo.

## Implementation ideas

- Test runner `cargo test -p flexdrum-imaging --test golden -- --ignored` reading a directory from
  `FLEXDRUM_GOLDEN_DIR`; skips cleanly when unset (so CI without the files stays green).
- Per file: parse, render IFD2 with the stored current setting, compare with IFD1: mean, p99 and
  max error per channel; write a CSV report and a diff heatmap PNG for the worst files.
- Thresholds tighten as ports land: mean < 1.0 at first, mean < 0.1 since the USM port.
- Structural checks: strict re-save of each file has the same tag set and settings as the
  original (ignoring offsets and our own provenance).
- A tiny synthetic golden set (generated, committed) for CI that exercises the same code paths.

## How to test

- This item is itself the test; run locally before each release and after pipeline changes.

## Acceptance criteria

- One command produces the report for all of the owner's files; regressions beyond the threshold
  fail the run.

## Status

Done: `crates/flexdrum-imaging/tests/golden.rs`. `FLEXDRUM_GOLDEN_DIR=<dir> cargo test -p flexdrum-imaging
--test golden -- --ignored --nocapture` renders IFD2 with the stored setting on the classic engine.
The test compares the result to IFD1 using the same statistics as `flexctl inspect --compare`
(mean, p99 and maximum per channel in 8-bit levels). It writes `golden.csv` to
`$FLEXDRUM_GOLDEN_OUT` (default `out/golden/`). For files with both previews, it also saves a
strict copy in a temporary directory and compares the tags in each IFD and the stored settings.
A generated synthetic set (positive, negative, B&W) runs in the normal `cargo test`.

First real file (Flextight 848, 596x739
preview): mean 0.87/0.87/0.85, p99 9, max 40 before the USM port, 0.02/0.03/0.04, p99 1, max 1
after it; the threshold is now mean 0.1. The IFD1 of a Mac scan is not ICC converted, so the
ICC port will not show here. Files edited in FlexColor for Mac store the on-screen preview
(re/image-pipeline.md §W.5); `reproduce` picks the closer of the two, and these are held to 2.5. FlexColor for Windows files store a display-converted preview with no
USM and the neutral curves off (re/image-pipeline.md Part W); `flexcolor_preview::reproduce` picks
the Windows flavor from the application string. Three Windows files (2026-12-08): 0.07 to 0.09 through
Windows ICM; on other OSes they fall back to Little CMS and are held to 2.5.

A scan re-saved by Photoshop can have only one image directory and no FlexColor tags. For
these files the test checks the 16-bit RGB layout and the image data ranges without decoding
the full image. The CSV marks these rows as structure only and leaves the preview fields
empty. The run still needs at least one file with both previews. Missing previews on a tagged
3F, an incomplete pair or a read error fail the test.

Follow-ups:

- Diff heatmap PNG for the worst files.
- Strict re-save still loses 0xB4C5 (the only entry left in `KNOWN_GAPS`; see
  flexcolor-3f-compatibility). NewSubfileType and PlanarConfiguration now match FlexColor.
