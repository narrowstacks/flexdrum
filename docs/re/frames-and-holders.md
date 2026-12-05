# Frames, holders and automatic holder detection

Source: FlexColor 4.8.13 i386 decompilation (`re/decomp/CFrameManager.c`, `CFrame.c`, `CHolder.c`,
`CScannerSCSI.c`, `CCaptureFlow.c`, `TFrameWindow.c`, `TFramePic.c`, `TFrameListView.c`) and the data
tables `_kStdHolderTable` (i386 0x9078c0) and `_kStdFrameTable` (0x908620). Addresses are i386.
**C** = confirmed from code or data, **I** = inferred.

Two different things are called "holder id" in FlexColor, and keeping them apart matters:

- The **holder code**: a 15-bit number physically encoded on the holder and read optically by the
  scanner. Stored in `CHolder::HolderID` (u16). Example: 0x760a.
- The **holder frame**: the `eFrameType` that describes the whole holder (for example 55,
  "60x60 / 60x45"). Stored per frame at `CFrame+0x40` and returned by
  `CFrameManager::GetHolderFrameID` 0x2de3a4. This is the `holder` field in `crates/flextight/src/frames.rs`.

There is no function literally named `CFrameManager::HolderID` or `CustomFrameIdx` in this build. The
code-to-frame lookups are `HolderID2Frame` (0x2db502, and 0x2de56c with an offset out-parameter),
`FrameID2HolderID` 0x2db48c and `GetHolder` 0x2db1de. The custom-frame index helpers are
`CustomFrameIdx2Item` 0x2de9f8 and `Item2CustomFrameIdx` 0x2de01a (menu item to frame id).

## 1. Data model

### 1.1 CFrame (0x50 bytes)

One per frame type, standard or custom, in `_gFrameList`. **C** (ctor 0x2dd058, `EncodeTo` 0x2dc21c)

| Off | Type | XML key | Meaning |
|---|---|---|---|
| 08 | i32 | `Frame` | frame id (`eFrameType`). Standard < 100, custom >= 100 |
| 0C | i32 | `Model` | frame model: the standard frame whose geometry rules apply |
| 10 | f32 | (none) | unnamed, copied from the base frame; not persisted |
| 14 | f32 | `YOffset` | Y offset of the frame start along the holder, cm |
| 18 | f32 | `Width6k0m` | optical width, 6k CCD, scanner mode 0 |
| 1C | f32 | `Width6k1m` | optical width, 6k CCD, scanner mode 1 |
| 20 | f32 | `Width8k0m` | optical width, 8k CCD (type 1), mode 0 |
| 24 | f32 | `Width8k1m` | optical width, 8k CCD, mode 1 (**the 848 uses this**) |
| 28 | f32 | `Height` | frame length along the drum, cm |
| 2C | u32 | `ModelMap` | scanner model bitmask the frame is valid for (848 = 0x10) |
| 30 | u32 | `MenuMap` | per-model "show in frame menu" bits |
| 34 | u8 | (none) | reflective |
| 38 | i32 | (none) | frame category |
| 3C | string | `Name` | display name |
| 40 | i32 | (none) | holder frame (`eFrameType`), -1 if none |
| 44 | u8 | (none) | aperture number within that holder |
| 48 | string | (none) | holder frame name |
| 4C | i16 | (none) | name index into `FrameNames` (standard frames only) |

This settles the `aux` array in `frames.rs`: `aux[1]` (+0x14) is `YOffset` (**C**, by key name), and
`aux[2]`/`aux[3]` (+0x18/+0x1C) are the 6k-CCD widths, irrelevant to the 848. `aux[0]` (+0x10) has no
key and is never written to prefs.

### 1.2 CHolder (0x2c bytes)

One row per (holder code, aperture number) in `_gHolderList`. Row 0 of a multi-aperture holder is the
"overview" of the whole holder. **C** (ctor 0x2da660, `EncodeTo` 0x2da718)

