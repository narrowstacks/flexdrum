# DX barcode reading for 35 mm (Proposed)

Status: Proposed | Size: M | Group: Holders and frames
Depends on: auto-frame-detection, roll-cataloging-and-metadata

## Goal

Read the DX barcode printed on the rebate of most 35 mm films to identify the film maker and stock
(and the frame number), and fill in the roll's stock automatically, which then picks the stock's
engine preset.

## Background

- Kodak and Fuji (and most other makers) expose a DX bar code along one edge of 35 mm film: a
  clock track and a data track encoding a product number and a generation code, plus frame
  numbers with half-frame marks (Kodak's DX film edge code documentation).
- Roll cataloging plans OCR of the printed edge numbers only (`roll-cataloging-and-metadata.md`,
  "optional OCR of edge numbers"); the barcode is easier to read reliably than printed digits.
- Frame detection finds frames and the rebate (`crates/flexdrum-imaging/src/detect.rs`, `rebate.rs`).
  The 24x36 holders scan the rebate when "keep film base" margin is set.
- The stock database (`stocks.rs`) has names, aliases and engine presets but no DX product codes.

## Implementation ideas

- Locate the rebate strips above and below the frames from the detection result; on the preview
  (or a fast strip scan at about 1000 dpi if the preview is too coarse), find the two-track bar
  pattern by its clock track period.
- Decode the data track bits per Kodak's DX edge code layout into product number and generation;
  check the parity bit; read the frame number track where present.
- Add `dx: Vec<u16>` (product codes) to `Stock` and fill the database for common current stocks.
  Map a decoded code to a stock; if unknown, show the raw code and let the user pick and save it.
- On a successful read: suggest the stock for the roll (one click to accept), and set frame numbers
  from the edge code when they disagree with the auto-increment.
- `flexctl detect --dx` prints decoded codes.

## Open questions and risks

- The DX edge code layout must come from published Kodak documentation; verify every claim against
  real scans before shipping, and keep decoding behind a confidence threshold.
- Rebate is cut off by tight holders and is often fogged or overexposed in the camera; fail quietly.
- Motion picture and some respooled films (ECN-2 stocks) carry KeyKode, not DX; detect and ignore.

## How to test

- Unit: synthetic rebates with known codes, at several dpi, with blur and noise.
- Fixtures: rebate crops from the owner's 3F files of known stocks (Portra, HP5, Gold).

## Acceptance criteria

- On the owner's 35 mm scans with visible rebate, the stock is identified correctly on at least
  90 % of rolls and no wrong stock is suggested with high confidence.
