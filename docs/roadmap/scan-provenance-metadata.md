# Scan provenance metadata (Proposed)

Status: Proposed | Size: S | Group: Files and formats
Depends on: hardware-bring-up-848 for real values

## Goal

Record everything needed to understand or reproduce a scan inside the file: optical dpi, take,
integration time, shutter, focus offset, calibration target and stats, firmware versions, holder
code, detected crops and the software version.

## Background

- FlexColor's `CSourceInfo` (tag 0xB4C7) stores device type, model, dark std dev, date, scan ppi,
  frame, app version and serial only (`docs/re/3f-format.md` §8, §14).
- The driver already returns `ScanInfo { plan, integration_time, shutter }` per scan
  (`crates/flextight/src/scanner.rs`), and Flexdrum flavor has a `Flexdrum` plist key.
- Resize level and hidden upsampling were invisible to FlexColor users
  (`docs/resolution-and-improvements.md` item 2).

## Implementation ideas

- `ScanMetadata.Provenance = { optical_dpi, take, take_one_dpi, zoom_field_cm, integration,
  shutter, focus_offset, white_target, dark_std_dev, gains_mean, firmware: {os, main_fpga,
  ccd_fpga}, holder_code, aperture, crop_source: Manual|Auto{confidence}, app_version,
  passes, exposures }` in `settings.rs`.
- Show it in an "Info" panel and print with `flexctl inspect`.
- TIFF/DNG exports: write the essentials as XMP (`xmp:CreatorTool`, `tiff:Make/Model`, a custom
  namespace for the rest).

## Open questions and risks

- Serial numbers identify the owner's unit; add a preference to omit serials from exports.

## How to test

- Unit: round trip through save/open; strict flavor must not contain it.
- Simulator scan: provenance fields filled and plausible.

## Acceptance criteria

- Every Flexdrum-flavor scan carries provenance; strict files are unchanged.
