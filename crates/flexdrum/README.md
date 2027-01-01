# flexdrum

The Flexdrum desktop app, built with GPUI: one window with a filmstrip, a large viewer, docked
panels for scanning and adjustments, a Library view and a Tasks tab for the batch queue. Part
of [Flexdrum](../../README.md); [Features in detail](../../docs/features.md) lists what it does.

```sh
cargo run -p flexdrum -- --simulator          # the built-in 848 simulator, with a preview
cargo run -p flexdrum -- scan.fff             # open 3F or TIFF files
cargo run -p flexdrum --features gpui-fast    # on GPUI Fast instead of upstream GPUI
```

Settings, the library and the scan cache live in the platform config folder;
`FLEXDRUM_CONFIG_DIR` points the app somewhere else.

## Layout

| Path | What |
|---|---|
| `src/workspace/` | The window: `mod.rs` holds `Workspace`, and one file per area (viewer, filmstrip, panels and their sections, library, batch jobs, menus, shortcuts, `prefs/` for Settings) |
| `src/widgets/` | The app's controls (buttons, sliders, segmented controls, sheets, popovers) |
| `src/theme/`, `theme.rs`, `icons.rs` | Themes (built-in and user JSON themes, accent, text size, see [theming](../../docs/theming.md)) and Lucide icons |
| `src/platform/` | Everything OS-specific, the same functions on every OS. Nothing else checks the target OS. |
| `render.rs`, `tiles.rs`, `display.rs` | Rendering for the viewer: full-resolution tiles and the display color transform |
| `scan_cache.rs`, `memory_budget.rs` | What a scan needs to show, cached on disk, and the memory budget that unloads open scans |
| `batch.rs`, `joblog.rs`, `notify.rs` | The batch queue, its persistent log, and system notifications |
| `naming.rs`, `doc.rs`, `help.rs` | File naming, open documents, in-app help (`docs/help/`) |
| `perf.rs`, `performance.rs`, `diagnostics.rs`, `logging.rs` | Developer overlay, the performance profile, diagnostics bundles and logs |
| `src/bin/flexdrum-uitest.rs` | The offscreen UI test harness |

The scanner session, imaging, library and 3F code live in their own crates; this crate keeps
UI and wiring. Rules for code here (one path per job, thin `impl Workspace`, platform code behind
`platform/`) are in the repository's `CLAUDE.md`.

## UI tests

`flexdrum-uitest` opens the real window offscreen, plays a script of input events and writes
screenshots rendered on the GPU, so it works with the screen asleep or locked. Scripts are in
[`tests/ui/`](../../tests/ui/); the commands are documented at the top of
`src/bin/flexdrum-uitest.rs`.

```sh
just ui-test                      # every script (tools/ui-test.sh)
just ui-test tests/ui/crop-editing.txt
```

More: [theming](../../docs/theming.md), [developer options](../../docs/developer-options.md),
[performance notes](../../docs/perf/), [UI review](../../docs/design/ui-review-2026-12-06.md).

## License

GPL-3.0-or-later: see [LICENSE](../../LICENSE).
