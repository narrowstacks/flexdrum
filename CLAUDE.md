# Flexdrum

Rust + GPUI rebuild of Hasselblad FlexColor for Flextight scanners. See `README.md` and `docs/roadmap/ROADMAP.md`.

## Feature parity

`docs/flexcolor-feature-parity.md` lists every FlexColor feature with Flexdrum's status and a Must/Should/Not needed class; update it when a feature lands.

## Checks

`just check` must pass before any commit: it runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and the UI text checks (`cargo test -p flexdrum --lib i18n`). Fix warnings, or use a targeted `#[allow(...)]` with a one-line reason. Run `just` to list the other recipes (tests, UI suite, bench, icons, release builds); each one wraps a `cargo` command or a script in `tools/`, and a new script gets a recipe.

## Changelog

A PR that changes what a person sees or does adds an entry under `## [Unreleased]` in `CHANGELOG.md`: one plain sentence for users, with the issue link. Leave out changes nobody using the app can notice (refactors, tests, CI, release tooling, dependency bumps with no visible effect). When several PRs land together, one changelog PR after them avoids conflicts.

## User docs

The help topics in `docs/help/` are the user docs for both the app's help panel and the website's `/docs`. A PR that changes what a person sees or does updates its topic. See `docs/agents/help.md`.

## Screenshots

A PR that changes what the app looks like shows it in the PR body: before and after for a change, after for something new. An issue that reports a visual bug or proposes a visual change has a screenshot of how it looks now (and a mockup or prototype shot for a proposal where one is possible). If you cannot make one, say why in the PR or issue. Upload them with `gh --attach` (the `github-attach` skill in `.claude/skills/`); how to make them, and the fallback for cloud sessions: `docs/agents/screenshots.md`.

## UI text (ASD-STE100)

All user-facing English (labels, tooltips, info cards, notes, status lines, errors, notifications, help pages) follows ASD-STE100 Simplified Technical English and `docs/style/ui-text.md`: the STE sentence rules, the Flexdrum word list, and the placement rules (label, inline note, tooltip, info card, help). New or changed strings that do not follow it are not merged. Write new strings straight into `en-US` Fluent messages and keep the `cargo test` UI text checks green; an exception needs a `# ste-ignore: <reason>` comment.

## Code rules (from the 2026-12-07 architecture review, #229 to #237)

- One path per job: before writing an export, naming, develop or render helper, search for the existing one (app, `flexctl` and batch share it). Exports go through one path that links, records and verifies.
- Compute once and pass it down: the time, ICC transforms, LUTs and developed tiles. Cache by key; never redo work just to get a by-product.
- Keep `impl Workspace` thin: put rules in plain functions or modules that test without GPUI.
- Platform code lives behind `platform/` with the same functions on every OS; no `target_os` checks elsewhere. The app crate cannot be checked for Windows from macOS, so keep Windows-only code small and self-contained; `just check-platform` (`tools/check-platform.sh`) type-checks `platform/` for Windows and Linux. Labels and key choices read `platform::MAC`.
- UI text goes in `crates/flexdrum/i18n/en-US/flexdrum.ftl` and is read with `t!`; never persist, compare or match on display text. See `docs/agents/i18n.md`.
- Shared imaging helpers (percentile, median, luma, 8-bit conversion, blur) live in one module.

## Frame budget

- UI work gets at most 6 ms of main-thread time per frame (165 Hz displays), and less where it can. Optimize and test every UI change against it: `just bench <script>` (`flexdrum-uitest bench` on a release build with `FLEXDRUM_BENCH_NATURAL=1`, see `docs/perf/`), median and p95.
- A slow image never slows the UI: develop, render, histogram, thumbnail and texture work runs off the main thread or is cached by key, and the UI keeps its frame rate while it runs.
- Notify only what changed: a change that only the viewer shows uses `notify_viewer`, not `cx.notify()` on `Workspace`. Animations go in small cached views of their own, never inside `Workspace` or a region.

## Parallel work

- Several PRs land together: keep edits to shared files (`menus.rs`, `shortcuts.rs`, `prefs/model.rs`, `workspace/mod.rs`) small and additive. Do not hand-edit the parity doc's Summary counts beyond your own rows; they are recounted when PRs land.
- Never `git stash` (stashes are shared across worktrees); commit WIP instead.
- Claim your work and check for an existing or planned equivalent before building anything new: see `docs/agents/parallel-work.md`.

## Agent skills

### Issue tracker

Issues live in GitHub Issues for narrowstacks/flexdrum (via `gh`). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role vocabulary (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Topic labels

Label every issue and PR by area, goal and platform (`area: imaging`, `goal: feature parity`, `needs hardware`, ...). See `docs/agents/labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
