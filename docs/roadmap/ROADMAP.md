# Flexdrum roadmap

Index of planned work. Each item has its own file with goal, background (with docs/re
references), implementation ideas, risks, test plan and acceptance criteria.

- **Status**: `planned`, `in progress` (being built now), `done-partly` (some of it exists),
  `done` (implemented; follow-ups listed in the file), `Proposed` (new suggestion, not yet agreed
  with the owner).
- **Size**: S (days), M (one to two weeks), L (several weeks), rough.
- Statuses were last checked on 2026-12-11 against the item files, the code and `git log`.
- Evidence labels in the item files: "confirmed" from code or decompile, "inferred" when guessed.
- Feature-by-feature comparison with FlexColor, and the gaps not yet on this list:
  [../flexcolor-feature-parity.md](../flexcolor-feature-parity.md).

## Suggested order

1. Finish hardware bring-up on the 848 (Windows PC): holder detection, calibration reuse, batch
   raw scanning, reconnect and real traces for CI; then switch autofocus on by default.
2. Golden tests and ICC follow-ups (classic engine parity).
3. Aperture probing and scan holder measurement; frame detection tuned on real files.
4. Modern negative engines (paper model, film profiles) and output follow-ups (DNG validation,
   more export formats).
5. Library and workflow follow-ups: roll metadata, library.
6. The first published release (packaging, signing and notarisation already pass a dry run of
   the Release workflow), then Linux on hardware.

## Scanning and hardware

| Item | Summary | Status | Size | Depends on |
|---|---|---|---|---|
| [Hardware bring-up of the 848](hardware-bring-up-848.md) | Transport, firmware, calibration, preview and scan on the real scanner; settle inferred protocol details. On the Windows PC (`scsiscan`) the 848 has previewed, scanned, run autofocus and detail scans; bring-up kit `flexctl bringup` ready; FireWire on a Big Sur iMac works too; every-holder, calibration-reuse and reconnect checks and ASFireWire (macOS 26+) remain | in progress | L | none |
| [Firmware import during onboarding](firmware-import-onboarding.md) | First-run step: link to Hasselblad's FlexColor download, import the Mac or Windows installer (848 firmware is identical in both), verify and store; gates real-scanner connect | done | M | none |
| [Autofocus](autofocus.md) | Port `FocusCorrection`, sub-step peak fit, per-crop focus, Check focus popover, `flexctl check-focus`; verified on the 848, still off by default | done-partly | M | bring-up |
| [Crop-aware optical zoom](crop-aware-optical-zoom.md) | Zoom optics to the crop, never upsample silently, live true dpi | done-partly | M | bring-up, crop editing |
| [Multi-pass and oversampling](multi-pass-and-oversampling.md) | Averaging passes, multi-exposure HDR, vertical line averaging | planned | L | bring-up, headroom, registration |
| [Highlight headroom calibration](highlight-headroom-calibration.md) | Calibrate below full scale so the film base does not clip (FlexColor maps it to 106 %) | Proposed | M | bring-up |
| [Calibration reuse and black offset](calibration-reuse-and-black-offset.md) | Reuse dark/white like FlexColor; refresh ADC offset on FlexColor's timer (Flexdrum did it once) | done-partly | S | bring-up |
| [Robust transport](robust-transport.md) | Bounded retries, cancel everywhere, unplug recovery (FlexColor can loop forever on BUSY); sense errors with what to do; simulator fault injection; partial scan salvage; hardware check and drum homing on reconnect remain | done-partly | M | bring-up |
| [Scanner state backup](scanner-state-backup.md) | Read-only snapshot of per-unit flash data on connect (kit, `flexctl` and the app; fixed-white buffers left out) | done-partly | S | bring-up |
| [Network scanning](network-scanning.md) | Scanner on one machine (e.g. Windows), app on another (e.g. Mac); headless host streams the session over the LAN | done-partly | L | bring-up, robust transport, Windows backend for a Windows host; host also runs on 2009-2010 iMacs (macOS 10.13) |
| [Grain-limited dpi finder](grain-limited-dpi.md) | Measure a max-dpi test strip, find where detail ends and only grain remains, suggest and save a dpi per stock | Proposed | M | bring-up, autofocus |
| [Focus map and focus peaking](focus-map.md) | Sharpness heatmap overlay, peaking in the loupe, warning when one side of the frame is softer (bowed film) | done-partly | M | zoom-and-pan |
| [Scanner info, maintenance and statistics](scanner-stats.md) | Settings > Scanner: model, serial, firmware, calibration age; calibration history, problems, cleaning reminders; scanning time, passes, frames, megapixels and bytes by period and breakdown; CSV/JSON export, `flexctl stats`; the scanner's own usage log and service verdict (#197) | done | M | robust transport, calibration reuse |
| [Scanner health dashboard](scanner-health.md) | Track integration time, gains, dark noise, defect columns and focus per calibration; trends and warnings from the unit's own baseline | Proposed | M | provenance, library, bring-up |

