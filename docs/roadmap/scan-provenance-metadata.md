# Scan provenance metadata

Status: done-partly | Size: S | Group: Files and formats
Depends on: hardware-bring-up-848 for real values

Implemented (2026-12-05): `Provenance` v1 block (`crates/flexdrum-imaging/src/provenance.rs`) stored in
the Flexdrum metadata under `extra["Provenance"]`, like `FlexdrumGrayMix`. The strict FlexColor save
drops the whole Flexdrum block, so strict files are byte-identical with or without it. Recorded:
optical dpi, take, take-1 dpi, field width, integration time, shutter, white target, frame name and
code, scanner name, serial, firmware revision (inquiry, e.g. R185), calibration reused/age/taken,
crop in cm, scan time, software name and version. `focus_offset` holds the steps autofocus moved
the lens (empty when it did not run). `ScanInfo` carries the driver facts; `flexctl inspect` prints the block.
TIFF exports write Software and the block as JSON in ImageDescription (standard tag, no XMP
packet needed, readable by exiftool). The serial is left out of exports.

### Follow-ups

- Done: Info section in the adjustments panel (collapsed by default, `workspace/info.rs`) and the
  Settings toggle "Include scanner serial in saved 3F files" (default on; off leaves the serial out
  of the 3F metadata and provenance of new scans).
- Info section could offer copy to clipboard and show times in local time (UTC today).
- Firmware versions of the main and CCD FPGAs, dark std dev, gains mean, aperture, passes and
  exposures, focus offset (need hardware or driver work); crop source Manual or Auto.
- XMP packet and DNG tags when DNG output lands.
- Imported TIFFs carry no provenance.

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
