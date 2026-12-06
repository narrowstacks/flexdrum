# File name presets and variables

Status: done (follow-ups listed) | Size: S | Group: Library and workflow
Depends on: roll-cataloging-and-metadata (for roll and frame variables)

Implemented (2026-12-05):

- Engine: `crates/flexdrum-imaging/src/naming.rs`, shared by the app and `flexctl`. A parser
  (`Template::parse`) for `{name}`, `{name:format}`, `{name|fallback}`, `{{`/`}}`, `/` for
  subfolders, reporting every error with its position (unknown variable, bad format, lone or
  unclosed brace). 31 variables in `VARS` (scan: `frame n name film engine dpi width height
  rotation`; roll: `roll roll_id camera lens format stock stock_short iso ei dev developer
  photographer`; frame: `frame_no caption rating`; dates: `date time shot_date developed` with
  strftime formats; counters: `seq roll_seq day_seq` with widths). Widths pad numbers and the
  leading number of text (`{frame_no:2}` gives `07A`). Missing values give the fallback or
  nothing and are reported (`Expansion::missing`).
- Cross-platform names (`safe_component`): `/ \ : * ? < > |` become `_`, control characters
  go, leading dots and trailing dots and spaces are trimmed, Windows device names (CON, NUL,
  COM1, LPT1, ...) get a `_`, each component is cut to 200 bytes, the whole path to the
  platform limit (`MAX_PATH_BYTES`: 259 Windows, 1023 macOS, 4095 Linux). Values never make
  folders; `..` and empty folders vanish; an empty name becomes "scan".
- Presets (`NamePresets`, in `settings.json` under `name_presets`): five built-ins (FlexColor
  style `{frame} {n}`, Document name `{name}`, Roll and frame, Roll folders, Date and sequence)
  that cannot be changed, plus the user's, with create, rename, duplicate and delete. One preset
  for batch scans, one for exports and Save As. Migration: a settings file without presets turns
  its `name_template` into the user preset "Default" used for scans (a `/` in it stays a
  character, as before); `name_template` is kept in step with the scans' preset so an older
  build still names scans the same way.
- Conflict policy per preset (`Conflict`, `reserve`): add a number (`name 2`, as before), skip,
  or replace. Replace needs a confirmation in the editor and never replaces a file open in the
  app. Batch scans with Skip leave out crops whose file exists (status says how many); a file
  that appears during the batch gets a number instead of losing the scan.
