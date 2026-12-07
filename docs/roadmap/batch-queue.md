# Per-job batch queue with log

Status: done (log, retry, reorder and measured times landed; CPU queue and restart persistence remain) | Size: M | Group: UI and workflow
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
  Done (2026-12-06), except the clipping and focus warnings: the scanner reports no focus
  failure and clipping is not measured at scan time, so only "recalibrated" is logged.
- Retry failed job; "retry all failed"; reorder waiting jobs by drag. Done (2026-12-06).
- Notify when a batch finishes (macOS user notification; on other platforms a window flash).
  Done in [job-notifications](job-notifications.md).
- Estimated time per job from previous jobs at the same dpi. Done (2026-12-06) for the queue's
  waiting and ready rows; the footer's batch total still uses the model.

## Open questions and risks

- Queue persistence across restarts: only for jobs not yet started (see `.part` handling in
  `batch-raw-scanning.md`).

## How to test

- Offscreen UI: queue three crops, cancel the second, `expect` states in `state`; fault injection
  for a failed job.
- Unit: log record format and append.

## Acceptance criteria

- Every job shows a final state and has a log line; failures name the cause in plain words.

## Done

- `flexdrum::joblog`: one JSON line per job that ended (saved, failed, canceled, removed) in
  `flexcolor-log.jsonl` in the output folder: `time`, `job`, `retry_of`, `name`, `frame`, `dpi`,
  `status`, `file`, `duration_s`, `warnings`, `error`. Empty fields are left out. Lines that do
  not parse are skipped when reading.
- The queue popover has Queue and Log tabs. The Log tab lists the folder's last 300 jobs, newest
  first, with a Show file button.
- Failed rows have a Retry button and the header has "Retry failed (N)". A retry is a new job with
  the failed job's plan, name, roll frame and crop; the failed row leaves the list and the retry's
  log line carries `retry_of`. Retrying needs an idle, connected scanner.
- Waiting rows drag to reorder (`Session::reorder` reorders the scanner thread's pending list).
- Waiting and ready rows show `~time` when earlier saved jobs at the same dpi are in the log
  (mean of the last five); without any, the model's estimate stays.
- Finished rows show how long the job really took (`QueueItem::took`, the same figure as the
  log's `duration_s`). The batch total in the Scan panel counts each job with a measured time at
  that time; setup and calibration stay the model's, as they happen once per batch or take
  (`batch::estimate_batch_measured`).
- Tests: unit tests in `joblog.rs`, `session.rs` and `batch.rs`; `tests/ui/batch-log.txt`,
  `tests/ui/queue-times.txt`.

- Background tasks and the quit guard (#199, FlexColor's Tasks window and its "There are still
  active background tasks" confirmation): the queue popover has a Tasks tab listing what runs
  besides the window (the scanner or batch with its progress, saves, exports, firmware import,
  library work, and waiting for a lost scanner), `app/workspace/tasks.rs`. Quit (menu, Cmd/Ctrl+Q)
  and closing the window go through it: with nothing running Flexdrum quits at once, otherwise a
  sheet lists the tasks with Keep Running and Stop and Quit, which cancels the scan, waits up to
  10 s for the scanner to stop and saves to finish, then quits. Test: `tests/ui/scanner-errors.txt`.

## Decisions

- Tasks are a tab of the queue popover, not FlexColor's separate window, for the single-window
  layout; waiting for a lost scanner is listed but does not hold up quitting.
- Stop and Quit cancels instead of quitting at once, so the scanner gets its STOP (a scan cut
  off mid-transfer leaves it busy) and a save is not cut off mid-write.
- A retry is a new job, not a reopened one: the notification tracker ignores a job that already
  ended (job-notifications), and a new job gives the retry its own batch run, notifications,
  progress and log line with no special case.
- The log is read and written synchronously on the main thread: a line is under 300 bytes, and a
  failed write only logs a warning (a log must never fail a scan).
- Retry is for failed jobs only, not canceled ones (a cancel is the user's own doing).
- Retry applies the development setting kept with the first retried job; a "retry failed" over
  failures from different batches uses that one for all of them.
- The log pane is a tab of the queue popover, not a window, to keep the single-window layout.
- Reordering is by dragging rows, dropping on a row (before it when dragged up, after it when
  dragged down).
- No `flexctl` subcommand: the log is a plain JSON lines file (`jq` reads it), and flexctl does
  not link the app crate.

## Follow-ups

- Clipping and focus-failed warnings in the log.
- Separating scanner jobs from CPU jobs, and queue persistence across restarts, stay open above.
