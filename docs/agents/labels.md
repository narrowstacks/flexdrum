# Topic labels

Issues and PRs carry triage labels (`docs/agents/triage-labels.md`) plus topic labels from the groups below. Apply every label that fits: usually one or two `area:` labels, a `goal:` label when the work is user-visible, and any platform or cross-cutting label.

## Area

| Label | Covers |
| --- | --- |
| `area: driver` | `flextight`: scanner protocol, scan planning, calibration, holders |
| `area: transport` | SCSI transport per OS (ASFireWire on macOS, Linux, Windows) |
| `area: firmware` | Firmware import, upload gate and onboarding |
| `area: imaging` | Develop pipeline, film engines, density, dust, sharpening |
| `area: color` | ICC color management, display profiles, output spaces |
| `area: ui` | The GPUI app: workspace, panels, viewer, shortcuts, themes |
| `area: cli` | `flexctl` |
| `area: file formats` | `fff-format`: 3F, TIFF, DNG reading and writing |
| `area: library` | Rolls, catalog, history and the library database |
| `area: network` | Network scanning: the scanner host, discovery and pairing |
| `area: performance` | Speed and memory work (with `performance`) |
| `area: docs` | Help topics, READMEs and developer docs |
| `area: ci` | GitHub Actions workflows |
| `area: release` | Packaging, signing, updates and the release scripts |
| `area: tooling` | The `justfile`, `tools/` and the Claude Code setup |

## Goal

| Label | Covers |
| --- | --- |
| `goal: feature parity` | Matches a FlexColor feature (`docs/flexcolor-feature-parity.md`) |
| `goal: beyond parity` | Goes past FlexColor (modern engines, library, roadmap proposals) |
| `goal: usability` | Easier or clearer to use |
| `goal: workflow` | Fewer steps for a job people repeat |
| `goal: release` | Needed for a release |
| `compatibility` | 3F/FlexColor file round trips and interop with other software |

## Platform

`platform: macos` (including the universal arm64 + x86_64 build), `platform: windows`, `platform: linux`.

## Cross-cutting

| Label | Covers |
| --- | --- |
| `performance` | Speed, memory or main-thread cost |
| `architecture` | Refactors and module design with no user-visible change |
| `testing` | Unit, golden and offscreen UI tests and the harness |
| `needs hardware` | Can only be built or verified with a real Flextight connected |
| `simulator` | The built-in Flextight 848 simulator |
| `no-changelog` | A PR that needs no `CHANGELOG.md` entry (tooling, refactor, tests, CI) |

Apply with `gh issue edit <n> --add-label "area: imaging"` or `gh pr edit <n> --add-label ...`.
