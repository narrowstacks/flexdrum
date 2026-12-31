# Robust transport: bounded retries, cancel, unplug recovery

Status: done-partly (simulator-verified; a cable pulled in the middle of a scan on a scanner
that stays on remains to check on hardware) | Size: M | Group: Scanning and hardware
Depends on: hardware-bring-up-848

## Goal

Never hang on a scanner that stops answering, always leave the scanner in a known state, and
survive cable or power loss with a clear message instead of a frozen app.

## Background

`docs/re/scsi-commands.md` §2 (confirmed code):

- `ReadData` sync loop on BUSY (status 8): waits 2 ticks and resends, **forever**.
- `WaitUnitReady` polls every 250 ms and only exits on user cancel or status 4/7 (meaning inferred).
- Default timeout 10 s, 30 s for FPGA download. Busy is signaled by a READ payload starting
  `FF FF FF FF` (`CheckCustomBusy`).
- Cancel on the 848 only comes from the progress object or sense 0x09F0.

So FlexColor can spin indefinitely if the scanner wedges. Flexdrum already always sends STOP
after a scan (`scanner.rs`, "Always stop the scan, even after an error or cancel").

## Implementation ideas

- `crates/flextight/src/scanner.rs`: a single `RetryPolicy { busy_backoff, max_busy, deadline }`
  used by every loop; busy retries back off from 30 ms to 500 ms and fail after a deadline scaled
  to the expected line time.
- Cancellation token checked in every wait (already an `AtomicBool` in `session.rs`); wire it
  into `wait_ready` and the read loop.
- Device-gone detection: map transport errors (IOKit `kIOReturnNoDevice`, SG_IO `ENODEV`, Windows
  `ERROR_DEVICE_NOT_CONNECTED`) to `Error::Disconnected`; the session emits `Disconnected` and the
  device list (`device-enumeration.md`) shows it grayed.
- On reconnect after a failed scan: home the drum, re-check firmware, invalidate calibration.
- Partial scan salvage: keep lines received so far in memory and offer "Save partial scan"
  (useful for long scans that fail late).

## Open questions and risks

- Real busy durations are unknown; too short a deadline would abort valid slow scans. Derive the
  deadline from integration time and drum velocity, and log actual waits during bring-up.

## How to test

- Simulator fault injection: `Sim848` options to return BUSY for N reads, stop answering, return
  sense errors, or "unplug" mid-scan.
- Unit: retry policy timing with an injected clock.
- Offscreen UI: script triggers a simulated unplug during a batch; `expect` the error message and
  that the queue marks the job failed and continues or stops per setting.
