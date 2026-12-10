# flexdrum-quicklook

Finder thumbnails and Quick Look previews for 3F files on macOS. Part of
[Flexdrum](../../README.md); the app bundle ships the two extensions built from it.

FlexColor stores three previews in every 3F: a corrected thumbnail of at most 300 px (tag
0xC51A), a corrected 8-bit preview of about 800 px (IFD1) and an uncorrected 16-bit preview
(IFD2). Flexdrum writes the same. This crate reads one of them, a few hundred kilobytes, and
never decodes the scan. A 3F without usable previews (re-saved by another program) falls back to
a coarse decimation of the scan, refused above 24 megapixels so an extension stays inside its
memory budget.

| Path | What |
|---|---|
| `src/lib.rs` | `render(path, max_side)` in Rust, and the C ABI |
| `include/flexdrum_quicklook.h` | The C ABI: `fdql_render` and `fdql_free` |
| `macos/` | The Swift extensions: `FlexdrumThumbnail` (`QLThumbnailProvider`) and `FlexdrumPreview` (`QLPreviewProvider`) |
| `examples/synthetic_3f.rs` | Writes a test 3F for the extension tests |

## Build and test

```sh
cargo test -p flexdrum-quicklook
tools/build-quicklook.sh dist/Flexdrum.app    # both extensions, arm64 + x86_64, into the app
tools/test-quicklook.sh                       # the extensions against real Quick Look
```

`tools/build-universal.sh` runs the build step for you. Signing, and what other Macs need to load
the extensions, are in [`docs/quicklook.md`](../../docs/quicklook.md).

## License

GPL-3.0-or-later: see [LICENSE](../../LICENSE).
