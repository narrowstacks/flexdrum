# Native Mac menu bar (and menus elsewhere)

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: nothing

Implemented (2026-12-05): native menu bar with App, File, Edit, Scanner, Image, View, Window and Help menus rebuilt from state, keyboard shortcuts sheet.
On Windows and Linux the same menus show as a menu bar above the toolbar (#449).

## Goal

A complete native macOS menu bar with standard items and shortcuts, and every command reachable
from the window on Windows and Linux too.

## Background

- Implementation: `workspace/menus.rs` defines the actions and the menu bar ("On macOS the menus
  are the native menu bar; every item is also reachable from the window"), shortcuts table,
  `ShowShortcuts` sheet, Hide/Hide Others/Show All/Minimize/Zoom/Full Screen.

## Follow-ups

- Standard macOS items: Window menu with open documents, Help menu with search (macOS provides
  menu search when a Help menu exists), "Open Recent".
- Validate enabled/disabled state for every item (for example Paste Adjustments disabled with no
  clipboard; exists).
- Shortcuts follow platform conventions (Cmd on macOS, Ctrl elsewhere; `MOD` already does this);
  avoid conflicts with system shortcuts (Cmd-H, Cmd-M, Cmd-Q).

- User-editable shortcuts: see `custom-keyboard-shortcuts.md`.

## How to test

- Unit: every action has a menu entry or a documented reason not to; no duplicate shortcut.
- Offscreen UI: trigger each shortcut via `keys` and `expect` its effect (the harness drives
  actions, not the native menu itself).

## Acceptance criteria

- Every action appears in a menu with its shortcut; no two actions share a shortcut.
