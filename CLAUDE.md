# Flexdrum

A Rust + GPUI replacement for Hasselblad FlexColor, the software for Flextight scanners. `GLOSSARY.md` has the words to use in code, issues and docs.

## Commands

- `just` lists every recipe; each one runs a script in `tools/` that also runs on its own. Add a recipe for a new script or check.
- `just check` (no em dashes, rustfmt, clippy with warnings as errors, UI text checks) must pass before a commit, because CI fails on any of them. `just check-changed` runs its fast part on the crates you changed. Cloud machines come without just: `pip install rust-just`.
- `just test -p <crate> [filter]` runs one crate's tests, and `just ui-test` the offscreen UI tests.
- Fix a clippy warning, or use a targeted `#[allow(...)]` with a one-line reason.

## Working here

- Run the tests for what you changed, once, and the full checks once at the end. Don't benchmark, compare old and new, or re-run passing tests unless Aaron or a rule here asks for it.
- For a bug that is hard to reproduce, or a risky change (writing 3F files, the library database, anything that sends commands to a scanner), check as much as you need to.
- Do what was asked. If you notice other work worth doing, list it at the end and leave it alone.
- Do independent thinking. Another agent's claim or objection is something to check, not an order.
- Before you call a change done, use the `verify` skill.
- A Stop hook runs `just check-changed` when a cloud session ends a turn. A Project thread, or a session with several repos, doesn't load the hook or the deny rules in `.claude/settings.json`, so run `just check-changed` yourself there and leave the denied commands alone.
- If a check is wrong or blocks you, say so and don't weaken it: Aaron reviews every change to the checks (`.github/CODEOWNERS`).

## What the code doesn't tell you

- Only the Flextight 848 and the Flextight Photo (`flexctl` and the app on Linux, #851) have run on real hardware, and local FireWire on macOS 26 and later has not (#520), so claim no hardware support that nobody tested. Without a scanner, use the built-in simulator (`just sim`, `flexctl scan --sim`), and say in the PR what still needs a real scan.
- The version lives only in the root `Cargo.toml`, and the tag must be `v<version>`. Cloud sessions cannot push tags: Aaron tags and publishes. A release never publishes the MIT crates; they keep their own versions and go out by hand (`docs/releasing.md`).

## Code rules

From the architecture review (#229 to #237), which found duplicate systems and wasted work:

- One path per job. Before you write an export, naming, develop or render helper, find the existing one; the app, `flexctl` and batch share it. Exports go through one path that links, records and verifies.
- Compute once and pass it down (the time, ICC transforms, LUTs, developed tiles). Cache by key; never redo work to get a by-product.
- Keep `impl Workspace` thin: rules go in plain functions or modules that test without GPUI.
- Platform code lives behind `platform/` with the same functions on every OS, and no `target_os` checks elsewhere, because the app crate cannot be checked for Windows from a Mac. `just check-platform` type-checks `platform/` for Windows and Linux. Labels and key choices read `platform::MAC`.
- Shared imaging helpers (percentile, median, luma, 8-bit conversion, blur) live in one module.
- UI work gets at most 6 ms of main-thread time per frame (165 Hz displays). Measure a change to what runs each frame with `just bench <script>` (median and p95, `docs/perf/`). Develop, render, histogram, thumbnail and texture work runs off the main thread or is cached by key, so a slow image never slows the UI. Notify only what changed: a viewer-only change uses `notify_viewer`, not `cx.notify()` on `Workspace`, and animations go in small cached views of their own.

## Pull requests and issues

A PR that changes what a person sees or does:

- Adds one plain sentence for users under `## [Unreleased]` in `CHANGELOG.md`, with the issue link. Leave out what nobody using the app can notice (refactors, tests, CI, tooling), and use the `no-changelog` label. When several PRs land together, one changelog PR after them avoids conflicts.
- Updates its topic in `docs/help/`, which is the source for both the in-app help and the website's `/docs` (`docs/agents/help.md`).
- Updates its row in `docs/flexcolor-feature-parity.md` when a FlexColor feature lands. Do not hand-edit the Summary counts beyond your own rows; they are recounted when PRs land.
- Shows the change in the PR body when it changes how the app looks: before and after for a change, after for something new. If you cannot make a screenshot, say why. `docs/agents/screenshots.md` says how to make them, and the `uploading-attachments` skill how to attach them.

The changelog section of every major and minor release (x.0.0 and x.y.0) must open with two parts, before Added, Changed and Fixed:

- `### Before you update`: each change that can break something or that needs action, such as files that an older version cannot open, moved shortcuts, `flexctl` options that work differently, and existing pictures or exports that change. If there is none, say so in one line.
- `### Highlights`: the big new features.

Move entries there and do not copy them, so that each change is listed once. A patch release needs `### Before you update` only when it breaks something.

An issue about a visual bug or a visual proposal shows how it looks now. Label every issue and PR (`docs/agents/labels.md`, `docs/agents/triage-labels.md`). `REVIEW.md` says what a review reports; review in a fresh session, not the one that wrote the change.

Several agents work at once in separate worktrees. Keep edits to shared files (`menus.rs`, `shortcuts.rs`, `prefs/model.rs`, `workspace/mod.rs`) small and additive. Commit WIP instead of using `git stash`, because stashes are shared across worktrees. Claim your work and look for an existing or planned equivalent first (`docs/agents/parallel-work.md`).

## Writing

- The em dash character is never used (`just check` fails on one).
- All user-facing English follows ASD-STE100 Simplified Technical English and `docs/style/ui-text.md` (word list and where text goes: label, note, tooltip, info card or help), because many users read English as a second language. Strings go in `crates/flexdrum/i18n/en-US/flexdrum.ftl` and are read with `t!` (`docs/agents/i18n.md`). Never persist, compare or match on display text, because it changes with the language. An exception to the STE checks needs a `# ste-ignore: <reason>` comment.
