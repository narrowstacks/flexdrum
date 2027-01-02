# Imacon / Hasselblad 3F (FFF) file format, as written by FlexColor 4.8.13 for Flextight scans

Source: Ghidra decompile of `FlexColor.i386` (addresses below are i386 VAs in that binary), plus
disassembly of the bundled Photoshop reader `Imacon3F.plugin/Contents/MacOS/3FPlugin` (x86_64 slice).
Validated on 2026-12-05 against a real FlexColor 4.8.13 Mac scan from a Flextight 848 (a
7153x8873 color negative; the file itself is not in the repo, see section 14). Every claim is tagged **confirmed** (read directly from code) or **inferred** (deduced,
needs a sample file to verify).

Scope: scanner (Flextight) files. Camera paths (`.3fr`, X12, Ixpress, Leica DMR, DNG) share the
same container and are only noted where the reader must skip them.

## 1. Summary

A Flextight 3F file is a plain baseline TIFF 6.0 container:

| Part | Location | Content |
|---|---|---|
| Header | offset 0 | `MM\0*` (big-endian) when FlexColor creates the file |
| IFD0 | header offset | Full-resolution scan, RGB, 16 bits/sample, uncompressed, 1 strip. Samples are the 14-bit scanner values shifted left by 2. Also carries all private tags. |
| IFD1 | IFD0 next-IFD | Corrected 8-bit RGB preview (NewSubfileType=1) |
| IFD2 | IFD1 next-IFD | Uncorrected 16-bit RGB preview (14-bit data expanded to 16-bit) |
| Private tags in IFD0 | | 0xC519 settings as XML plist, 0xB4C5 settings as binary, 0xB4C7 source info, 0xC51A RGB thumbnail (max 300 px), IPTC in 0x83BB / 0x8568 / 0x8649 |

File extension `.fff` for scanner files (**confirmed**: `CCaptureFlow::Write3fLoresClone` 0x291cee
builds `c<name>.fff`; `CThumbnailHandler` formats `"%s %04i.fff"`; the 3FPlugin only accepts paths
containing `.FFF`, see section 9). Cameras use `.3fr` (**confirmed**, strings).

## 2. Classes involved

| Class | Role |
|---|---|
| `CRawImageFile` | Owns one 3F file: open, settings, thumbnail, previews, raw data. |
| `CImageFileDirectory` | Generic read/modify/write TIFF IFD engine with in-place space allocation. Parses IFD chain, SubIFDs (0x14A), EXIF (0x8769) and MakerNote (0x927C) sub-directories. |
| `CTag` | One IFD entry (tag, type, count, value/offset). |
| `CStream` / `CStreamBuffer` | Endian-aware byte stream used for all payloads. |
| `CStreamable` | Base for binary serialization (version byte + fields) and key/value (plist) serialization. |
| `CKeyCoderMac` | Wraps a CFDictionary, serializes it as an Apple XML plist. |
| `CImageSetting`, `CImageCorrection`, `CImageDescription`, `CPointCurve`, `CCurvePoint`, `CDateTime`, `CFileSpec` | The embedded settings object graph. |
| `CSourceInfo` | Capture metadata (device type, scanner model, scan ppi, frame, dark noise). |
| `CScannerTIFF` | "Virtual scanner" that replays IFD0 of a 3F through the scan pipeline when processing. |
| `CTiffHeader` | Unrelated minimal TIFF reader used only by `CPhotoShopLayers` (**confirmed**: only caller). Ignore for 3F. |

## 3. TIFF header and byte order

* Header written by `CImageFileDirectory::WriteTIFFHeader` 0x2fd7dc: two bytes `MM` if the stream is
  big-endian else `II`, then u16 42, then u32 offset of IFD0 (**confirmed**).
* `CStream::CStream` 0x2b4014 initializes the stream as big-endian (`this[4]=1`) and nothing in the
  3F write path calls `SetBigEndian(false)` or `SetToNativeEndian` (**confirmed** by grep), so files
  FlexColor creates are Motorola `MM` (**inferred**, high confidence).
* On read, `CImageFileDirectory::ParseFile` 0x2fefda accepts `MM` or `II`, sets the stream endianness
  from it, requires 42, and rejects files shorter than 21 bytes (**confirmed**).
* **All private payloads (lengths, shorts, floats, doubles inside tags 0xB4xx/0xC51x) use the same
  byte order as the TIFF header**, because they are written/read through the same `CStream`
  (**confirmed** for `CStream::WriteLong` 0x2b497c, `WriteUShort` 0x2b4af2, `WriteMulti(u16)`
  0x2b3e0c which all branch on the stream flag).
* Camera files whose `CRawCaptureInfo` version is 3 have the raw-data byte order inverted
  (`CRawImageFile::SwapNeeded` 0x3831d0). Not applicable to scanners (**confirmed**).

## 4. IFD layout and standard tags

### 4.1 How IFD0 is written

`CRawImageFile::Write` 0x385742: if settings are dirty, `WriteSettings`; then `WriteIPTCTags`; then
`CImageFileDirectory::WriteDirectory(height, width, mode, 72, 1)` on IFD0 (**confirmed**).

`WriteDirectory(ulong,ulong,eModeType,ushort,ushort)` 0x2fe02a sets ImageLength, ImageWidth,
`SetImageMode`, ResolutionUnit field, `SetResolution`, then `WriteDirectory()` 0x2fd8d0 which calls
`Verify4Writing` 0x2fcdca to (re)build the standard tags (**confirmed**).

Standard tags built by `Verify4Writing` (all **confirmed**; tags are kept sorted ascending by
`InsertTag` 0x2fa228):