| Off | Type | XML key | Meaning |
|---|---|---|---|
| 06 | u16 | `HolderID` | holder code |
| 08 | bool | `Alias` | alternate code for an existing holder; ignored by most lookups, never offered for custom use |
| 09 | u8 | `ApertureNo` | 0 = whole holder, 1..n = aperture |
| 0A | bool | `IsPhysicalAperture` | true for a real opening, false for a logical sub-frame of one opening |
| 0C | i32 | `Frame` | holder frame (`eFrameType`) |
| 10 | i32 | `Aperture` | frame used for this aperture |
| 14 | f32 | `ApertureOffset` | Y offset of the aperture frame, cm |
| 18 | u32 | `ModelMap` | scanner models the row applies to |
| 1C | u32 | `CourtesyMap` | models allowed to use the holder "by courtesy" (see 2.5) |
| 20 | f32 | `PhysicalOffset` | measured start of the opening, cm |
| 24 | f32 | `PhysicalWidth` | measured opening width, cm |
| 28 | f32 | `PhysicalHeight` | measured opening length, cm |

`_kStdHolderTable` uses 0x24-byte records: `+0` last-row flag, `+1` Alias, `+2` code, `+4` ApertureNo,
`+5` IsPhysical, `+8` ApertureOffset, `+0C/+10/+14` physical offset/width/height, `+18` Frame,
`+1C` Aperture, `+20` s16 ModelMap, `+22` s16 CourtesyMap (`InitHolderList` 0x2df4d0). **C**

### 1.3 Standard holder codes usable on the 848

Rows whose ModelMap includes 0x10, decoded from the table. Offsets and sizes in cm. **C**

| Code | Holder frame | Apertures (aperture frame @ ApertureOffset) |
|---|---|---|
| 0x7601 | 41 "24x36 / 36x24" | 1: 8 (36x24) @0.0; 2: 0 (24x36) @4.5 |
| 0x7602 | 2 "4x5" | single |
| 0x7603 | 3 "60x70" | single |
| 0x7604 | 40 "60x60x2" | 1: 1 @0.0; 2: 1 @6.5 |
| 0x7608 | 4 "A4" | single |
| 0x760a | 55 "60x60 / 60x45" | 1: 1 (60x60) @0.0; 2: 26 (60x45) @6.5 |
| 0x7701 | 6 "60x90" | single |
| 0x7702 | 37 "60x80" | single |
| 0x7703 | 30 "45x60" | single |
| 0x7704 | 38 "90x120" | single |
| 0x7705 | 12 "120x170" | single |
| 0x7706 | 33 "36x24x5" | 1..5: 8 @0.0, 3.6, 7.2, 10.8, 14.4 (5 physical openings) |
| 0x7707 | 10 "24x36x4" | one opening, logical 1..4: 0 @0.2, 3.9, 7.7, 11.5 |
| 0x7708 | 34 "60x170" | single |
| 0x7709 | 7 "60x120" | one opening, logical 1..2: 1 @0.2, 6.0 |
| 0x770a | 5 "4x6 Reflective" | single |
| 0x770b | 11 "60x60x3" | one opening, logical 1..3: 1 @0.2, 6.2, 12.2 |
| 0x770c | 36 "24x36x6" | one opening, logical 1..6: 0 @0.2 ... 19.1 |
| 0x770d | 35 "24x65" | single |
| 0x7715 | 31 "35 mm Slide" | single |
| 0x7277 | 61 "60 mm Slide" | single |
| 0x07d3 | 9 "24x36x2" | one opening, logical 1..2: 0 @0.0, 4.0 |

Alias rows (Alias = 1) that still resolve on the 848: 0x770e (60x90), 0x4001 and 0x0837 (A4),
0x6200/0x0023 (60x60x2), 0x4810/0x0409 (60x90), 0x4820/0x0209 (60x80), 0x4840/0x0109 (45x60),
0x4880/0x0089 (4x5), 0x4900/0x0049 (60x70), 0x7c00/0x001f (24x36 / 36x24). Each pair is the same code
read with its 15 bits reversed (0x0837 is the reverse of 0x7608), so they cover a holder whose code is
read from the other end, plus older code assignments. **C** for the values, **I** for the reason.

