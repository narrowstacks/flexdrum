# flexcolor-3f

Reads and writes the 3F (`.fff`) files that Hasselblad/Imacon FlexColor 4.8 writes for Flextight
scans. Part of [Flexdrum](../../README.md), usable on its own by raw converters, darktable
plugins, scanner apps or anything else that wants to open or write 3F files.

## What it reads and writes

- **TIFF and BigTIFF** (`tiff`): either byte order, IFD chains, SubIFDs, chunky strips,
  uncompressed or Deflate with the horizontal predictor, any private tag, rationals. Files that would
  pass 4 GiB are written as BigTIFF; everything else stays classic TIFF.
- **The 3F container** (`document`, `ScanDocument`): the full-resolution scan in IFD0, the
  corrected 8-bit preview in IFD1, the uncorrected 16-bit preview in IFD2, the 0xC51A
  thumbnail, the 0xB4C7 source info and IPTC (passed through unchanged). Also imports a 3F
  re-saved by another program (Photoshop's 3F plugin keeps the pixels but drops FlexColor's
  tags) when you name its pixel encoding.
- **FlexColor image settings** (`settings`): the 0xC519 XML plist (read and write), the binary
  0xB4C5 tag (read every version FlexColor 4.8 reads, and write), and legacy 0xB4C0 (read).
  Keys the model does not know are kept and written back unchanged.

## Flavors

- `Flavor::FlexColor` (strict) writes what FlexColor 4.8 writes: IFD0 as gamma-2.0 14-bit values
  shifted left by 2, one strip, FlexColor's tag set and types, only FlexColor's settings keys,
  previews at FlexColor's size. `SaveOptions::binary_settings` adds the binary 0xB4C5 tag for
  FlexColor versions before 4.x.
- `Flavor::Flexdrum` keeps the same layout (FlexColor still opens it) but stores IFD0 as `sqrt`
  encoded 16-bit, which inverts exactly to the linear 14-bit scan, and adds Flexdrum's metadata
  under the `Flexdrum` key of the settings plist. This crate treats that block and the
  `Flexdrum*` setting keys as opaque plist data; the strict flavor drops them.

## Limits

FlexColor cannot open a 3F with more than 2 GiB of image data or with 65501 lines or more. Strict
saves past those limits are refused. The Flexdrum flavor writes them anyway, in strips of about
1 MB, and as BigTIFF past 4 GiB; only Flexdrum and TIFF readers open those files.

## Previews

This crate does not develop images. A 3F stores a corrected preview, so writing one takes a
`PreviewDeveloper` that renders it from the scan downscaled to preview size. `Uncorrected`
stores the scan as it is, in FlexColor's gamma 2.0.

```rust
use std::path::Path;

use flexcolor_3f::{Flavor, SaveOptions, ScanDocument, Uncorrected};

fn main() -> flexcolor_3f::Result<()> {
    let doc = ScanDocument::open(Path::new("scan.fff"))?;
    println!("{} x {} at {} dpi", doc.image.width, doc.image.height, doc.dpi);
    let opts = SaveOptions::default();
    doc.write_3f(Path::new("copy.fff"), Flavor::FlexColor, opts, &Uncorrected)
}
```

The format notes behind this code, with the FlexColor routines each rule comes from, are in
`docs/re/3f-format.md` in the Flexdrum repository.

## License

MIT: see [LICENSE](LICENSE). The rest of Flexdrum (the app and its image, library and
command-line crates) is GPL-3.0-or-later.

## Trademarks

Hasselblad, Imacon, Flextight and FlexColor are trademarks of their respective owners. This crate
is part of Flexdrum, an independent project. It is not affiliated with, made by or endorsed by
Hasselblad. The names are used only to say which scanners and files it works with.