| Tag | Name | Type | Count | Value for scanner IFD0 |
|---|---|---|---|---|
| 0x00FE | NewSubfileType | LONG | 1 | 0 (IFD0), 1 (preview IFDs) |
| 0x0100 | ImageWidth | SHORT if < 16384 else LONG | 1 | scan pixel width |
| 0x0101 | ImageLength | SHORT if < 16384 else LONG | 1 | scan pixel height |
| 0x0102 | BitsPerSample | SHORT | spp | 16,16,16 (array stored out of line when spp > 1) |
| 0x0103 | Compression | SHORT | 1 | 1 (inserted only if absent) |
| 0x0106 | PhotometricInterpretation | SHORT | 1 | 2 (RGB) |
| 0x0111 | StripOffsets | LONG | strips | 1 strip |
| 0x0115 | SamplesPerPixel | SHORT | 1 | 3 |
| 0x0116 | RowsPerStrip | LONG | 1 | = ImageLength when 1 strip |
| 0x0117 | StripByteCounts | LONG | strips | `ceil(bps*width/8) * spp * height` = width*height*6 |
| 0x011A | XResolution | RATIONAL | 1 | 72/1, stored as (72<<14)/(1<<14) = 1179648/16384 |
| 0x011B | YResolution | RATIONAL | 1 | same |
| 0x0128 | ResolutionUnit | SHORT | 1 | 1 (none) as passed by `Write`; forced to 2 only if 0 |
| 0x014A | SubIFDs | LONG | n | only when sub-directories exist (not for scanners) |

`SetResolution` 0x2f855a always stores `value<<14 / 0x4000` (**confirmed**). The real scan ppi is
NOT in XResolution; it is in `CSourceInfo.ScanPPI` (tag 0xB4C7) and the setting's
`ImageDescription.Resolution` (**confirmed**: `CCaptureFlow::Scan` 0x2921b6 calls
`CSourceInfo::SetScanPPI(ImageDescription::GetResolution())`).

No Make, Model, Software, DateTime or Orientation tags are written for scanner files (**inferred**:
none are set in the scanner write path; `CMetaCollection` sets them only for camera EXIF).

### 4.2 eModeType to TIFF mapping

`CImageFileDirectory::SetImageMode` 0x2f8444 and the reverse mapping at the end of
`Verify4Reading` 0x2f8c22 (**confirmed**):

| eModeType | Meaning | BitsPerSample | SamplesPerPixel | Photometric |
|---|---|---|---|---|
| 0 | RGB 8 | 8 | 3 | 2 |
| 1 | RGB 16 | 16 | 3 | 2 |
| 2 | Gray 8 | 8 | 1 | 1 |
| 3 | Bitmap | 1 | 1 | 1 |
| 4 | CMYK 8 | 8 | 4 | 5 |
| 5 | Gray 16 | 16 | 1 | 1 |
| 6 | CMYK 16 | 16 | 4 | 5 |
| -1 | unsupported | | | |

A new `CRawImageFile` defaults to mode 1 (`this+0x170 = 1`, ctor 0x3863c4) and resolution 72
(**confirmed**).

### 4.3 Reader acceptance rules (`Verify4Reading` 0x2f8c22, **confirmed**)

* NewSubfileType, if present, must be LONG count 1.
* BitsPerSample must be SHORT with count 1, 3 or 4, all values equal.
* Compression must be 1 (none) or 7 (JPEG, camera only). Scanner files are always 1.
* Photometric SHORT count 1; SamplesPerPixel SHORT count 1 with value 1, 3 or 4.
* StripOffsets / StripByteCounts SHORT or LONG; for one uncompressed strip the byte count is
  recomputed from the geometry rather than trusted.
* X/YResolution RATIONAL count 1; ResolutionUnit SHORT count 1 non-zero.
* `ParseDirectory` 0x2ff566 rejects an IFD with 0 or more than 3000 entries, then follows EXIF
  (0x8769) or MakerNote (0x927C), SubIFDs (0x14A) and the next-IFD chain.

### 4.4 IFD chain for a scanner file

Written by `CCaptureFlow::Scan` 0x2921b6 in this order (**confirmed** unless noted):

1. `InitRawFile(file, eInputDeviceType 0)` 0x290dba: creates one `CImageSetting` from the current
   UI state, with crop cleared, zoom 100, resolution 300 (device type 0 = scanner, confirmed from
   the immediate `$0x0` at 0x292459).
2. `CSourceInfo` with `SetDeviceType(0)` (immediate at 0x292598), scanner model, created date,
   frame, scan ppi, dark std-dev, two strings, approval level, written to tag 0xB4C7.
3. Width/height = `ImageDescription::ScanPixWidth/ScanPixHeight`, `Write()` creates IFD0.
4. `GetTIFFWriteStream(width*height*6)` allocates the IFD0 strip; a `CRGB16LineHandler`
   (0x2ef85e) writes each scan line.
5. After the scan: settings updated (auto levels), then
   `WritePreviewImage(false, correctedPreview, pw, ph, false)` creates **IFD1** and the thumbnail,
   then `WritePreviewImage(true, rawPreview, pw, ph, false)` creates **IFD2**.
6. Optional "lo-res clone" file (`Write3fLoresClone` 0x291cee) if a clone folder is configured.
7. `WriteDefaultIPTC`, `Write()`.

## 5. Image data

### 5.1 IFD0 full-resolution scan (**confirmed**)

* RGB, chunky (interleaved R,G,B), 16 bits per sample, uncompressed, single strip, rows top to
  bottom, width = scan pixel width.
* Written by `CRGB16LineHandler::WriteLine` 0x2ef85e: every sample is `raw14 << 2`, then
  `CStream::WriteMulti(u16)` in file byte order. `SetColorManage(false)` is called on it in
  `Scan`, so no ICC conversion is applied: this is scanner RGB before any `CImageCorrection`.
  The two low bits are always zero.
