# File name presets and variables

Status: planned | Size: S | Group: Library and workflow
Depends on: roll-cataloging-and-metadata (for roll and frame variables)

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
