# GPUI Fast vs upstream GPUI (2026-12-05)

gpui-kit 0.10 on `gpui-pre` 0.3.12 against its `gpui-fast` feature (gpui-fast 0.1.17). Built
with `--features gpui-fast`; the lockfile pins wgpu 30.0.1, which gpui-fast-wgpu requires.

## Method

`flexdrum-uitest` `bench` command, release build, 1440x900 offscreen window, 60 Hz pacing,
3 alternating runs per backend. `FLEXDRUM_BENCH_NATURAL=1` lets the platform frame callback
draw only when the window is dirty, as the real app does. Main-thread CPU per frame covers
input dispatch, render, layout and paint. Process CPU: 100% = one core.

```sh
cargo build --release -p flexdrum --features "ui-test gpui-fast" --bin flexdrum-uitest
FLEXDRUM_BENCH_NATURAL=1 target/release/flexdrum-uitest bench.txt
```

| Scenario | Upstream mean / p95 ms, CPU | GPUI Fast mean / p95 ms, CPU | Mean |
| --- | --- | --- | --- |
| Scroll holder list, 8 pt/frame | 7.42 / 9.28, 45% | 6.77 / 9.10, 41% | -9% |
| Scroll right panel, 8 pt/frame | 7.30 / 12.27, 44% | 7.08 / 9.31, 43% | -3% |
| Hover sweep, holder list | 4.42 / 13.87, 27% | 3.49 / 10.55, 21% | -21% |
| Hover sweep, right panel | 3.39 / 13.44, 21% | 2.68 / 10.39, 16% | -21% |
| Drag exposure slider | 27.1 / 35.2, 238% | 25.3 / 32.9, 247% | -7% |
| Idle, live preview | ~0 | ~0 | - |

Forcing a draw every frame (no `FLEXDRUM_BENCH_NATURAL`) shows what retention can do when the
`Workspace` entity did not change: 7.4 ms upstream vs 1.2 ms on GPUI Fast. With
`GPUI_VIEW_RETENTION=0` GPUI Fast is back to 6.9 ms, so nearly all of its gain is retained views.

## Why the gain is small here

Almost the whole UI is one view, `Workspace` (`impl Render` in `workspace/panels.rs`). Any
notify, or any scroll of a panel whose scroll state it reads, rebuilds all of it, so retention
has nothing to skip. Splitting the sidebar, right panel, filmstrip and viewer into their own
entities would let GPUI Fast reuse the untouched ones (and upstream's `.cached()` views too).

The exposure drag spends ~25 ms of main-thread time a frame on both backends, so it drops
frames no matter which GPUI is used; that work is in the app, not in GPUI.
