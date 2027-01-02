# Batch scanning of multiple crops as raws

Status: done in the simulator, not yet verified on the 848 (Scan 3F options, per-crop film type and conversion, free disk space check) | Size: M | Group: Files and formats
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

## Done

- FlexColor's Scan 3F options, folded into the normal flow (#193): Settings > Scanning
  "Detect frames after each preview" (`workspace/frames.rs` `detect_after_preview`); film type
  Auto (`flexdrum_imaging::film_guess`, Film section); resolution % of native and a per-file
  size limit (`batch.rs` `Resolution::Percent`, `ScanOptions::max_bytes`, Scan section);
  Scanner > Preview and Scan (Shift+Cmd+R). Test: `tests/ui/scan-options.txt`.
- Per-crop film type and conversion (FC-SCN-07, #193): `batch.rs` `CropLook` on each crop, set
  under the crop list; `scan_jobs.rs` `job_look` picks what each scan starts with. Test:
  `tests/ui/crop-look.txt`.
- Free disk space check (FC-SCN-13, #193): `workspace/disk_space.rs` asks before a scan, batch or
  batch export the output disk has no room for, and the Scan readout warns; free space comes
  from `platform/disk.rs` (`statvfs`, `GetDiskFreeSpaceExW`). Test: `tests/ui/disk-space.txt`.

## Decisions

- No separate Scan 3F window or mode: every scan already writes a raw 3F, so its options join
  the Scan section and Settings, with the same queue, log and notifications (owner's call).
- "Crop Auto" is Detect Frames run after each preview (opt-in, off by default). When detection
  finds nothing or is unsure of a frame (confidence under 0.5) the preview stays uncropped and the
  status line says so, rather than scanning frames it may have got wrong.
- Film type Auto guesses from the preview's colors only (median blue/red of film pixels under
  0.55: color negative; median chroma under 0.06: B&W negative; else positive). B&W positive is
  never guessed (rare, and colors cannot tell it from a negative). FlexColor's own rule is not
  reverse-engineered; the guess only picks the starting setting, so a wrong one costs nothing.
- Resolution % and the size limit snap to the scanner's takes (100, 50, 33, 25 % of take-one
  dpi) instead of resampling to the exact dpi as FlexColor does: Flexdrum scans never resample,
  and the readout shows the dpi a scan really gets.
- Preview and Scan scans only once the preview it asked for has landed; an error or a missing
  holder cancels it. So does detection after the preview that finds nothing or is not sure: it
  never falls back to a full-frame scan. With detection off, it scans the full frame.
- The size limit is kept between sessions (Settings file, `batch` section); resolution % is like
  the other resolution choices, per session.
- Per-crop settings are the film type and the conversion only. A crop with either of its own
  is fitted on its own scan (the preview's setting belongs to another look); the others share
  the preview's setting as before, refitted on each scan (levels for the classic engine; for
  Print and Flat negatives the film base and ranges, then one roll fit over the batch's scans
  when it is over, unless the user fitted the preview's crops as a roll, #319). Per-crop tone adjustments before the scan would need a
  setting per crop on the preview; adjusting the scans afterwards (and Paste Adjustments)
  covers that.
- The disk check keeps a margin of a tenth of what is written, at least 1 GB, and asks rather
  than refuses: "Anyway" goes ahead once. Unknown free space (an unreadable folder) never
  blocks. Exports count uncompressed sizes for TIFF, PNG and DNG and a generous bound for the
  lossy formats; moving sources to the Trash frees nothing on the same disk, so it is not
  counted.
