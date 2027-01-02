# Code layout

Where things are in this repository. Each crate has its own README.

| Crate | What | License |
|---|---|---|
| [`flexdrum`](../crates/flexdrum/README.md) | The GPUI desktop app and its offscreen UI test harness | GPL |
| [`flexctl`](../crates/flexctl/README.md) | The command line tool and scanner host ([docs](cli.md)) | GPL |
| [`flexdrum-imaging`](../crates/flexdrum-imaging/README.md) | Correction engines, developing and saving scan documents, color management, exports | GPL |
| [`flexdrum-library`](../crates/flexdrum-library/README.md) | The scan library in SQLite, the one export path, fixity and statistics | GPL |
| [`flexdrum-host`](../crates/flexdrum-host) | The menu bar and tray program of Share this scanner: runs the scanner host without the app (macOS 10.13 and later, no GPUI) | GPL |
| [`flexdrum-session`](../crates/flexdrum-session/README.md) | The scanner session worker and the network scanner host | GPL |
| [`flexdrum-acquisition`](../crates/flexdrum-acquisition/README.md) | Turns a finished acquisition into a scan document; shared by the app and `flexctl` | GPL |
| [`flexdrum-quicklook`](../crates/flexdrum-quicklook/README.md) | Finder thumbnails and Quick Look previews for 3F files | GPL |
| [`flextight`](../crates/flextight/README.md) | Scanner driver: models, frames and holders, calibration, focus, firmware, scan planning, simulator | MIT |
| [`flextight-transport`](../crates/flextight-transport/README.md) | SCSI transport per OS (macOS SCSITask, Linux SG_IO, Windows scsiscan) | MIT |
| [`flextight-remote`](../crates/flextight-remote/README.md) | Network scanning client: protocol, connection, LAN discovery, pairing | MIT |
| [`flextight-py`](../crates/flextight-py/README.md) | Python bindings for the driver, local and through a scanner host | MIT |
| [`fff-format`](../crates/fff-format/README.md) | 3F files: TIFF/BigTIFF I/O, the 3F container, FlexColor settings | MIT |
| [`flexdrum-pool`](../crates/flexdrum-pool/README.md) | The one bounded worker pool every image kernel runs on | MIT |

| Folder | What |
|---|---|
| `docs/re` | Notes on how FlexColor and the scanners work, from reverse engineering for interoperability |
| `docs/roadmap` | Planned work, one file per item, indexed in [ROADMAP.md](roadmap/ROADMAP.md) |
| `docs/hardware` | Hardware bring-up session plans |
| `docs/perf`, `docs/research` | Performance measurements and research notes |
| `docs/help` | The user guides: the app's Help panel and the website's `/docs` read these files |
| `integrations/streamdeck` | The Stream Deck plugin (TypeScript), which uses the app's [control connection](control-protocol.md) |
| `examples/scripts` | Shell and Python scripts that use `flexctl` ([guide](cli-examples.md)) |
| `tests/ui` | Scripts for the offscreen UI tests |
| `tools` | Build, test and release scripts (run through the `justfile`); `tools/re` holds the local reverse-engineering tools |

The original FlexColor installers and anything extracted from them stay local in git-ignored
folders (`vendor/`, `re/`). They are never committed.

## Licenses

The Flexdrum app and its image, library and command-line crates are licensed under the GNU
General Public License, version 3 or later: see [LICENSE](../LICENSE).

The scanner and file format crates are MIT licensed so other tools can reuse them: `flextight`
(Flextight protocol, calibration, firmware import), its Python bindings (`flextight-py`),
`flextight-transport` (SCSI and FireWire transports), `flextight-remote` (the network scanning
client: protocol, connection, discovery, pairing) and `fff-format` (reading and writing
FlexColor 3F files: TIFF/BigTIFF, previews, FlexColor settings), with the worker pool it uses
(`flexdrum-pool`). See [LICENSE-MIT](../LICENSE-MIT) and the `LICENSE` file in each crate.