* Read back by `CImageFileDirectory::GetLine` 0x2fac5c: 16-bit samples are byte-swapped if needed
  and shifted `>> 2` to recover 14-bit values (8-bit data is `<< 6`). `CImageData::CorrectBuffer`
  0x2f2f9a likewise does `>> 2`. FlexColor's whole internal pipeline therefore runs on 0..16383,
  which is why `Highlight`/`Shadow` in the settings are on that scale.
* Processing a 3F to TIFF goes through `CScannerTIFF` (0x3b7210 `OpenTIFF`, 0x3b6e74 `NextLine`),
  which opens IFD0 with `CImageFileDirectory` and replays lines (via `GetLine`, so 14-bit) through
  the same correction chain as a live scan (**confirmed**).
* Whether the scanner values are linear light or already gamma encoded is not determined by this
  code path (see image-pipeline.md). For negatives the data is stored un-inverted (**inferred**:
  inversion happens in the correction curves, not before `CRGB16LineHandler`).
* Size limits in `Scan`: total file size estimate `ImageDescription::GetFileSize + 0x1F4000 +
  pw*ph*9` must be <= 2 GiB and the raw line count < 65501, else errors 0x15/0x14
  (**confirmed**). Offsets are 32-bit, no BigTIFF.

### 5.2 IFD1 corrected 8-bit preview (`WritePreviewImage(false,...)` 0x386f30, **confirmed**)

* Created with `AddDirectory` as the next IFD of IFD0, NewSubfileType = 1.
* For scanners (device type != 1) it is written as mode `param_1` = 0, i.e. RGB 8-bit, 72 dpi,
  ResolutionUnit 1, size = preview width x height (`CCaptureFlow::PreviewWidth/PreviewHeight`).
* Preview size: `CalcPreviewResize` 0x28cb74 sets the divisor `d = max(w, h) / 800 + 1`, rounded
  up to even; `PreviewWidth/Height` 0x28cd0c return `w / d` and `h / d` (integer division) unless
  a camera path set explicit sizes (**confirmed** from the decompile; 7153 x 8873 gives d = 12 and
  596 x 739, exactly the real file, §14). `AdaptHiresDimensions` may first halve `w, h` to fit a
  memory budget; halving gives the same result for the real file, and the exact budget is not
  traced. Flexdrum's strict flavor uses this rule (`document::flexcolor_preview_size`).
* Each byte = `corrected14 >> 6`. Input is the preview after the image correction pipeline:
  a `CLineHandlerResize` shrinks the raw scan lines (kept for IFD2) and a
  `CLineHandlerCorrection` corrects them with ScannerType 2 and USM scale 1.0, with no line
  handler, so there is no ICC conversion (see image-pipeline.md §II.1). This is the preview that
  FlexColor for Mac writes when it scans. Files edited in FlexColor for Mac hold the on-screen
  preview instead, converted to sRGB (**confirmed** numerically, image-pipeline.md §W.5), and
  FlexColor 4.8.9 for Windows stores its on-screen preview instead: no USM, neutral curves
  off and converted to the monitor profile through Windows ICM (image-pipeline.md Part W).
* The same bytes are passed to `gWritePlatformThumbnail` (Finder icon), and are downsampled with
  `CResize` to fit 300x300 (aspect preserved, long side = 300) and stored in tag 0xC51A.
* Camera files (device type 1) instead turn IFD0 itself into mode 0 and copy it; ignore.

### 5.3 IFD2 uncorrected 16-bit preview (`WritePreviewImage(true,...)`, **confirmed**)

* Next IFD of IFD1, mode 1 (RGB16), 72 dpi, NewSubfileType 0 (not set).
* Each sample `v14*4 + (v14 >> 12)` (expands 14-bit to the full 16-bit range).
* If the caller passes `param_5=true` (already 16-bit data, camera case) samples are written as is
  and tag 0x0154 (SMinSampleValue, SHORT, count 3, symbol `_maxSampleVal`) is added; the reader
  treats the presence of 0x0154 as "do not shift". Scanners pass false.
* `ReadPreviewImage` 0x385536 reads IFD2 (`param_1=true`) or IFD1 and returns 14-bit data by
  `>> 2` unless 0x0154 exists. FlexColor uses IFD2 to rebuild the on-screen preview without
  rescanning.

### 5.4 Thumbnail tag 0xC51A (`WriteThumbNail` 0x386e52, `ReadThumbnail` 0x385002, **confirmed**)

Payload (type BYTE, count = 6 + w*h*3):

| Offset | Type | Meaning |
|---|---|---|
| 0 | u16 | version, writer uses 3 |
| 2 | u16 | width (<= 300) |
| 4 | u16 | height (<= 300) |
| 6 | u8[w*h*3] | RGB 8-bit, corrected |

Reader: if version < 3 there are 20 extra header bytes after the 6-byte header (skipped). Legacy
tag 0xB4C1 uses the same layout and is consulted if 0xC51A is missing.

## 6. Private tags

Tag names come from the table built in `_global.c` (string table around `_kTagNamesTable`,
e.g. `kTagSettingsXML`), **confirmed**. Space for any 0xB4C0..0xB4C9 tag is allocated by
`Verify4Writing` (loop 0xb4c0..0xb4c9). All live in IFD0.

