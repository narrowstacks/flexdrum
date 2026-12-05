# User preferences and customization

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: theme-and-icons, output-folder-and-naming

Implemented (2026-12-05): Settings sheet (appearance, output folder and names, viewer, panels, film defaults) persisted in the config dir.

## Goal

One Preferences sheet for defaults that matter: film type and engine defaults, output folder and
names, UI appearance, panels, auto-detection, and scanner behavior.

## Background

- FlexColor kept preferences in a binary/plist store with keys like `AutoFrame`, `3fBleed`,
  `CropOption` (`docs/re/frames-and-holders.md` §2.6; `re/decomp/CPreferences.c`), and duplicated
  some toggles in two windows.
- Implementation: `workspace/prefs.rs` (settings file in the config dir, `FLEXDRUM_CONFIG_DIR`
  override, film preference, output, template, histogram, panels, appearance).

## Follow-ups

- Scanner section (calibrate every scan, idle limit and serial in 3F files are done; the rest
  remains): auto holder detection (one place only), autofocus default, calibration reuse,
  headroom calibration mode, "keep film base" margin for auto crop, default dpi policy (native vs
  requested).
- Versioned settings file with defaults for unknown keys so old files keep working.
- "Reset to defaults" per section.
- Import FlexColor's preferences where they map (AutoFrame, 3fBleed, default output profiles).

## How to test

- Unit: settings serialization round trip, missing keys, unknown keys ignored.
- Offscreen UI: change a preference, relaunch harness with the same `FLEXDRUM_CONFIG_DIR`,
  `expect` the value.

## Acceptance criteria

- Every preference persists, has a default, and is covered by a round-trip test.
