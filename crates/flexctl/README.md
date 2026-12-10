# flexctl

Flexdrum's command line tool: scan with a Flextight, convert and inspect 3F files, manage rolls
and the scan library, and analyze scans. It does what the app does, without a window, and
shares the app's code and settings, so a scan or export from `flexctl` matches one from the app.
Part of [Flexdrum](../../README.md).

```sh
cargo run -p flexctl -- --help
cargo run -p flexctl -- scan --sim --frame 60x60 --dpi 1600 -o scan.fff
```

Every hardware command takes `--sim` to use the built-in simulated 848, which scans the file in
`$FLEXDRUM_SIM_IMAGE` (a 3F or TIFF) when set, else a test chart.

| Group | Commands |
|---|---|
| Scanner | `list`, `info`, `capabilities`, `load-fpga`, `frames`, `plan`, `scan`, `preview`, `check-focus`, `firmware`, `bringup`, `serve` |
| Files | `convert`, `inspect`, `profile`, `export-info`, `update-export` |
| Analysis | `detect`, `dx`, `focus`, `negative`, `match`, `build-profile` |
| Rolls and library | `roll`, `names`, `library`, `contact-sheet`, `stats` |

`flexctl serve` is the scanner host for network scanning: it runs the scanner on one machine
for the app or the Python bindings on another. Its x86_64 macOS build targets macOS 10.13, so it
runs on FireWire-era Intel Macs.

Output is text by default; most commands that report something take `--json`. Exit codes
and output streams are stable for scripts. The full reference is [`docs/cli.md`](../../docs/cli.md), with worked scripts in
[`docs/cli-examples.md`](../../docs/cli-examples.md) and
[`examples/scripts`](../../examples/scripts).

## Tests

```sh
cargo test -p flexctl
```

## License

GPL-3.0-or-later: see [LICENSE](../../LICENSE).