- Counters (`Counters`, `name-counters.json` next to `settings.json`): read, used and advanced
  under a file lock only when a file is written, so the app and `flexctl` never hand out the
  same number; `{roll_seq}` per roll, `{day_seq}` per day; the start value is editable ("Next
  number").
- App (`crates/flexdrum/src/workspace/names.rs`): the editor in Settings > Output > File names
  (preset chips, New, Duplicate, Delete, Use for scans, Use for exports, name and template
  fields, conflict choice, next number, a variables list behind "All variables"), with a live
  preview of the next three scans of the preview (with the roll's next frame numbers and
  counters; duplicates and existing files flagged) and of the selected document's export, plus
  missing values and errors. Batch scans are named when saved (roll, frame and counters as
  written); File > Export to Output Folder (Alt+Cmd/Ctrl+E) exports with the exports' preset
  and policy without a dialog; the Export and Save As dialogs suggest the preset's name.
- `flexctl`: `--name-preset NAME` or `--name-template T` (plus `--conflict`) on `scan` and
  `convert` turn every output path into a folder and name the file in it; a preset's
  "replace" applies only with `--conflict overwrite`. `flexctl names list|vars|show FILES`.
- Tests: parser, every variable, padding, dates, fallbacks, subfolders, Windows names, path
  limits, the three policies, counters (per roll and day, eight concurrent writers), presets and
  migration (imaging `naming::tests`, app `prefs` tests); offscreen UI `tests/ui/name-presets.txt`
  (preset from roll and frame variables, preview, rename, duplicate, delete, batch scan, export
  twice, skip, confirm and replace).

## Follow-ups

- A conflict policy that takes the next `{seq}` instead of adding " 2".
- Replace only files that are earlier outputs of the same document (needs provenance or the
  library); today Replace replaces any file except one open in the app.
- A per-export preset choice in the Export dialog itself (today: one exports preset in Settings).
- `{holder}` (the detected holder's name) and `{scanner}`; text formats such as upper/lower case.
- Variable autocomplete in the template field and a real popover for the variable list.
- Counters in the library DB once it exists (`library-management.md`).
- Windows paths over 260 characters (`\\?\` prefixes) instead of shortening the file name.
- The UI test harness's `expect-file` cannot name files with spaces ("name 2.tif").

## Goal

Named file-name presets with a rich, documented variable set drawing on roll and frame metadata,
sequence counters with padding, a live preview, and predictable conflict handling.

## Background

- Current implementation: `crates/flexdrum/src/naming.rs` `expand_template` supports `{frame}`,
  `{n}`, `{date}`, `{time}`, `{film}`, `{dpi}`, makes the result file-safe (`file_safe`) and falls
  back to "scan" when empty. The template is one string in settings (default `{frame} {n}`) edited
  in the Settings sheet with a live example; `reserve_path` avoids overwriting.
- See `output-folder-and-naming.md` (done) for the folder side.

## Implementation ideas

- Parser instead of string replace: tokens `{name}` and `{name:format}`, literal braces as `{{`
  and `}}`, unknown tokens reported as errors in the editor (not silently kept).
- Variables:
  - roll: `{roll}` (label), `{roll_id}`, `{camera}`, `{lens}`, `{stock}` (full), `{stock_short}`
    (database abbreviation), `{iso}`, `{ei}`, `{dev}`, `{photographer}`;
  - frame: `{frame_no}` (edge/frame number), `{n}` (crop number in this preview), `{caption}`;
  - scan: `{holder}`, `{frame}` (holder frame name), `{dpi}`, `{film}`, `{engine}`, `{width}`,
    `{height}`;
  - time: `{date}`, `{time}`, `{date:%Y%m%d}` (strftime), `{shot_date}` from roll/frame;
  - counters: `{seq}` (global, persisted), `{roll_seq}` (per roll), `{day_seq}`, with padding
    `{seq:4}` -> `0042`, and a configurable start value;
  - path: `/` allowed in a preset to create subfolders (`{roll}/{roll}-{frame_no:2}`), each part
    made file-safe separately.
- Presets: named list in settings with a default; built-in examples ("Roll and frame",
  "Date and sequence", "FlexColor style" `{frame} {n}`); duplicate, rename, delete; per export
  preset override (`non-tiff-export.md`).
- Live preview: the editor shows the expansion for the selected document and for the next three
  queued jobs, flags duplicates among them, and shows missing values (for example no stock set)
  with a fallback syntax `{stock|unknown}`.
- Conflicts: policy per preset: add suffix ` (2)` (current behavior), increment `{seq}`, overwrite
  only when the target is a previous output of the same document (with confirmation), or skip.
  Counters advance only when a file is actually written, under a lock, so batch jobs never collide.
- Length limits: cap components at 200 bytes and the whole path at the platform limit; strip
  trailing dots and spaces (Windows) and reserved names (`CON`, `NUL`).

## Open questions and risks

- Counter persistence across machines is not a goal; counters live in the library DB once it
  exists (settings file before that).

## How to test

- Unit: parser (escapes, formats, errors), every variable, padding, subfolders, Windows reserved
  names, collision policies; extend the existing `naming.rs` tests.
- Offscreen UI: pick a preset, batch scan three crops, `expect` the three file names.

## Acceptance criteria

- Every variable is documented in the editor's help popover and covered by a test.
- A batch with a counter preset never produces duplicate or overwritten files.
