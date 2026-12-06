# Output folder picker and filename template

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: nothing

Implemented (2026-12-05): output folder picker and reveal, file name template with live example (`crates/flexdrum/src/naming.rs`: `{frame}` `{n}` `{date}` `{time}` `{film}` `{dpi}`), no overwrites (`reserve_path`).

## Goal

Choose where scans go and how they are named, with safe, predictable, collision-free names.

## Background

- Implementation: settings hold `output_dir` and `name_template` (default `{frame} {n}`);
  `crates/flexdrum/src/naming.rs` expands `{frame}`, `{n}`, `{date}`, `{time}`, `{film}`,
  `{dpi}` file-safely with tests; `ChooseOutput`, `RevealOutput`; `FLEXDRUM_OUTPUT_DIR`
  overrides for tests; `reserve_path` avoids overwriting.

## Follow-ups

- Presets, roll/frame variables, counters with padding and conflict policies moved to
  `file-name-presets.md` (done: `reserve_path` became `naming::reserve` with policies).
- Warn if two jobs in the queue expand to the same name.
- Always `.fff` for 3F (Photoshop's plugin needs it, `docs/re/3f-format.md` §9).
- Remember the last folder per session; a recent-folders menu.

## How to test

- Unit: template expansion (exists), collision handling with `reserve_path`, subfolders.
- Offscreen UI: set a template in Preferences, batch scan two crops, `expect` file names.

## Acceptance criteria

- No scan ever overwrites an existing file; names are valid on macOS, Windows and Linux.
