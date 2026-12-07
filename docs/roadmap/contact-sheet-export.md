# Contact sheet and roll index export

Status: done-partly (film-look option and an Acrobat print check open) | Size: M | Group: Files and formats
Depends on: library-management, roll-cataloging-and-metadata

Implemented (2026-12-06): a roll, or whatever the Library's search and filters match, exports as
a PDF or as JPEG pages from the Library view and from `flexctl contact-sheet`.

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

## What was done

- `flexdrum_imaging::contact_sheet`: layout, the PDF writer and JPEG pages.
  - Layout in PDF points from the page's top-left. Presets 35 mm (6 x 6 frames in 3:2 boxes,
    about 30 mm wide on A4) and 120 (4 x 3 square boxes), and a custom grid (columns, and rows or
    as many 3:2 rows as fit). Paper A4, US Letter, A3 (portrait or landscape) and Fit (one page
    sized to the grid, every frame on it). 10 mm margins; frames page-break onto further pages.
  - Header: the roll's label, then stock (with the EI when it differs from box speed), format,
    camera and lens; shot dates, developed date and development (process, developer, time,
    push or pull); place, photographer and the frame count. A selection across rolls is titled
    "Contact sheet" with the rolls and stocks it holds. Footer: roll id and date, page n of m.
  - Each frame: its number under it (the scan's title when the selection spans rolls), the
    frame caption cut to the cell with an ellipsis, and the rating as asterisks.
  - The layout becomes a list of marks per page (images, text, rules); the PDF writer and the
    JPEG renderer draw the same marks, so both outputs match.
  - PDF 1.4 written by hand (`pdf.rs`, about 300 lines): one page per sheet page, each frame a
    JPEG (DCTDecode, 4:4:4) in an `ICCBased` color space with the output profile, text in the
    embedded font (TrueType, WinAnsiEncoding, `/Widths` from the font), deflated content
    streams, document info (title, producer, date). Checked with `pdfinfo`/`pdffonts`/
    `pdftoppm` (poppler) and Quartz (`sips`, Preview's renderer).
  - JPEG pages at the sheet's ppi (default 300) with the output profile embedded; several pages
    are written as `name-1.jpg`, `name-2.jpg`... Text is drawn from the font's outlines with
    `tiny-skia`.
  - Font: Inter Regular (SIL OFL 1.1, no reserved font name), cut down with `pyftsubset` to the
    WinAnsi characters (18 KB, `data/fonts/`, license beside it). Text is reduced to what the
    font and WinAnsi can print (others become `?`).
- Frames are developed by `render_frame`: the scan box-filtered to about twice its printed size,
  `develop_scaled` with the library's current setting (roll fit, dust repair at the scaled dpi,
  orientation and skew), converted to the sheet's output space, then Lanczos-resized to fit its
  box. Gray documents use the gray output on the RGB space's tone curve.
- `flexdrum_library`: `Library::export_contact_sheet(rows, path, format, options, input,
  progress)` develops three scans at once and reports progress; a missing or unreadable file is
  drawn from its library thumbnail (reported), `Library::sheet_header` builds the header.
  `fixtures::write_roll` makes an N-frame cataloged roll for tests.
- App: a Contact sheet section at the bottom of the Library sidebar (layout, custom columns,
  paper, orientation, format, Export contact sheet...). It exports every scan the Library's
  filter matches (not only the 500 shown), in the export settings' output space and with the
  app's input profile, with progress where imports show theirs.
- `flexctl contact-sheet -o roll.pdf --roll 2026-041` (or `--search`, `--stock`, `--film`,
  `--rating`, `--scans 4,5,9`), `--paper`, `--landscape`, `--layout 35mm|120`, `--columns`,
  `--rows`, `--ppi`, `--space`, `--quality`, `--no-captions`, `--format`, `--input-profile`.
- Tests: layout math for each preset, paper and page break (unit); a 36-frame roll to PDF
  checked by a small parser in the test (cross-reference offsets, stream lengths, one A4 page,
  36 JPEGs that decode, the ICC profile and font, every frame number and the roll details in
  the content); JPEG pages numbered and sized for the paper; the thumbnail stand-in; a golden
  6-frame JPEG (`crates/flexdrum-library/tests/golden/contact-sheet-6.jpg`, mean difference
  under 1 level; `FLEXDRUM_BLESS=1` rewrites it); `tests/ui/contact-sheet.txt`.

## Decisions

- Selection: the scans the Library's search and filters match (a roll when one is picked), as
  the Library has no multi-select yet; `flexctl --scans` takes any list.
- PDF: a small hand-written writer instead of a crate, since only images, text and rectangles
  are needed and the workspace had no PDF dependency.
- Font: Inter (OFL) subset to WinAnsi and embedded, rather than a base-14 font, so the JPEG
  and the PDF use the same metrics and the PDF does not depend on the viewer's Helvetica.
- Color: frames carry the output profile as `ICCBased` (correct for Adobe RGB, P3 and ProPhoto)
  instead of an sRGB output intent, since the sheet is not PDF/X or PDF/A. "No conversion" means
  sRGB, as a sheet mixes engines whose sources differ.
- Rendering: develop from the scan at about twice the printed size rather than reuse the 256 px
  library thumbnails (too small for 300 ppi); thumbnails stand in only for missing files. The
  preview cache was not reused: it holds the open session's documents, not library scans.
- Frames sit on their caption line (bottom of the box), so a 3:2 frame in a 120 box keeps its
  number under it.
- Several JPEG pages are numbered files rather than one tall image.
- Options are kept for the session only (not saved in Settings).

## Follow-ups

- "Film look": render the rebate and frame edges from the crop plus margin.
- Multi-select in the Library grid and a filmstrip selection as sources.
- Save the sheet options in Settings; a rating filter or caption toggle in the app (the CLI has
  `--no-captions`).
- Check the PDF in Acrobat and on the owner's printer (manual; checked in poppler and Quartz).
- `qpdf --check` or `lopdf` in CI (the test parses the cross-reference table itself).