Rows for other models (not the 848): 0x7605, 0x7606, 0x7607, 0x7609, 0x07d1, 0x07d2, 0x07d4 (mask 0x420),
0x7716 slide feeder (0x4800), 0x0000/0x0001 roll feeder (0x1000).

## 2. Automatic holder detection

### 2.1 Where the code comes from

The holder code is **not** in any SCSI status byte. Neither `DF` (status/busy) nor any MODE SENSE
`5A` page carries it; page 0x27 byte 0x13 (`GetRollFeederHolder` 0x3341b6) is only used for the roll
feeder (model 0xd). **C**

Instead every holder carries an optical code strip that the CCD reads in transmitted light.
`CScannerSCSI::ScanFrameID` 0x3a50ac: **C**

1. `CheckFeederPosition`, then `UpdateFrameIDWhiteLevel` 0x3a0e44 (black offset, white level and
   integration time for a one-line read).
2. SET WINDOW for one full-width line at the current take, `WaitUnitReady`, set CCD shutter,
   `ScanMode(2,0,1)` (0xF0), wait for `DF` idle.
3. READ(10) type 1 of one RGB line, then decode it with `CFrameManager::FrameId` 0x2daaf6.
4. If neither "code found" nor "no holder" is reported, move the drum (0xE0, motor 1) by 2500 steps
   and retry. Attempts at offsets 0, 2500, 5000 and 7500 steps.

### 2.2 Code format (`CFrameManager::FrameId` 0x2daaf6, `ValidateIdBit` 0x2daa64)

Only the green sample of each pixel is used. **C** for the algorithm; physical interpretation **I**.

- Thresholds: `hi` = 0.75 x expected white (8000 of 16383 if not calibrated), `lo` = `hi`/2.
- The strip is 33 cells of nominally 0.08 cm (2.64 cm total), centered across the CCD field.
- "No holder" (bright everywhere): if the central window never has 3 consecutive pixels below `hi`,
  the read reports an empty drum.
- Start and stop marks: the first bright run from the left and the last from the right. Cell pitch is
  recomputed as (stop center minus start center) / 32, so the decode tolerates scale error.
- Validation: cells 0 and 32 must be bright, every odd cell 1..31 must be dark. A cell is "bright" or
  "dark" if it contains a run of at least 1/7 cell above `hi` or below `lo`.
- Data: 15 bits in the even cells 2..30. Bit i is set when cell (30 - 2i) is bright, so cell 30 is the
  LSB and cell 2 the MSB.

`ScanFrameID` returns `(empty, found, code)`. `CScannerSCSI::FrameId` 0x3ae094 turns that into a frame:
**C**

| Result | Frame value | User message (ScannerErrors) |
|---|---|---|
| empty drum | -1 | "No holder inserted!" |
| no valid code after 4 tries, or code 0 | -2 | "Holder not recognized!" |
| code known but not for this model or aperture | -3 | "Invalid holder!" |
| frame fails `CheckFrameLegality` | error 0x13 | "Illegal frame!" plus the reason |
| frame 44 (slide feeder holder) | loops | Scanner message "Please carefully remove the inserted holder..." then reads again |

The group/item numbering of the message factory is inferred by matching string meaning
(ScanPreview maps -1/-2/-3 to items 11/13/10, which are those strings when counted from 1).

### 2.3 Mapping code to frame

`HolderID2Frame(code, 1)` 0x2db502: **C**

1. Scan `_gHolderList` for a row with `HolderID == code`, `ApertureNo == 1` and
   `ModelMap & scannerMask != 0` (848 mask 0x10). Alias rows are **not** excluded here.