| Tag | Dec | Table name | Type written | Scanner file | Payload |
|---|---|---|---|---|---|
| 0xB4C0 | 46272 | kImageSettings | | legacy read only | Old settings, see 7.4 |
| 0xB4C1 | 46273 | kThumbNail | | legacy read only | Old thumbnail, layout of 5.4 |
| 0xB4C2 | 46274 | kRawDataHeader | | camera only | Old `CRawCaptureInfo` |
| 0xB4C3 | 46275 | kRawData | BYTE | camera only | Bayer raw u16; not present in scanner files |
| 0xB4C4 | 46276 | kBurnOutData | | camera only | |
| 0xB4C5 | 46277 | kTagSettings | BYTE | yes | Binary settings list, 7.3 |
| 0xB4C7 | 46279 | kTagSourceInfo | BYTE | yes | `CSourceInfo`, section 8 |
| 0xB4C9 | 46281 | kTagBurnout | | camera only | |
| 0xC519 | 50457 | kTagSettingsXML | BYTE | yes | XML plist settings list, 7.2 |
| 0xC51A | 50458 | kTagThumbnailV3 | BYTE | yes | Thumbnail, 5.4 |
| 0xC51B | 50459 | (not in table) | BYTE | camera only | Original source file info ("GAIN" block) |
| 0x83BB | 33723 | kTagIPTC | LONG | yes | IPTC-NAA records |
| 0x8568 | 34152 | kTagIPTCKodak | LONG | yes | Same IPTC bytes again |
| 0x8649 | 34377 | kTagAdobeStuff | BYTE | yes | Photoshop IRB: `8BIM`, id 0x0404, empty name (u16 0), u32 len, IPTC bytes, padded even |
| 0x8773 | 34675 | kICCProfile | UNDEFINED | no | Only written to exported TIFFs, not the 3F |

`GetTagWriteStream(tag, count, type)` 0x2fc816 always places the payload out of line (it only
allocates when `count*size > 4`), inserts a `CTag`, and returns the stream positioned at the
payload (**confirmed**). The tag count is the reserved size, which may exceed the meaningful data
(see 7.2, 7.3). IPTC default record 2:00 = version 4 is inserted if empty (`CIPTCHandler`
WriteTags, **confirmed**).

## 7. Embedded settings

A file holds a list of `CImageSetting` objects plus the index of the current one. Since 4.x the
writer stores the list twice (**confirmed**, `CRawImageFile::WriteSettings` 0x38435a):
XML in 0xC519 and binary in 0xB4C5. The reader (`ReadSettings` 0x3874c0) prefers 0xC519, then
0xB4C5, then legacy 0xB4C0 (**confirmed**). A new implementation should read all three and write
0xC519, optionally also 0xB4C5 for old FlexColor versions.

### 7.1 Stream primitives (big-endian in FlexColor-made files)

| Primitive | Encoding (**confirmed**, `CStream.c`) |
|---|---|
| Boolean, Byte, Char | 1 byte |
| UShort / Integer | 2 bytes, file byte order |
| Long | 4 bytes, file byte order |
| Float | IEEE-754 single, bit pattern written as a Long (disasm of `WriteFloat` 0x2b4ad4 / `ReadFloat` 0x2b4618) |
| Double | two Longs, high word first when big-endian |
| String | C string including the terminating NUL (`WriteString` 0x2b4258); readers cap at 255 bytes |
| StdString | same as String (`WriteStdString` 0x2b42f6) |
| Streamable header | 1 byte version (`CStreamable::WriteTo` 0x2b4e72) |
| WithOffset | u32 body length, then body; reader seeks to start+length after parsing (`ReadWithOffset` 0x2b4f2e), so unknown trailing fields are skipped safely |
| WriteStreamable | u16 class type (1 ImageDescription, 2 ImageCorrection, 3 PointCurve) then body (`CStream::ReadStreamable` 0x2b46e2) |

### 7.2 Tag 0xC519, XML settings (**confirmed**)

Writer: `WriteSettings` creates a `CKeyCoderMac`, writes key `ImageSettings` as an array of
dictionaries (one per `CImageSetting`, via `StreamableAsDictionary` 0x4543c / `EncodeTo`) and key
`CurrentIx` (int). `CKeyCoderMac::SaveTo(stream, true)` 0x452e8 writes:

| Offset | Type | Meaning |
|---|---|---|
| 0 | u32 | N = length of XML data (file byte order) |
| 4 | u8[N] | `CFPropertyListCreateXMLData` output: an Apple XML plist, UTF-8 |
| 4+N | ... | unused padding |

The tag is allocated with count `(size / 400000) * 400000 + 400000` bytes, where size is
`StreamedSize()` = N + 4, so there is always slack to rewrite in place. Readers must use N, not the
tag count. The reader (`CKeyCoderMac` ctor 0x46b3e) reads N then N bytes and throws
"Unable to decode XML stream!" on parse failure.

Plist structure:

```
<dict>
  <key>CurrentIx</key> <integer>k</integer>
  <key>ImageSettings</key>
  <array>
    <dict>  one CImageSetting::EncodeTo (0x3017aa):
      Name (string), Info (string), Flags (integer),
      Created (dict Year Month Day Hour Minute Second),
      Modified (same),
      ImageCorrection (dict, same keys as Resources/Settings/*.xml ImageCorrection, plus streamableVersion 11),
      ImageDescription (dict, plus streamableVersion 11)
    </dict> ...
  </array>
</dict>
```

Each array element has exactly the shape of the `ImageSetting` dict inside the bundled
`Settings/**/*.xml` presets (which are the same encoder wrapped in a top-level `ImageSetting` key),
so `Sources/FlexKit/Settings/ImageSetting.swift` can decode it directly (**confirmed** by comparing
key sets with `Flextight/Standard Negative/Negative CMYK standard.xml`). The ImageSetting level has
no `streamableVersion` key (`CImageSetting::EncodeTo` does not call the base encoder), while
ImageCorrection, ImageDescription and each profile `FileSpecification` dict do (**confirmed**).

