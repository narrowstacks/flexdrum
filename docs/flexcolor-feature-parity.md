# FlexColor feature parity

A living inventory of everything a FlexColor 4.8.x user could touch, whether Flexdrum has it, and
whether Flexdrum should have it. Use it to pick work, to avoid rebuilding legacy features nobody
needs, and to spot where Flexdrum should do better than FlexColor instead of copying it.

- Last reviewed: 2026-12-23, at commit `36be686` (main), rows FC-TON and FC-RES-05 only; the others
  2026-12-09 at `de0f367`.
- Scope: the Flextight scanner side of FlexColor 4.8.13 (Mac), as used with a Flextight 848.
  Camera-back features are listed once, grouped, as out of scope.

## How to update this document

- **Status legend** (column "Status"):
  - `done`: implemented and reachable by a user (app or `flexctl`). Scanner features marked
    "(sim)" in the evidence work against the simulator only, not yet checked on the 848.
  - `partial`: some of it exists (for example the engine renders it but there is no UI).
  - `planned`: a roadmap item exists, no meaningful code yet.
  - `not started`: no code and no roadmap item.
  - `won't do`: classified "Not needed" and deliberately absent.
- **Class** (column "Class"): **Must** (needed for a scanner app that replaces FlexColor for the
  owner's workflow), **Should** (worth doing, not blocking), **Not needed** (superseded by
  Photoshop, Lightroom, the OS, or obsolete hardware and workflows).
- **Evidence rule**: every status needs a code path (file and line where useful) or a doc link.
  Check "done" claims against the code, not only the roadmap. If you cannot find evidence, the
  status is not `done`.
- **IDs are stable**: never renumber. Add new rows at the end of their table with the next free
  number; mark removed features `won't do` instead of deleting the row.
- When you change rows: update the counts in the Summary, the "Last reviewed" date and commit
  above, and add a line to the Changelog at the bottom.
- Never use the em dash character in this file.

### Evidence abbreviations

| Prefix | Means |
|---|---|
| `app/` | `crates/flexdrum/src/` (the GPUI app) |
| `img/` | `crates/flexdrum-imaging/src/` |
| `ft/` | `crates/flextight/src/` (scanner driver) |
| `fff/` | `crates/fff-format/src/` (3F reader and writer) |
| `ctl/` | `crates/flexctl/src/` (command line) |
| `lib/` | `crates/flexdrum-library/src/` |
| `rsrc CMNU 4`, `rsrc STR# 2300`, `rsrc View 1003` | Resource type and id in `vendor/flexcolor48/FlexColor.app/Contents/Resources/English.lproj/Localized.rsrc` (menus are `CMNU`, string lists `STR#`, MacApp window layouts `View`) |
| `msg <Group>` | Group key in `English.lproj/messages.xml` of the same bundle |
| `Settings/...` | `vendor/flexcolor48/FlexColor.app/Contents/Resources/Settings/...` (shipped presets) |
| `` `TName` ``, `` `CName` `` | Class in `re/decomp/` (git-ignored decompile) |
| `re/...`, `roadmap/...` | Files under `docs/` |

### Method and sources

1. FlexColor inventory, from the app bundle (git-ignored, regenerate with `tools/`):
   - `Localized.rsrc` decoded with `DeRez -useDF <file>`, then the `CMNU`, `MENU`, `STR#`,
     `DITL` and `View` resources reduced to their strings. The help-tag lists `STR# 2300`/`2301`
     name nearly every control in the main window and tool windows; `STR# 1002` lists every
     window title; `CMNU 2/3/4/5/11/14` are the File, Edit, Maintenance, Window, Image and View
     menus.
   - `messages.xml` (errors, progress, frame names, labels).
   - Shipped presets under `Settings/` and the Windows install in `vendor/win/files`.
   - Class names in `re/decomp/` (`T*` MacApp windows and commands, `C*` engine classes).
   - The reverse-engineering notes in `re/*.md` and `resolution-and-improvements.md`.
   - The public FlexColor manual was not consulted for this pass; the resource strings were
     detailed enough. Cross-checking against it is listed under Open questions.
2. Flexdrum state, from `crates/*` (menus in `app/workspace/menus.rs`, panels in
   `app/workspace/panels.rs` and its section files, settings in `app/workspace/prefs/`, the
   CLI in `ctl/main.rs`), every file in `roadmap/`, `README.md`, `GLOSSARY.md` and `git log`.
   Each "done" claim below was checked in code, not only in the roadmap.

## Summary

Counts over the 131 rows below (the "Beyond FlexColor" list is not counted).

| Status | Rows |
|---|---|
| done | 93 |
| partial | 10 |
| planned | 2 |
| not started | 8 |
| won't do | 18 |

| Class | Rows | done | partial | planned | not started | won't do |
|---|---|---|---|---|---|---|
| Must | 58 | 56 | 2 | 0 | 0 | 0 |
| Should | 54 | 36 | 8 | 2 | 8 | 0 |
| Not needed | 19 | 1 | 0 | 0 | 0 | 18 |

Most Must rows are done in code. The 848 has scanned on the Windows PC (preview, final scans,
autofocus, detail scans) and over FireWire on a Big Sur era iMac, but most scanner rows are **not yet verified on it**: hardware bring-up
([roadmap/hardware-bring-up-848.md](roadmap/hardware-bring-up-848.md)) is the precondition for
every scanner row marked "(sim)".

### Top must-implement gaps, in priority order

Every Must row is done or partial; what remains is verification on the 848 and two partial rows.

1. **Calibration reuse and black offset refresh** (FC-CAL-02, partial): coded, but the time
   saved and dark stability over a batch are not yet measured on the 848.
2. **Windows build** (FC-PLT-01, partial): `flexctl` scans with the 848 on Windows 10 x86_64 and
   the app builds there; packaging and Windows on arm64 remain.
3. **Defective CCD column repair** (FC-CAL-05, done (sim)): repaired at every take, but the
   848's listed columns are not yet seen on a real scan.
4. **Scanner error messages** (FC-DEV-05, done (sim)): sense codes and holder states map to
   clear instructions; the reconnect and error checklist has not yet run on the 848.
5. **Autofocus on by default** (FC-CAL-04): verified on the 848 (the app, a batch,
   `flexctl check-focus`, `flexctl scan --autofocus`); still off by default until 10 frames show
   it never softens a scan.

### Surprises found during this review

- `set_bad_columns` (`ft/lines.rs`) had no caller: bad-column repair was coded but not wired
  (wired since 2026-12-09, FC-CAL-05).
- The classic engine already renders gradation curves, levels, neutral point, selective color
  and enhanced shadow from any FlexColor setting, and all shipped presets load, but the app has no
  way to pick a preset; levels, curves and the neutral point became editable with the tone tools
  (2026-12-07), selective color and enhanced shadow still only through `flexctl --preset`.
- FlexColor's 848 frame table includes reflective frames (A4, 4"x6"), so external white
  calibration is a real 848 feature, not only a 949/X5 one.
- Registration and upgrade codes gate nothing in the scan path, so Flexdrum can skip them.
- No free-disk-space check existed before scans or exports (added 2026-12-07, FC-SCN-13).
- FlexColor had a Detail view that rescans a small region at higher resolution; no roadmap item
  covered it (done since 2026-12-09, FC-SCN-14).

## Feature tables

Columns: ID, FlexColor feature, FlexColor evidence, Status, Flexdrum evidence, Class, modern use
case, reason, roadmap link.

### Scanner connection and device (FC-DEV)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-DEV-01 | Find and list scanners (File > Devices…) | rsrc CMNU 2, View 7002; `CDeviceManager`, `TDeviceWindow` | done | Scanner > Find Scanners, Disconnect (`app/workspace/menus.rs:203-205`); `ft/discovery.rs` lists only targets whose INQUIRY names a Flextight and reports per-source errors; `crates/flextight-transport` | Must | Connect the 848 over FireWire on current macOS | Nothing works without it | [device-enumeration](roadmap/device-enumeration.md) |
| FC-DEV-02 | Virtual scanner | msg DeviceStuff "Virtual scanner"; `CHWInterfaceVirtual` | done | `ft/sim.rs`; Scanner > Use Simulator (`menus.rs:203`) | Must | Develop, test and demo without hardware | The 848 is not connected; all UI tests use it. Flexdrum's simulator is far richer (timing, film strips, hold/release) | [offscreen-testability](roadmap/offscreen-testability.md) |
| FC-DEV-03 | Online/offline and scan status | msg DeviceStuff "Offline/Online"; rsrc STR# 808 "Ready to scan / Scanning / Scan successful / Scan error" | done | Status bar (`app/workspace/panels.rs:1571`) | Must | Know whether the scanner is ready | Basic feedback | none |
| FC-DEV-04 | Firmware and FPGA check and download at connect | msg Processing "Firmware update", "Mainboard FPGA update"; `CheckFirmware` 0x3ac6f0; `Resources/Firmware` | done | `ft/scanner.rs:378-451` (sim); `ft/firmware/import.rs`; first-run sheet `app/workspace/firmware.rs`; a network host without firmware gets the app's set (Send to Host, `ToHost::SendFirmware`) | Must | The 848 loses its OS code and FPGAs at power-off | Required to scan; Flexdrum imports the files from the official download instead of bundling them | [firmware-import-onboarding](roadmap/firmware-import-onboarding.md) |
| FC-DEV-05 | Scanner error, sense and holder messages | msg ScannerErrors, SenseErrors, Scanner ("No holder inserted!", "Holder not recognized!", "Please carefully remove the inserted holder") | done (sim) | `ft/sense.rs`: FlexColor's 16 sense codes with its message and what to do, unknown codes as "key/ASC" ([re/scsi-commands.md](re/scsi-commands.md) table); `ft/lib.rs` `Error::Scanner`, `Disconnected`, `NotResponding`; holder states with what to do (`app/workspace/session_events.rs` `HolderDetected`); `tests/ui/scanner-errors.txt`; a scan cut short by a lost connection keeps the rows read and its failed job offers Save partial scan, a 3F marked partial (`app/workspace/partial_scan.rs`, `tests/ui/partial-scan.txt`); outside programs get the rows with any scan failure (`ft/api.rs` `ScanError`, remote sessions, Python `partial`) and `flexctl scan --keep-partial` saves them | Must | Tell the user what to do when a scan fails | Old hardware fails often; clear steps protect film and holders | [robust-transport](roadmap/robust-transport.md) |
| FC-DEV-06 | Reconnect after power cycle or firmware reload | `CDeviceManager`; [re/scanner-lifecycle.md](re/scanner-lifecycle.md) §1.4 re-enumeration | done (sim) | A lost scanner is looked for every 2 s and connected again when it is back (`flexdrum-session/src/session.rs` `Watch`, `same_scanner`); power-cycle sense errors wait for it to go and come back; after a stall the toolbar's Reconnect (`app/workspace/toolbar.rs`); until it is back the lost scanner stays in the device list, greyed, noted "not responding" or "disconnected"; hot-plug notifications for new scanners are a follow-up | Should | Plug in or power-cycle without restarting the app | Convenience; firmware download already forces a reconnect | [device-enumeration](roadmap/device-enumeration.md) |
| FC-DEV-07 | Registration and upgrade codes (Registration, OptiRes, FlexTouch, Scan 3F unlock) | rsrc STR# 807, STR# 1014, View 1023, View 1057; `Register` 0x3aae6c | won't do | none, deliberately | Not needed | none | Gates nothing in the scan path ([re/scanner-lifecycle.md](re/scanner-lifecycle.md) §5); registering writes scanner flash | [small-ideas](roadmap/small-ideas.md) item 13 |
| FC-DEV-08 | Background tasks window; quit warning while tasks run | rsrc View 1067 Tasks, `TTaskWindow`; msg Confirm "There are still active background tasks..." | done | Tasks tab in the queue popover and the quit sheet (`app/workspace/tasks.rs`; Quit and window close both go through it, `menus.rs` `bind_keys`); jobs started with `Workspace::run_task` are listed by construction; `tests/ui/scanner-errors.txt`, `tests/ui/lut-export.txt` | Should | Don't lose an overnight batch by quitting | Protects long unattended scans | [batch-queue](roadmap/batch-queue.md) |