2. Found: return the row's **holder frame** (`Frame`, +0x0C), not the aperture frame. So 0x760a
   returns 55, 0x7707 returns 10.
3. Code present but no row matches: -3. Code absent: -2.

Then, if the caller asked for aperture probing (preview does, 3F scan does not) and the holder frame
is 55, 40, 41 or 33, FlexColor scans each aperture quickly with `FrameApertureUsed` 0x3a665e (low-res
read of the central 80 % of the aperture fed to `CFilmDetector`) and narrows the frame: **C**

- Exactly one aperture holds film and the holder is 41 or 55: use that aperture's frame
  (`Frame2Aperture`), for example 55 with only aperture 2 used gives 26 "60x45".
- Holder 40 or 33 with only aperture 1 used: use aperture 1's frame (1 "60x60" or 8 "36x24").
- Otherwise keep the holder frame, which scans all apertures.

`HolderID2Frame(code, ap, &offset)` 0x2de56c also returns the aperture's Y offset.

### 2.4 When detection runs

| Trigger | Function | Notes |
|---|---|---|
| Every preview | `CCaptureFlow::ScanPreview` 0x290a0c | Only if the AutoFrame pref is on, Protocol 2, model not 0xb or 0xd, and the current frame's category is not 5. Probing on. If the frame changes, the UI callback updates the frame selector before the preview. On error the drum is homed and no preview is made. |
| Start of a 3F scan | `CCaptureFlow::Scan3F` 0x293a64 | Gated by the 3F window's own copy of the flag. No probing. If a stored crop exists and the detected holder does not contain its aperture (`DoesHolderContainAperture`), error "Invalid holder!". |
| "Scan holder" custom frame | `CScannerSCSI::ScanHolder` 0x3ad5f4 | Always reads the code first (except model 0xb). |
| Service window | `FrameIDEdgePosition` 0x3a18e2 | Finds the drum position of the code edge. |

It does **not** run on connect, on a timer, or before a final scan; the final scan uses whatever frame
the preview settled on. `TPreviewWindow::CheckPreviewFrame` 0xe7e1e turns the pref off temporarily
for a re-preview of the same frame. **C**

The 848 (model 5, Protocol 2, category 0 frames) takes the full path. **C** by code path; that
Hasselblad 848 holders carry the strip is **I** (the table has 848-masked codes for every 848 holder).

### 2.5 Courtesy holders

When the lookup returns -3, `UpdateForCourtesy` 0x2de148 checks the code's `CourtesyMap`. If it
includes the current model, the holder frame is accepted and the model bit is added permanently to the
holder rows' and aperture frames' `ModelMap` (saved with prefs). Only 0x7705 (120x170) has a courtesy
map (0x2000) in the standard table, so this never matters for the 848. **C**

### 2.6 User preference

- `CPreferences::Get/SetAutoFrameRecognition` 0x34c276/0x34c286, field `CPreferences+0x8d7`,
  saved under the key `AutoFrame` in the main preferences. **C**
- Exposed twice: checkbox `aufr` "Automatic frame recognition" in the Preferences window, and checkbox
  `afrm` "Auto frame recognition" (tooltip "Enable automatic frame recognition") in the preview
  window. **C** for the bindings, strings from `Localized.rsrc`.

## 3. Custom frames and custom holders

### 3.1 Id ranges and limits

| Range | Meaning | Source |
|---|---|---|
| frame id < 100 | standard frame | `SetStandardFrameInfo` 0x2dd2b8 |
| frame id >= 100 | custom frame; lowest unused id from 100 up | `GetFreeCustomFrameNo` 0x2dc646 |
| code 0x0800..0x0FFF | virtual holder (no physical code), lowest unused from 0x800 | `GetFreeVirtualHolderID` 0x2dbd10 |
| code 0x1000..0x4FFF | physical custom holder code, valid if unused or already custom (not an alias) | `ValidCustomHolderID` 0x2db294 |
| code 0x0800..0x4FFF | rows in this range are user data and saved | `WriteTo`, `ReorderApertures`, `DeleteCustomHolder` |

