# flexdrum-acquisition

The one place a scanner's `flextight::scanner::ScanInfo` becomes the imaging crate's
`ScanDetails`, and a received scan becomes its document (`finish_scan`). Part of
[Flexdrum](../../README.md).

`flexdrum-imaging` cannot see `flextight` types, and the scanner crates must not depend on
imaging, so the app and `flexctl` share this thin crate instead of each copying the mapping.

| Item | What |
|---|---|
| `finish_scan` | A finished acquisition to a scan document, with its setting and provenance |
| `FramePlan`, `ScanLook` | What the scan was planned as and how it should develop |
| `report` | What a scanner says about itself (identity, FPGAs, optics, usage, service state, firmware to load): `flexctl info` prints it, the app's scanner settings show it |
| `usage_date` | A local date for the scanner's service interval |

The scanner serial is left out of the metadata unless asked for.

## License

GPL-3.0-or-later: see [LICENSE](../../LICENSE).
