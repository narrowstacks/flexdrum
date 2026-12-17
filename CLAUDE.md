# Flexdrum

A Rust + GPUI replacement for Hasselblad FlexColor, the software for Flextight scanners.

## Checks

`just check` (rustfmt, clippy with warnings as errors, UI text checks) must pass before a commit, because CI fails on any of them. Fix a warning, or use a targeted `#[allow(...)]` with a one-line reason. In cloud sessions a Stop hook (`.claude/hooks/stop-checks.sh`) runs the fast part on the crates you changed and sends you back on a failure. If a check is wrong or blocks you, say so; do not weaken it, because Aaron reviews every change to the checks (`.github/CODEOWNERS`).

## Hardware

Only the Flextight 848 has run on real hardware, and local FireWire on macOS 26 and later has not (#520). Cloud sessions have no scanner: use the built-in simulator (`just sim`, `flexctl scan --sim`), and say in the PR what still needs a real scan. Never claim hardware support that nobody tested.

## Releases

The version lives only in the root `Cargo.toml`, and the tag must be `v<version>`. Cloud sessions cannot push tags: Aaron tags and publishes. A release never publishes the MIT crates; they keep their own versions and go out by hand (`docs/releasing.md`).

## Every PR that changes what a person sees or does

- Adds one plain sentence for users under `## [Unreleased]` in `CHANGELOG.md`, with the issue link. Leave out what nobody using the app can notice (refactors, tests, CI, tooling). When several PRs land together, one changelog PR after them avoids conflicts.
- Updates its topic in `docs/help/`, which is the source for both the in-app help and the website's `/docs` (`docs/agents/help.md`).
- Updates its row in `docs/flexcolor-feature-parity.md` when a FlexColor feature lands. Do not hand-edit the Summary counts beyond your own rows; they are recounted when PRs land.
- Shows the change in the PR body when it changes how the app looks: before and after for a change, after for something new. An issue about a visual bug or a visual proposal shows how it looks now. If you cannot make a screenshot, say why. How to make and attach them, including from a cloud session: `docs/agents/screenshots.md`.

## UI text

All user-facing English follows ASD-STE100 Simplified Technical English and `docs/style/ui-text.md` (word list and where text goes: label, note, tooltip, info card or help), because many users read English as a second language. Strings go in `crates/flexdrum/i18n/en-US/flexdrum.ftl` and are read with `t!`. Never persist, compare or match on display text, because it changes with the language. An exception to the STE checks needs a `# ste-ignore: <reason>` comment.

## Code rules

From the architecture review (#229 to #237), which found duplicate systems and wasted work:

- One path per job. Before you write an export, naming, develop or render helper, find the existing one; the app, `flexctl` and batch share it. Exports go through one path that links, records and verifies.
- Compute once and pass it down (the time, ICC transforms, LUTs, developed tiles). Cache by key; never redo work to get a by-product.
- Keep `impl Workspace` thin: rules go in plain functions or modules that test without GPUI.
- Platform code lives behind `platform/` with the same functions on every OS, and no `target_os` checks elsewhere, because the app crate cannot be checked for Windows from a Mac. `just check-platform` type-checks `platform/` for Windows and Linux. Labels and key choices read `platform::MAC`.
- Shared imaging helpers (percentile, median, luma, 8-bit conversion, blur) live in one module.

## Frame budget

UI work gets at most 6 ms of main-thread time per frame (165 Hz displays). Measure UI changes with `just bench <script>` (median and p95, `docs/perf/`). Develop, render, histogram, thumbnail and texture work runs off the main thread or is cached by key, so a slow image never slows the UI. Notify only what changed: a viewer-only change uses `notify_viewer`, not `cx.notify()` on `Workspace`, and animations go in small cached views of their own.

## Parallel work

Several agents work at once in separate worktrees. Keep edits to shared files (`menus.rs`, `shortcuts.rs`, `prefs/model.rs`, `workspace/mod.rs`) small and additive. Never `git stash`: stashes are shared across worktrees, so commit WIP instead. Claim your work and look for an existing or planned equivalent first (`docs/agents/parallel-work.md`).

## Agent docs

`docs/agents/` covers the issue tracker, triage and topic labels (label every issue and PR), i18n, help and domain docs (`GLOSSARY.md`, `docs/adr/`).
