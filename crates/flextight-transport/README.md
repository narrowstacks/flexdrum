# flextight-transport

Sends SCSI commands to a Flextight scanner, one backend per OS. Everything above this crate
speaks CDBs. Part of [Flexdrum](../../README.md); the `flextight` driver is its only user.

| OS | Backend |
|---|---|
| macOS | IOKit `SCSITaskDeviceInterface`, the API FlexColor itself used. On macOS 26 and later FireWire scanners need the ASFireWire driver; older Intel Macs use Apple's own FireWire stack. |
| Linux | `SG_IO` on `/dev/sg*` (firewire-sbp2 or a SCSI host adapter) |
| Windows | The still-image class driver's `\\.\ScannerN` (`IOCTL_SCSISCAN_CMD`), as Windows FlexColor 4.8.9.1 opens it. The scanner must be bound to `scsiscan` with Hasselblad's INF. |

## API

```rust
use std::time::Duration;
use flextight_transport::{enumerate, open, DataPhase};

let device = enumerate()?.into_iter().find(|d| d.product.contains("Flextight")).unwrap();
let mut scsi = open(&device)?;
let mut inquiry = [0u8; 36];
scsi.execute(&[0x12, 0, 0, 0, 36, 0], DataPhase::In(&mut inquiry), Duration::from_secs(10))?;
```

Errors carry the scanner's fixed-format sense data (`Sense`), including FlexColor's 16-bit code
for it. Windows' `scsiscan` cannot cancel a command the scanner never answers: the backend
times out, marks the device wedged and says to power-cycle the scanner.

The Windows backend, the Linux backend (`SG_IO` on `/dev/sg*`) and the macOS backend on Apple's
FireWire stack (a Big Sur era iMac) have scanned with a real 848. The ASFireWire path has not run
on hardware yet.

A parallel SCSI bus does not report a scanner that is turned on after the computer. On Linux,
`rescan()` asks the kernel to search those buses again. That needs root, the helper and the polkit
policy that Flexdrum's `.deb` and `packaging/linux/scanner-access.sh` install, or a password (`Prompt`).

## License

MIT: see [LICENSE](LICENSE). Hasselblad, Imacon, Flextight and FlexColor are trademarks of
their respective owners; this crate is not affiliated with or endorsed by Hasselblad.