## Holders and frames

| Item | Summary | Status | Size | Depends on |
|---|---|---|---|---|
| [Automatic frame detection](auto-frame-detection.md) | Find one or many frames on previews, deskew, "keep film base" margin; fine angle in Flexdrum metadata only (Detect Frames, `flexctl detect`, `FlexdrumSkew`; real-file tuning open) | done-partly | L | crop editing, preview cache, rotate/mirror |
| [Aperture probing](aperture-probing.md) | Find which opening of holders 55/41/40/33 has film, like FlexColor | planned | M | holder verification |
| [Scan holder measurement](scan-holder-measurement.md) | Create custom holder profiles by scanning the empty holder | planned | M | bring-up, holder verification |
| [Holder detection verification](holder-detection-verification.md) | Confirm code reading and drum-move retries on hardware, record fixtures | planned | S | bring-up |
| [DX barcode reading](dx-barcode-reading.md) | Decode the 35 mm rebate DX code to identify the stock and frame numbers, and suggest the stock for the roll (`flexctl dx`, Roll section suggestion, edge numbers on scanned crops; real-file target open) | done-partly | M | auto-frame-detection, roll cataloging |

## Image processing and color

| Item | Summary | Status | Size | Depends on |
|---|---|---|---|---|
| [Unsharp mask](unsharp-mask.md) | Exact `CSharpenAndBlur` port (golden mean 0.87 to 0.03) for the classic engine; modern sharpener for Print and Flat (linear light, radius in microns, grain limit) | done | M | none |
| [ICC color management](icc-color-management.md) | 848 input profile (or labeled stand-in) to sRGB, Adobe RGB, ProPhoto, P3 and gray with embedded profiles; color-managed viewer (export conversion then display profile); follow-ups: BPC and intents, CMYK, soft proof, library grid | done-partly | L | none |
| [Dust and scratch removal](dust-and-scratch-removal.md) | `CFilmRepair` port, an Auto detector with mask overlay, editable masks (brush) and a texture fill done | done-partly | L | preview cache, zoom |
| [Advanced dust removal](advanced-dust-removal.md) | No IR on Flextight: score Auto's candidates (edge sharpness, flat interior, shape, frame edges; a small RGB term on B&W from a pilot on real scans); learn from brush edits; grain-aware fill and optional LaMa ([research](../research/dust-removal-without-ir.md)). Candidate scoring, frame edges, scratches at any angle and the texture fill ([#203](../research/dust-fill-quality.md)) done | done-partly | L | dust removal, whole-scan repair, editable masks |
| [Dust spotting](dust-spotting.md) | Per-spot dust edits without re-rendering the scan: detection cached apart from edits, click a detected spot to reject it, per-spot fill cache, dirty-box rendering. All four done: a stroke at fit renders in about 20 ms, and at 100 % only the tiles it reaches develop again | done | L | advanced dust removal, zoom |
| [Classic tone tools](classic-tone-tools.md) | Levels with Auto %, black/white/gray/tone pickers, per-channel curves for every engine, Midtone and Shadow depth, neutral presets, Auto on the crop and after a new crop; follow-ups: curve presets, FlexColor neutralization files | done | M | none |
| [Modern negative engines](modern-negative-engines.md) | Density engine with rebate base, roll fit, WB picker and crosstalk correction; paper model and film profiles left | done-partly | L | ICC, headroom |
| [Modern slide engine](modern-slide-engine.md) | Print and Flat engines for slides: scene-linear white balance and exposure, hue-preserving tone curve with soft shoulder, auto fit; then faded-dye restoration and dense-shadow recovery | done-partly | L | ICC, custom input profile |
| [Flat positive output](flat-positive-output.md) | Unclipped low-contrast positive as a first-class export: Flat positive batch preset and `flexctl --flat` (16-bit ProPhoto, under 0.01 % clipped); open: Lightroom check with the owner | done | S | negative engines |
| [Densitometer](densitometer.md) | Point/area log density per channel, film base, Dmin/Dmax/range, loupe, gray balance; clipped and noisy readings shown as bounds; follow-ups: step wedge, roll report, headroom | done-partly | M | zoom, headroom |
| [Black-and-white film](black-and-white.md) | B&W positive and negative develop to true gray (1-sample TIFF), gray mix for Print/Flat, gray UI; follow-ups: gray ICC, Gray 16 encoding | done | S | none |
| [Channel registration](channel-registration.md) | Measure and correct sub-pixel R/B offsets from the trilinear line gap | Proposed | M | bring-up |
| [Custom input profile](custom-input-profile.md) | Build a per-unit ICC input profile from an IT8 target scan, with dE report; done: reader, fit, ICC, report, `flexctl build-profile`; open: in-app grid alignment, real-scan check | done-partly | L | ICC, highlight headroom, bring-up |
| [Match to a reference](reference-matching.md) | Fit the Print/Flat develop to a lab scan or print photo of the same frame (registered through turns, mirroring, tilt, crop, scale), report mean Delta E, apply to the frame or its roll; `flexctl match`; follow-ups: amount slider and reference split view, owner's lab-scan check | done-partly | M | modern negative engines |

