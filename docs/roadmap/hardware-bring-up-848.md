# Flextight 848 hardware bring-up

Status: in progress (the 848 scans on the Windows PC; and on a Big Sur iMac; full session and ASFireWire open) | Size: L | Group: Scanning and hardware
Depends on: nothing (blocks most hardware verification items)

## Goal

Run the existing driver against the owner's real 848 over FireWire, end to end: discover, check and
load firmware, read per-unit calibration, calibrate, preview, final scan, holder detection. Turn
every "inferred" protocol detail into "confirmed" or fix it.

## Background

- Connect path: INQUIRY, FPGA IDs from the ExtConf page versus `p3main.bit`/`p3ccd.bit`, OS code
  version versus `R185` in `oscode.bin`, download and wait for re-enumeration, then read the CCD,
  Focus and Conf pages (`docs/re/scanner-lifecycle.md` §2, §6).
- Transport: SCSITask user client; on macOS 26+ through ASFireWire (see the
  `firewire-transport-asfw` project note). FlexColor uses a 10 s default timeout, 30 s for FPGA
  download (`docs/re/scsi-commands.md` §2).
- Open items that only hardware can settle: wire byte order of SET WINDOW and samples
  (`scan-flow.md` open item 3), sense 0x900/0x902 meaning, `ScanMode` sub-codes, integration time
  when SET WINDOW leaves it zero (open item 6), FPGA bitstream format (`scsi-commands.md` §5.1),
  `1B` direction quirk (§5.4).
- Calibration: dark 180 lines per the lifecycle doc versus 60 per the scan-flow doc. The two docs
  disagree (`scanner-lifecycle.md` §4.2 vs `scan-flow.md` §1.2 step 6); hardware logs will settle it.
- The simulator (`crates/flextight/src/sim.rs`) mirrors the driver's expectations, so it cannot
  prove protocol correctness.

## Implementation ideas

- Add a `flexctl bringup` subcommand that runs one stage at a time with a confirmation between
  stages: `inquiry`, `pages` (dump every mode page, hex plus parsed), `firmware --check`,
  `firmware --load`, `calibrate`, `preview`, `scan`, `holder`. Each stage writes a log and the
  raw transfers (see `scsi-trace-record-replay.md`).
- Hard rule in code: no command path can write scanner flash or the Registry page. Make the
  write opcodes unreachable from the public `Scanner` API (a `cfg(feature = "service")` gate at
  most), and assert in tests that the opcode log never contains them.
- First connect: back up every readable page (`scanner-state-backup.md`).
- Firmware: never load without an explicit flag the first time; record the before/after
  versions. Stop with a clear message if the unit reports R < 130 (needs `osloader2.bin`, not in
  the bundle).
- Keep a checklist file `docs/re/hardware-findings.md` (outside this folder, created at bring-up
  time) that upgrades each **I** in docs/re to **C** with the log that proves it.

## Open questions and risks

- FireWire on current Macs needs adapters (Thunderbolt to FireWire) and ASFireWire on macOS 26+.
  If the scanner does not enumerate, the problem is below our code; have a Linux SG_IO machine
  as a second path (`crates/flextight-transport/src/linux.rs`).
- A wrong motor target could drive a carriage into an end stop. Start with commands that do not
  move motors (INQUIRY, MODE SENSE), then the drum home, then the documented positions only.
- Firmware download interrupted mid-way: unknown recovery. Keep FlexColor 4.8 on an old Mac
  available as a recovery tool before the first download.

## How to test

- Unit tests and the simulator must stay green before each hardware session.
- Hardware session script: each `flexctl bringup` stage in order, logs kept under
  `~/FlexColorRebuild/bringup/<date>/` (never in the repo; they contain the serial).
- Compare a Flexdrum preview and final scan of the same frame with a FlexColor 4.8 scan of it
  (owner's old Mac, if available): geometry, channel alignment, tonal range.

## Acceptance criteria

- Connect, firmware check, calibration, preview and a full-resolution scan of a 6x6 and a 35 mm
  frame succeed three times in a row without restarting the scanner.
- No flash write opcode appears in any trace.
- Every open item listed above is resolved in docs/re with a log reference.

## Progress

- Bring-up kit (#204): `flexctl bringup run` records a guided first-connect session into one
  bundle (trace of every command, INQUIRY, state backup, usage log samples, holder reads with
  their raw lines, previews), refusing any command that writes scanner state. `bringup replay`
  runs the driver against a bundle; `bringup fixture` redacts one for tests. The session plan for
  the Windows PC is [docs/hardware/bringup-session.md](../hardware/bringup-session.md).
- On the Windows PC (`scsiscan` backend, firmware R185): `flexctl scan` made a correct 800 dpi
  scan of a 120 negative (2026-12-05, [windows-backend.md](windows-backend.md)); the
  buffer-lines counter was checked (2026-12-08, #310); `flexctl preview` read a 60x60 holder and
  previewed it (#395); the autofocus sweep, Check focus and autofocus scans work (#393, #396,
  [autofocus.md](autofocus.md)); a detail scan at 3200 dpi lined up with its preview (#397).
  FireWire on a Big Sur era iMac (macOS 11, Apple's FireWire stack) works well too.
  Still open: the acceptance criteria above, every holder, calibration reuse, reconnect after a
  power cycle, and ASFireWire on macOS 26 and later.
- Calibration sanity checks, simulator-tested only: a holder read whose open light falls under
  half the last good read's is read again, and if still low the cached dark/white is dropped
  for a fresh calibration (#321, `HOLDER_WHITE_MIN_RATIO`); a dark still out of FlexColor's
  3..=800 after the retry scans on with a warning, failing only from `DARK_BROKEN_MIN` (#246).
  To check on the 848: how often either fires, and what a dim holder read's line looks like
  (record one with the kit).

## Decisions

- One `run` session instead of stages with confirmations: the first sessions are on Windows,
  where a wedged command needs a power cycle, so the kit orders steps from safest to riskiest and
  saves each step as it ends rather than stopping between them.
- The kit never loads firmware. It compares the scanner's FPGA and OS versions with the firmware
  files (no commands) and skips holder reads and previews when the files are newer, pointing at
  FlexColor (traced with `tools/re/scsiscan-trace`) to load them.
- The write guard sits in the kit's recorder (`trace::changes_scanner_state`), not in the
  `Scanner` API, so the existing firmware commands stay usable outside the kit.
