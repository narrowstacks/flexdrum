# Collapsible side panels and empty states

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: theme-and-icons

Implemented (2026-12-05): collapsible left/right panels, filmstrip and panel sections (remembered), empty states with actions.

## Goal

Let the image take the whole window when wanted (collapse left/right panels and filmstrip), and
make every empty area say what to do next with a button that does it.

## Background

- Implementation: `ToggleLeftPanel`, `ToggleRightPanel`, `ToggleFilmstrip`, collapsed sections
  remembered in settings (`prefs.rs`), panel visibility in Preferences.

## Follow-ups

- Empty states: no scanner ("Find scanners", "Use simulator", "Open files"), scanner but no
  preview ("Preview" with the detected holder), preview but no crop ("Draw a crop" or "Auto
  crop"), empty filmstrip ("Open 3F or TIFF").
- Tab/Shift-Tab style shortcut to hide all panels (editor convention), restored on second press.
- Panel widths draggable and remembered; minimum window size that keeps controls usable
  (test at small `--size` in the harness).

## How to test

- Offscreen UI: launch with no scanner, `expect` the empty-state buttons, click "Use simulator";
  toggle panels and `shot` at `--size 1024x700`.

## Acceptance criteria

- Every empty state has a primary action; collapsing panels never loses their state.