### Scanner maintenance (FC-MNT)

FlexColor's Maintenance menu is rsrc CMNU 4: Focus Calibration…, White Calibration…, Feeder…,
Preventive Maintenance…, Secure for Transportation…, H-system Update….

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-MNT-01 | Focus calibration with the focus sheet | rsrc CMNU 4; STR# 1014 "Mount transmission focus sheet…"; msg Scanner "Unable to detect calibration bar"; [re/scanner-lifecycle.md](re/scanner-lifecycle.md) §4.8 | not started | Factory Focus page is read only (`ft/scanner.rs:466-476`) | Should | Re-focus an aged 848 whose optics drifted | FlexColor writes the result to flash; Flexdrum should measure host-side and keep the offset in its config, never writing flash by default | [autofocus](roadmap/autofocus.md), [scanner-state-backup](roadmap/scanner-state-backup.md) |
| FC-MNT-02 | External white calibration (reflective) | rsrc CMNU 4; msg ScannerErrors "You must perform external white calibration before scanning reflectives"; `FixedWhiteCalibration` 0x3afa9c ([re/scanner-lifecycle.md](re/scanner-lifecycle.md) §4.6) | not started | `ft/scanner.rs:599` only sets the transmissive flag from the frame | Should | Scan prints up to A4 on the 848 | Needed only if reflective scanning is supported; low priority for a film workflow | none |
| FC-MNT-03 | CCD calibration of sensor pixel irregularities | rsrc View 1036, View 1039 "Selective whitecal"; STR# 1014 procedure (two full scans of a uniform original), STR# 1010 "Use calibration" | not started | none | Should | Remove faint streaks in dense slide shadows | A host-side flat field, stored per scanner serial, would do this better and reversibly | none |
| FC-MNT-04 | Preventive maintenance reminder and usage log | rsrc View 1074, `TPreventiveMaintenanceWindow`; msg Confirm "Service is recommended at least once a year"; STR# 1014 "Power on time / Power ups / Transm. scans / Last service date"; LOG SENSE page 0x30 (`CLogPageInfo`), NVRAM service record (`ReadServiceValues`) | done | Settings > Connect shows the scanner's own usage log (power-on time, power-ups, film and reflective scans with light-on time, feeder and flatbed counts when non-zero), the last service date and FlexColor's due/overdue verdict (`flextight::usage`, `app/workspace/prefs/scanner.rs`), read on connecting and when the pane opens (sim); `flexctl info` prints them; plus Flexdrum's own usage log and cleaning reminders (`app/workspace/stats.rs`, `lib/stats/`). Not done: Postpone and Reset, which write to the scanner. Time units and the hardware read are unverified (#146) | Should | See the scanner's hours and scan counts; plan service | Read-only health information; useful for an old used unit | [scanner-stats](roadmap/scanner-stats.md) |
| FC-MNT-05 | Secure for transportation (park drum, power off) | rsrc CMNU 4; msg Confirm "Secure the scanner for transport? The drum moves to a secure position..." | not started | none | Should | Park the drum before moving or shipping the scanner | Prevents mechanical damage; the command sequence still needs RE | none |
| FC-MNT-06 | Calibration rail cleaning procedure | rsrc STR# 1014 cleaning steps and "Position" button; View 1030 Cleaning | not started | none | Should | Clean the white calibration rail (dust there makes streaks) | A guided procedure plus one motor move | none |
| FC-MNT-07 | Scanner info (serials, firmware, FPGA ids) | rsrc View 1062, `TScannerInfoWindow`; STR# 1014 "MB S/N / CCD S/N" | done | Settings > Connect shows model, serial (masked unless 3F files include it), firmware, connection, holders, resolutions and calibration age (`app/workspace/prefs/scanner.rs`); `flexctl info` adds FPGA ids | Should | Support requests, bug reports, firmware checks | Cheap and helpful | [scanner-stats](roadmap/scanner-stats.md) |
| FC-MNT-08 | Lamp-off and power-down timers | rsrc STR# 7000 "Power down after / Light off after", STR# 7600; Timing page 0x28 `UpdatePowerTiming` ([re/scsi-commands.md](re/scsi-commands.md) §3.2) | not started | Lamp CDB exists but is unused (`ft/cdb.rs:119-121`) | Should | Save lamp life between sessions | The lamp is hard to replace; page semantics need hardware checks | none |
| FC-MNT-09 | Lamp warm-up wait | msg ScannerProgress "Waiting for light warmup" | partial | Calibration cache dropped after idle because a cold lamp is not trusted (`ft/calib_cache.rs:65`); Settings "Recalibrate after idle" (`app/workspace/prefs/scanning.rs:122`) | Should | Stable color from the first scan of a session | Exposure drifts while the lamp warms | [calibration-reuse-and-black-offset](roadmap/calibration-reuse-and-black-offset.md) |
| FC-MNT-10 | Feeder mount, align, unmount, test, slot range, film spooling | rsrc CMNU 4 Feeder…, View 1044, 1045, 1064; msg Scanner feeder steps; STR# 2300 "Rewind one frame / Spool forward"; [re/feeders.md](re/feeders.md) | planned | Feeder type parsed only (`ft/pages.rs`); nothing loads a slot | Should | Scan up to 10 holders (848, 949, X5) or 50 slides (949, X5) unattended | The slot range comes first; mounting and alignment need a tester. Film spooling is the RF's roll feeder and stays out | [batch-feeders](roadmap/batch-feeders.md) |
| FC-MNT-11 | Service tools: motor and service positions, monitor, focus dump, factory flash, debug parameters | rsrc View 1028, 1037, 1050, 1053, 1061, 1063; CMNU 1030, 1037; `IsAuthorisedTo` | won't do | none | Not needed | none | Service-only and able to destroy per-unit calibration; a read-only backup is the safe replacement | [scanner-state-backup](roadmap/scanner-state-backup.md) |

### Calibration and focus per scan (FC-CAL)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-CAL-01 | Dark and white calibration before scanning | [re/scanner-lifecycle.md](re/scanner-lifecycle.md) §4.1-4.5; msg ScannerProgress "CCD calibration…", "White calibration" | done | `ft/scanner.rs:561`, `ft/calibration.rs` (sim) | Must | Even illumination, correct black level | Fundamental to every scan | [hardware-bring-up-848](roadmap/hardware-bring-up-848.md) |
| FC-CAL-02 | Calibration reuse and black offset refresh | [re/scanner-lifecycle.md](re/scanner-lifecycle.md) §4.1 | partial | `ft/calib_cache.rs`; Settings "Calibrate before every scan", "Recalibrate after idle" (`app/workspace/prefs/scanning.rs:107-127`) | Must | Faster batches without quality loss | Hardware verification pending | [calibration-reuse-and-black-offset](roadmap/calibration-reuse-and-black-offset.md) |
| FC-CAL-03 | Automatic exposure (integration time, CCD shutter) | [re/scanner-lifecycle.md](re/scanner-lifecycle.md) §4.4 | done | `ft/calibration.rs:98-108` (sim) | Must | Correct exposure per take | Fundamental | [hardware-bring-up-848](roadmap/hardware-bring-up-848.md) |
| FC-CAL-04 | Autofocus on final scans | rsrc STR# 2300 "Enable auto focus on final scan", "Auto focus indicator"; `TAutoFocusIndicator`; `FocusCorrection` 0x3a1cce; msg ScannerProgress "Optimizing focus" | done | Sweep, scoring and correction after calibration (`ft/focus.rs`, `Scanner::focus_sweep` in `ft/scanner.rs`); FlexColor's peak rule refined by a parabola fit, flat sweeps keep the planned focus; Scan section "Autofocus before each scan" (`AppSettings.autofocus`, on by default), every batch crop sweeps its own most detailed preview line (`batch::autofocus_jobs`, `sharpness::most_detailed_row`); the 3F's `AutoFocus` flag and the provenance focus offset (Info section) record it, a sweep with no peak warns on its job; `flexctl scan --autofocus`, `ScanSpec.autofocus`; the Check focus popover sweeps a crop without scanning (`Scanner::check_focus`, `workspace/focus_check.rs`, also over the network), then starts the image scan and stops it at once so the 848 does not leave the holder pulled in on the film line (verified on the 848, 2026-12-09); defocus model in `ft/sim.rs`, `tests/ui/autofocus.txt`, `tests/ui/check-focus.txt`. On the 848 (2026-12-09) the sweep peaks clearly and follows the lens (`flexctl check-focus`, which also takes `--start`), and an autofocus scan moved the lens -482 steps and came out slightly sharper; Check focus, the Scan section toggle and a batch work in the app on it | Must | Sharp scans of curled film at 3200 to 8000 dpi | Depth of field is tiny at these resolutions | [autofocus](roadmap/autofocus.md) |
| FC-CAL-05 | Defective CCD column repair | [re/scan-flow.md](re/scan-flow.md) §4.4 `RemoveCCDImprint` | done (sim) | The CCD page's (column, level) pairs (`ft/pages.rs` `CcdPage::bad_columns`), read with the calibration (`Scanner::load_calibration`), mapped to window columns at every take (`ft/lines.rs` `window_bad_columns`: take-1 line indices counting the 24 dark pixels, as FlexColor.dll 0x703518e0) and bridged from the nearest good columns (`LineAssembler::set_bad_columns`); simulator defects (`Sim848::bad_columns`) scan flat at takes 1 and 4. The 848's user page lists 18 columns and parses; they do not stand out in its take-1 white or dark calibration lines, so the repair is not yet seen on a scan | Must | No colored vertical lines | Visible defect; FlexColor fixed it at take 1 only, Flexdrum should at every take | [small-ideas](roadmap/small-ideas.md) item 10 |
| FC-CAL-06 | Flare compensation (None, Normal, Medium, Large) | rsrc CMNU 1035; STR# 1014 "Flaring adjustment:"; MotorTable page 0x2C byte 0x0B | not started | none | Should | Less veiling flare in dense slides | FlexColor reads the page for model 9 only ([re/scsi-commands.md](re/scsi-commands.md) §3.2); may not apply to the 848, see Open questions | none |

