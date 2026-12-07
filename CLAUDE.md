# Flexdrum

Rust + GPUI rebuild of Hasselblad FlexColor for Flextight scanners. See `README.md` and `docs/roadmap/ROADMAP.md`.

## Feature parity

`docs/flexcolor-feature-parity.md` lists every FlexColor feature with Flexdrum's status and a Must/Should/Not needed class; update it when a feature lands.

## Checks

`cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` must both be clean before any commit. Fix warnings, or use a targeted `#[allow(...)]` with a one-line reason.

## Agent skills

### Issue tracker

Issues live in GitHub Issues for narrowstacks/flexdrum (via `gh`). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role vocabulary (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Topic labels

Label every issue and PR by area, goal and platform (`area: imaging`, `goal: feature parity`, `needs hardware`, ...). See `docs/agents/labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