`ImageDescription` keys (`EncodeTo` 0x2f75e4, **confirmed**): Frame, Mirror, Resolution, Descreen,
AdaptiveLight, Zoom (percent, default 100), CropLeft, CropTop, CropRight, CropBottom (doubles),
Rotation (0..3; a value of 1 read from old files is mapped to 0 by `DecodeFrom` 0x2f77cc),
CaptureType, Exposure, Aperture, ResizeLevel, ISO, AutoFocus, FeederPosition.
Crop units and meaning (**confirmed** from the decompile):

- Centimeters, measured from the top-left of the stored 3F image (not film or holder
  coordinates). `resolution` below is the description's own `Resolution` key. A scan sets it from
  its dpi; `InitRawFile` writes 300 for a file without settings.
  `ScanPixWidth` 0x2f7e28 is `(CropRight - CropLeft) * resolution * zoom/100 / 2.54`
  and `GetFileSize` 0x2f6f54 is `extent * resolution * zoom / 254` (zoom in percent);
  `CTaskServerSaveFrom3f::CalcCropRect` 0x3ea034 uses `resolution / 2.54`. `UnitScaling` returns
  1 when the binary-only `UnitCm` flag is set (the default) and 2.54 otherwise.
- `GetCropValid` 0x2f7df4: a crop with zero or negative width or height (all four 0 included)
  means "whole image". FlexColor writes 0 after a crop scan because the stored pixels already
  are the crop.
- A valid crop re-crops a saved 3F. `CTaskServerSaveFrom3f::SaveTIFF` keeps it when saving one
  source file and calls `CImageData::SetCropFull` (ignores it) when saving several.
  `CalcCropRect` rounds the four edges to pixels (`cm * resolution / 2.54`, +1 on right and bottom
  when inside the image) and crops only if the rectangle covers less than 90% of the image;
  then it resets the description to `(0, 0, width, height)`. Otherwise the whole frame is saved.
