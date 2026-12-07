# Scanner info, maintenance and usage statistics

Status: done (follow-ups listed) | Size: M | Group: Scanning and hardware
Depends on: robust-transport (lost connections), calibration-reuse-and-black-offset (calibration
age), batch-queue (batch log), job-notifications. Issue #190.

## Goal

One place that says what the connected scanner is, how it has been looked after, and how much it
has been used: model, serial, firmware, connection, holders and resolutions, calibration age;
calibration history, failures, lost connections and focus warnings; cleaning reminders; scanning
time, passes, frames, megapixels and bytes, broken down by resolution, film, holder, stock, format
and scanner, over a day, week, month or all time. Off hardware everything works with the
simulator, whose usage is recorded separately and left out by default.

## Background

- The driver reads the inquiry (model, firmware revision) and the Conf mode page (serial) when it
  connects (`crates/flextight/src/scanner.rs`, `Scanner::open`); every pass's `ScanInfo` says
  whether its dark and white calibration was measured or reused and when it was measured
  (`CalibrationUse`).
- The batch log (`flexcolor-log.jsonl` in the output folder, `crates/flexdrum/src/joblog.rs`) has
  one line per batch job that ended: time, dpi, frame, status, duration, warnings, error. It does
  not say which scanner ran the job, and it has no previews.
- Robust transport (#145) reports a lost connection as `Event::Disconnected { reason: Some }`;
  focus warnings come from the scan's focus check (`render::Focus`).
- FlexColor's Preventive Maintenance window (FC-MNT-04) shows power-on time, power-ups,
  transmission scans and the last service date, read from the scanner. Its Scanner Info window
  (FC-MNT-07) shows serials and firmware ids.
- `docs/re/scanner-lifecycle.md` step 8: `PreventiveMaintenanceNeeded` (0x398c72) "reads service
  counters", page not identified. `docs/re/scsi-commands.md` 3.2: the ExtConf page (0x25) has CCD
  and outside temperatures; the driver reads it only for firmware checks (`flexctl info`,
  `firmware_state`), not when the app connects.

## Design

- **Placement**: a Scanner pane in Settings, after Scanning: Info, Maintenance and Statistics as
  three groups of the usual right-aligned rows. The cleaning reminder is a strip over the status
  bar with Mark cleaned and Later.
- **Storage**: `stats.sqlite` in the config folder (`flexdrum_library::stats`), schema version 1
  in `user_version`, migrations as in the library. Two tables: `passes` (one per preview, batch
  scan or export that ended: kind, outcome, retry, scanner, serial, simulator flag, scanner
  seconds, dpi, pixels, bytes, format, film, holder, stock, error, backfilled) and `events`
  (connected, calibration, disconnect, error, focus, cleaned). A calibration reported by several
  passes is kept once (unique index on serial, simulator flag and measured time). Nothing goes
  into 3F files.
- **Recording** (`crates/flexdrum/src/workspace/stats.rs`): one insert per pass when it ends, on
  the UI thread (WAL, `synchronous=NORMAL`): previews when the image arrives (time from the
  Preview command), batch jobs at the same place the batch log is written (`log_job_end`), exports
  when the file is written. Jobs that never reached the scanner (removed, canceled while waiting,
  not scanned after a lost connection) are not passes. A failed preview is recorded when the
  session goes idle after an error or a lost connection; a holder read that finds no holder is
  not a failure.
- **Aggregation** (`stats::Summary`): in memory over the period's rows. Day starts at local
  midnight; week and month are the last 7 and 30 days counting today; the chart has a bar per
  hour, day, or month (all time, at most 24). Breakdowns count scans, except Format, which adds
  exports.
- **Backfill**: when the statistics file is new (no rows, not read before), the output folder's
  batch log is read in the background, once. Saved lines read their 3F's tags (size, serial,
  film, stock; no pixels).
- **Export**: CSV (one line per pass) and JSON (all-time summary, every breakdown, passes,
  events). `flexctl stats` prints the same summary as text or `--json`, or the passes as `--csv`.

## Decisions

- Placement: a Settings pane, not a docked panel: the data changes slowly, is looked at rarely,
  and the sheet already holds the Scanning choices it explains (calibration reuse, serial in
  files). The reminder, which must be seen, sits over the status bar instead.
- Storage in its own file, not the library: it resets and can be deleted without touching the
  library, has its own schema version (no library migration and backup copy), and stays when the
  library is disabled (`FLEXDRUM_NO_LIBRARY`).
- A "frame" in the statistics is a scan saved to a file; "scans" are batch jobs the scanner ran
  to the end, saved or failed; canceled ones are counted apart.
- Serial numbers show in full in the pane and exports only when Settings > Scanning > 3F files
  includes them; otherwise all but the last four characters are hidden. The database keeps the
  full serial so scanners stay apart.
- Simulator passes are always recorded and flagged, never mixed in unless "Include the
  simulator" is on (off by default). The cleaning reminder counts the simulator's scans while it
  is connected and real scanners' otherwise, so testing it never moves the real count.
- Backfilled batch log lines count as a real scanner's only when their saved 3F names a serial
  that is not the simulator's (`SIM...`); failed jobs, moved files and files saved without a serial
  count as simulator usage. Old simulator runs then never land in real totals; the cost is some
  real usage from before the statistics left out by default.
- Reset deletes every pass and event except cleanings (so reminders keep counting from the last
  cleaning) and does not read the batch log again. It asks with a second click.
