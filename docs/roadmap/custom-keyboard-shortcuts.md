# Customizable keyboard shortcuts

Status: planned | Size: M | Group: Library and workflow
Depends on: native-menu-bar and preferences (both done)

## Goal

Let users change any shortcut in Settings, see and resolve conflicts, reset to defaults, and
import/export their set; menus and the shortcuts sheet always show the current bindings.

## Background

- Shortcuts are a static table `SHORTCUTS: &[(&str, &str)]` in
  `crates/flexdrum/src/workspace/menus.rs` (key string, action name), turned into GPUI
  `KeyBinding`s with `platform_keys` (cmd on macOS, ctrl elsewhere) and listed in the shortcuts
  sheet with macOS symbols. Menus are rebuilt from state (`cx.set_menus(...)` with App, File, Edit,
  Scanner, Image, View, Window, Help), so they can pick up changed bindings.

## Implementation ideas

- Keymap model: `Keymap { version, bindings: Vec<(Keystroke, ActionName)> }`; defaults from the
  existing table; user overrides stored as a diff (added, removed) in
  `<config dir>/keymap.json`, so new default bindings in later versions still arrive.
- Apply: on change, clear and re-bind (`cx.clear_key_bindings()` then `bind_keys`, check the GPUI
  API) and rebuild menus so menu items display the new keystrokes.
- Editor in Settings: searchable list of actions grouped like the menus; click a row and press
  the new key combination to record it; multiple bindings per action allowed.
- Conflicts: when the recorded keystroke is already bound, show which action has it and offer
  "Replace" or "Cancel"; warn for system-reserved combinations (macOS Cmd-Q, Cmd-H, Cmd-Tab,
  Cmd-Space; Windows Alt-F4, Win-key combos) and for keys used by text inputs (plain letters while
  a field has focus).
- Context: some shortcuts act only in the viewer (crop nudges, J for clipping); keep GPUI key
  contexts and show the context in the editor.
- Reset one action, reset all; export/import JSON (versioned, unknown actions ignored with a
  warning).
- Cross-platform: store keystrokes in GPUI's platform-neutral form with `secondary-` for cmd/ctrl
  so an exported keymap works on both macOS and Windows.

## Open questions and risks

- GPUI's support for removing bindings at runtime; if limited, apply changes on next launch.
- Non-US keyboard layouts: record keys by character as GPUI reports them; test with a German
  layout (`/` and `,` positions differ).

## How to test

- Unit: diff merge of defaults and overrides, conflict detection, import of an older version.
- Offscreen UI: rebind an action via the editor (record with `keys`), then trigger the new
  shortcut and `expect` its effect; the old shortcut does nothing.

## Acceptance criteria

- Every action is rebindable; menus and the shortcuts sheet show the new keys immediately (or
  after restart if GPUI requires it, stated in the UI); reset restores the shipped table exactly.
