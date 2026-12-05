# Display-off testability

Status: done-partly | Size: M | Group: Testing
Depends on: nothing; every UI item adds scripts here

## Goal

Everything in the app can be tested unattended with the display off or locked: real window,
scripted input, state assertions and GPU screenshots, against the simulator.

## Background

- `tools/ui-test.sh` and `crates/flexdrum/src/bin/flexdrum-uitest.rs`: offscreen window,
  commands `click`, `drag`, `move`, `scroll`, `keys`, `type`, `wait`, `idle`, `shot`, `state`,
  `sim`, `open`, `expect`, `echo`, and the element-addressed `click-id`, `scroll-to`,
  `expect-visible`, `drag-id`, `ids`; `# env:` lines per script; outputs to temp folders.
- Scripts: `tests/ui/batch-scan.txt`, `custom-holder.txt`, `review-fixes.txt`.
- Project rule: no `screencapture`, no posted CGEvents (project note "UI testing offscreen").
- Limits: window size fixed at launch; viewer canvas gestures (drawing and moving crops) still
  use raw coordinates, which is inherent to them.

## Implementation ideas

- Element-addressed commands (done): controls are tagged in the app with `tid("id", element)`
  (crates/flexdrum/src/workspace/testid.rs), which records the element's window bounds and its
  clip rectangle while drawing; with the `ui-test` feature off `tid` returns the element
  unchanged. `click-id ID [MODS]` scrolls the panel under the element into view, then clicks its
  center; `scroll-to`, `expect-visible`, `drag-id` (sliders) and `ids` (list what is drawn) round
  out the set. Ids are lower-case words joined by dashes (`film-bwpos`, `aspect-4-3`,
  `section-info`, `pref-file-names`); `segment` and `section_header` tag themselves. A new
  control that a script needs gets a `tid`; a script never needs a coordinate for it.
- `action NAME` to dispatch an action directly (tests behavior without menus).
- Structured state: `state --json` and `expect-json PATH VALUE` instead of substring matching.
- Screenshot comparison: `shot-compare PATH.png TOLERANCE` against committed references, used
  sparingly (theme and viewer), with an update flag.
- Simulator controls from scripts: `sim-holder CODE`, `sim-film NAME`, `sim-fault KIND`, instead
  of env vars only.
- Run all scripts in CI on macOS (GPU available on hosted runners, inferred; verify) and locally
  via `tools/ui-test.sh`.
- Rule for contributors: each UI feature lands with at least one script.

## How to test

- The harness tests itself: a script that exercises every command.

## Acceptance criteria

- Every roadmap UI item has at least one passing script; the suite runs in CI and locally with the
  display asleep.
