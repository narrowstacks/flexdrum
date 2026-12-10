# flexdrum-imaging

The image side of Flexdrum: the correction engines, developing and saving scan documents, and
exports. Part of [Flexdrum](../../README.md); the app, `flexctl` and the library all render
through it. It does not depend on the scanner crates (`flexdrum-acquisition` maps between them).

The 3F format itself is the MIT [`fff-format`](../fff-format/README.md) crate, re-exported here
under its old module paths.

## Engines

- **Classic:** FlexColor's own pipeline (levels, gamma, negative curves, gradations, gray point,
  color correction, selective color, saturation, unsharp mask, film repair). It reproduces
  FlexColor's stored previews within about one level, and every shipped FlexColor preset loads.
  The reverse-engineered notes are in [`docs/re/image-pipeline.md`](../../docs/re/image-pipeline.md).
- **Print and Flat for negatives:** density-domain conversion with the film base from the rebate,
  a roll-wide fit, white balance and crosstalk correction (`negative`, `rebate`, `roll`).
- **Print and Flat for slides:** white balance and exposure in linear light, a hue-preserving
  tone curve and faded-dye restoration (`slide`).
- **Black and white:** develops to true single-channel gray.

## Modules

| Group | Modules |
|---|---|
| Rendering | `pipeline`, `develop`, `tile`, `curves`, `color`, `tone`, `knobs`, `orient`, `straighten`, `sharpen` |
| Negatives and slides | `negative`, `rebate`, `roll`, `slide`, `film_guess`, `reference` (match to a lab scan) |
| Color | `icc` (input and output profiles, cached transforms), `cie`, `it8` (per-unit input profile from an IT8 target), `lut` (`.cube` export) |
| Analysis | `detect` (frame detection), `dx` (DX edge codes), `density` (densitometer), `sharpness` (focus map), `exposure` (roll exposure report) |
| Dust | `dust`, `dust_edits`, `repair` (FlexColor's `CFilmRepair` and a texture fill) |
| Documents | `document`, `workflow`, `provenance`, `paste`, `setups`, `flexcolor_preview` |
| Output | `export` (TIFF, JPEG, PNG, WebP, AVIF), `dng`, `contact_sheet` (PDF and JPEG), `metadata` (EXIF, XMP, IPTC), `naming`, `roundtrip`, `verify` |
| Data | `catalog`, `stocks` (film stock database, `data/stocks.toml`) |
| Shared | `helpers` (percentile, median, luma, 8-bit conversion, blur), `host` (per-OS code) |

## Tests

```sh
cargo test -p flexdrum-imaging
```

Some tests (`golden`, `*_real`) compare against private real scans and skip when those files
are absent. The debug profile builds this crate at `opt-level = 3`, since unoptimized image code
is unusably slow.

## License

GPL-3.0-or-later: see [LICENSE](../../LICENSE).