## Files and formats

| Item | Summary | Status | Size | Depends on |
|---|---|---|---|---|
| [Strict FlexColor 3F compatibility](flexcolor-3f-compatibility.md) | Strict files match FlexColor (tags, preview size); 0xB4C5 read/write (byte-exact on the real file, opt-in), 0xB4C0 read, §12 contract test; open: UI toggle, more real files, old-Mac check | done-partly | M | golden tests |
| [DNG output](dng-output.md) | Linear DNG (LinearRaw, matrices from the scanner profile) of the scan or a negative's linear positive, in the app's export formats and `flexctl --dng`; follow-ups: `dng_validate`, compression | done-partly | M | ICC, headroom |
| [BigTIFF and large scans](bigtiff-and-large-scans.md) | 64-bit offsets above 4 GiB, banded streaming export, memory budget | done | M | none |
| [Preview cache](preview-cache.md) | Disk-backed previews and render cache, restore session without rescanning | done-partly | M | none |
| [Batch raw scanning](batch-raw-scanning.md) | Many crops from one preview to raw 3F unattended, render later | done | M | batch queue, auto detection |
| [Non-TIFF export](non-tiff-export.md) | Export format choice: TIFF, JPEG, PNG 8/16, WebP, AVIF (sRGB), DNG, with embedded profiles, long-edge resize and output sharpening; JPEG XL (#484), presets; follow-ups: HEIF, batch, metadata | done-partly | M | ICC, name presets, roll metadata |
| [Scan provenance metadata](scan-provenance-metadata.md) | Record take, exposure, focus, firmware, calibration in Flexdrum metadata | done-partly | S | bring-up |
| [Contact sheet export](contact-sheet-export.md) | Roll or the Library's filtered scans as a print-ready PDF or JPEG grid with frame numbers and roll details (Library view, `flexctl contact-sheet`); follow-ups: film look, multi-select | done-partly | M | library, roll cataloging |
| [Look as 3D LUT](lut-export.md) | A develop's color and tone as a 65-point `.cube` (File menu, Negative section, `flexctl --lut`) on the scan's log TIFF, checked against Flexdrum's render (mean Delta E 0.1 to 0.3); open: manual check in Resolve and darktable; follow-ups: Rec.709, Lightroom profile | done-partly | M | modern negative engines, DNG or flat output |
| [Round-trip editing](round-trip-editing.md) | Opt-in (off by default) setting: exports remember their source scan and setting; opening one (Open With, Lightroom Edit In) opens the scan with the setting, and Update Export rewrites the file in place keeping other apps' metadata (File menu, `flexctl export-info`/`update-export`); follow-ups: Lightroom plugin, IPTC/EXIF merge, folder update | done-partly | M | library, non-TIFF export |

## UI and workflow

| Item | Summary | Status | Size | Depends on |
|---|---|---|---|---|
| [Crop editing](crop-editing.md) | Select, move, resize from 8 handles (Shift, Alt), aspect presets incl. Frame (X swaps), numeric entry in mm and px, arrow nudge, delete, undo/redo; follow-ups: snapping, rotated crops | done | M | none |
| [Batch queue with log](batch-queue.md) | Per-job state, remove, reveal, persistent log, retry, drag reorder, measured times, Tasks tab and quit guard; follow-ups: CPU queue | done | M | batch raw scanning |
| [Live scan preview](live-scan-preview.md) | Rows fill in on screen during previews and batch scans; realistic simulator timing with a speed control; placeholder effects | done | M | batch queue |
| [Filmstrip selection and settings](filmstrip-selection-and-settings.md) | Cmd/Shift multi-select, copy/paste/apply adjustments, close; selective paste by group, badges, one close prompt | done | S | preview cache |
| [Zoom and pan](zoom-and-pan.md) | Cmd-scroll, wheel and pinch zoom, Alt/middle-drag pan, before/after split, full-resolution tiles at 100 %, navigator, double-click fit/100 %; follow-ups: space-drag, loupe | done | M | preview cache |
| [Histogram and before/after](histogram-and-before-after.md) | Histogram with clipping notes, clipping overlay (J), split compare; crop and raw histograms, before choice; follow-up: side-by-side | done | S | ICC |
| [Output folder and naming](output-folder-and-naming.md) | Folder picker, name template, no overwrites; presets move to file-name-presets | done | S | none |
| [Panels and empty states](panels-and-empty-states.md) | Collapsible panels and sections, empty states | done | S | theme |
| [Theme and icons](theme-and-icons.md) | Lucide icons, neutral theme with brightness/accent/text size; follow-up: contrast checks | done | S | none |
| [Native menu bar](native-menu-bar.md) | App/File/Edit/Scanner/Image/View/Window/Help, shortcuts sheet | done | S | none |
| [Preferences](preferences.md) | Settings sheet with sidebar panes (Appearance, Scanning, Output, Viewer, Shortcuts); follow-ups: scanner section, versioned file | done | S | theme, naming |
| [Rotate and mirror](rotate-and-mirror.md) | Rotate/flip for scans stored as FlexColor does; follow-up: fine rotation | done | S | none |
| [Per-crop rotation](per-crop-rotation.md) | Quarter turns and flip per crop, carried into the batch scans; preview, overlays and live scan display rotate too | done | M | crop editing, live scan preview |
| [Device enumeration](device-enumeration.md) | Background enumeration, reconnect after a lost connection or power cycle; follow-ups: hot-plug notifications | done | M | robust transport |
| [Job notifications](job-notifications.md) | System notifications for batch done, job failed, stalled, disconnected or holder changed; optional webhook to a phone | done-partly | S | batch queue, robust transport |

## Library and workflow

| Item | Summary | Status | Size | Depends on |
|---|---|---|---|---|
| [Roll cataloging and metadata](roll-cataloging-and-metadata.md) | Per-roll and per-frame metadata entered once, film-stock database with presets, written to 3F and EXIF/XMP/IPTC | done-partly | L | library, name presets, non-TIFF export |
| [Library management](library-management.md) | SQLite library of rolls, scans, thumbnails and edit history (done: import, Library view with search and filters, history across relaunches, snapshots, virtual copies, relinking by content hash, `flexctl library`); follow-ups: history inside the 3F, live preview cache, folder watching | done-partly | L | roll metadata; absorbs the disk side of preview cache |
| [File name presets](file-name-presets.md) | Named presets (built-in and user), roll/frame variables, padded counters, live preview, conflict policies (number, skip, replace) for scans and exports; `flexctl --name-preset` | done | S | roll metadata |
| [Custom keyboard shortcuts](custom-keyboard-shortcuts.md) | Shortcut editor in Settings, conflicts, reset, import/export; applied live to keymap and menus | done | M | native menu bar, preferences |
| [Archive fixity checks](archive-fixity.md) | Periodic re-hash of library files, damage versus outside edits, verified backup copies and restore | done-partly (restore deferred) | S | library |
| [Roll exposure report](roll-exposure-report.md) | Per-frame density chart for a roll with thin/normal/dense bands and plain verdicts (underexposed, pushed, metering varied, fog) in the Library and `flexctl roll report`; follow-ups: per-stock curves, tuning on real rolls | done-partly | M | densitometer, library |

## Platform and distribution

| Item | Summary | Status | Size | Depends on |
|---|---|---|---|---|
| [Windows backend](windows-backend.md) | `scsiscan`/SCSI pass-through transport (`flexctl` scans with the 848 on Windows 10 x86_64); Windows x64 and arm64 installers built and signed (Azure Artifact Signing) by the Release workflow | in progress | L | bring-up |
| [Linux support](linux-support.md) | SG_IO exists; CI tests on Linux; the Release workflow builds the AppImage and `.deb` (with the udev rule) for x86_64 and aarch64; hardware scan and a Wayland/X11 check remain | done-partly | M | bring-up |
| [Universal macOS build](universal-macos-build.md) | arm64 + x86_64 always, built in parallel; signing, notarisation and Sparkle updates (`docs/releasing.md`); a dry run of the Release workflow signed and notarised it; first published release remains | done-partly | S | none |

## Testing

| Item | Summary | Status | Size | Depends on |
|---|---|---|---|---|
| [Display-off testability](offscreen-testability.md) | Offscreen harness for every feature; element-addressed commands, JSON state | done-partly | M | none |
| [SCSI trace record and replay](scsi-trace-record-replay.md) | Record real hardware sessions, replay in CI (record, replay, redaction, `ReplaySource` and real 848 scan and holder traces done; preview trace left) | done-partly | M | bring-up to record |
| [Golden reference tests](golden-reference-tests.md) | Measure classic engine vs FlexColor's own previews on the owner's 3F files | done-partly | M | none |

## Small ideas

[small-ideas.md](small-ideas.md): 25 Proposed small fixes and limitations of FlexColor 4.8 (8-bit
truncation, USM color factors that only affect the preview, defect columns uncorrected above
take 1, discarded preview resolution, `Hasselbl` vendor refusal, QuickLook thumbnails, doc fixes).
