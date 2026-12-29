# Job notifications (done-partly)

Status: done-partly (webhook deferred) | Size: S | Group: UI and workflow
Depends on: batch-queue, robust-transport (failure and stall states)

## Goal

Tell the user when an unattended job needs them: a batch finished, a job failed, the scanner
stalled, or the holder needs turning over. They should not have to come back to the computer to find a
2-hour batch stopped at frame 3.

## Background

- The batch queue emits per-job `Scanned` and `JobFailed` events (`batch-queue.md`,
  `crates/flexdrum-session/src/session.rs`); "notify when a batch finishes" is listed as a follow-up there.
  This item extends that follow-up to failures, stalls and optional phone delivery.
- Robust transport plans bounded retries and unplug recovery (`robust-transport.md`); a job that
  has made no progress for a while is the stall signal.
- Batch raw scanning makes long unattended runs the normal workflow (`batch-raw-scanning.md`).

## Implementation ideas

- macOS: `UNUserNotificationCenter` through `objc2-user-notifications`, asking permission the first
  time a batch starts, not at launch. Windows: toast; Linux: `org.freedesktop.Notifications`.
- Events: batch done (count, failures, total time), job failed (frame and cause in plain words),
  stalled (no rows for N times the expected line time), scanner disconnected, holder changed.
- Click opens the app on the queue with the job selected.
- Optional phone delivery for users who walk away: a user-supplied ntfy topic or webhook URL in
  Settings > Notifications, sending only the text above (no image, no serial). Off by default.
- Dock badge with the count of failed jobs; a sound option.
- Offscreen harness: record notifications instead of posting them, so UI tests can `expect` them.

## Open questions and risks

- An unsigned development build may not be allowed to post notifications on macOS; check with the
  signing work in `universal-macos-build.md`.
- Webhooks send text off the machine; keep them opt-in and show exactly what is sent.

## How to test

- Offscreen UI: a three-job batch with a failure injected on job 2 records one failure and one done
  notification with the right text.
- Unit: stall detector against simulator timing at several speeds.

## Acceptance criteria

- Done, failed and stalled batches each produce one clear notification, clicking it opens the job,
  and nothing is sent off the machine unless the user set a webhook.

## Decisions

- Stall: robust transport has no stall state yet, so a stall is a running batch with no progress
  (rows, progress steps, job changes) for a configurable time, default 5 min, 1 to 60. It is
  checked every 10 s while a batch runs, told once per stall, and re-armed by the next progress.
  This is conservative on purpose: a slow high-dpi line never looks stalled at that default.
- One failure note per failed job, at most 3 per batch (a batch that fails all the way through
  does not bury the user in banners); the done summary always counts every failure. The summary is sent when
  every job has ended, unless the user canceled (their own doing) or a one-job batch only failed
  (the failure note already says it).
- Quiet when frontmost: the doc does not ask for it, so the default is to notify anyway; Settings
  has "Only while Flexdrum is in the background". A stall nobody was told about stays open and is
  told on the next tick once the app is in the background.
- Scanner disconnected: sent when the scanner goes away with jobs unfinished, once per batch.
  Robust transport now reports unplugs mid-batch, so it fires for real (simulator-verified).
- Click: opens the queue popover with the job's row highlighted, and selects its document when
  the job saved one. Done and stall notes name a job; the batch summary opens the queue only.
- Webhook or ntfy: deferred (see Follow-ups). No HTTP client is in the app, and adding one only
  for this is a larger change than the rest of the item. Until then nothing leaves the computer, which
  Settings says.
- Holder changed: sent when the holder in the scanner is not the one the queued jobs need, once
  per batch (see "Holder changed" below).
- macOS: `UNUserNotificationCenter` through `objc2-user-notifications` (already built for GPUI,
  now also a direct macOS dependency in `platform/macos.rs`). Permission is asked when the first
  batch starts, not at launch. A bare executable has no bundle identifier and the center raises
  an exception there, so it is never touched: the Dock icon bounces instead and Settings shows
  why. A refused permission or a failed post is logged and shown in Settings > Notifications.
- Linux and Windows: no desktop notification code yet. The text goes to the status line and the
  log; the platform functions are in place for a later implementation.
