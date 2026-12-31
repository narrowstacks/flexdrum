# 848 bring-up session on the Windows PC

A step-by-step plan for one session with the Flextight 848 (firmware R185) on the Windows PC where
it already scanned (2026-12-05, `scsiscan` backend, see
[windows-backend.md](../roadmap/windows-backend.md)). It runs the bring-up kit (`flexctl bringup`,
issue #204) first, then the manual checks from #146, #160 and the reconnect/error checklist from
PR #222. Work top to bottom: the most valuable data comes first, the steps that might wedge the
scanner come last.

Plan about 3 hours, plus a final usage sample at least 2 hours after the start.

## Before you start: what can go wrong

- **A command the scanner never answers wedges it.** Windows' `scsiscan` cannot cancel an
  outstanding command. Flexdrum times out after 10 s and says "the scanner stopped responding",
  but the process may not exit until the scanner is switched off. Then: switch the scanner off,
  wait 10 s, switch it on, wait until it has finished starting (it can drop off and rejoin the
  FireWire bus once), and go on. Kill a stuck `flexctl` with Ctrl+C; if it does not end, the
  power cycle releases it.
- **Data survives a hang.** The kit writes every command to its trace as it goes and saves each
  step's files when the step ends. A run that wedged still has everything before the hang; start
  the next run with a new folder (the kit refuses to overwrite a bundle).
- **What the kit sends.** Only reads (INQUIRY, MODE SENSE, LOG SENSE, NVRAM byte reads with the
  write bit clear, the 0xDF status) and what FlexColor sends to read a holder strip and preview
  (SET WINDOW, scan mode, shutter, motor moves, READ, STOP). Its recorder refuses anything that
  writes flash, NVRAM, mode pages or firmware, or reboots the scanner, before it reaches the
  scanner. It never loads firmware.
- **The bundles contain the scanner's serial number.** Keep them private (the repo is private;
  do not attach them to public pages). `flexctl bringup fixture` makes a copy without it.

## 0. Build (about 15 min, scanner off)

In PowerShell, in your Flexdrum checkout:

```powershell
git fetch origin
git checkout i204-bringup          # or main, once the kit's PR has merged
cargo build --release -p flexctl
cargo build --release -p flexdrum  # the app, for parts 6 and 7
cd tools\scsiscan-trace; cargo build --release; cd ..\..
$flexctl = "$PWD\target\release\flexctl.exe"
& $flexctl bringup --help
```

Part 7 checks the reconnect, error and quit behaviour from PR #222, and part 4 the usage
counters from PR #209; both are on main.

Import the firmware once, so the kit can compare it with what the scanner runs (nothing is sent
to the scanner):

```powershell
& $flexctl firmware import "C:\path\to\FlexColor program folder or installer"
& $flexctl firmware show
```

Check free disk space: every preview adds about 45 MB to the bundle's trace.

Have ready: every holder you own, a 35 mm strip with visible rebate (DX code), a 120 negative,
slide film with a bar code if you have one, and a note file for observations.

## 1. Power on and find the scanner (5 min)

1. Switch the scanner on. Wait until it has finished starting (the drum stops moving).
2. `& $flexctl list` shows `\\.\Scanner0  Imacon Flextight 848 R185`. If it does not, wait
   30 s and try again (the 848 can drop off the bus once after power-on). Note how long it took.
3. `& $flexctl info --firmware "<folder>"`, with the folder `firmware show` printed after
   "stored in". Note the `FPGAs` and `needs` lines: this answers whether the FPGAs need loading
   after a power cycle (the README says so; the scans on 2026-12-05 worked without loading them).

## 2. Run the kit (about 40 min)

```powershell
& $flexctl bringup run --out bringup-1
```

It asks questions in the terminal. In order it:

1. **connect**: INQUIRY and the Conf page (serial), the 0xDF status.
2. **usage-start**: the usage log (LOG SENSE page 0x30) and three reads of the 22-byte service
   record, with the time. This starts the timing for the time-counter unit (part 4).
