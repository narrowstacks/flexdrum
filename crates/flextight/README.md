# flextight

A driver for Hasselblad/Imacon Flextight film scanners, reimplemented from FlexColor 4.8.13 and 4.0.3 for interoperability. Part of [Flexdrum](../../README.md);
the app, `flexctl` and the Python bindings all scan through it.

Status: the Flextight 848 scans with it over FireWire on Windows (the `scsiscan` backend), on
Linux and on macOS Big Sur (Apple's FireWire stack), including calibration, holder detection, previews,
final scans and the autofocus sweep. The ASFireWire path for macOS 26 and later and the other
models have not been run on hardware yet, except the Flextight Photo, which scans over SCSI on
Linux. The older SCSI scanners (Precision, Precision II and III, Progression and Progression III,
film only) and the 646, 343, 949, 2848 (film only), X1 and
X5 scan in their simulators. Nothing in this crate writes to scanner flash.

## Stable API

Programs outside Flexdrum should use `flextight::api` only. It and the items it re-exports
(`Error` and its classification, `Result`, `scanner::Observer`, `scanner::ScanInfo`,
`scanner::FirmwareState`, `holders::Detection`) follow semver.

```rust
use flextight::api::{self, Film, ScanSpec, Session, Window};

let devices = api::list_devices(false)?;          // true adds the simulator
let mut session = Session::open(&devices[0].id)?;
let caps = session.capabilities();
let spec = ScanSpec {
    window: Window::Normalized { left: 0.1, top: 0.1, right: 0.9, bottom: 0.9 },
    dpi: Some(caps.frames[0].dpis[1]),
    film: Film::Negative,
    ..ScanSpec::default()
};
let scan = session.scan(&spec, &mut ())?;          // linear 16-bit device RGB
```

Scans are linear, device RGB (no ICC profile), 14-bit samples shifted to 16. Negatives are
calibrated so open light lands at 90 % of full scale and a clear film base does not clip;
positives keep FlexColor's 106 %. A scan that fails after rows arrived returns them with the
error (`ScanError::partial`). `Error::kind` says whether to retry, reopen or power-cycle.

Every other module is public because Flexdrum's own crates use it, but it is internal and may
change in any release.

## Modules

| Module | What |
|---|---|
| `api` | The stable entry point above |
| `scanner` | Open, identify, calibrate, expose and scan; streaming acquisition |
| `discovery` | Lists Flextight targets from the transport |
| `model`, `frames`, `holders`, `optics` | Models, the frame table, holder code reading, lens zoom steps |
| `calibration`, `calib_cache`, `lines`, `pages` | Dark and white calibration, its reuse, line realignment and defective-column repair, the scanner's mode pages |
| `protocol1` (private) | The older SCSI scanners: their ten commands, scan path, flash and firmware start |
| `focus` | The autofocus sweep and focus measurement |
| `firmware` | Firmware and FPGA check and load, import from FlexColor's Mac or Windows installers |
| `cdb`, `sense`, `retry`, `state` | Commands, sense codes with what to do, bounded retries, session state |
| `sim` | A simulated scanner of each model but the RF, for tests and development, configured from `FLEXDRUM_SIM_*` |
| `trace`, `bringup` | SCSI trace record and replay, and the hardware bring-up kit |
| `usage`, `profiles` | The scanner's usage log, holder profiles |

The protocol notes behind it are in [`docs/re/`](../../docs/re/).

## Firmware

The scanner loads its firmware from the host at every power-on. This crate does not include it
(Hasselblad owns it); `firmware` imports it from the user's own FlexColor download.

## Tests

```sh
cargo test -p flextight          # runs against the simulator, no scanner needed
```

## License

MIT: see [LICENSE](LICENSE).

Hasselblad, Imacon, Flextight and FlexColor are trademarks of their respective owners. This crate
is not affiliated with, made by or endorsed by Hasselblad.