All **C**. There is no cap on the number of custom frames. `GetFreeVirtualHolderID` has no overflow
check and would return 0x1000 after 2048 virtual holders, colliding with the physical range (**C**,
latent bug).

The high nibble of a physical custom code sets the maximum aperture length
(`CustomHolderMaxApertureHeight` 0x2db0ee): < 0x1000 11.7 cm, 0x1xxx 12.5, 0x2xxx 18.5, 0x3xxx 24.5,
0x4xxx 28.0. The frame window clamps against the smaller of that and the category maximum
(`TFrameWindow::MaxApertureHeight` 0xa6338). **C**

### 3.2 Creating a custom frame

`TFrameWindow::NewCustomFrame` 0xa8680 shows a dialog with a name field and a "Scan holder" checkbox
(disabled below Protocol 2). Names are trimmed, must be non-empty and are compared case-insensitively
with all valid frames (`NameUsed` 0x2ddc1a); a duplicate only triggers "Duplicate name! Proceed
anyway?". **C**

**Copy mode** (checkbox off): `CFrameManager::InitCustomFrameInfo(id, base, name)` 0x2de6e8 creates
frame `GetFreeCustomFrameNo()` from the selected frame (or the current preview frame). Model =
`CalculateFrameModel(base)` 0x2de5da, which on the 848 is 13 "Transmission" for a non-reflective
category-0 base and the base's own model otherwise. `CFrame::InitCustomFrameInfo` 0x2dcdd4 copies
YOffset, all four widths, height, reflective flag and category from the base, sets ModelMap from the
model, MenuMap = ModelMap, and clears the holder link. **C**

**Scan mode** (checkbox on): `TFrameWindow::ScanHolder` 0xa7b66 calls `CScannerSCSI::ScanHolder`
0x3ad5f4, which reads the code, then sweeps the drum with `ScanHolderForAperture` 0x3977c0 to find each opening
(start at 1.3 cm, reference 2.9 cm, search length from the holder's maximum aperture length). Per
opening it records, rounded: **C**

| Field | Value |
|---|---|
| physical offset | opening start - 2.9 cm |
| physical length, width | measured |
| frame YOffset | opening start - 0.35 - 2.9 cm, snapped to 0 within +-0.15 |
| frame height | opening length + 0.7 cm, 0.1 cm steps |
| frame width | opening width + 0.4 cm, 0.1 cm steps |

With more than one opening it appends an overview entry (ApertureNo 0) spanning first to last opening
with the widest width. No openings gives "Invalid holder! No Custom frames added." Then: **C**

- Each entry becomes a custom frame via `SetCustomFrameInfo`, named "name" for the overview and the
  name plus the aperture number for the others.
- Holder code: the scanned code if `ValidCustomHolderID` (any previous definition of that code is
  deleted first); otherwise, if there are several openings, a new virtual code; a single opening with
  no usable code gets no holder rows at all.
- `SetCustomHolderInfo` 0x2dccfc writes one CHolder row per entry: holder frame = the overview frame
  (the last entry), aperture frame = that entry's frame, IsPhysical = ApertureNo > 0, ModelMap from
  model 13. `SetHolderPhyApInfo` 0x2dbc60 stores the measured physical box.
- `UpdateCustomFramesHolderInfo(holderFrame)` 0x2debf2 copies holder frame, aperture number and holder
  name into each aperture frame (+0x40/+0x44/+0x48).

A scanned physical custom code is then recognized automatically by the normal detection path, because
its rows sit in `_gHolderList` like standard ones.

### 3.3 Editing (`CFrameManager::SetCustomFrameInfo` 0x2de8be, `CFrame::SetCustomFrameInfo` 0x2dd8e4)

Arguments: frame id (-1 allocates a new one), model, Y offset, width, height, name. **C**

- ModelMap is reset from the model; reflective flag and category come from the model frame.
- Width goes only into the slot for the current scanner's CCD type and scanner mode (Width8k1m on the
  848). If the model is "strict" the width is forced to the model frame's width. `StrictModel`
  0x2da98e: in scanner mode 1, models 13, 14, 15, 28, 31, 44, 45, 50 and 61 are free-width; everything
  else is strict.