3. **state**: the scanner-state backup: every mode page FlexColor reads when it connects (ExtConf,
   Conf, ScannerStatus, Registry, the user and factory CCD and Focus copies, Drum, Mainboard), raw
   and parsed, plus the optical calibration derived from them. A copy also goes to
   `%APPDATA%\Flexdrum\Scanners\<serial>\` (one per scanner; later runs keep a new one only when
   something changed, and print what).
   - If the scanner runs older firmware than the files, the kit says "Skipping holder reads and
     previews" and finishes. Then: start FlexColor once with the tracer (part 3 steps 1 to 3; it
     loads the FPGAs, which are lost at power-off), quit FlexColor, and run the kit again with
     `--out bringup-2`.
4. **holders**: for each holder, insert it, type a label (e.g. `6x6`, `35mm`, `66-slide`) and
   press Enter. The kit reads the code strip as FlexColor does (up to four tries, moving the drum
   between them) and prints the code and frame, or "not recognized". It then asks "Preview this
   holder?": answer `y` the first time for each holder type with film in it, `n` otherwise.
   - Every holder: 5 insertions (take it out and put it back each time, same label). Insert it
     the other way round too where it physically fits. Note any read that needed more than one
     try or failed.
   - The empty drum once, labelled `empty`: expect "no holder (empty drum)".
   - Press Enter on an empty label to finish.
5. **usage-end**: a second usage sample.

At the end it prints `N steps, M failed` and the counter changes per hour. If a step fails,
note the message; the run goes on unless the scanner stopped answering.

Optional, last, and only if all went well: `& $flexctl bringup run --out bringup-probes
--extra-probes` (press Enter at the first holder question) reads the mode pages FlexColor never
reads, INQUIRY VPD pages 0x00 and 0x80 and the supported log pages. These are standard reads, but the 848 has never
been asked them; if one hangs, power cycle (part 0 above) and note which (the last line of the
bundle's `trace.jsonl`).

Check the replay works on this machine (no scanner needed; it runs the driver against the
recording):

```powershell
& $flexctl bringup replay bringup-1 --previews
```

Expect "the driver sent exactly the recorded commands". `bringup-1-replay\previews\` then holds a
3F of each preview.

A redacted session from the 848 is committed as `crates/flextight/tests/fixtures/848-r185-holder`
(connect, usage, state pages and a 60x60x3 holder read; no preview, to keep it small) and replayed
by `crates/flextight/tests/real_848.rs`. If a driver change makes that test fail on purpose,
re-record it with the scanner: `flexctl bringup run --holders 60x60x3 --no-preview --out b`, then
`flexctl bringup fixture b crates/flextight/tests/fixtures/848-r185-holder`.

## 3. FlexColor reference trace (about 15 min)

The same steps in FlexColor, recorded with `tools/re/scsiscan-trace`, so the two command sequences
can be compared (connect, holder read, preview, cancel).

1. Start FlexColor and wait until it shows the scanner.
2. In a second PowerShell: `.\tools\scsiscan-trace\target\release\scsiscan-trace.exe`
   (attaches to `HasDeviceLinkMFC64.exe`).
3. Let FlexColor connect fully. Insert the 6x6 holder with a negative; preview once.
4. Start a second preview and press Cancel while it calibrates (before the image appears).
   Note how long FlexColor takes to stop and whether the next preview works.
5. Quit FlexColor (the tracer detaches). Rename
   `tools\scsiscan-trace\target\release\scsiscan-trace.log` to `flexcolor-trace.log` and put it in
   `bringup-1`.

Quit FlexColor before running Flexdrum again: only one program can hold the scanner.

## 4. Usage counters: the unit of the times (#146, #197)

The usage log's times (power-on time, "Transm. light on") have no unit in FlexColor. The kit took
samples at its start and end; add one now and one later, with the scanner left on:

```powershell
& $flexctl bringup usage bringup-1 --label "before power cycles"
```

Run this right before part 7 (the first power cycle), and again at the end of the day
(`--label "end of day"`, at least 2 hours after the kit started). Each run prints every counter's
change per hour since the first sample: about 3600 per hour means seconds, 60 minutes, 1 hours.
Power cycles in part 7 stop the power-on clock, so the "before power cycles" sample gives the
clean figure; for the later one, note how long the scanner was off.

Also check the service record: in `bringup-1\usage.jsonl` the three `service` reads should agree,
and the date in them (bytes 16 to 19: day, month, LE16 year) should be plausible. Each `service` entry also
shows the record as Flexdrum parses it. Compare with `& $flexctl info` and Settings > Scanner.

## 5. Higher-resolution scans (about 30 min)

Only 800 dpi has run on hardware. FlexColor reads mode page 0x20 (lines buffered) before each
READ during a scan; Flexdrum reads and retries on "not ready", which may behave differently when
the scanner is slower than the host. Run each with the driver log on and note the time:

```powershell
$env:RUST_LOG = "flextight=debug"
& $flexctl scan --frame 60x60 --dpi 1600 --film negative --no-serial -o scan-60-1600.fff 2> scan-60-1600.log
& $flexctl scan --frame 60x60 --film negative --no-serial -o scan-60-native.fff 2> scan-60-native.log
& $flexctl scan --frame 24x36 --film negative --no-serial -o scan-35-native.fff 2> scan-35-native.log
Remove-Item Env:RUST_LOG
```

(The 35 mm native scan is 6300 dpi optical; it takes several minutes and makes a large file.)
For each: did it finish, how long, does the image look right (geometry, channel alignment,
banding). A hang: power cycle, note which scan and the last lines of its log.

## 6. DX codes (#160)

1. Preview the 35 mm strip in the app (24x36 holder). Look at the film edges: does the holder
   cover the outer millimetre of each edge, where the DX track is? Note it with a screenshot.
2. Scan the strip with its rebate visible and run `& $flexctl dx <file>`: is the stock (DX
   number) found and are the frame numbers right? Repeat on as many rolls as you have to measure
   the 90 % target.
3. If you have slide film with a bar code, try it too.

## 7. Errors, reconnect and cancel in the app (#146, PR #222)

Start the app (`target\release\flexdrum.exe`). Turn on Settings > Developer > log file and the
SCSI trace. The log is in `%APPDATA%\Flexdrum\Logs`. For each step write down the messages
exactly and the time around them.

1. **Unplug mid-preview.** Start a preview, pull the FireWire cable (or switch the scanner off)
   during the transfer. Expect within about 2 s "Scanner connection lost. Preview failed: the
   scanner disconnected (...)... Flexdrum reconnects when it is back", a **Reconnect** button, and
   "Reconnecting" in queue > Tasks. Note the Windows error in the log (expected
   `ERROR_DEVICE_NOT_CONNECTED`, `ERROR_NO_SUCH_DEVICE` or `ERROR_DEV_NOT_EXIST`; anything else,
   such as a plain I/O error or a timeout, means the loss is not recognized as "gone").
2. **Power cycle while unplugged.** Plug in or switch on again and wait. Expect "Reconnected to
   Imacon Flextight 848 ..." without clicking, a few seconds after `\\.\Scanner0` is back; then a
   preview works. If it never reconnects, click Reconnect and note the error.
3. **Batch interrupted.** Queue 2 or 3 crops, start, switch the scanner off during job 1. Expect
   job 1 failed with the disconnect message, the rest "not scanned", one notification. After
   power-on: automatic reconnect, then queue > Retry failed scans them.
4. **Cancel.** Cancel a preview while it calibrates and again during the transfer. Note how long
   it takes to stop and whether the next preview works without a power cycle. Compare with
   FlexColor's cancel (part 3, step 4). The STOP-then-wait after a cancel during calibration is
   modelled on FlexColor's code, not on a trace.
5. **Holder swap mid-batch (#175).** Turn on Holder check. Queue a batch, swap the holder between
   jobs: expect the batch to stop with the holder-changed message; put the right holder back and
   Retry. Note how long the holder read takes per job.
6. **Holder messages.** With Holder check on: an empty drum gives "No holder inserted. Insert a
   holder..."; a holder with a dirty or covered strip gives "Holder not recognized. Carefully
   remove the holder...".
7. **Quit guard.** During a scan press Ctrl+Q, and also the window's close button. Expect the
   "Quit Flexdrum?" sheet listing the batch. Keep Running continues; Stop and Quit cancels, waits
   up to 10 s for the scanner and exits; the next launch connects normally.
8. **Stalls and sense errors (only if they happen on their own; do not provoke).** A timeout
   reads "the scanner stopped responding ... turn it off and on": expect no automatic probing in
   the log and a Reconnect button with a power-cycle tooltip. Note how long the report took (it
   should be about 20 s: 10 s timeout plus one STOP), and whether switching off released a stuck
   app. Any "(scanner error XXXX)": write down the code and the full text.

Also note any BUSY waits in the log (`busy, status ...` lines): how long they lasted, against the
10 s command timeout and the busy-read deadline (20 times the expected read time, at least 10 s).

## 8. Last usage sample

At least 2 hours after part 2 started:

```powershell
& $flexctl bringup usage bringup-1 --label "end of day"
```

## What to send back

Zip each bundle folder and send them privately (they hold the serial number):

```powershell
Compress-Archive -Path bringup-1 -DestinationPath bringup-1.zip
```

- `bringup-1` (and `bringup-2`, `bringup-probes` if you made them), with `flexcolor-trace.log`
  inside `bringup-1`. Each has `manifest.json` (steps and answers), `trace.jsonl`/`trace.bin`
  (every command), `driver.log`, `inquiry.json`, `state.json`, `usage.jsonl`, `holders\`
  (each read and its raw strip line as CSV) and `previews\`.
- The output of the `flexctl list`, `info` and `bringup usage` runs (copy the terminal text).
- Part 5: the `.log` files, timings, and the 3F files of any scan that looks wrong.
- Part 6: screenshots of the 35 mm edges, and the `flexctl dx` output per roll.
- Part 7: the app logs from `%APPDATA%\Flexdrum\Logs` and your notes per step.
- Anything that wedged: which step, the last line of the trace or log, and whether the power
  cycle released it.

Any other `flexctl` command can record its scanner commands the same way: add
`--record <folder>` (for example `flexctl --record scan-trace scan --frame 60x60x3`). The folder
gets `trace.jsonl` and `trace.bin`, headed by the command line with the home folder written as
`~`. It works with real scanners only, and `bringup run` always records into its bundle. Image
lines are recorded too, so a scan's trace is about as big as its 3F. `flexctl bringup fixture
<folder> <copy>` redacts such a trace like a bundle; tests replay it as a scanner with
`flextight::ReplaySource` (see `crates/flextight/tests/replay_scan.rs`, which replays
`tests/fixtures/848-r185-scan`, recorded with `flexctl --no-app-settings --record <dir> scan
--frame 60x60x3 --dpi 200 --crop 1,1,0.5,0.5 --export small.jpg`). Add `--thin` to `fixture` for
a preview or a larger scan, which is too big to commit whole. A trace of an older scanner that
gets its firmware at power-on also holds that firmware: do not publish it.

The app records the same way: turn on Settings > Developer > Recording, then connect the scanner.
Each connection gets a folder in `Recordings\` in the app's config folder.

The app keeps a backup of each scanner's state too: every time it connects to a real scanner it
reads the same pages as the kit's `state` step (read-only) and keeps them in
`Scanners\<serial>\state-<date>.json` in its config folder when they differ from the last backup.
Settings > Developer > Scanner state shows the folder.
