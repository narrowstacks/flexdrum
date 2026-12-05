# Batch scanning of multiple crops as raws

Status: done-partly | Size: M | Group: Files and formats
Depends on: batch-queue (UI), auto-frame-detection (crops), calibration-reuse-and-black-offset

## Goal

Preview a holder once, mark several crops (by hand or auto-detected), then scan all of them
unattended to raw 3F (Flexdrum flavor by default), with shared or per-crop settings, and render or
export them later in a batch.

## Background

- FlexColor's Scan 3F path builds a list of crops (`vector<sAutoCropInfo>`) and calls
  `PrepareScan3F` per entry (`CCaptureFlow::Scan3F` 0x293a64; `docs/re/frames-and-holders.md` §2.4
  for the holder check at 3F scan start). Its batch window (`TBatchWindow`, `CBatchItem` in
  `re/decomp`) is not documented yet.
- Done: the app builds jobs from preview crops (`Workspace::jobs`) and the session scans a
  `Vec<ScanJob>` with per-job progress and failure events (`session.rs`); the offscreen test
  `tests/ui/batch-scan.txt` scans two crops and checks both are saved.

## Implementation ideas

- Job model in `session.rs`: `ScanJob { id, name, request, settings: SettingsRef, output:
  OutputSpec }` where `SettingsRef` is Shared(id) or Own(ImageSetting).
- Ordering: group jobs by calibration key and drum position to minimize drum travel and
  recalibration (see `calibration-reuse-and-black-offset.md`).
- Raw-first: always write the raw 3F first, then queue rendering/export as separate background
  jobs so the scanner never waits for the CPU.
- Autofocus per crop, pre-computed like FlexColor's `AutoFocusCropList` when focus is enabled.
- Failure policy: continue with the next job by default, retry once on transport errors after
  reconnect, record the outcome per job in the log (`batch-queue.md`).
- Crash safety: write to `name.fff.part` then rename; a relaunch lists unfinished jobs.

## Open questions and risks

- Holder removal mid-batch: re-read the holder code before each job (cheap, one line) and stop if
  it changed.

## How to test

- Existing `tests/ui/batch-scan.txt`; add a 6-crop strip test with auto crops and a failure
  injected on job 3 (`robust-transport.md` fault injection).
- Unit: job ordering, `.part` rename behavior.

## Acceptance criteria

- A 6-frame 35 mm strip scans unattended to six raw 3F files; a failed job does not stop the rest;
  rendering never delays the next scan.