- Also read by `CRawImageFile::CroppedSize` 0x3881b6 (size estimate) and
  `CThumbnailHandler::Save` 0x3f1b0e (crop as a fraction of the scanner's frame size).
- Flexdrum reads and writes these keys with the same rounding (`fff_format::crop`, #122). It sets
  `Resolution` to the scan's dpi with a crop, and writes 0 with a new scan. It applies every
  crop, not only one under 90% of the image. A crop on a preview (`Crop::to_mm`) is another thing:
  film millimeters relative to the preview, never written here. Not yet checked in a running
  FlexColor.

`ImageCorrection` keys are emitted by `EncodePartTo` 0x2eb514 in 13 groups (0 sliders, 1 curves,
2 histogram, 3 color, 4 USM, 5 dust, 6 noise, 7 lens, 8 color temp, 9 EV, 10 mode, 11 color sync,
12 film type) plus a common tail (AutoShadow, AutoHighlight, RemoveCastShadow, RemoveCastHighlight).
Additional keys beyond the Swift model: InputProfile, RGBProfile, CMYKProfile, GrayProfile
(FileSpecification dicts: Creator, Name, ParID, Path, ReadOnly, Type, VRefNum), GradationSliders,
ColorModel, FilmCurve, NoiseFilterBias, ApplyCNFilter, LensCorrection, VignetteAmount,
ColorTemperature, Tint, EV, OptimizeBW (**confirmed** key strings in `_global.c`). Semantics are in
image-pipeline.md.

### 7.3 Tag 0xB4C5, binary settings (**confirmed**: decompile, and byte-exact against a real file)

```
u32 currentIx
u32 count
count x { u32 bodyLength; CImageSetting body }
```
Allocated as `(size / 200000) * 200000 + 200000` bytes, where `size = 6 + Σ(bodyLength + 4)`
(`WriteSettings` 0x38435a starts its estimate at 6, so size is the payload length minus 2), and
zero padded. Read through a `CStreamBuffer`. Every body is read with `ReadWithOffset`, which seeks
past the declared length afterwards, so a reader may stop early inside a body.

`CImageSetting::WriteTo` 0x30111c body:
`u8 version` (1), `String Name`, `String Info`, `Long Flags`, `WithOffset CDateTime Created`,
`WithOffset CDateTime Modified`, `WithOffset CImageCorrection`, `WithOffset CImageDescription`.
(Note: correction precedes description.) An unset Modified is stored as all zeros.

`CDateTime::WriteTo` 0x2b9be0: `u8 version(1)`, `u16 year`, `u8 month`, `u8 day`, `u8 hour`,
`u8 minute`, `u8 second`, `u8 0` (the pad byte is read only from version 2).

`CImageDescription::WriteTo` 0x2f6dd2, version 11 (memory offsets in brackets):
`u8 ver`, `u8 Frame`, `bool Mirror`, `u16 Resolution`, `char Descreen`, `bool UnitCm [0x35]`
(`SetUnitCm`, default true, not in XML), `bool false`, `u8 AdaptiveLight`, `float Zoom`,
`float CropLeft [0xc]`, `float CropTop [0x14]`, `float CropRight [0x10]`, `float CropBottom [0x18]`,
`bool ExtendedWhite [0x38]` (`SetExtendedWhite`, default true, not in XML), `i16 Rotation`,
`u8 CaptureType`, `i16 Exposure`, `i16 Aperture`, `char ResizeLevel`, `float ISO`, `bool AutoFocus`,
`i16 FeederPosition`. Crop order is confirmed by `EncodeTo` 0x2f75e4 using the same offsets.

`CImageDescription::ReadFrom` 0x2f7b22 version gates: v<4 has an extra `u8` and `bool` after Frame;
the floats (Zoom, crops) and everything after them need v>=2; ExtendedWhite v>=3; Rotation v>=5;
CaptureType v>=6; Exposure and Aperture v>=7; ResizeLevel v>=8; ISO v>=9 (else 50); AutoFocus
v>=10; FeederPosition v>=11. Missing fields keep `SetDefaultValues` 0x2f7aa6: Frame 1, Zoom 100,
Resolution 300, Exposure 12, Aperture 9, ResizeLevel 1, ISO 50, AutoFocus true, Feeder 1.

`CImageCorrection::WriteTo` 0x2ea618, version 11 (lossy: shadow/highlight are reduced to 8 bits):
1. `u8 ver`
2. 7 x WriteStreamable(gradation curve), each `u16 3` + `CPointCurve::WriteTo` 0x2b7838:
   `u8 ver` (1), `i16 n` (max 10), n x {`u8 X`, `u8 Y`, `float DY`}, `i16 selected` (the curve
   editor's selected point, `SetSelected`; -1 = none, the `SetDefault` value; not in XML).
3. `char Contrast`, `char Brightness`, `float Gamma`
4. 4 x {`u8 Shadow[i]>>6`, `u8 Gray[i]`, `u8 Highlight[i]>>6`} for i = master,R,G,B
5. 36 x `i16` ColorCorr, in XML array order: both `WriteTo` and `EncodePartTo` walk the same
   36 contiguous shorts at `this + 0x1a8` (**confirmed** from the decompile; the real file's
   values are all zero, so it cannot show the order).
6. `bool ApplyCC`, `i16 USMAmount`, `i16 USMDarkLimit`, `i16 USMRadius`, `char AutoShadow`,
   `char AutoHighlight`, `bool RemoveCastShadow`, `bool RemoveCastHighlight`
7. 2 x {`u8 0`, 3 x `u8` DotColor, `u8 EndPoints[i]`}. DotColor is 14 bytes at `this + 0x1f3`
   (`EncodePartTo` writes all 14 to XML), 7 per tone (`GetDotColor(hs, color)` = `this[0x1f2 +
   hs*7 + color]`). The binary groups hold XML indices 0..3 and 7..10 (**confirmed** from the
   loop; the real file has 0,0,0 and 255,255,255, the reset values). The other 8 entries exist
   only in XML. The leading 0 is a literal, discarded on read.
8. `bool Convert` (`kKeyUseColorSync`, XML key "Convert"), `String InputProfile.name`,
   `String RGBProfile.name`, `bool SoftProof`, `u8 FilmType`, `bool ApplyUSM`, `u8 Mode`,
   `i16 Saturation`, `i16 Threshold`, `u8 USMNoiseLimit`, 3 x `i16 USMColFactor`,
   `bool EnhancedShadow`, `bool EmbedProfile`, then `i16 VRefNum, i32 ParID` for the Input, RGB and
   CMYK profiles in that order, `String CMYKProfile.name`, `i16 Lightness`, 6 x `char` at 0x224,
   `i16 FilmMidpoint`, `i16 FilmShadowComp`, `i16 FilmHighlightComp`, `bool OptimizeBW`,
   `bool ApplyDust`, `i16 DustLevel` (a byte widened), `String GrayProfile.name`, `i16 VRefNum`,
   `i32 ParID`.

Details settled with the decompile and the real file (FlexColor 4.8.13 Mac, §14):
* Profile VRefNum/ParID are the XML `FileSpecification` values (**confirmed**: the real file's
  Input profile has VRefNum -1, ParID 17419 in both tags; RGB and CMYK are 0, 0 in both).
* The 6 chars at 0x224: the first 3 are GradationSliders (`Get/SetGradationSlider`, `ResetCC`
  clears only 3). Nothing in FlexColor reads or sets the other 3 except `ReadFrom`; they are
  0 in the real file (**inferred** unused).
* 0x5D8 is `OptimizeBW` (`Set/GetOptimizeBW` 0x2eac6a; used by `CCaptureFlow` at scan time),
  default true (`ResetSetup`), true in the real file. The key string "OptimizeBW" exists but
  `EncodePartTo` never writes it, so it is binary only.
* FilmMidpoint, FilmShadowComp, FilmHighlightComp (0x5d2..0x5d6) are binary only, default 50
  (`ResetSetup`), 50 in the real file.
* Fields only in XML: ApplyCurves, ApplyHistogram, ApplySliders,
  ColorNoiseRadius, ApplyCNFilter, NoiseFilterBias, FilmCurve, ColorModel, ColorTemperature, Tint,
  EV, LensCorrection, VignetteAmount, and DotColor indices 3..7 and 10..14.
* Strings are written as stored (ASCII in the real file); a non-ASCII name's encoding in the
  binary form is not determined (Flexdrum writes UTF-8, **inferred** harmless for ASCII names).

Validation: encoding the real file's XML settings (tag 0xC519) with FlexColor's defaults for the
binary-only fields reproduces its 0xB4C5 tag byte for byte, 200000 bytes including padding
(`crates/flexcolor-3f/tests/flexcolor_compat.rs`). A second FlexColor file with non-default
DotColor, ColorCorr, curves or several settings would confirm the orders by data, not only by code.

`CImageCorrection::ReadFrom` 0x2e9842 version gates (fields a version lacks keep the constructor
values, or the value given here):
* all versions: curves through ApplyUSM (items 2 to 8 up to ApplyUSM). An input profile named
  "FlexTight Input" is renamed "Flextight Input".
* v>=2: Mode, Saturation, Threshold.
* v>=3: USMNoiseLimit, USMColFactor; else USMNoiseLimit 0 and USMRadius forced to 10.
* v>=4: EnhancedShadow; else true.
* v>=5: EmbedProfile, the three VRefNum/ParID pairs, CMYK name; else EmbedProfile false,
  Convert = (Mode == 4), CMYK profile = the RGB profile.
* v>=6: Lightness; else 0. v>=7: the 6 chars; else 0. v>=8: film compensations.
* v>=9: OptimizeBW; else true. v>=10: ApplyDust, DustLevel; else false, 50.
* v>=11: GrayProfile name, VRefNum, ParID; else empty.

Flexdrum reads every version (`SettingsList::from_binary`) and writes version 11
(`SettingsList::to_binary`), the latter only for the strict flavor with the maximum compatibility
option (`SaveOptions::binary_settings`, `flexctl --flexcolor --max-compat`). Binary-only fields
are not kept on read and are written with FlexColor's defaults.

### 7.4 Legacy tag 0xB4C0 (**confirmed** read path only)

One `CImageCorrection` body immediately followed by one `CImageDescription` body (no list, no
lengths), each starting with its version byte and read with the version gates of §7.3
(`ReadSettings` 0x3874c0 calls the `ReadFrom` methods directly on the tag stream). The setting gets
the file name as Name and the file creation date as Created. Flexdrum reads it as the last fallback
(`SettingsList::from_legacy`; name = file name without extension, **inferred**). No sample file
with 0xB4C0 has been seen; the reader is tested with a synthetic version 1 body only.

## 8. Tag 0xB4C7, CSourceInfo (`WriteTo` 0x3d997e, `ReadFrom` 0x3d9aa4, **confirmed**)

Written with `WriteWithOffset`, so the payload starts with a u32 body length. Current version 4.

| Field | Type | Scanner value |
|---|---|---|
| version | u8 | 4 |
| approved | bool | |
| deviceType | i16 | 0 scanner, 1 camera (eInputDeviceType) |
| scannerModel | i16 | eScannerModel from `CScanner::GetModel` (enum values not yet mapped) |
| darkStdDev | float | scanner dark noise, from scanner vtable +0x30 |
| created | WithOffset CDateTime | scan time |
| rawCaptureInfo | WithOffset CRawCaptureInfo | only if deviceType == 1 |
| scanPPI | u16 | `ImageDescription.Resolution` at scan time (v >= 2) |
| frame | i16 | eFrameType / holder frame (v >= 2) |
| flag (0x34) | bool | unknown (v >= 3) |
| string1 (0x38) | String | from `CCaptureFlow` vtable +0x68, likely application/version (**inferred**) |
| string2 (0x3C) | String | from scanner vtable +0xC0, likely scanner serial or firmware (**inferred**) |
| approvalLevel | i16 | from preferences 0xE7E, clamped 0..2 (v >= 4; older: `!approved`) |

`CSourceInfo::GetCaptureType` returns 5 for non-camera sources (**confirmed** 0x3d965a).

## 9. Validation / detection

FlexColor (`CRawImageFile::Valid` 0x387cb2, **confirmed**):
* IFD0 must parse; then tag 0xB4C1 or 0xC51A must exist (a thumbnail is the 3F marker).
* Otherwise a DNG (0xC621 ColorMatrix1 present) is accepted only if Make starts with
  "Leica Digital Back DMR", "Digital Back DMR", "Leica Camera AG", "X29" or "Hasselblad" and no
  IPTC tag 0x83BB exists; these set `this+0x1c8 = 1` (DNG/Leica path, ignore).
* For native files the IFD0 must have no SubIFDs (`+0x1bc == 0`).

Internal file kind `CRawImageFile+0x1c8`: 0 native 3F, 1 DNG/Leica, 2/3 X12 camera image bank
(**confirmed**). Device type `+0x1a8` comes from `CSourceInfo` (0 scanner, 1 camera; default 2
when absent).

3FPlugin (`IsValidImaconFile` x86_64 0x8fa0, **confirmed**): uppercases the document path and
accepts it only if it contains `.FFF`. It does not look at any private tag.

## 10. Photoshop 3FPlugin behavior (x86_64 slice, **confirmed** unless noted)

* Built on stock libtiff (`/Udvikling/ImaconPlugin/Imacon3f/Mac/libtiff`), no custom field info
  registered: no immediate or data reference to 0xB4xx/0xC51x anywhere in the slice.
* Opens the file, `TIFFSetDirectory(0)`, reads ImageWidth, ImageLength, SamplesPerPixel,
  BitsPerSample, RowsPerStrip, Photometric, X/YResolution, PlanarConfig, then `TIFFReadScanline`
  rows (PluginMain 0xa4ed, reads at 0x947c..0x9529, 0xa803). So Photoshop sees only IFD0 as a
  plain 16-bit RGB TIFF, with no corrections applied.
* It can save back into the same file: `ValidateFileParamsOnWrite` refuses if mode or depth changed
  ("Image format has changed ... can't save the file"), then rewrites IFD0 strips in place with
  `TIFFWriteScanline`. `Prepare16bitRowBytes` 0x885c doubles each 16-bit sample with clamp to
  0xFFFF (Photoshop 0..32768 to file 0..65535) and swaps bytes when needed. The matching read side
  halving was not located (**inferred** to be done by the host or elsewhere).
* Private tags are preserved on save because only strip data is rewritten (**inferred**).

## 11. Reader checklist (scanner files)

1. Parse TIFF header (MM or II), IFD0, follow next-IFD pointers to IFD1 and IFD2.
2. Require 0xC51A (or 0xB4C1). Optionally require SourceInfo deviceType == 0.
3. IFD0: check spp 3, bps 16, compression 1, photometric 2. Read StripOffsets/ByteCounts (support
   multiple strips for robustness although FlexColor writes one). Convert each sample to file byte
   order native and `>> 2` to get 14-bit 0..16383 for the FlexColor pipeline (or keep 16-bit and
   rescale pipeline constants by 4).
4. Settings: read 0xC519: u32 length N, N bytes XML plist; decode `ImageSettings` array and
   `CurrentIx` (clamp to count-1). Fall back to 0xB4C5 binary, then 0xB4C0.
5. Source info: 0xB4C7, u32 length, then fields of section 8; use scanPPI for physical size.
6. Thumbnail: 0xC51A. Previews: IFD1 (8-bit corrected), IFD2 (16-bit uncorrected; `>> 2` unless
   0x0154 present).
7. IPTC from 0x83BB (or 0x8568, or the 8BIM 0x0404 block in 0x8649).

## 12. Writer checklist (to produce files FlexColor 4.8 opens)

1. Big-endian `MM`, 42, offset of IFD0.
2. IFD0 entries sorted ascending: 0xFE=0, 0x100, 0x101 (SHORT below 16384, else LONG),
   0x102 = {16,16,16}, 0x103=1, 0x106=2,
   0x111, 0x115=3, 0x116=height, 0x117=w*h*6, 0x11A/0x11B = 72/1 (FlexColor writes
   1179648/16384), 0x128=1, 0x83BB, 0x8568, 0x8649, 0xB4C5 (optional), 0xB4C7, 0xC519, 0xC51A.
3. Strip: big-endian u16 RGB, value = 14-bit value << 2 (low bits zero).
4. 0xC519: u32 N + XML plist `{CurrentIx, ImageSettings:[...]}`; pad the tag to a 400000-byte
   multiple if you want FlexColor to be able to rewrite in place (not required for reading).
5. 0xB4C7: u32 length + version 4 CSourceInfo with deviceType 0.
6. 0xC51A: u16 3, u16 w, u16 h, RGB8, long side 300.
7. IFD1: RGB8 corrected preview, NewSubfileType 1; IFD2: RGB16 preview `v*4 + (v>>12)`; next-IFD
   of IFD2 = 0. FlexColor tolerates their absence only partially (`ReadPreviewImage` returns -1
   and the app rescans/recomputes; **inferred**).
8. Payloads longer than 4 bytes go out of line; word-align is not enforced by FlexColor
   (`SelectTagOffset` 0x2fbcf6 picks free space), but aligning to 2 bytes keeps libtiff happy.

`crates/flexcolor-3f/tests/flexcolor_compat.rs` checks each rule on strict files Flexdrum
writes (with and without 0xB4C5), with its own TIFF parser, and the tag and type lists against
the real file's (the type list per tag is the real file's, so a writer change that alters a type
fails the test).

## 13. Open questions / blockers

* One real file so far (§14) settled byte order, preview size, the CSourceInfo strings and the
  binary settings layout. Still open by data: ColorCorr and DotColor order with non-zero values,
  several settings in one file, a 0xB4C0 file, a non-ASCII setting name.
* The memory budget in `AdaptHiresDimensions` (whether very large scans halve before the preview
  divisor) is not traced.
* Whether 3F scanner data is linear or gamma encoded (affects pipeline, not container).
* Plugin read-side scaling for Photoshop's 15-bit range not located.

## 14. Validation against a real file (FlexColor 4.8.13 Mac, Flextight 848)

Confirmed by dumping a real scanner 3F and decoding it with `flexctl inspect`:

* `MM`, three IFDs. FlexColor writes the private tag payloads first (0xB4C7 at offset 8, 0xC519 at
  64, 0xB4C5 at 400064), then IFD0 at 600064, then the strip. IFD0 has 20 entries, one strip, no
  PlanarConfiguration, X/YResolution 1179648/16384 with ResolutionUnit 1.
* IFD1: 596x739 RGB8, NewSubfileType 1. IFD2: 596x739 RGB16, NewSubfileType 0. So for this scan the
  preview long side is 739 px (about 1/12 of the scan).
* 0xC519: count 400000, u32 big-endian length 0x2B62 then the XML plist. 0xB4C5: count 200000,
  503 bytes used (one setting, body 491 bytes: correction 384, description 45), the rest zero.
  Every field decodes as §7.3 says and agrees with the XML; re-encoding the XML reproduces all
  200000 bytes.
* 0xC51A thumbnail: version 3, 241x300.
* 0xB4C7 (56 bytes): length 52, version 4, approved 0, deviceType 0, **scannerModel 5 for the 848**,
  darkStdDev 15.96 (float), WithOffset CDateTime (length 9, version 1, year 2026 as u16, then month,
  day, hour, minute, second, pad), scanPPI 3200, frame 11, flag 0, string1 `"4.8.13 Mac"` (the
  application), string2 `"FX04261010"` (**the scanner serial**), approvalLevel 0.
* IFD0 samples are FlexColor's gamma-2.0 14-bit values << 2. Running IFD2 through our port of the
  correction pipeline with the file's own setting ("Negative RGB standard") reproduces IFD1 to a
  mean of 0.87 8-bit levels per channel (86 % of samples within 1 level, none off by more than 25)
  without USM. With the USM port (the setting has USMAmount -60, radius 10, so it softens) the
  mean is 0.02 to 0.04 levels, p99 1, max 1. IFD1 has no ColorSync conversion (§5.2), so the
  residual was USM alone.
* A 3F re-saved by Photoshop (3F plugin) keeps IFD0's samples but drops every FlexColor tag; its low
  two bits are 0 or 3 (Photoshop's 15-bit round trip). `flexctl convert --import flexcolor` reads
  such files.

