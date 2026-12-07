# Job notifications (Proposed)

Status: Proposed | Size: S | Group: UI and workflow
Depends on: batch-queue, robust-transport (failure and stall states)

## Goal

Tell the user when an unattended job needs them: a batch finished, a job failed, the scanner
stalled, or the holder needs turning over. They should not have to come back to the Mac to find a
2-hour batch stopped at frame 3.

## Background

- The batch queue emits per-job `Scanned` and `JobFailed` events (`batch-queue.md`,
  `crates/flexdrum/src/session.rs`); "notify when a batch finishes" is listed as a follow-up there.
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
