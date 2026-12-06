# User preferences and customization

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: theme-and-icons, output-folder-and-naming

Implemented (2026-12-05): Settings sheet (appearance, output folder and names, viewer, panels, film defaults) persisted in the config dir.

Reorganized (2026-12-05): Settings is a macOS-style sheet with a sidebar of panes, one pane shown
at a time: Appearance, Scanning, Output, Viewer, Shortcuts.

## Settings panes

- Appearance: interface theme (built-in or a user theme file, see docs/theming.md), accent color
  (including System on macOS), text size, viewer surround.
- Scanning: new documents (holder auto-detect, film type, negative conversion), calibration
  (before every scan, recalibrate after idle), saved 3F files (scanner serial), simulator speed
  (only with the simulator connected).
- Output: files (folder, file names, TIFF compression), color (color space, gray images, scanner
  input profile).
- Viewer: image (histogram, clipping overlays, crop size and resolution), panels (frames,
  adjustments, filmstrip), live scan (unscanned area effect, effects quality, scan line glow).
- Shortcuts: the keyboard shortcut editor (see custom-keyboard-shortcuts.md), no longer folded.

What changed from the single scrolling sheet:

- The overlapping headings (Appearance vs Interface, Scanning vs Scanner) are gone; every setting
  lives in exactly one pane, under small group headings.
- Rows share one layout (`pref_row` in `workspace/prefs.rs`): right-aligned labels in a fixed
  column, the label lined up with the control's first line, notes under the control. Checkboxes
  that share a label stack under it.
- The sheet has a fixed size (780 x 580, capped at 88% of the window) so it does not jump between
  panes; each pane scrolls on its own and keeps its scroll position.
- The last pane is stored in `settings.json` (`settings_pane`) and shown when Settings reopens.
- Keyboard: Settings focuses the sidebar when it opens; Up and Down step through the panes
  (`settings_sheet::PreviousPane`/`NextPane`, bound in the `SettingsPanes` key context, outside
  the shortcut editor). Esc still closes the sheet, and the Esc binding now returns focus to the
  window when it closes a sheet.
- Element ids for the controls are unchanged; the sidebar items are `pref-pane-appearance`,
  `pref-pane-scanning`, `pref-pane-output`, `pref-pane-viewer`, `pref-pane-shortcuts`.
  `tests/ui/settings-panes.txt` switches every pane, changes a setting in each, checks the pane
  is remembered and the arrow keys.

## Goal

One Preferences sheet for defaults that matter: film type and engine defaults, output folder and
names, UI appearance, panels, auto-detection, and scanner behavior.

## Background

- FlexColor kept preferences in a binary/plist store with keys like `AutoFrame`, `3fBleed`,
  `CropOption` (`docs/re/frames-and-holders.md` §2.6; `re/decomp/CPreferences.c`), and duplicated
  some toggles in two windows.
- Implementation: `workspace/prefs.rs` (settings file in the config dir, `FLEXDRUM_CONFIG_DIR`
  override, the sheet, its sidebar and one function per pane).

## Follow-ups

- Scanner section (calibrate every scan, idle limit and serial in 3F files are done; the rest
  remains): auto holder detection (one place only), autofocus default, calibration reuse,
  headroom calibration mode, "keep film base" margin for auto crop, default dpi policy (native vs
  requested).
- Versioned settings file with defaults for unknown keys so old files keep working.
- "Reset to defaults" per pane.
- Tab between the sidebar and the pane's controls (only Up and Down move in the sidebar now).
- Import FlexColor's preferences where they map (AutoFrame, 3fBleed, default output profiles).

## How to test

- Unit: settings serialization round trip, missing keys, unknown keys ignored.
- Offscreen UI: change a preference, relaunch harness with the same `FLEXDRUM_CONFIG_DIR`,
  `expect` the value.

## Acceptance criteria

- Every preference persists, has a default, and is covered by a round-trip test.
