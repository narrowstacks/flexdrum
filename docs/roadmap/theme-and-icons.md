# Custom theme and icons

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: nothing

Implemented (2026-12-05): Lucide icons (`icons.rs`), custom neutral theme with brightness, accent and text size (`theme.rs`).

## Goal

A neutral, image-editor look that never tints how a picture is judged, with consistent custom
controls and a coherent icon set.

## Background

- Implementation: `crates/flexdrum/src/theme.rs` (neutral grays, Brightness Black/Dark/Medium/
  Light, Accent Amber/Blue/Green/Magenta/Graphite, TextSize, segmented controls, tool buttons) and
  `crates/flexdrum/src/icons.rs` (embedded icon assets).

## Follow-ups

- Verify that the canvas background behind the image is a true neutral gray in every brightness
  setting (measure the rendered color in a harness screenshot; R = G = B).
- Contrast check of text and accent on each brightness (WCAG AA for body text).
- App icon and document icon for `.fff` (with a QuickLook thumbnail later, see small-ideas).
- Icon license recorded in the repo if icons come from an icon set (for example Lucide, ISC).

## How to test

- Offscreen UI: `shot` each brightness/accent combination; a small script checks neutral canvas
  pixels and text contrast from the PNGs.

## Acceptance criteria

- No colored tint in any area adjacent to the image; all text meets AA contrast.