- Dock badge (failed jobs in the queue) and a sound switch are in; both are Settings choices.
- The harness records notifications instead of posting them (`Workspace::record_notifications`),
  lists them in `state` as `notify N: kind | title | text | job | outcome`, and has `sim-fail N`,
  `notify-advance SECS` and `notify-click N`.
- Queue hook: `set_job` queues a small event and `drain_notifications` hands it to the tracker.
  The tracker ignores a job that already ended, so a retry feature (see #96) must start a new
  tracker run (`Tracker::start`) or add a reopen call.
- No `flexctl` subcommand: notifications belong to the running app.

## Done

- `crates/flexdrum/src/notify.rs`: pure `Tracker` (done, failed, stalled, disconnected, dedupe,
  prefs, frontmost rule) with unit tests, including the stall detector at several speeds.
- Holder changed event and notification (#118), see above.
- Settings > Notifications: each kind, stall time, background-only, sound, Dock badge.
- macOS delivery, click-to-open and Dock badge in `platform/macos.rs`.
- Harness: failure injection, recorded notifications, `tests/ui/job-notifications.txt` (a
  three-job batch with a failure on job 2 records one failure and one done note; a held scan
  records one stall; clicking opens the queue on the job).

Acceptance: done, failed and stalled batches each produce one clear notification and clicking
opens the job (met; the click path on macOS is code-complete but not exercised, see below).
Nothing is sent off the machine (no webhook exists yet).

## Holder changed (#118)

If the holder is changed or removed while a batch is queued or running, the batch does not scan
frames meant for another holder.

- Opt-in: Settings > Scanning > "Check the holder before each batch scan", off by default. As far
  as our RE shows, FlexColor's batch (`CBatchItem` -> `DoScanNew`, `docs/re/scan-flow.md`) does not
  re-identify the holder between items, so the check is a Flexdrum extra and costs a holder read
  per job. Off: no read between jobs, behaviour as before. The setting is stamped on each job when
  the batch starts (`ScanJob::check_holder`), so a retry follows the setting at that time. The
  Notifications > Holder switch only matters when the check is on.
- Where (when on): the session reads the holder (`Scanner::detect_holder`, FlexColor's `ScanFrameID`, the
  same read the preview uses) before each job starts, never during a scan, and sends no command
  beyond that read. A read costs one full-width line, a few seconds on hardware.
- What a job expects: the code the app detected for its frame (`ScanJob::holder`, kept for
  retries); when holder detection was not used, the holder found before the batch's first job.
- Outcome: an empty drum or a different code gives `Event::HolderChanged` (status line and a
  `holder` notification, once per batch), then the job and every queued job fail with "not
  scanned: the holder changed: expected the 60x60 / 60x45 holder, found no holder. ...". The
  connection stays up. "Retry failed" checks again before the first job, so it only scans once the
  right holder is back.
- A read that finds no code (`Unreadable`) or fails for another reason does not stop the batch:
  it proves nothing about the holder, and a flaky read must not block a long unattended batch.
  A lost connection is handled as a disconnect.
- Fail rather than pause: the queue has no paused state, and failed jobs plus Retry is the path
  robust transport already uses.
- Settings > Notifications has a "Holder" switch. The simulator swaps holders with `sim-fault
  holder=CODE|none` and `holder-after=READS:CODE|none` (`SimFaults`).
- Tests: `session.rs` (swap and removal, retry after the right holder is back, no check when the setting is off), `notify.rs`,
  `sim.rs`, `tests/ui/holder-event.txt`. Hardware check still open (needs hardware): swap a holder
  mid-batch on the 848 and confirm the strip reads on the first try between jobs.

## Follow-ups

- Optional phone delivery (ntfy topic or webhook, HTTPS only, opt-in, counts and status only,
  shown exactly as sent) once the app has an HTTP client.
- Explicit stall state from robust transport to replace the time-based stall.
- Windows toasts and Linux `org.freedesktop.Notifications`.
- Not verified on a signed app bundle: posting and clicking real macOS notifications needs a
  signed bundle (`universal-macos-build.md`); the unbundled build was checked for the fallback.