### Holders and frames (FC-HLD)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-HLD-01 | Standard 848 holders and frames (Frame menu) | rsrc CMNU 1000; msg FrameNames; `kStdFrameTable` ([re/scanner-lifecycle.md](re/scanner-lifecycle.md) §3.4) | done | `ft/frames.rs` | Must | Pick the holder in use | Defines geometry and optical dpi | none |
| FC-HLD-02 | Automatic holder recognition by code | rsrc STR# 2300 "Auto frame recognition"; msg ScannerProgress "Identifying holder"; `CFrameManager::FrameId` | done | `ft/scanner.rs:786`, `ft/holders.rs:153` (sim); Scanner > Detect Holder Automatically (`menus.rs:211`); Settings (`prefs/scanning.rs:84-95`) | Must | No manual holder choice | Removes a common mistake | [holder-detection-verification](roadmap/holder-detection-verification.md) |
| FC-HLD-02b | Check the holder before each batch scan | none: FlexColor's batch (`CBatchItem` -> `DoScanNew`, [re/scan-flow.md](re/scan-flow.md)) does not re-identify the holder between items as far as the RE shows | done | `flexdrum-session/src/session.rs` `check_holder`; Settings > Scan (opt-in, off by default) | Not needed | Stop a batch if the holder was swapped or removed | Beyond parity: protects long unattended batches at the cost of one holder read per job; FlexColor has no equivalent, so it is opt-in | [job-notifications](roadmap/job-notifications.md) |
| FC-HLD-03 | Custom frames: new, rename, size, offset, delete | rsrc View 7003, View 1041; msg FrameStuff "Customize…", "Duplicate name!"; `TFrameWindow` | done | `ft/profiles.rs:196-234`; `app/holder_editor.rs`; Scanner > New Holder from Selected Frame | Must | Glass carriers, panoramic strips, odd holders | Needed for anything outside the standard set | [re/frames-and-holders.md](re/frames-and-holders.md) §3 |
| FC-HLD-04 | Split a custom frame into equal apertures | rsrc View 1034; STR# 1014 "Split the frame ^0 into equally sized apertures"; `SplitCustomFrame` 0xa90d2 | done | `ft/profiles.rs:258`; `app/holder_editor.rs:558` | Should | Multi-frame custom holders | Saves manual measuring | none |
| FC-HLD-05 | Frame list filters: include/exclude, sort by holder, show all, show recommended only | rsrc STR# 7000 "Sort frames by holder / Show all / Show recommended only"; msg FrameStuff "Include / Exclude" | won't do | Frames grouped by format (`ft/frames.rs:421`) | Not needed | none | Auto detection picks the holder; a grouped list is enough | none |
| FC-HLD-06 | Scan the holder to find apertures with film | msg FrameStuff "Scanning holder for apertures", "Looking for apertures"; msg ScannerProgress "Analyzing apertures"; STR# 1010 "Scan holder" | planned | none | Should | Skip empty openings in multi-aperture holders | Avoids wasted batch scans | [aperture-probing](roadmap/aperture-probing.md), [scan-holder-measurement](roadmap/scan-holder-measurement.md) |
| FC-HLD-07 | Frame width and resolution limits | msg Confirm "Frame width is set lower than possible...", "Max resolution is set higher than possible..." | done | `ft/profiles.rs:101-113` (`clamp`) | Must | Safe custom holders | Prevents impossible scans | none |

### Preview and scan (FC-SCN)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-SCN-01 | Preview scan | rsrc STR# 2300 "Scan a preview"; msg ScannerProgress "Creating preview" | done | Preview button (`app/workspace/panels.rs:160`), menu (`menus.rs:207`) (sim); `flexctl preview`, which reads the inserted holder by default (`ctl/main.rs` `Cmd::Preview`); one preview at a time: a new preview replaces the one before, its scans stay and the status counts crops lost unscanned (`app/workspace/one_preview.rs`) | Must | Frame and crop before scanning | Core flow | [live-scan-preview](roadmap/live-scan-preview.md) |
| FC-SCN-02 | Final scan | rsrc STR# 2301 "Make final scan and save it to selected destination" | done | Scanner > Scan (`menus.rs:208`) (sim) | Must | The scan itself | Core flow | none |
| FC-SCN-03 | Crop tool and crop mask | rsrc CMNU 14 "Crop Mask"; `TCropToolHandler`, `TCropTracker` | done | `app/doc.rs`, `app/workspace/viewer.rs`; a saved scan is cropped in Edit in FlexColor's own keys (`app/workspace/scan_crop.rs`, `fff_format::crop`; not yet checked in a running FlexColor) | Must | Crop one or many frames on the preview, or a saved scan | Core flow | [crop-editing](roadmap/crop-editing.md) |
| FC-SCN-04 | Lock crop proportions; show cropped size | rsrc STR# 2300 "Lock crop proportions", "Cropped width", "Cropped height" | done | Aspect presets incl. Frame, orientation follows the crop, X swaps (`app/doc.rs`); Shift on a handle keeps a free crop's aspect; View > Crop Details (`menus.rs:268`) | Must | Exact aspect crops | Common need | [crop-editing](roadmap/crop-editing.md) |
| FC-SCN-05 | Numeric crop entry in cm, inch or pixels | rsrc STR# 1014 "Width / Height"; CMNU 1048 Units | done | Crops section: place and size in the chosen unit (a suffix such as `2 in` overrides it), output size in px (`app/workspace/crop_entry.rs`, `app/units.rs`) | Should | Repeatable crops (full gate, fixed margins) | Precision beyond dragging | [crop-editing](roadmap/crop-editing.md) |
| FC-SCN-06 | Batch scan of several crops | rsrc CMNU 5 "Batch Scan"; `TBatchWindow`, `CBatchItem`; msg ScannerProgress "Batch Scan - #" | done | `app/batch.rs` (`plan_batch`), `app/workspace/scan_jobs.rs` (`start_scan`), the queue popover (`app/workspace/drawer.rs`); `tests/ui/batch-scan.txt` | Must | Scan a whole holder unattended | The owner's core workflow | [batch-queue](roadmap/batch-queue.md) |
| FC-SCN-07 | Per-item settings in a batch | rsrc STR# 1013 "Individual settings & cropping / Current setting & cropping"; CMNU 128 "Batch Scan Update" | done | Each crop carries its own rotation, skew, film type and conversion (`app/batch.rs` `Crop`, `CropLook`), set under the crop list ("Crop N develops as"); a crop with its own look is fitted on its own scan, the rest share the preview's setting (`app/workspace/scan_jobs.rs` `job_look`); `tests/ui/crop-look.txt`. Per-crop tone adjustments before the scan are not offered: adjust the scans afterwards (Paste Adjustments) | Must | Mixed holders (a slide and a negative), per-frame engine | Without it mixed batches need separate runs | [batch-raw-scanning](roadmap/batch-raw-scanning.md) |
| FC-SCN-08 | Cancel the current scan or the rest of a batch | rsrc View 1025 "All Remaining / Current" | done | Scanner > Cancel (`menus.rs`); remove from queue (`app/workspace/drawer.rs`, `job-remove-N`) | Must | Stop a wrong scan | Basic control | [batch-queue](roadmap/batch-queue.md) |
| FC-SCN-09 | Scan progress in the preview | `CProgressInPreviewMac` | done | Rows fill in live (`app/workspace/live.rs`) | Must | See the scan arrive | Flexdrum shows real rows, not a bar | [live-scan-preview](roadmap/live-scan-preview.md) |
| FC-SCN-10 | Scan time and file size estimate | rsrc STR# 1014 "Est. time"; STR# 2300 "Size of saved file" | done | `app/batch.rs` (`estimate`, `estimate_batch_measured`); the Scan section readout (`app/workspace/inspector/scan.rs` `resolution_readout`) | Must | Plan an overnight batch | Drum scans are slow | [small-ideas](roadmap/small-ideas.md) item 14 |
| FC-SCN-11 | Scan 3F window: unattended raw scans with film type Auto, crop Auto/Current/Full, size limit, resolution % | rsrc CMNU 5 "3F Scan", CMNU 1043, 1044, 1050, 1052; `TScan3fWindow`, `CScan3fPreferences`; STR# 2300 3F help tags | done | Folded into the normal flow, deliberately no separate Scan 3F window (one window, one Scan button, the same queue and log): raw 3F batch from crops; Settings > Scan "Detect frames after each preview" (`app/workspace/frames.rs` `detect_after_preview`, unsure detection leaves the preview uncropped); film type Auto from the preview (`img/film_guess.rs`, Film section checkbox); resolution % of native and a per-file size limit in the Scan section (`app/batch.rs` `Resolution::Percent`, `ScanOptions::max_bytes`; scans snap to the scanner's takes instead of resampling); Scanner > Preview and Scan; `tests/ui/scan-options.txt` | Must | Scan rolls to raws, decide the look later | The owner's goal: batch scanning to raws | [batch-raw-scanning](roadmap/batch-raw-scanning.md) |
| FC-SCN-12 | 3F scan log and batch error list | rsrc CMNU 5 "3F Scan Log"; View 1065 3FBatchErrors, View 1073 LogProgress; `CLogList` | done | Per-job state and failures, the queue's Log tab and `flexcolor-log.jsonl` in the output folder (`joblog.rs`, `workspace/job_log.rs`); `tests/ui/batch-log.txt` | Should | Check what failed overnight | Needed once batches run unattended | [batch-queue](roadmap/batch-queue.md) |
| FC-SCN-13 | Free disk space check before scanning or saving | msg ScannerErrors "Not enough disk space"; rsrc STR# 807 "Not enough free space on '#'" | done | Before a scan, batch or batch export, what it writes (3F estimate; export size by format) is compared with the space free on the output folder's disk plus a margin (a tenth, at least 1 GB): short of room, a sheet asks (Scan Anyway / Export Anyway), and the Scan readout warns ahead (`app/workspace/disk_space.rs`, `app/batch.rs` `disk_short`). Free space from `statvfs` on macOS and Linux, `GetDiskFreeSpaceExW` on Windows (`app/platform/disk.rs`); `tests/ui/disk-space.txt` | Should | Don't fail at the end of a multi-GB scan | Cheap insurance | [batch-raw-scanning](roadmap/batch-raw-scanning.md) |
| FC-SCN-14 | Detail view: rescan a small area at higher resolution | rsrc CMNU 5 "Detail"; `TDetailWindow`, `TDetailView`; msg ScannerProgress "Detail view"; STR# 2300 "Add detail view" | done | Scan section > Scan detail (`app/workspace/detail.rs`): scans the part of the selected crop on screen (else its middle, at most 1200 px a side) with the crop's own optics, dpi and autofocus (`ScanRequest::detail`, `field_cm`), develops it with the preview's setting and shows it in place over the preview; locally and over the network (`Command::Detail`, protocol 5). Seen on the 848 (2026-12-09, 3200 dpi, slide strip): lines up with the preview | Should | Check focus, grain and dust at final dpi before a long scan | Better than FlexColor: the detail stays in place on the preview instead of a separate window | none |