- If Y offset + height exceeds the category's maximum length, the offset is pulled back by the
  overhang, clamped at 0, and the height shrinks by whatever is left.
- `SetCustomFrameName` 0x2de6a4 only renames (id >= 100).

The frame window (`ValidateField` 0xa73b8) keeps values as integers in 1/10000 cm and shows them in mm
with three decimals (`Format2Value` 0xa642a). Limits: width 0.1 cm up to `GetMaxWidth(category)` (or
the scanner's optical maximum for authorized service users), with a warning below `MinimalWidth`;
width can also be typed as dpi (`DPIWidthConversion`); height at least 0.1 cm and offset + height at
most `MaxApertureHeight`; offset + height at most `GetMaxHeight(category)`. Changing the model popup
re-runs `InitCustomFrameInfo` from the new model. Width and dpi are editable only for free-width
models; the model popup is disabled for frames that belong to a multi-aperture holder. **C**

### 3.4 Splitting (`TFrameWindow::SplitCustomFrame` 0xa90d2)

Turns one custom frame into a strip of N equal sub-frames, like the standard 24x36x4 holder. **C**

- Maximum N = floor((H - 0.7) / 1.2) (`MaxSplitApertures` 0xa61a4); the button is enabled when that
  is at least 2 and the frame is custom and not already part of a multi-aperture holder.
- Holder code: the frame's existing code, else a new virtual one.
- `CreateOverview` 0x2dcc3a adds row ApertureNo 0 with the original frame as both holder and aperture
  frame.
- Sub-frame i (1..N): pitch p = (H - 0.7) / N, YOffset = Y + (i - 1) p, height = p + 0.7, same width
  and model, name = original name plus i. Each gets a CHolder row with IsPhysical = false.

### 3.5 Deleting

`TFrameListView::DeleteSelectedFrames` 0xa3776 confirms ("Delete the custom frame "#"?" or "Delete
selected frames?") and, per frame, calls: **C**

1. `DeleteCustomHolder(frame)` 0x2dd89c: if the frame is a holder overview, delete every non-alias row
   with that code (`DeleteCustomHolder(code)` 0x2dbfbe) and clear the holder link of the member frames
   (`RemoveCustomFramesHolderInfo` 0x2dd7ce). The member frames survive as stand-alone frames.
2. `DeleteCustomHolderAperture(frame)` 0x2ded7e: remove the row whose aperture frame is this one, then
   `ReorderApertures` 0x2decbe renumbers the rest 1..n (a lone survivor becomes aperture 1).
3. `DeleteCustomFrame(frame)` 0x2dbebe: remove the CFrame (ids >= 100 only).

Standard frames cannot be deleted, only hidden from the menu (`SetFrameInMenu`, the window's `pref`
button; `defa` restores the defaults from the standard table's menu column).

### 3.6 Persistence

**Current format** **C**: `FlexColor Frame Preferences.xml` in the FlexColor preference folder (Mac
`FindFolder`, ~/Library/Preferences: **I**). Written by `SavePreferences` 0x2dcaac through
`CKeyCoderMac`, which builds a CFDictionary and serializes it with `CFPropertyListCreateXMLData`, so it
is an XML plist. Root keys `Frames` and `Holders`, each an array of dictionaries with the keys in the
tables of 1.1 and 1.2 (plus the generic `streamableVersion`, **I**). Integers are plist integers,
floats are plist reals, `Alias`/`IsPhysicalAperture` are booleans.

The whole lists are written, standard entries included, but on load (`InitFrameManager` 0x2df718): **C**

- `InitStandardFrameList` 0x2dd402 rebuilds every standard frame from `_kStdFrameTable` and keeps only
  the saved `MenuMap`. Custom frames (id >= 100) are kept as saved.
- `InitHolderList` 0x2df4d0 drops saved standard rows and re-adds them from `_kStdHolderTable`,
  keeping a saved ModelMap only where a courtesy bit was earned. Rows with codes 0x0800..0x4FFF that
  are not aliases are kept.
- `FinalizeFrameList` 0x2dee1a masks MenuMap with ModelMap, re-derives reflective, category and
  ModelMap of custom frames from their model frame, and rebuilds the holder link fields.

**Legacy format** **C**, read only if the XML file is missing: binary `FlexColor Frame Preferences`
via `ReadFrom` 0x2def38 (writer `WriteTo` 0x2dc6c2, stream version 3). After the `CStreamable` header:

1. u16 count, then per standard frame: u16 id, i16 ModelMap, i16 MenuMap.
2. u16 count, then per custom frame: u16 id, u16 model, f32 YOffset, f32 Width6k1m, f32 Width8k1m,
   f32 Height, i16 ModelMap, i16 MenuMap, string name (at most 31 bytes). Mode-0 widths are taken from
   the model.
3. u16 count, then per custom holder row: u16 code, u8 ApertureNo, bool IsPhysical, f32
   ApertureOffset, u16 holder frame, u16 aperture frame, i16 ModelMap.
4. Version >= 2: u16 count, then per row: u16 code, u8 ApertureNo, f32 PhysicalOffset, f32
   PhysicalWidth, f32 PhysicalHeight.

Byte order of `CStream` is not checked here (**I**: big-endian, as on PPC).

### 3.7 What the frame window shows

`TFrameWindow` holds a frame list (`flst`, `TFrameListView`, optionally "Sort frames by holder" which
groups apertures under their holder), a picture (`fpic`, `TFramePic`) and the edit fields `name`,
`type` (model popup), `yoff`, `widt`, `dpi `, `heig`, plus buttons `new `, `dele`, `spli`, `pref`,
`defa`. **C**

`TFramePic::Draw` 0xa54c2 draws a scaled schematic of the selected frame's **holder**: a gray holder
body, every physical opening (`GetPhyApOffset/Width/Height`) as a light rectangle, and the selected
frame's scan area (YOffset, width, height) highlighted. The scale depends on category (film, reflective,
other). **C** for the calls, **I** for the exact colors and layout.

## 4. Notes for the Rust implementation

Keep:

- The two-level model: frames (geometry) and holder rows (code to frame, with per-aperture frames and
  offsets). It handles single, multi-opening and single-opening-multi-frame holders with one structure.
- Optical code reading as the only source of the holder id, with the "empty drum" and "unknown code"
  outcomes and retry at four drum offsets.
- The probe step for 41/55/40/33 that picks the loaded aperture automatically.
- Scan-to-create custom holders (margins 0.35 cm per end and 0.4 cm in width) and split-into-N.
- The 848 free-width rule: custom frames based on Transmission (13) can take any width.

Pain points to avoid:

- Numbers in 1/10000 cm, prefs keyed by display order, and the per-CCD/per-mode width slots that leave
  three of four widths stale. Store one width per frame for the 848.
- Custom frame identity is a bare integer from 100 and names only need to be "probably unique";
  deleting and recreating reuses ids, which breaks anything that stored the old id (3F files store the
  frame number). Use stable ids and keep the original geometry in the output file.
- Virtual code allocation can overflow into the physical range; the overview frame doubles as the
  holder identity, so deleting it silently dissolves the holder.
- Standard data is saved and then thrown away on load, so a user cannot correct a standard offset.
- Detection only runs at preview time and is a global toggle duplicated in two windows; a modern UI can
  show the detected holder live after insertion (one line read is cheap) and keep per-session overrides.
