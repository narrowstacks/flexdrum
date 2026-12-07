# Per-job batch queue with log

Status: done (follow-ups listed) | Size: M | Group: UI and workflow
Depends on: batch-raw-scanning, robust-transport (failure states)

Implemented (2026-12-05): queue of scan jobs with per-job state, progress, remove, reveal in file browser, clear finished, cancel.

## Goal

A visible queue of scan and export jobs: state per job (waiting, scanning, rendering, saved,
failed, canceled), progress, remove/reorder/retry, and a persistent log of what happened.

## Background

- FlexColor had a batch window (`TBatchWindow`, `TBatchListView`, `TRedoBatchItemCommand` in
  `re/decomp`); not documented.
- Implementation: `QueueItem` list in `workspace/mod.rs`, `set_job`, `remove_job`,
  `clear_finished_jobs`, `Cancel` action; session emits per-job `Scanned`/`JobFailed`.

## Follow-ups

- Separate scanner jobs from CPU jobs (render/export) so a long export never blocks scanning.
- Log: append-only JSON lines in the output folder (`flexcolor-log.jsonl`) and a log pane: time,
  job, frame, dpi, file, duration, warnings (clipping, focus failed, recalibrated), errors.
- Retry failed job; "retry all failed"; reorder waiting jobs by drag.
- Notify when a batch finishes (macOS user notification; on other platforms a window flash).
  Expanded in [job-notifications](job-notifications.md).
- Estimated time per job from previous jobs at the same dpi.

## Open questions and risks

- Queue persistence across restarts: only for jobs not yet started (see `.part` handling in
  `batch-raw-scanning.md`).

## How to test

- Offscreen UI: queue three crops, cancel the second, `expect` states in `state`; fault injection
  for a failed job.
- Unit: log record format and append.

## Acceptance criteria

- Every job shows a final state and has a log line; failures name the cause in plain words.