- Cleaning reminders are off by default; steps are 5 to 500 scans and 7 to 365 days, whichever
  comes first. Later hides the strip until the next launch or the next change of the reminder
  settings; Mark cleaned records a cleaning and starts the count again.
- Hardware usage counters (#197): the usage log (LOG SENSE page 0x30) and the service record
  (22 one-byte NVRAM reads) are read when the scanner connects and when the Scanner pane opens,
  never during a scan (the app only asks while idle, and the session thread runs one command at
  a time). Both are read-only; FlexColor's rewrite of an invalid service record, Postpone and
  Reset are not done. Layout and rule: docs/re/scsi-commands.md section 3.4.
- The log's times are shown as raw numbers: FlexColor shows them without a unit and the unit is
  not confirmed (#146). "Transm. light on" is shown as the film light-on time, labeled as time
  spent scanning film, the closest the scanner keeps to lamp hours.
- Official intervals: the hint under "Clean every" gives Imacon's service interval and says it
  gives no fixed cleaning interval (sources below). "Every 12 months, like service" sets the
  days step to 365 and leaves the scan step alone: the scan steps stop at 500, far below 25,000,
  and service is not cleaning.
- Exports are recorded as passes without scanner time, so bytes written and the Format breakdown
  include them; they count for the simulator only when the simulator was the last scanner
  connected.
- `flexctl` scans are not recorded: the statistics describe the app's use, and the CLI only reads
  them.

## Done

- `flexdrum_library::stats`: database, schema, passes and events, cleaning counts, reset,
  backfill bookkeeping; `Summary` with periods, chart buckets, breakdowns and averages; CSV and
  JSON; serial masking; `file_facts` for backfill. `ConfigDir::stats`,
  `settings::include_serial`.
- App: Settings > Scanner (Info, Maintenance with calibration history, problems and cleaning
  steppers, Statistics with period, simulator switch, totals, activity chart, breakdown table,
  Export CSV/JSON and Reset); the cleaning reminder strip; recording hooks; the state dump lines
  `stats real`, `stats all`, `stats shown`, `cleaning` for UI tests.
- `flexctl stats [--period] [--by] [--simulator] [--json | --csv] [--stats FILE]`.
- Tests: aggregation, periods, chart, breakdowns, storage, reset, schema refusal, CSV/JSON and
  masking (library); batch log backfill (app); `tests/ui/scanner-stats.txt` (sim preview and
  batches with a failure and a retry, counts, the pane, the reminder after 5 scans, Later, Mark
  cleaned, exports, restart, reset).

## Done (#197)

- `flextight::usage`: usage log and service record parsing, FlexColor's maintenance rule;
  `Scanner::usage` (LOG SENSE plus NVRAM reads); the simulator answers both.
- Settings > Scanner: power-on time and power-ups, film scans with light-on time, reflective,
  flatbed and feeder counts when non-zero, last service with FlexColor's verdict; Imacon's
  intervals under "Clean every" and an "Every 12 months, like service" preset. `flexctl info`
  prints the same. Test: `tests/ui/scanner-usage.txt`.

## Official cleaning and service intervals (#197)

What the sources say, and nothing more:

- Service: "All Flextight scanners should be serviced every 25,000 scans or every 12 months,
  whichever comes first. If a Feeder is mounted, the recommended number of scans is 15,000
  provided that the feeder is mounted for all scans. Please note that previews are also counted
  as scans." Same wording in the Flextight X5/X1 User Manual v1.5, "Preventive maintenance"
  (p. 4, galerie-photo.com/manuels/x1-x5-scanner-manual-v1.5_eng.pdf), the Hasselblad 848 Batch
  Feeder User Guide, "Preventive Maintenance" (manualslib.com/manual/66535, p. 33) and the
  FlexColor 4.0 Software Reference for Flextight Scanners, "Preventive maintenance" (p. 127,
  galerie-photo.com/manuels/Flexcolor-Manual-Scanners.pdf).
- FlexColor 4.8.13 (`messages.xml`): "Service is recommended at least once a year." and the due,
  overdue and recommended messages; the code counts 365 days and weighs feeder scans 5/3, which
  matches the manuals' 25,000 / 15,000 (docs/re/scsi-commands.md section 3.4).
- Cleaning: no source gives a cleaning interval. The X5/X1 manual says to clean the outside with
  a damp cloth (no solvents), and FlexColor says "The first 22 mm of the flatbed is used for
  calibration, and must be kept free and clean." Related intervals that are not cleaning: focus
  calibration "not more than once every three months" and, for reflectives on the X5, white
  calibration "every six months or so" (X5/X1 manual, pp. 12-13; FlexColor's external white
  calibration text says the same).
- The 848, 646 and 343 user manuals were not found online; the 848 feeder guide and the FlexColor
  reference cover "All Flextight scanners".

## Follow-ups

- Confirm the usage log and service record on the 848 and the unit of the times (#146).
- The ExtConf page (0x25) has CCD and outside temperatures and is read-only; reading it once per
  connection (or with each calibration) would give a temperature column for the
  [scanner health dashboard](scanner-health.md). Not sent on connect today, so not added.
- Calibration rows carry only integration time and shutter; gains and dark noise per calibration
  belong to the scanner health dashboard, which can reuse the `events` table.
- Record `flexctl scan` passes too, behind a flag.
- Persist Later across launches (snooze for N scans).
- Show the last known scanner's details when none is connected.
