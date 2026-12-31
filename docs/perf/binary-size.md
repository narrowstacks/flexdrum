# Size of the installed app

The release scripts build with the `dist` profile (root `Cargo.toml`). `cargo build --release`, `just bench` and the
dev builds keep the `release` profile, which links faster.

`dist` differs from `release` in four ways: full link-time optimization in one codegen unit, `opt-level = "s"` for
everything except the listed crates, no symbol names in what ships (they go to a separate file, `docs/releasing.md`), and `-dead_strip` for the Quick Look extensions (`swiftc` does not
pass it; `rustc` always does).

## Size

Measured 2026-12-31 on GitHub runners, before stripping where noted. MB (10^6 bytes), one architecture.

| Build | macOS `flexdrum` | macOS `flexctl` | Windows `flexdrum` | Windows `flexctl` | Linux `flexdrum` | Linux `flexctl` |
|---|---|---|---|---|---|---|
| `release` (thin LTO, symbols kept) | 97.1 | 57.2 | 90.9 | 51.0 | 145.6 | 69.7 |
| ... stripped | 71.2 | 43.0 | 90.9 | 51.0 | 106.5 | 51.4 |
| Full LTO, one unit, stripped | 59.7 | 37.8 | 86.3 | 50.5 | 90.9 | 46.5 |
| ... and `opt-level = "s"` (about `dist`) | 50.2 | 33.4 | 66.6 | 42.4 | 70.9 | 40.0 |
| Full LTO, `panic = "abort"`, stripped | 50.8 | 33.4 | 60.3 | 38.8 | 82.0 | 43.4 |

The last two rows kept `tract-core`, `tract-data`, `tract-hir` and `ndarray` at level 3; `dist` does not, so it is a
little smaller. Windows keeps its symbols in a separate file, so stripping changes nothing there. A Quick Look extension
went from 2.8 to 0.9 MB.

`panic = "abort"` is not used: `flexdrum-pool` and the Quick Look extensions catch panics, so a failure in one picture
would close the app.

## Speed

Linux, 4 cores, `release` against `dist` without the strip, runs alternated, median of three.

- UI (`tools/bench` viewer, edit and pan): between 6 % faster and 9 % slower per frame. That is at
  most 0.2 ms, or 0.4 ms for an exposure drag, which develops the picture in the same step here.
- Exports of a 3200 dpi 6x6 negative with `flexctl convert`: JPEG 2.85 to 3.00 s, TIFF 5.86 to 6.10 s, PNG 6.73 to
  7.18 s. The files are identical.
- The AI models (dust, rotation): the same time and the same result. Their matrix kernels (`tract-linalg`) are at level 3.

## What is left

- `flexctl` in the Mac app and the Linux and Windows packages repeats most of the app's code.
- The Mac app holds both architectures, so half of it is never used on one Mac.
- The AI models' runtime (`tract` and the crates it uses) is at least 15 MB of the 106 MB Linux app
  before these changes.
