# Custom theme and icons

Status: done (follow-ups listed) | Size: S | Group: UI and workflow
Depends on: nothing

Implemented (2026-12-05): Lucide icons (`icons.rs`), custom neutral theme with brightness, accent and text size (`theme.rs`).

Theming data model (2026-12-06): themes are plain data (`theme/model.rs`); the four built-in themes
(`theme/builtin.rs`) and user JSON themes from the config folder (`theme/user_themes.rs`,
docs/theming.md) share it. More accents plus a System accent that follows macOS, text on the accent
picked by contrast, neutral slider and checkbox fills, center-filled bipolar sliders, named text
roles with tabular figures for values (`theme/type_scale.rs`), radii 6 and 10, and a viewer
surround setting (Black, Dark gray, 18% gray) apart from the UI theme. A unit test checks text and
text-on-accent contrast for every built-in theme and accent.

## Goal

A neutral, image-editor look that never tints how a picture is judged, with consistent custom
controls and a coherent icon set.

## Background

- Implementation: `crates/flexdrum/src/theme.rs` (neutral grays, Brightness Black/Dark/Medium/
  Light, Accent Amber/Blue/Green/Magenta/Graphite, TextSize, segmented controls, tool buttons) and
  `crates/flexdrum/src/icons.rs` (embedded icon assets).

## Follow-ups

- Verify that the canvas background behind the image is a true neutral gray in every brightness
  setting (measure the rendered color in a harness screenshot; R = G = B). The viewer surround
  colors are R = G = B by construction.
- App icon and document icon for `.fff` (with a QuickLook thumbnail later, see small-ideas).
- Icon license recorded in the repo if icons come from an icon set (for example Lucide, ISC).

## How to test

- Offscreen UI: `shot` each brightness/accent combination; a small script checks neutral canvas
  pixels and text contrast from the PNGs.

## Acceptance criteria

- No colored tint in any area adjacent to the image; all text meets AA contrast.
