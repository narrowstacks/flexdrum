# Roadmap

What the rebuild does today and what is planned. The goal is better scanning on current machines,
not a pixel-for-pixel clone, but FlexColor's own pipeline and 3F files stay fully supported.

## Working now (tested without the scanner)

- Scanner driver for the Flextight 848 (protocol 2): identification, firmware/FPGA check and load,
  calibration, exposure, scanning, RGB line realignment. Runs end to end against a built-in
  simulator. Not yet run on hardware.
- Transport: SCSITask on macOS (with ASFireWire on macOS 26+), SG_IO on Linux, Windows stubbed.
- Resolution planner with the lens zoom ("true resolution") rules, see `resolution-and-improvements.md`.
- 3F files:
  - read FlexColor's 3F files;
  - write strict FlexColor 3F (`--flexcolor`) that FlexColor 4.8 on older Macs opens like its own;
  - our default 3F flavour keeps the same layout but stores the scan losslessly.
- FlexColor's correction pipeline ("classic" engine): levels, gamma, negative curves, gradations,
  contrast/brightness, grey point, colour correction, saturation, lightness. It matches FlexColor's
  own preview within 1 level on a real scan. All FlexColor presets load, film-specific ones included.
- Modern negative engine: film-base division, density domain, per-channel range fit that ignores
  the rebate; `flat` (low contrast, unclipped, for editing elsewhere) and `print` outputs.
- Exports: corrected 8/16-bit TIFF, and an uncorrected linear 16-bit TIFF.
- `flexctl` CLI, universal (arm64 + x86_64) via `tools/build-universal.sh`.

## Planned

- **App (Rust + GPUI)**: one window, docked panels (Photoshop/SilverFast style). Thumbnail strip
  for the holder, a large preview with live crop showing the true optical dpi, and a tool panel
  for levels, curves, colour and the engine choice. No floating windows.
- **Batch scanning**: select several frames of a holder (e.g. a 6-frame 35 mm strip), preview once,
  then scan them all to raw 3F unattended with per-frame or shared settings. Batch re-render and
  export afterwards.
- **Preview cache**: keep the preview scan and rendered tiles per document and frame, so editing,
  reopening and switching settings never rescans. Re-render in the background on a worker thread.
- **Negative conversion**: more modern engines and controls in the spirit of Negative Lab Pro and
  NegPy (sampled film base from the rebate, per-film profiles, white balance picker, tone and
  colour models), next to FlexColor's classic one. Flat positive output as a first-class export.
- Port the rest of FlexColor's pipeline: USM, colour noise filter, dust/scratch removal, ICC
  output (Adobe RGB/sRGB/ProPhoto tags and conversion).
- DNG (linear) export, BigTIFF for scans over 4 GB, 0xB4C5 binary settings for old 3F files.
- Autofocus (opt-in until verified on hardware), multi-pass exposure / HDR for dense slides,
  vertical oversampling.
- Windows (scsiscan) backend, then Linux and Windows app builds.