- Hardware: pull the FireWire cable mid-preview once (owner's call; low risk to the device).

## Acceptance criteria

- No code path waits on the scanner without a deadline and a cancel check.
- Simulated unplug yields a clear message within 15 s and the app stays responsive.

## Done

- `flextight-transport`: `TransportError::Timeout` and `TransportError::Disconnected`. The
  backends map their codes: IOKit `kIOReturnNoDevice`, `NotAttached`, `Offline`, `NotFound`
  (gone) and `kIOReturnTimeout`, `NotResponding` (timeout); SG_IO `ENODEV`, `ENXIO`, `ENOENT`,
  host `DID_NO_CONNECT`, `DID_BAD_TARGET` (gone) and `ETIMEDOUT`, `DID_TIME_OUT`; Windows
  `ERROR_DEVICE_NOT_CONNECTED`, `ERROR_NO_SUCH_DEVICE`, `ERROR_DEV_NOT_EXIST`, a missing
  `\\.\ScannerN` on open (gone) and `ERROR_SEM_TIMEOUT`, SRB timeouts (timeout).
- `flextight::Error::Disconnected` and `Error::NotResponding`, with messages that say what to do
  ("check its cable and power", "turn it off and on, then connect again").
- `flextight::retry::RetryPolicy`: the one loop every wait on the scanner uses. Busy answers
  back off from 30 ms to 500 ms; ready polls stay at FlexColor's 250 ms. Cancel is checked before
  every attempt and the loop fails at a deadline, on an injectable clock
  (`calib_cache::Clock::sleep`). A busy READ's deadline is 20 times the time the read should
  take (integration time per line plus transfer), at least 10 s; before exposure is set it
  assumes the take's longest integration time.
- `Scanner::scan` stops the scanner (STOP, then wait for ready) after any failure or cancel from
  the first state-changing command on, calibration included; not after a disconnect, and after a
  timeout it sends STOP without the ready wait. A READ failing with sense 0x09F0 (the scanner's
  own cancel) ends the scan as canceled.
- Simulator fault injection, `flextight::sim::SimFaults`, shared by every simulator built from a
  `SimConfig`: busy status polls, busy READs ("line not ready"), SCSI status BUSY (optionally for
  one opcode), queued sense errors (optionally for one opcode), a stall (every command times
  out, paced by the simulator speed), unplug, and both after N image READs (mid-transfer).
  Scriptable from tests (`Session::sim_faults`) and the UI harness (`sim-fault SPEC ...`).
- Session: a disconnect or an unresponsive scanner during a preview, holder read or batch closes
  the connection and sends `Event::Disconnected { reason }`. In a batch the running job fails
  with the message, then the disconnect is reported, then the jobs never started fail as "not
  scanned" (retryable after reconnecting). Scanning with no connection repeats why it was lost.
  Reconnecting opens a fresh `Scanner`, so the firmware state is read again and calibration is
  measured again. The status line shows "Scanner connection lost. ..."; the job notification
  tracker notes the disconnect once and leaves out per-job notes for the frames it left.
- Tests: `retry.rs` (backoff, deadline and cancel on a fake clock); `sim.rs` (busy READs resent
  with identical output, endless busy READ and ready poll fail at their deadlines, BUSY resent
  only for read-only commands, sense errors, cancel in calibration, preview, scan start and
  transfer each ending STOP then ready, unplug and stall mid-transfer, replug);
  `session.rs` (unplug mid-batch, unplug at realistic speed reported in under 2 s, stall, a
  canceled preview followed by a working one); `tests/ui/robust-transport.txt` (unplug mid-batch,
  connect while unplugged, replug and retry).

### Commands that may be resent

Only answers that say the scanner did nothing are retried (status BUSY, a DF poll that is not
idle, a READ payload starting `FF FF FF FF`), and only for these commands
(`flextight::retry::resend_safe`):

| Opcode | Command | Why it is safe |
|---|---|---|
| 12 | INQUIRY | Read only |
| 5A | MODE SENSE(10) | Read only |
| DF | Vendor status | Read only; FlexColor polls it in a loop |
| 28 | READ(10) | Only after a busy answer, which delivered no line; FlexColor resends it the same way (forever) |

Everything else changes scanner state and is sent once: SCAN (1B), SET WINDOW (24), WRITE(10)
downloads (2A), STOP (DB), SCAN MODE (F0), motor moves (E0), register writes (E4), boot (D0).
FlexColor retries MODE SELECT, flash commands and FPGA downloads up to 3 times; Flexdrum never
sends the first two and does not retry downloads. A timeout is never retried for any command:
the scanner may have carried it out.

- Sense errors (#199): `flextight::sense` maps FlexColor's 16 known codes to its message and what
  to do (table in `docs/re/scsi-commands.md`); `Error::Scanner` shows them, unknown codes read
  "key/ASC" like FlexColor. Codes that need a power cycle (0400, 0401, 0921) close the connection
  like a loss; the others fail only their job. Reconnecting after the power cycle is automatic
  (`device-enumeration.md`).

## Decisions

- Busy READ deadline: 20 times the expected read time, at least 10 s, from the integration time
  and transfer rate (the simulator's timing model), so slow high-integration scans are not
  aborted; real busy times get logged at bring-up.
- Timeouts are not retried, only BUSY-type answers: a timed-out command may have run, and the
  acceptance time budget leaves no room for a second 10 s timeout.
- A timeout or a scanner busy past its deadline closes the connection like an unplug: the
  message says to power cycle, which re-enumerates the device anyway.
- A lost connection stops the batch (there is no scanner to continue with); the remaining jobs
  fail as "not scanned" so "Retry failed" picks them up after reconnecting. Other failures (sense
  errors) fail only their job and the batch goes on, as before.
- After a failure or cancel, STOP is sent from the first state-changing command on, calibration
  included (FlexColor sends 0xDB in `StartScanCalibrate`'s loops too). Holder reads are left as
  they were: `ScanFrameID` sends no STOP.
- The wait after STOP has a 30 s deadline and no cancel check: the scan is already ending.
- The disconnect event comes after the running job's failure and before the queued jobs fail, so
  the status line keeps the connection message and the notification counts the frames left.

## Follow-ups

- Holder changed during a batch landed with #118 (see `job-notifications.md`).

- Hardware verification (deferred, owner's call): pull the FireWire cable mid-preview on the 848
  and check the IOKit code and the message; log real busy durations during bring-up.
- Home the drum on reconnect after a failed scan: done with STOP (#147, #224). When the
  connection was lost during a holder read, preview, focus check, detail view or scan, the next
  connection to that scanner sends STOP and waits for idle before anything else
  (`Scanner::end_interrupted`), so a scanner that stayed on returns the film holder. On the 848
  STOP returns the holder after a holder read (#705), and a power cycle homes the drum without
  help. After a focus sweep neither STOP nor drum home returns it there; the end of the next
  preview or scan does.
  Left: pull only the cable in the middle of a scan on the 848 and plug it in again.
- Partial scan salvage: done (#282, `app/workspace/partial_scan.rs`; a failed job offers Save
  partial scan, a 3F marked partial; `flexctl scan --keep-partial`).
- Device list showing a lost scanner grayed: done (#267), alongside the toolbar's Reconnect.
- A stall takes about 20 s at 1x to report (the 10 s command timeout plus one STOP attempt);
  only the unplug case is held to 15 s.

