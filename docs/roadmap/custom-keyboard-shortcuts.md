# Customizable keyboard shortcuts

Status: done (follow-ups listed) | Size: M | Group: Library and workflow
Depends on: native-menu-bar and preferences (both done)

Implemented (2026-12-05): the Shortcuts pane of Settings lists every action by menu, with search; click a key to re-record it, + to add another, Remove to drop one. Keys another
action has, or keys the system keeps, ask first (Replace or Use Anyway, Cancel). Reset per action
and Reset All; import and export as versioned JSON. Changes apply at once to the GPUI keymap, the
native menus and the shortcuts sheet, no restart.

## What was built

- `workspace/shortcuts.rs`: the model. `ACTIONS` (menu, action, label) comes from the one
  `declare_actions!` list in `menus.rs`, which also declares the GPUI actions and names the
  menu items; `defaults()` replaces the old
  `SHORTCUTS` table and is spelled with `secondary-`. The user's changes are an `Overrides` diff
  (`version`, `added`, `removed`) kept in `settings.json` as `shortcuts`, so new defaults still
  arrive and an empty diff is exactly the shipped set. `effective` merges (a replacement keeps the
  replaced binding's place, so the menu still shows it first), `diff`, `assign`, `unassign`,
  `conflicts`, `reset_action`, `import`/`export`, `normalize` (one canonical spelling, Cmd on
  macOS and Ctrl elsewhere become `secondary`), `display` (macOS symbols, `Ctrl+Shift+S`
  elsewhere), `reserved` (Cmd-Tab, Cmd-Space, Cmd-Shift-3/4/5, Alt-F4, Win-key combos, ...).
- `install` rebuilds the keymap: it keeps the UI components' bindings, clears the keymap and binds
  them again with ours (`cx.clear_key_bindings()` then `cx.bind_keys`). The native menus read key
  equivalents from the keymap, so `refresh_menus` after it shows the new keys.
- Key contexts: plain keys (no Cmd/Ctrl; F-keys excepted) bind in `Workspace && !Input` and the
  editor says "Not while typing in a field"; Quit and Hide bind app-wide.
- Recording uses a keystroke interceptor (`cx.intercept_keystrokes`) that runs before action
  dispatch, so the pressed keys never trigger their current action. Esc stops recording.
- `workspace/shortcut_editor.rs`: the Settings pane (toolbar fixed above a scrolling list) and the
  read-only shortcuts sheet, built from the live bindings. The rows are drawn only while the
  Shortcuts pane is shown, so the other panes stay cheap during a live scan. (Until the panes
  landed this was a section at the end of Settings that started folded for the same reason.)
- The recorder notes when it took a keystroke, so Esc while recording stops only the recording
  even when focus is inside Settings (GPUI still calls the sheet's capture listener then).
- Tests: unit tests in `shortcuts.rs` and `prefs.rs` (merge and diff, conflicts, reset to the
  shipped set, import of an unversioned file with an unknown action and unreadable keys, contexts,
  display, settings round trip); `tests/ui/keyboard-shortcuts.txt` rebinds Filmstrip, checks the
  new keys toggle it and the old ones do nothing, the conflict prompt and Replace, Esc while
  recording, a system-reserved warning, search, reset one and reset all. The state text lists
  `shortcut ACTION: keys` and the installed GPUI `keymap ACTION: keys`.

## Follow-ups

- Hide Others moved to Ctrl-Opt-Cmd-H (it clashed with Histogram on Option-Cmd-H). Saved changes that
  moved or cleared the old Hide Others key still apply (`RENAMED` in `shortcuts.rs`); a unit test
  checks the shipped set has no conflicts.

- Tooltips still name fixed keys ("Preview (Cmd/Ctrl P)"); build them from the bindings.
- Import replaces the user's changes; offer merge.
- Multi-keystroke chords (`ctrl-k ctrl-s`) are not recorded; one keystroke per binding.
- Non-US layouts: keys are recorded as GPUI reports them; test with a German layout.
- A virtualized list (`uniform_list`) if the open Shortcuts pane ever slows a live scan; rows
  vary in height (conflict notes, the Replace prompt), so it needs fixed-height rows first.
- Offscreen UI cannot open the import/export file dialogs; import and export are unit-tested only.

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
