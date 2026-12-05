# Robust transport: bounded retries, cancel, unplug recovery (Proposed)

Status: Proposed | Size: M | Group: Scanning and hardware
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