### Resolution and sharpening (FC-RES)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-RES-01 | Output dpi menu with optical values marked | rsrc CMNU 1009, STR# 2008; STR# 2301 "underlined values are pure optical resolutions" | done | Resolution buttons (`app/workspace/panels.rs:586-622`) | Must | Choose scan resolution | Core setting | [crop-aware-optical-zoom](roadmap/crop-aware-optical-zoom.md) |
| FC-RES-02 | Scan at maximum resolution | rsrc STR# 1010 "Maximum resolution" | done | "Native" button (`panels.rs:604`) | Must | One click to the best optical dpi | Common choice | none |
| FC-RES-03 | Resizing optimization: Quality, Speed, True resolution | rsrc CMNU 1013; STR# 2300 "Resizing optimization" | done | "Zoom lens to crop (true resolution)" (`panels.rs:613`); Flexdrum never upsamples silently | Must | Real optical resolution, honest dpi | Better than FlexColor, which hid 15 to 60 % spline upsampling ([resolution-and-improvements.md](resolution-and-improvements.md)) | [crop-aware-optical-zoom](roadmap/crop-aware-optical-zoom.md) |
| FC-RES-04 | Output size by zoom %, PPI and units | rsrc STR# 1014 "Zoom / Size / PPI / Output Size", "Output Resolution (PPI)"; CMNU 1048 | done | Settings > Export > Size by: pixels (long edge), percent, or print size (long edge in cm or inch at a PPI, written to the file); `img/export.rs` (`scale_percent`, `ppi`, and `short_edge` and `fit` for a short edge or a W x H box, with `flexctl --short-edge`, `--fit`, `--percent`), `app/workspace/prefs/output.rs` | Should | Size for a print or the web | Size for a print or the web; the scan's own optical dpi is kept unless a print size is chosen | [non-tiff-export](roadmap/non-tiff-export.md) |
| FC-RES-05 | Unsharp mask: amount, radius, grain limit, dark limit | Texture window, `TUnsharpWindow`; `CSharpenAndBlur`; rsrc STR# 1014 "Unsharp Mask / Radius / Grain Limit / Dark Limit" | done | Exact port `img/sharpen.rs`; UI Amount, Radius, Grain limit (USMNoiseLimit) and Dark limit (USMDarkLimit) (`app/workspace/sharpening.rs`, knobs in `img/knobs.rs`); typed amounts from -200 to 999 as FlexColor's field. FlexColor's Color % per channel (USMColFactor) is kept in the file but has no control: FlexColor uses it only in its preview pane, never in the output ([re/image-pipeline.md](re/image-pipeline.md) §II.2). Print and Flat get Flexdrum's modern sharpener instead (linear-light luminance USM, radius in microns on the film, grain limit; `img/sharpen/modern.rs`) | Should | Capture sharpening | Raw and flat outputs are sharpened in the editor; keep for classic parity | [unsharp-mask](roadmap/unsharp-mask.md) |
| FC-RES-06 | Color noise filter | rsrc STR# 1014 "Color Noise Filter"; `Settings/Flextight/Standard/Color Noise Filter` | done | Port `img/sharpen.rs`, stored in FlexColor's keys (`ApplyCNFilter`, `ColorNoiseRadius`, 0 to 5 px); Edit > Noise (`app/workspace/noise.rs`); Print and Flat get Flexdrum's own noise reduction instead (grain and color, sizes in microns on the film, detail and tone controls; `img/noise.rs`) | Should | Less chroma noise in dense areas | Parity; also done well by editors | [unsharp-mask](roadmap/unsharp-mask.md) |
| FC-RES-07 | Descreen | rsrc STR# 1010; View 1008 "desc"; msg ScannerProgress "Descreen %i" | won't do | Key kept when reading and writing settings (`fff/settings.rs:1016, 1079`) | Not needed | none | For printed reflective originals only; editors descreen better | none |

### Tone and color tools (FC-TON)

