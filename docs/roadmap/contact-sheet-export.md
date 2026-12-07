# Contact sheet and roll index export (Proposed)

Status: Proposed | Size: M | Group: Files and formats
Depends on: library-management, roll-cataloging-and-metadata

## Goal

Export a roll (or any selection) as a contact sheet: a grid of frames with frame numbers and roll
details, as a print-ready PDF or a JPEG, for the negative sleeve binder, sharing a roll, or an
index of the archive.

## Background

- The library stores rolls, frame numbers and small JPEG thumbnails
  (`crates/flexdrum-library/src/schema.rs`: `rolls`, `scans.frame_no`, `previews`).
- Roll metadata (stock, camera, lens, dates, place, development) lives in `catalog::Roll` and
  `FrameMeta` (`crates/flexdrum-imaging/src/catalog.rs`) with a film stock database.
- Rendering goes through `develop` (`crates/flexdrum-imaging/src/develop.rs`) so the sheet matches
  the viewer and exports.

## Implementation ideas

- Export > Contact Sheet from the Library view or a filmstrip selection.
- Layout presets: 35 mm (6 x 6 frames per strip row, like a darkroom proof), 120 (4 x 3), and a
  custom grid; page sizes A4, US Letter, A3, and "fit to image" for JPEG.
- Each cell: the frame rendered at print size (300 ppi), frame number, optional rating and caption.
  Header: roll label, stock, camera and lens, dates, development; footer: page number and date.
- Option "film look": render the rebate and the frame edges (keep film base margin) like a real
  proof sheet, from the crop plus margin.
- PDF: a small writer (one page per sheet, JPEG images embedded with DCTDecode, sRGB output intent,
  one built-in font) to avoid a large dependency; JPEG output through the existing encoder.
- `flexctl contact-sheet --roll <id> -o roll.pdf`.

## Open questions and risks

- Rendering 36 frames at print size takes time; reuse the preview cache, render in the CPU queue,
  and show progress.
- Fonts: embed one open-licensed font (the app's UI font if its license allows) and check the PDF
  in Preview, Acrobat and a print driver.

## How to test

- Unit: layout math (cells, margins, page breaks) for each preset.
- Golden: a 6-frame simulator roll exported to JPEG compared to a stored image; the PDF parses with
  `lopdf` or `qpdf --check` in CI.
- Manual: print a sheet on the owner's printer.

## Acceptance criteria

- A 36-frame roll exports as a PDF that opens in Preview and Acrobat, prints at the right size,
  and shows every frame with its number and the roll details.