FlexColor's tool windows: Histogram, Gradations, Color Correction, Texture, Color Info (rsrc
CMNU 5). The classic engine (`img/pipeline.rs`, `img/curves.rs`, `img/color.rs`) renders every
one of their settings; the gaps below are mostly missing UI.

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-TON-01 | Histogram, input and final output values | rsrc CMNU 5 Histogram; `THistogramWindow`; STR# 2300 "Show final output histogram values" | done | `app/workspace/viewer.rs:1222`; pinned above the inspector tabs, floating in the viewer with the inspector hidden; View > Histogram and a toolbar toggle; counts the selected crop, and an Output/Raw chip shows the linear scan data | Must | Judge exposure and clipping | Basic | [histogram-and-before-after](roadmap/histogram-and-before-after.md) |
| FC-TON-02 | Highlight and shadow levels, Auto % | rsrc STR# 1014 "Highlight / Shadow / Auto %"; View 1012 Setup Auto; `CHighShadowCurve`; [re/image-pipeline.md](re/image-pipeline.md) §I.3 | done | Develop > Levels (classic): Shadow and Highlight for RGB or one channel, in FlexColor's 8-bit units (`img/tone.rs:53-110`, `app/workspace/tone.rs:464`); Auto % shadow and highlight (typed from -50 to 95 as FlexColor's fields) re-run auto levels live (`img/knobs.rs:459`, `app/workspace/tone.rs:159`); as in FlexColor's Histogram window, handles on a histogram of the input set shadow, midtone and highlight, or the neutral point of a channel (`app/workspace/levels_editor.rs`); Print has the same levels, stored apart and applied before the curves (`img/print_levels.rs`); tests in `img/tone.rs`, `tests/ui/tone-tools.txt` and `tests/ui/levels-histogram.txt` | Must | Set black and white points of slides | Positives get only saturation, contrast, brightness today | [classic-tone-tools](roadmap/classic-tone-tools.md) |
| FC-TON-03 | Highlight, shadow and gradation point pickers | rsrc STR# 2300 "Shadow point picker / Highlight point picker / Gradation point picker"; `TGradPickToolHandler` | done | Black, White and Find tone pickers on the image (`app/workspace/tone.rs:218`, `app/workspace/viewer.rs` on_down); FlexColor's pick math: through the negative inversion, kept 10 levels apart, cast kept unless Alt or Remove cast (`img/tone.rs:154-220`); the tone finder marks the curve input (`img/tone.rs:309`) | Should | Click the whitest and darkest point | Fast, familiar | none |
| FC-TON-04 | Keep or remove cast | rsrc STR# 2300 "Keep image cast", "Keep highlight cast"; STR# 1014 "Remove Cast" | done | "Remove cast: Shadow / Highlight" checkboxes write RemoveCastShadow/Highlight and fit again (`app/workspace/tone.rs:174`); the pickers honour them (`img/tone.rs:182`) | Should | Keep a sunset's warmth when auto-levelling | Avoids neutralizing intended color | none |
| FC-TON-05 | Gradation curves per channel | rsrc CMNU 5 Gradations, CMNU 1002 RGB/Red/Green/Blue/Cyan/Magenta/Yellow; `TGradationWindow`, `CPointCurve`; `Settings/Flextight/Standard/Gradation Curves` | done | Develop > Curves: RGB, R, G, B, C, M, Y tabs, drag, click to add, double-click to remove, up to 10 points, end points that set black and white, a fixed histogram of the picture before the curves, arrow keys for the selected point, Save as a curves-only setup (FlexColor's Gradation Curves files import and export the same way), Bezier as FlexColor (`app/workspace/tone.rs:339`, `:636`; `img/tone.rs:240-300`); stored in the Gradations key for every engine and applied after Print and Flat (`img/curves.rs:286`, `img/negative.rs:508`) | Must | Per-channel curves, as in Negative Lab Pro | Core tone tool; the density engines need it too | [modern-negative-engines](roadmap/modern-negative-engines.md) |
| FC-TON-06 | Contrast, brightness, midtone, shadow depth | rsrc View 1009 Setup Contrast; STR# 1014 "Contrast / Brightness / Midtone / Shadow Depth"; `CContrastCurve`, `CGammaCurve` | done | Midtone (Gamma key, FlexColor's (Gamma-1)x100) and Shadow depth (Lightness key) sliders in Adjust (`img/knobs.rs:360-375`, `img/tone.rs:116`); Contrast and Brightness as before | Must | Brighten midtones without clipping | Midtone is the most used FlexColor control | none |
| FC-TON-07 | Enhanced shadow detail | rsrc STR# 1010 "Enhanced shadow detail"; `DarkColorFilter` 0x2ec024 | done | Ported (`img/pipeline.rs` DarkColorFilter, `img/curves.rs` gamma_neg for negatives); "Enhanced shadow detail" checkbox in Levels writes EnhancedShadow (`app/workspace/tone.rs`) | Should | Cleaner dense slide shadows | Parity | none |
| FC-TON-08 | Neutralize (gray picker) and neutralization presets | rsrc CMNU 12 Neutralize, CMNU 1042; `CNeutralization`, `CalcNeutralCurves`; STR# 2300 "Neutralization picker" | done | Gray picker sets the classic neutral point, with Clear; Levels has a Neutral point slider for R, G and B (`app/workspace/tone.rs:266`, `img/tone.rs:222`); Print/Flat picker as before (`app/workspace/negative.rs`); neutral presets saved from the shown picture, applied, deleted (`app/workspace/tone.rs:828-960`, `app/workspace/prefs/model.rs` NeutralPreset). FlexColor's own neutralization presets are camera gains in its preferences (`CNeutralization`, `CPreferences::AddNeutralization`), not files, and do nothing for scans | Must | Click a gray to remove a cast | The quickest color fix | none |
| FC-TON-09 | Selective color correction (six hues, dominant color picker) | rsrc CMNU 5 Color Correction, View 1003; `TColorCorrWindow`; STR# 2300 "Dominant color picker / Corrected color"; [re/image-pipeline.md](re/image-pipeline.md) §I.5.1 | done | `ColorMap` renders it (`img/color.rs`); Color section: hue tabs, six sliders per hue writing ColorCorr (typed from -500 to 500 as FlexColor's fields), ApplyCC switch, dominant color picker (`color::dominant_color`) with picked and corrected swatches (`app/workspace/selective_color.rs`) | Should | Fix one hue (skies, skin) | Editors do this well; useful for slide scans | none |
| FC-TON-10 | Saturation | rsrc STR# 1011 "Color Saturation" | done | Classic Saturation slider, -100 to 100 as in FlexColor (`img/knobs.rs`) | Must | Adjust saturation | Basic | none |
| FC-TON-11 | Auto corrections on the current crop; auto after new crop | rsrc CMNU 11 "Auto Corrections"; STR# 2301 "Perform auto corrections based on current crop"; STR# 7000 "Auto after new crop" | done | Auto and Image > Auto Adjust fit levels (classic) or base and ranges (Print/Flat) on the selected crop of a preview, keeping other adjustments (`img/develop.rs:231`, `app/workspace/tone.rs:118`); "Auto on each new crop" setting (`app/workspace/tone.rs:139`) | Must | Good start per frame of a strip | Rebate and neighbors skew a whole-frame fit | none |
| FC-TON-12 | Reload or reset corrections | rsrc CMNU 11 "Reload Corrections"; STR# 2300 "Reset ..." | done | Undo and redo (`app/doc.rs`); Auto; Reset in Edit and Image > Reset go back to the start look, or reset one part or everything (`app/workspace/reset.rs`) | Must | Go back to the start | Basic | none |
| FC-TON-13 | Color Info: values under the cursor, sample size, fixed sample points | rsrc CMNU 5 Color Info, CMNU 1022 1x1/3x3/5x5; `TColorInfoWindow`, `TColorInfoTracker`; STR# 2300 "Hide sample points" | done | Densitometer: density at the pointer with a loupe, 8 points per picture, areas, sample sizes 1 px, 3x3, 5x5 and up, hide points; a card in the viewer lists each point's output values (8-bit RGB, or gray and K %) as the export holds them, and makes a point neutral, black or white or marks it on the curve (`app/workspace/densitometer.rs`, `color::output_sample`) | Should | Check neutrals and clipping by number | The densitometer is better for film; output values are the missing half | [densitometer](roadmap/densitometer.md) |
| FC-TON-14 | Named setups (create, rename, delete, defaults for positive and negative) | rsrc CMNU 1001, CMNU 1040 "Add Setup / Add Default Setup"; `TSetupWindow`, `CSetupHandler`; msg Labels "Positive Setup / Negative Setup" | done | Setups button in the toolbar in Edit, with a panel over the picture: save the picture's look, rename, delete, search, apply to the selection (one undo step each), export as a FlexColor file, default for new positive and negative previews and for crops with their own film type or conversion, or for one film stock (`app/workspace/setups.rs`, `img/setups.rs` `SetupStore`, `setups.json` in the config folder; `app/workspace/session_events.rs` preview start) | Should | Reuse a look across rolls | Better: search, hover summary and preview on the picture, apply to many at once, FlexColor files in and out | none |
| FC-TON-15 | Shipped standard setups and per-tool presets | `Settings/Flextight/Standard` (RGB standard, dark, saturated; Gradation Curves "Lighten"; Sharpness Medium, High) | done | Flexdrum's own looks and tool setups built in (`img/setups.rs` `builtins`: Vivid, Soft, sharpening, curves); FlexColor's standard setups and tool presets imported from the user's install ("From FlexColor", `img/setups.rs` `read_flexcolor`, `img/host/`) or from chosen files; tool setups overlay only their keys. On the Print and Flat engines a tool setup's contrast, saturation and unsharp mask become the engine's contrast, saturation and modern sharpening, and the setup box names the parts the engine does not use (`img/setups.rs` `ignored_parts`). Also `flexctl --preset` (`ctl/main.rs:455`) | Should | Starting points | FlexColor's values are not shipped (proprietary): they come from the user's own install | none |
| FC-TON-16 | Film-specific negative setups | `Settings/Flextight/Film Specific/{AGFA,FUJI,KODAK,...}`; `vendor/win/files/*.xml_2` | done | Imported from the user's FlexColor install (Mac `.xml`, Windows `.xml_2`), listed under "Film Specific/<maker>", applied with the FlexColor engine set as the negative default, or chosen for a film stock so that new pictures on it start from the setup (`img/setups.rs` `start_for`); also `flexctl --preset`, by file or setup name | Should | Per-stock start for color negatives | Better: per-stock profiles for the density engine | [modern-negative-engines](roadmap/modern-negative-engines.md) |
| FC-TON-17 | Dot gain compensation | rsrc View 1013 Setup Dot; STR# 1014 "Dot Gain Compensation" | won't do | none | Not needed | none | CMYK prepress; done at print time today | none |
| FC-TON-18 | Soft proof | rsrc CMNU 14 "Soft Proof"; STR# 811 | won't do | none | Not needed | none | Print proofing belongs in the editor | [icc-color-management](roadmap/icc-color-management.md) |
| FC-TON-19 | Output levels per channel and endpoints | rsrc View 1013 Setup Dot; `TSetupWindow`, `TDotTrackCommand`; DotColor and EndPoints keys; [re/image-pipeline.md](re/image-pipeline.md) §I.4.6 | done | Develop > Output levels (classic): Minimum and Maximum for RGB or one channel, and what tones past the limits do (DotColor, EndPoints; `img/tone.rs` `set_output`, `set_end_point`; `app/workspace/tone.rs` `output_levels_section`) | Should | Keep paper white off 255 for print | Also needed to change files whose FlexColor setup has output limits | [classic-tone-tools](roadmap/classic-tone-tools.md) |
| FC-TON-20 | Turn each tone tool off and on | ApplyHistogram, ApplyCurves and ApplySliders keys (`CImageCorrection::DecodePartFrom`) | done | Switches in Levels, Curves and Light (`app/workspace/tone.rs` `apply_switch`); Color and Sharpening had theirs; an edit turns its tool on | Should | Compare with and without one tool | Files saved with a tool off could not be seen or changed | none |

### Negative conversion and B&W (FC-NEG)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-NEG-01 | Film type: positive, color negative, B&W negative | rsrc CMNU 1010 | done | Film section (`panels.rs:628-640`), Image menu (`menus.rs:221-231`); adds B&W positive | Must | Pick the film | Core | [black-and-white](roadmap/black-and-white.md) |
| FC-NEG-02 | FlexColor negative inversion and curves | `CGammaNegCurve`, `CNegativeCurve`; [re/image-pipeline.md](re/image-pipeline.md) §I.4.2-I.4.3 | done | `img/curves.rs:31, 72`; matches FlexColor's own preview within 0.1 level, Mac and Windows files (Windows: display-converted preview, [re/image-pipeline.md](re/image-pipeline.md) Part W) | Must | Old 3F files look as they did | Parity with existing archives | [golden-reference-tests](roadmap/golden-reference-tests.md) |
| FC-NEG-03 | Gray output for B&W (Grayscale, Grayscale 16 bit) | rsrc CMNU 1003 Mode | done | Gray documents and gray mix (`panels.rs:738-757`) | Must | True gray files for B&W | Smaller, correct files | [black-and-white](roadmap/black-and-white.md) |

### Dust and scratches (FC-DST)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-DST-01 | FlexTouch dust and scratch removal | Texture window; `CFilmRepairDust2`, `CFilmRepairDamage`; rsrc STR# 2300 "Apply FlexTouch dust and scratch filter" | done | Port `img/repair.rs`; Auto detector `img/dust.rs:49`; optional downloaded AI detector `img/dust_ai.rs`; Dust section with mask overlay, a brush to add or clear marks, and click (or shift-drag) to reject detected spots whole (`app/workspace/dust.rs`, `img/dust_edits.rs`) | Must | Fewer hours of spotting | The 848 has no infrared channel; better than FlexColor through the Auto detector (specks, and scratches at any angle, denser or lighter than the film), a texture fill that heals from nearby film instead of FlexColor's row and column interpolation (FlexColor's fill kept), mask view and editable masks, spots rejected with a click. Classic scratch tracer not ported | [dust-and-scratch-removal](roadmap/dust-and-scratch-removal.md) |
| FC-DST-02 | Grain filter | `CFilmRepair::GrainFilterAndLookup` | done | "Grain filter" in Edit > Noise (`app/workspace/noise.rs`); also runs with Remove dust off, which FlexColor's does not | Should | Tame grain before sharpening | Parity | [dust-and-scratch-removal](roadmap/dust-and-scratch-removal.md) |

### File output and naming (FC-OUT)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-OUT-01 | Save raw 3F with settings and previews | [re/3f-format.md](re/3f-format.md); `CScannerTIFF` | done | `fff/document.rs`; File > Save, Save As 3F (`menus.rs:168-169`) | Must | Archive the raw scan with its edit | Non-destructive archive | none |
| FC-OUT-02 | 3F files FlexColor 4.8 opens | [re/3f-format.md](re/3f-format.md) §12 | done | File > Save for FlexColor 4.8 (`menus.rs:170`); max compatibility setting (`prefs/output.rs:379`) | Should | Share with FlexColor users | Interop | [flexcolor-3f-compatibility](roadmap/flexcolor-3f-compatibility.md) |
| FC-OUT-03 | Open and reprocess 3F, including old versions | msg Confirm "This is a processed 3f file..."; tags 0xB4C5, 0xB4C0 | done | `fff/document.rs:647`; legacy readers in `fff/settings.rs` | Must | Re-render an archive of FlexColor scans | Existing archives | [flexcolor-3f-compatibility](roadmap/flexcolor-3f-compatibility.md) |
| FC-OUT-04 | Open 3F files resaved by the Photoshop plugin | `Plugins/Imacon3F.plugin`; [re/3f-format.md](re/3f-format.md) §10 | done | `fff/document.rs:796` `import_tiff`; `img/workflow.rs` `open_scan_file` | Should | Recover edited archives | Owner has such files | [small-ideas](roadmap/small-ideas.md) item 20 |
| FC-OUT-05 | Save TIFF: RGB or gray, 8 or 16 bit | rsrc CMNU 1003 Mode; STR# 2300 "Save as TIFF file" | done | `img/export.rs:39-52`; Settings > Export | Must | Hand off to an editor | Standard output | [non-tiff-export](roadmap/non-tiff-export.md) |
| FC-OUT-06 | Save JPEG with quality | rsrc CMNU 1201, CMNU 1202, View 1070 | done | `img/export.rs`; Quality setting (`prefs/output.rs:421`) | Should | Quick shares | Convenience | [non-tiff-export](roadmap/non-tiff-export.md) |
| FC-OUT-07 | Lineart mode | rsrc CMNU 1003 "Lineart"; `CLineArtLineHandler` | won't do | none | Not needed | none | 1-bit output is obsolete for film | none |
| FC-OUT-08 | CMYK mode with CMYK profiles | rsrc CMNU 1003 "CMYK"; `Settings/Flextight/Standard/CMYK *.xml`; STR# 811 | won't do | CMYK profile keys preserved (`fff/settings.rs:907`) | Not needed | none | Separation happens at print time from RGB | [icc-color-management](roadmap/icc-color-management.md) |
| FC-OUT-09 | Batch save from 3F: Normal, Preview, Layers, DNG; save final TIFFs; delete 3F after export | rsrc CMNU 1032; `TBatchSaveWindow`; STR# 1010 "Save final TIFF's", "Delete 3F files after export" | done | File > Export Marked (Shift+Cmd+E) exports the filmstrip's marked scans one after another in the background: Normal (the export settings, TIFF by default: FlexColor's "final TIFFs"), Preview (JPEG, 2048 px) or DNG (`app/workspace/batch_export.rs`); each export goes through the one export path (`lib/export.rs`: linked and recorded like a single export when Link exports is on, read back with `img/verify.rs`) and, opt-in per batch, only then is its source 3F moved to the Trash (such an export is written without a link, so none points at a trashed 3F); one run can use several presets, and the 3F then moves after the last of its exports; rows in the queue popover, lines in the batch log; `tests/ui/batch-export.txt`. Layers is FC-OUT-11. `flexctl convert` stays one file per call | Must | Render a roll of raws in one step | The scan-raw-then-render workflow depends on it | [non-tiff-export](roadmap/non-tiff-export.md) (batch export follow-up) |
| FC-OUT-10 | Export DNG | rsrc CMNU 1032 "DNG"; STR# 1000 "Exp. DNG"; `DNGstamp.icns` | done | `img/dng.rs`; export format and `flexctl --dng` | Must | Raw editors (Lightroom, NLP) | Better: linear DNG with matrices from the profile | [dng-output](roadmap/dng-output.md) |
| FC-OUT-11 | Photoshop layers output | rsrc CMNU 1032 "Layers"; `CPhotoShopLayers` | won't do | none | Not needed | none | DNG, flat TIFF and XMP cover non-destructive hand-off; content unverified | none |
| FC-OUT-12 | Destination folder and job folders | msg Labels "3F Job Folder Destination"; STR# 1010 "Add job folder"; STR# 807 "Select new destination" | done | Output folder (`prefs/output.rs:355-378`); subfolders in name presets (`img/naming.rs:1-12`, built-in "Roll folders") | Must | One folder per roll | Organization | [output-folder-and-naming](roadmap/output-folder-and-naming.md) |
| FC-OUT-13 | Name templates for folders and files | rsrc STR# 2300 "Name template for job folders / Name template for 3F files" | done | `img/naming.rs`; editor `app/workspace/names.rs` | Must | Predictable names | Organization | [file-name-presets](roadmap/file-name-presets.md) |
| FC-OUT-14 | Replace-existing prompt | rsrc STR# 1014 "Do you want to replace existing"; STR# 1000 "Replace All" | done | Conflict policies number, skip, replace | Must | Never lose a scan to a name clash | Safety | [file-name-presets](roadmap/file-name-presets.md) |
| FC-OUT-15 | Open the saved file in another app | rsrc STR# 1010 "Open final scan using:"; STR# 7000 "Open saved images with:"; `TOpenFinalScan` | done | Settings > Export: application and "open each export"; File > Open in App; `app/workspace/open_in_app.rs`, `app/platform/mod.rs` | Should | Jump into Photoshop or Lightroom | Small convenience | none |
| FC-OUT-16 | IPTC byline, copyright, caption, keywords | rsrc STR# 9001; `CIPTCHandler`; STR# 7001 "Default IPTC info" | done | EXIF, XMP and IPTC (`img/metadata.rs:7-14`); roll and frame fields (`app/workspace/roll.rs:95-110`) | Should | Searchable, credited archives | Better: roll and stock metadata | [roll-cataloging-and-metadata](roadmap/roll-cataloging-and-metadata.md) |
| FC-OUT-17 | Rotate and mirror the saved scan | rsrc CMNU 14 Rotate, Mirror; STR# 807 rotation of final scan | done | Image menu (`menus.rs:246-250`); per crop | Must | Upright files | Basic | [rotate-and-mirror](roadmap/rotate-and-mirror.md) |
| FC-OUT-18 | Print and Page Setup | rsrc CMNU 2; `TPrintHandler` | won't do | none | Not needed | none | Printing happens from the editor | none |
| FC-OUT-19 | File browser thumbnails for 3F | `vendor/win/files/FlexColorShThumbHandler.dll`, `FlexColorShIconHandler.dll`; `3fDocIcon.icns` | partial | Quick Look thumbnail and preview extensions for `.fff`, reading the embedded previews (`crates/flexdrum-quicklook`, `tools/build-quicklook.sh`, bundled by `tools/build-universal.sh`, `tools/test-quicklook.sh`). Needs Developer ID signing to load on other Macs (and `.3f` via an exported type); no document icon yet | Should | See scans in Finder | Nice for archives | [quicklook.md](quicklook.md), [small-ideas](roadmap/small-ideas.md) item 18 |
| FC-OUT-20 | Photoshop 3F import plugin | `Plugins/Imacon3F.plugin`; `vendor/win/files/Imacon_3f.8bi` | won't do | none | Not needed | none | TIFF and DNG exports replace it; plugin APIs have changed | none |

### Color management (FC-ICC)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-ICC-01 | Scanner input profile | `vendor/profiles/Flextight X1 848 & 646.icc`; rsrc View 7203; STR# 811 | done | Settings > Color "Scanner profile" (`prefs/output.rs:112, 501`); `img/icc.rs`. Unless one is chosen, a classic setting's named profile ("Flextight Input") is used when installed, as FlexColor for Windows (`icc::named_input`) | Must | Correct color from the 848 | Required for managed output | [icc-color-management](roadmap/icc-color-management.md) |
| FC-ICC-02 | Convert to an RGB output profile and embed it | rsrc STR# 1010 "Embed profile / Convert"; `Hasselblad RGB.icc` | done | sRGB, Adobe RGB, ProPhoto, Display P3 or any RGB ICC file, copied into the config folder (`OutputSpace::Custom`, `img/icc.rs`; Settings > Color "Custom", `app/workspace/prefs/profiles.rs`; `flexctl --output-profile`); converted with Little CMS and embedded in TIFF, JPEG, PNG and WebP (AVIF is always sRGB, DNG is not converted); round trips in `img/tests/output_profiles.rs` | Must | Deliver in the working space the editor expects | Standard practice | [icc-color-management](roadmap/icc-color-management.md) |
| FC-ICC-03 | Gray output profile | `Hasselblad Gray.icc`; [re/image-pipeline.md](re/image-pipeline.md) §II.5.4 | done | Gamma 1.8, gamma 2.2 or any gray ICC file (`GrayOutput::Custom`, `img/icc.rs`; Settings > Color "Gray profile"; `flexctl --gray-profile`), embedded in gray TIFF, JPEG and PNG | Should | Tagged B&W files | Follow-up listed | [black-and-white](roadmap/black-and-white.md) |
| FC-ICC-04 | Embed without converting | rsrc STR# 811 "To use embedding you must select an Input profile" | done | `OutputSpace::Unconverted` (`img/icc.rs:239`) | Should | Convert later in the editor | Parity | [icc-color-management](roadmap/icc-color-management.md) |
| FC-ICC-05 | Display profile for the preview | rsrc STR# 7000 "Use ColorSync default profiles"; `CColorSyncManager` | done | Color-managed viewer (`prefs/viewer.rs:182-218`), with a preview color accuracy choice (Standard or High) | Must | See what the export will look like | Basic | [icc-color-management](roadmap/icc-color-management.md) |

### Library and image info (FC-LIB)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-LIB-01 | Thumbnails browser: folders, favorites, sorting, icon size | rsrc CMNU 5 Thumbnails, CMNU 13, 1020, 1021; `TIconViewer` | done | Library view with search, filters and sort orders (`app/workspace/library.rs`, `library/load.rs`); `lib/` SQLite catalog | Should | Find past scans | Better: catalog across folders | [library-management](roadmap/library-management.md) |
| FC-LIB-02 | Get Info: general info, history, settings | rsrc CMNU 2 Get Info, CMNU 9000, View 9000-9002; `TInfoWindow` | done | Info section (`app/workspace/info.rs:24-100`); edit history and snapshots of library pictures in the History panel of Edit (toolbar button and View > History) | Should | What, when, how it was scanned | Provenance | [scan-provenance-metadata](roadmap/scan-provenance-metadata.md) |
| FC-LIB-03 | Approval levels | rsrc CMNU 11 Approve, MENU 7008 | done | Star ratings (`app/workspace/library.rs:440, 1158`) | Should | Cull a roll | Ratings are the modern form | [library-management](roadmap/library-management.md) |
| FC-LIB-04 | Keyword editing | rsrc View 9003 "Add keyword"; STR# 1010 "Add to existing keywords" | done | Roll and frame keyword fields in Info (`app/workspace/roll.rs`), default keywords added to every export (Settings > Export > Credit, `img/metadata.rs` `Credit`; `flexctl --keywords`); written to XMP, IPTC and the library search reads them | Should | Tag scans for search | Library search would use them | [roll-cataloging-and-metadata](roadmap/roll-cataloging-and-metadata.md) |

### Preferences (FC-PRF)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-PRF-01 | Preferences window (scanner, 3F, output profiles) | rsrc CMNU 2, View 7001, 7200-7203 | done | Settings sheet panes (`prefs/model.rs:63`) | Must | Configure the app | Basic | [preferences](roadmap/preferences.md) |
| FC-PRF-02 | Mark overexposed areas in the preview | rsrc STR# 7000 "Mark overexposed in preview" | done | Clipping overlays (`prefs/viewer.rs:219-239`; View menu `menus.rs:266-267`) | Must | See clipped areas | Basic | [histogram-and-before-after](roadmap/histogram-and-before-after.md) |
| FC-PRF-03 | Units: cm, inch, pixels | rsrc CMNU 1048; STR# 7000 "Show units in cm"; STR# 803 | done | Settings > View > Units: mm, cm, inch, pixels; used by the crop fields, the grid and print sizes; `app/units.rs` | Should | Inch users | Low priority | none |
| FC-PRF-04 | Default byline and copyright | rsrc STR# 7001 "Default IPTC Info / Byline / Copyright" | done | Default byline and copyright (Settings > Export > Credit, `img/metadata.rs` `Credit`; `flexctl --byline --copyright`) fill in what the roll leaves empty, written to EXIF Artist and Copyright, XMP and IPTC of every format, scans without a roll too | Should | Credit every file | Saves typing | [roll-cataloging-and-metadata](roadmap/roll-cataloging-and-metadata.md) |
| FC-PRF-05 | Setup menu customization | rsrc View 7006 "SetupMenu Preferences" | won't do | none | Not needed | none | A preset list does not need its own editor | none |
| FC-PRF-06 | Translation tools, debug commands, memory configuration | rsrc STR# 7002 "Translation / Debug Commands"; View 1058 | won't do | none | Not needed | none | Developer and classic Mac OS memory tools. Flexdrum has its own Developer pane (overlay, log, diagnostics) | [developer-options](developer-options.md) |

### UI and windows (FC-UI)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-UI-01 | Tool windows and Hide Tools | rsrc CMNU 5, CMNU 14 "Hide Tools"; `TToolFloatWindow` | done | Single window with collapsible panels; View menu toggles (`menus.rs:270-272`) | Must | One docked window | The owner's goal; better than floating palettes | [panels-and-empty-states](roadmap/panels-and-empty-states.md) |
| FC-UI-02 | Zoom in, out, fit, 100 % | rsrc CMNU 14 | done | View menu (`menus.rs:257-260`); 100 % shows full-resolution tiles (`tiles.rs`) with their own clipping and dust mask overlays and before/after, navigator, double-click fit/100 % (`workspace/tile_view.rs`) | Must | Inspect detail | Basic | [zoom-and-pan](roadmap/zoom-and-pan.md) |
| FC-UI-03 | Next and previous image | rsrc CMNU 14 "Next Image / Previous Image" | done | View > Next / Previous Document (Cmd+Right / Cmd+Left, rebindable), `app/workspace/nav_shortcuts.rs`, `app/workspace/menus.rs` | Should | Step through a roll from the keyboard | Speed | [filmstrip-selection-and-settings](roadmap/filmstrip-selection-and-settings.md) |
| FC-UI-04 | Grid overlay | rsrc CMNU 14 Grid, View 1052 "Grid options"; `TGridView` | done | View > Grid, Cmd+', toolbar button; spacing in the chosen unit (Settings > View); `app/workspace/grid.rs` | Should | Check straightness | Low priority; auto deskew covers most cases | [auto-frame-detection](roadmap/auto-frame-detection.md) |
| FC-UI-05 | Image overlay | rsrc CMNU 14 Overlay; STR# 2009 "Drag an image file to this location to use it as an overlay"; `TOverlayView` | won't do | none | Not needed | none | Camera-oriented alignment aid | none |
| FC-UI-06 | Undo and redo | rsrc CMNU 3; `TUndoRedoCommand`; CMNU 128 undo names | done | `app/doc.rs` | Must | Experiment safely | Basic | [crop-editing](roadmap/crop-editing.md) |
| FC-UI-07 | Help tags (tooltips) | `THelpTagBehavior`; rsrc STR# 2300, STR# 2301 | done | Tooltips throughout (e.g. `panels.rs:86, 165`) | Should | Discover controls | Basic | none |
| FC-UI-08 | User manual and help | Manual shipped separately | done | In-app help: 30 topics in `docs/help/` (also the website's `/docs`), search, links and pictures, docked or in its own window; F1 opens the topic for the element under the pointer, a toolbar Help button and Help > Flexdrum Help open it, and it opens again at start if it was open (#228). Help menu also has Keyboard Shortcuts | Should | Learn the scanner and app | Needed before other users | [native-menu-bar](roadmap/native-menu-bar.md) |
| FC-UI-09 | Localization (English, French, German, Italian, Japanese, Spanish, Simplified Chinese) | `Resources/*.lproj` | partial | Fluent loader and Language setting (system only); UI text read from `flexdrum.ftl` (#479, PRs #495 to #506); left in English: help topics, some shared-crate sentences (scanner errors, setup summaries, film guess reasons); no translations yet | Should | Non-English users | Later | none |
| FC-UI-10 | Sound when a task finishes | `CAudioFeedbackMac` | done | Settings > Notifications > When a batch ends: play a sound, off by default; `app/workspace/notifications.rs`, `app/platform/mod.rs` | Should | Know a batch has ended | Know a batch has ended; FlexColor has no such sound (`CAudioFeedbackMac` is the focus meter's tone, `AudioFeedback(float)` from `TFocusMeter`; errors use `SysBeep`) | [batch-queue](roadmap/batch-queue.md) |
| FC-UI-11 | AppleScript scripting | rsrc `aete`, `scpt`; `TOSADispatcher`, `COSAScript` | partial | `flexctl` command line (`ctl/main.rs:247-321`) | Should | Automate scans | The CLI is the modern form | none |

### Camera-back features (FC-CAM), out of scope

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-CAM-01 | Capture (single, multi, micro step), live video, exposure window | rsrc CMNU 2 Capture, CMNU 5 Exposure/Live Video, CMNU 1029; `CCamera`, `CLiveVideoImage` | won't do | none | Not needed | none | Flexdrum is scanner-only | none |
| FC-CAM-02 | Import from camera banks, transfer, approve, modify, rename, renumber | rsrc CMNU 5 Import, CMNU 11, 1033, 1036; View 10019, 10020; `CX12Transfer` | won't do | none | Not needed | none | Camera workflow | none |
| FC-CAM-03 | Camera calibration, lens corrections, white balance presets, film curves, color maps | rsrc CMNU 6001-6013, 7006, 7007, 1023; `Colormaps/*.xml` | won't do | none | Not needed | none | Camera workflow | none |
| FC-CAM-04 | H-system and Leica firmware update | rsrc CMNU 4 "H-system Update…"; msg H1FirmwareError, H1FirmwareInfo | won't do | none | Not needed | none | Camera hardware | none |

These four rows are counted under `won't do` and "Not needed" in the Summary.

### Platform (FC-PLT)

| ID | FlexColor feature | FlexColor evidence | Status | Flexdrum evidence | Class | Modern use case | Reason | Roadmap |
|---|---|---|---|---|---|---|---|---|
| FC-PLT-01 | Mac (PowerPC and Intel) and Windows builds | `re/FlexColor.ppc`, `re/FlexColor.i386`; `vendor/win` | partial | Universal arm64 + x86_64 macOS; Windows: flexctl scanned with an 848 on Windows 10 x86_64 (800 dpi), app builds there, FlexColor's page 0x20 reads and dark-retry drum move added, hardware checklist in windows-backend; Linux transport exists; a dry run of the Release workflow built signed and notarised macOS, signed Windows x64 and arm64, and Linux x86_64 and aarch64 packages, with no tagged release yet | Must | Run on current Macs, later Windows and Linux | FlexColor does not run on current macOS | [universal-macos-build](roadmap/universal-macos-build.md), [windows-backend](roadmap/windows-backend.md), [linux-support](roadmap/linux-support.md) |
| FC-PLT-02 | SCSI and FireWire transport | `CHWInterfaceSCSITaskMac` | done | `crates/flextight-transport/src/{macos,linux,windows}.rs` (Windows through scsiscan) | Must | Talk to the 848 | Nothing works without it | [robust-transport](roadmap/robust-transport.md) |

## Beyond FlexColor: what Flexdrum has that FlexColor never had

- **Modern negative engines** (Print and Flat): density-domain inversion, film base from the
  rebate, roll fit shared across frames, crosstalk correction, white balance picker, white
  balance as temperature (kelvin) and tint and a saturation slider for Print and Flat on
  negatives and slides (`img/white_balance.rs`), Highlights, Shadows, Whites and Blacks sliders
  for Print on negatives and slides (`img/print_tone.rs`)
  (`img/negative.rs`, `img/rebate.rs`, `app/workspace/negative.rs`;
  [modern-negative-engines](roadmap/modern-negative-engines.md)).
- **Modern slide engine** (Print and Flat for positives): white balance and exposure in linear
  light, a tone curve on the max-RGB norm that keeps hue and never clips, auto fit on the
  detected pictures, faded-dye restoration for color slides, and recovery of dense shadows above
  the scan's noise (`img/slide.rs`;
  [modern-slide-engine](roadmap/modern-slide-engine.md)).
- **Flat, unclipped positive output** for finishing elsewhere: the Flat positive batch preset
  and `flexctl --flat` (16-bit ProPhoto TIFF, ranges widened until under 0.01 % clips), for negatives and slides
  ([flat-positive-output](roadmap/flat-positive-output.md)).
- **Per-unit scanner input profile** from a scan of an IT8.7/1 target, with a Delta E 1976 and
  2000 report on fitted and held-out patches (`img/it8.rs`, `flexctl build-profile`; in the app,
  Scanner > Make Scanner Profile, `app/workspace/target.rs`). Exports record the profile's name
  and hash;
  see [custom-input-profile](roadmap/custom-input-profile.md).
- **Linear DNG** of the scan or of a negative's linear positive (`img/dng.rs`).
- **Crop-aware optical zoom** and honest dpi, never silent upsampling
  ([crop-aware-optical-zoom](roadmap/crop-aware-optical-zoom.md)).
- **Automatic frame detection and deskew** on previews (`img/detect.rs`, `img/straighten.rs`;
  Edit > Detect Frames).
- **Auto dust and scratch detector** with a mask overlay, a brush to edit the mask and
  click-to-reject for false detections, saved in the Flexdrum flavor (`img/dust.rs`, `img/dust_edits.rs`).
- **Optional AI dust detector** for negatives, a download that finds hairs and lint (`img/dust_ai.rs`).
- **Optional automatic rotation**, a download that turns new scans upright (`img/auto_rotate.rs`).
- **Densitometer** with film base, Dmin, Dmax, range and gray balance (`img/density.rs`).
- **Library**: SQLite catalog, search, filters, ratings, snapshots, virtual copies (stacked under
  their scan in the grid), relinking by content hash, imported folders followed for new, renamed
  and moved files, archive checks that restore a damaged file from its backup copy (`lib/`,
  [library-management](roadmap/library-management.md),
  [archive-fixity](roadmap/archive-fixity.md)).
- **Scan, Library and Edit modes** in the toolbar (Cmd+1, 2, 3): scanning tools, the catalog and
  developing each get the window, and a preview or batch keeps running in the background with a
  progress pill in the toolbar (`app/workspace/mode.rs`, `app/workspace/job_pill.rs`, #684).
- **Animations switch** (Settings > Application > Appearance) that stops all motion, as the
  system's reduce-motion setting does (`app/workspace/motion.rs`, #685).
- **Roll cataloging**: roll and frame metadata, film stock database, EXIF/XMP/IPTC, optional GPS
  ([roll-cataloging-and-metadata](roadmap/roll-cataloging-and-metadata.md)).
- **File name presets** with variables, padded counters, subfolders and conflict policies.
- **More export formats**: PNG 8/16, WebP, AVIF, JPEG XL (lossy and lossless), with embedded profiles, long-edge resize and
  output sharpening; lossless Deflate TIFF; 8-bit rounding or dither instead of truncation.
- **BigTIFF** and banded export past FlexColor's 2 GB limit
  ([bigtiff-and-large-scans](roadmap/bigtiff-and-large-scans.md)).
- **Lossless Flexdrum 3F flavor** alongside strict FlexColor 3F.
- **Network scanning**: the scanner on one machine (`flexctl serve`), the app on another, over an
  encrypted link with a shared secret; files are written on the app's machine. A scan the
  network cut short is finished on the host and collected when the app reconnects. Hosts are
  found on the LAN (mDNS) and paired by a short code (SPAKE2). The client is MIT
  (`crates/flextight-remote`) and other programs scan through it too; the host stays in
  `crates/flexdrum-session/src/remote/` ([network-scanning](roadmap/network-scanning.md)).
- **Scan provenance** (take, exposure, calibration age, firmware) in the file and Info section.
- **Color-managed viewer**, before/after split, clipping overlays.
- **Live scan view** with rows filling in, simulator speed control and optional effects.
- **Performance profile** (Settings > Application: Auto, Full, Reduced): a lighter working size,
  tile cache, scan memory, worker pool, live scan rate, animation and JPEG path for older Intel
  Macs, each still changeable; Auto picks it from the machine (`app/performance.rs`, #352).
- **Filmstrip multi-select** with copy, paste (all, or chosen groups) and apply adjustments,
  filmstrip badges, a right-click menu (also in the Library), one unsaved-changes prompt for a closed selection; per-crop rotation.
- **Custom keyboard shortcuts**, themes (JSON files, plus twelve included palette themes), accent color with dark and light values,
  Rich (soft shadows on floating things, thin light edges, a tinted selection, a ring on Scan
  while it scans) or Flat style (the default), text size.
- **Firmware import** from the official installer (Mac or Windows), verified.
- **Import FlexColor custom holders** (`ft/profiles.rs:300`).
- **Accepts the "Hasselbl" INQUIRY vendor** for the 848, which FlexColor refused.
- **Simulator** detailed enough for full UI tests, and an **offscreen UI harness**.
- **`flexctl`**: scriptable scan, convert, inspect (golden comparison with FlexColor's preview),
  detect, roll, names, library and negative-comparison commands; safe to drive from other programs
  (`--no-app-settings`, `scan --json`, `--progress json`, scans without a 3F, `--white-level` for film-base
  headroom, `capabilities --json`, Ctrl-C and SIGTERM stop the scan and exit 130; [cli.md](cli.md)).
- **Scanner library for other programs**: the stable `flextight::api` (Rust) and its Python
  bindings, scans as linear 16-bit numpy arrays with progress and cancel, shaped for NegPy's
  scanner backends, for a scanner on this machine or on a scanner host (`Session.connect`,
  `pair`, `list_hosts`) (`crates/flextight-py`; simulator only so far).
- **Universal macOS build** and Linux/Windows transports.
- **Opt-in default application for 3F scans** on every OS: Settings > Export > Open .fff and .3f makes
  Flexdrum open .fff and .3f (LaunchServices on macOS, the user's mimeapps.list on Linux, Settings
  > Default apps on Windows, which lets only the user choose); installing never takes the default
  (`app/workspace/file_default.rs`, `app/platform/mod.rs`).
- **Welcome guide**: the first launch without firmware asks one question at a time (where the
  scanner is, firmware or pairing, the output folder, the 3F default, the appearance with a live
  preview, batch notifications), with a
  Status panel beside it; Help > Welcome Guide and Settings > Connect open it again
  (`app/workspace/setup_sheet.rs`, `app/workspace/onboarding.rs`).
- **Drag files onto the window** on every OS: 3F, TIFF and exports open like File > Open (a
  folder opens the scans directly in it); in the Library, scans and folders are imported
  (`app/workspace/file_drop.rs`).

## Open questions and unverified items

- **Everything marked "(sim)"** needs the real 848: firmware download, calibration, exposure,
  holder detection, drum moves ([hardware-bring-up-848](roadmap/hardware-bring-up-848.md)).
- **Feeders** (FC-MNT-10): the model table answers it: the 848 takes the batch feeder and not the slide
  feeder ([re/feeders.md](re/feeders.md)). No feeder has been tried on hardware.
- **Secure for transport** (FC-MNT-05): which motor position ("Parking" in rsrc CMNU 1037) and
  power-off command FlexColor sends; not reverse-engineered yet.
- **Lamp-off and power-down timers** (FC-MNT-08): whether writing the Timing page persists in
  flash, and the units of the power-down field.
- **Flare compensation** (FC-CAL-06): MotorTable page is read for model 9 only; check whether the
  848 honors byte 0x0B at all.
- **Usage counters** (FC-MNT-04): the unit of the log's times (power-on, light on); FlexColor
  shows them without one. Read on hardware (#146).
- **CCD calibration** (FC-MNT-03): the algorithm and where FlexColor stores the result are not
  reverse-engineered.
- **Detail view** (FC-SCN-14): whether it rescans at final dpi or only magnifies; trace
  `TDetailWindow`.
- **"Layers" batch save** (FC-OUT-11): what `CPhotoShopLayers` writes.
- **"3F Auto Preferences"** (rsrc CMNU 1052) and "Film type Auto" (CMNU 1043): how FlexColor
  decides film type and crop without the user. Flexdrum's own Auto (FC-SCN-11) guesses from the
  preview's colors and uses Detect Frames; it does not copy FlexColor's rule.
- **"Adaptive Light"** and **"Film Response"** labels in rsrc STR# 1014: meaning not found.
- **Reflective scanning** on the 848: FlexColor's frame table has A4 and 4"x6" reflective frames;
  confirm the owner's unit has the reflective holder before investing in FC-MNT-02.
- **Manual cross-check**: compare this inventory with the public FlexColor 4.x user manual.

## Changelog

- 2026-12-06: First version, 128 rows across 16 areas, reviewed at `04da111`.
- 2026-12-07: FC-MNT-07 done and FC-MNT-04 partial (Settings > Scanner care, `flexctl stats`); Summary
  recounted from the rows (129, earlier changes had not updated it).
- 2026-12-07: FC-MNT-04 done: the scanner's usage log (LOG SENSE page 0x30) and service record
  are read and shown in Settings > Scanner care (#197).
- 2026-12-07: Tone tools (#192): FC-TON-02, 03, 04, 05, 06, 08 and 11 done (levels and Auto %,
  pickers, cast switches, curves editor for every engine, Midtone and Shadow depth, classic gray
  picker and neutral presets, Auto on the crop and after a new crop). Removed them from the top
  gaps.
- 2026-12-07: FC-SCN-11 done: Scan 3F's options folded into the normal flow (detect frames after
  each preview, film type Auto, resolution %, size limit, Preview and Scan); no separate window.
- 2026-12-07: FC-OUT-09 done: batch export of marked documents (Normal, Preview, DNG) with a checked,
  opt-in move of the source 3F to the Trash.
- 2026-12-07: FC-SCN-07 done: film type and conversion per crop in a batch.
- 2026-12-07: FC-SCN-13 done: free disk space check before scans, batches and batch exports.
- 2026-12-07: FC-UI-03, FC-UI-04, FC-PRF-03, FC-SCN-05, FC-RES-04, FC-OUT-15 and FC-UI-10 done
  (units, grid, next/previous, export size by percent and print size, open in app, finish sound).
  FC-UI-10's FlexColor evidence corrected: `CAudioFeedbackMac` is the focus meter's tone.
- 2026-12-07: FC-DEV-05 and FC-DEV-06 done (sim), FC-DEV-08 done (#199).
- 2026-12-07: FC-ICC-02, FC-ICC-03, FC-PRF-04 and FC-LIB-04 done (custom RGB and gray output
  profiles, default byline, copyright and keywords, keyword fields); Summary adjusted by those rows.
- 2026-12-07: FC-OUT-19 partial (Quick Look thumbnail and preview extensions for `.fff`, ad-hoc signed
  only); Summary counts updated.
- 2026-12-07: FC-TON-14, FC-TON-15 and FC-TON-16 done (#198): named setups in the Develop tab,
  Flexdrum's own standard and tool setups, FlexColor's setups imported from the user's install or
  files; Summary adjusted by those rows.
- 2026-12-07: FC-TON-07, FC-TON-09, FC-TON-13 and FC-RES-05 done (#201): enhanced shadow detail,
  selective color with the dominant color picker, Color Info output values, unsharp mask grain and
  dark limits. Summary not recounted here.
- 2026-12-09: Beyond FlexColor: the performance profile (#352). No row changed.
- 2026-12-09: FC-CAL-04 planned to partial: the focus sweep with a simulator defocus model,
  reachable from `flexctl scan --autofocus`; Summary adjusted by that row.
- 2026-12-09: FC-CAL-04 partial to done (sim): the Scan section toggle, each crop's most detailed
  line, the 3F flag and provenance; Summary adjusted by that row.
- 2026-12-09: FC-CAL-04 evidence: the Check focus popover, locally and over the network. No row
  changed.
- 2026-12-09: FC-CAL-04 done (sim) to done: the focus sweep works on the 848 once its window
  parks the drum on the line (the drum field, not `y`); Check focus, the Scan section toggle and
  a batch work in the app on it, and `flexctl check-focus` shows the sweep. No count changed.
- 2026-12-09: FC-SCN-01 evidence: `flexctl preview`, the app's preview from the command line (the
  inserted holder's frame by default). No row changed.
- 2026-12-09: FC-CAL-05 partial to done (sim): the CCD page's defective columns are read with the
  calibration and repaired at every take; the pairs are (column, level), columns counting the dark
  pixels (FlexColor.dll `RemoveCCDImprint` 0x703518e0). Summary adjusted by that row.
- 2026-12-09: FC-CAL-04 fix: check-focus left the 848's holder pulled in, because the sweep's
  window parks the drum on the film line and STOP leaves it there. Neither the image window
  before STOP nor drum home (`MoveMotor(1, 0, 5)`) returned it on the 848; it now starts the
  image scan (`ScanCommand(1, 0)`), as a scan does after its sweep, and stops it at once; the
  holder then comes back out on the 848 (`flexctl check-focus --frame 60x60`). No
  count changed.
- 2026-12-09: FC-SCN-14 done: Scan detail scans part of a crop at its final dpi and shows it in
  place over the preview, seen on the 848; Summary adjusted by that row.
- 2026-12-09: Prose only: the status legend and the sentence under the Summary say the 848 has
  scanned; the top gaps list rewritten from the rows' current status; the review's surprises
  marked where fixed since. No row or count changed.
- 2026-12-09: FC-CAL-04 status column set to `done` to match its Changelog line (#405); dates of the
  848 check corrected from 2026-12-10 (UTC) to 2026-12-09. No count changed (the Summary already
  counted it as done).
- 2026-12-12: Beyond FlexColor: default application for 3F scans (Settings > Export >
  Open .fff and .3f). No row or count changed.
- 2026-12-12: Beyond FlexColor: welcome guide (one question at a time). No row or count changed.
- 2026-12-12: Beyond FlexColor: files dragged onto the window open, or go into the Library. No
  count changed.
- 2026-12-15: Beyond FlexColor: welcome guide Appearance step and the System theme. No row or
  count changed.
- 2026-12-23: FC-TON-19 and FC-TON-20 added, both done: output levels with endpoints, and switches for
  levels, curves and the gradation sliders. FC-TON-02, 08, 09, 10 and FC-RES-05 take FlexColor's
  full ranges, read from the controls in `Localized.rsrc`. Counts adjusted by those two rows.
- 2026-12-31: FC-MNT-10 (feeders) from won't do to planned, and from Not needed to Should: the 848
  takes the batch feeder. Counts adjusted by that row.
