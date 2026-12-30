# Flextight 848 scan flow: from UI command to corrected pixels

Source: FlexColor 4.8.13 i386 (`re/FlexColor.i386`), Ghidra decompile in `re/decomp/`. All addresses are i386
virtual addresses of function entry points (the `// <address>` line in the decomp). Member offsets are given
as `this+0xNNN` on the `CScannerSCSI` object (the runtime class is `CScannerSCSIMac`, vtable `0x5d3ce0`, which
only overrides OS glue and `SwapBuffer`).

Tags: **confirmed** = read directly from code or binary data; **inferred** = interpretation of confirmed
behavior (naming, physical meaning, or something only reachable through data we do not have).

Opcode and mode-page details belong to the opcode-table doc; calibration internals (integration-time search,
flash position tables, focus) belong to the connect/firmware/calibration doc. They are referenced here by
method name and opcode only.

---

## 0. What the 848 is, inside FlexColor

| Fact | Value for the 848 | Evidence |
|---|---|---|
| Internal model (`this+0x64`) | 5 | `CalcModel` 0x391726 returns 5 for product "Flextight 848" (**confirmed**) |
| Protocol (`CScanner::Protocol` 0x38e876) | 2 (the newer FireWire protocol) | `_kModelProperties[5]+0x50` = 2 (table at 0x4fb100, stride 0x58) (**confirmed**) |
| Base model (`this+4`) | 0 | `SetCCDInfo` 0x3944e2 copies `_kModelProperties[5]+0x54` (table copy at 0x4fb720) = 0 (**confirmed**). So every `this+4 == 2 && category == 5` (flatbed) branch and the `this+4 == 1` mirror flip are dead for the 848. |
| CCD type (`this+0x494`) | 1 (9 um pixel pitch) | `SetCCDInfo` forces 1 when protocol == 2 (**confirmed**); 0.0009 cm pitch used in all optics math (**confirmed**) |
| CCD pixel count (`this+0x6d0`) | 7992 (0x1f38) | `SetCCDInfo` (**confirmed**) |
| Default number of take levels (`this+0x16`) | 4 | `SetCCDInfo` (**confirmed**) |
| Preview width (`this+0x14`) | 666 px (0x29a) | `SetCCDInfo` protocol-2 branch (**confirmed**) |
| Take factors (`_kTakeValue` 0x4fbca0, row `this+0x494`) | row 1 = {1, 2, 3, 4, 6, 12}; only indices 0..3 usable (see section 5) | binary dump (**confirmed**) |
| Max / min optical dpi per frame category | max 8000 for categories 0, 2, 3, 4; min 950; categories 1 and 5 unsupported (0) | `_kModelProperties[5]` +0x10..0x24 (max), +0x30..0x44 (min) (**confirmed**) |
| Model options mask (`ModelHasOption`, +0x08) | 7 (no bit 0x10, so no front-panel scan-button cancel) | (**confirmed**) |
| Mirror | none (`CScannerSCSI::Mirror` 0x390fb6 = base `CScanner::Mirror` (0) xor (base model == 1)) | (**confirmed**) |
| Gearing factor (`GearingFactor` 0x39f274) | 1.0 (only model 0xD or the `DrumGearing` debug key change it) | (**confirmed**) |
| Temperature-compensated dark (`UseTempCompensation` 0x38f006) | off (protocol 2 and model not in {0xB, 0xA, 0xE}) | (**confirmed**) |
| Auto-focus-before-white (`PerformAutoFocusBeforeWhite` 0x394814) | false; focus runs after calibration, final scans only | (**confirmed**) |

Physical interpretation of "take": the optics are always zoomed so that the full 7992-pixel CCD spans the
frame width ("take one dpi"); a take value N makes the scanner bin N CCD pixels horizontally and step the
drum N times coarser, giving `TakeOneDpi / N`. Evidence: raw line width = 7992/N, dark reference pixels =
24/N, RGB line gap = 12/N lines, integration limits tabulated per take (`_kIntegrTime` 0x4fbd00). (**inferred**,
the mechanism is in firmware; the host-side arithmetic is **confirmed**.)

---

## 1. Scan sequences

### 1.1 Call chain from the UI

| Step | Function | Notes |
|---|---|---|
| Preview button / menu | `TPreviewWindow::ScanPreview` 0x0e7216 -> `CCaptureFlow` (CCaptureFlow.c:3154) -> `CImageData::ScanPreview` 0x2f082c | sets `this[0x480]` (allow true-res in preview) around the call (**confirmed**) |
| Preview spec | `CScanner::PreviewScanSpec` 0x38e638 | `CScanSpec(frameWidth = 666, width = 666, height = round(666 * FrameHeight / FrameWidth))`, then `ScaleToPixels(maxPixels)` and `ScaleToMaxDim(3900, or MaxPreviewHeight capped at 4000)` (**confirmed**) |
| Line pump | `CImageData::Scan` 0x2edd96 | calls `StartScan(desc, preview = (spec != 0), progress, 0, 0, spec, false, 0)` (**confirmed**) |
| Final scan | `TPreviewWindow::MakeFinalScan` 0x0dfa14 / `CBatchItem` -> `CImageData::DoScanNew` 0x2f0068 | `StartScan(desc, false, progress, 0, 0, NULL, false, 0)` (**confirmed**) |
| 3F (raw) batch | `TScan3fWindow::Scan3F` 0x0ef21e -> `TPreviewWindow::Scan3FSession` 0x0e6608; resolution from `TScan3fWindow::Calc3fResolution` 0x0ed966 = `TakeResolution(0) * pct / 100` or `CalcResolutionFromFormat` | (**confirmed**) |
| Settings | `CImageDescription`: resolution `+0x26` (ushort dpi), zoom `+0x08` (%), crop left/right/top/bottom `+0x0c/+0x10/+0x14/+0x18` (cm), resize level (1..3), adaptive light, mirror, descreen | `ActualResolution` 0x2f6d72 = `res * zoom / 100`; `ScanPixWidth` 0x2f7e28 = `round((cropR - cropL) * ActualResolution / 2.54)`; `ScanPixHeight` 0x2f7e7a likewise (**confirmed**) |

The line pump loop (`CImageData::Scan`, **confirmed**): `LineReady` (vt 0x78), `BufferFreeSpace` (vt 0x74,
drain the scanner first when > 20 %), `NextLine` (vt 0x44) into a 16-bit RGB buffer, `AddGamma` (vt 0x94),
`CLineBuffer::PutLine`, then per buffered line: `CImageBuffer::WriteLine` (stored copy) and
`CLineCorrection::Correct` (host color pipeline). `NextLine` itself calls `StopScan` after the last line.

### 1.2 Scanner-layer sequence (`CScannerSCSI::StartScan` 0x3b2922)

Numbers in brackets are the SCSI command and CDB as built by `CHWInterface::SendCommand` 0x2e50dc
(10-byte CDB for opcodes with `op >> 5` not 0 or 6: `op, flags, p3[31:24], p3[23:16], p3[15:8], p3[7:0],
len[23:16], len[15:8], len[7:0], 0`; 6-byte CDB otherwise). (**confirmed**)

1. `ConfirmScanner` / `FindScanner` if needed; clear `_gCancelFromScanner`. `this[0x1fc] = !this[0x1fa]`
   (`0x1fa` = calibrate-only mode, returns before step 6).
2. **`StartScanPrepare` 0x3a6d5c**
   - Reset per-scan state (`this+0x46c` y-scale = 1.0, focus offset `this+0x448` = 0, ...).
   - Protocol 2: `UpdateBlackOffset(false)`; read mode page Scanner Status (`CModePage::Read` on `this+0x658`) to
     check table-down / slide-mode / feeder; `CheckFeederPosition`.
   - `CImageDescription::Validate`, `CheckFrameLegality`.
   - Loop: `SetCurrentPositions(frame)` (section 5.3), choose take (`this+0x48`):
     - preview with spec: largest take index `t` (from `NoOfTakes-1` down) with
       `MaxTake * 666 / take[t] >= spec.frameWidth`; with MaxTake 4 and frameWidth 666 this is **take 4**.
     - otherwise `FindTakeValue` 0x3940bc (section 5.2).
     - `ValidateTake` 0x394294 clamps to `MaxTake`; `CheckTakeResolutionBoundry` 0x39fb72 probes the firmware
       (SET WINDOW + `ScanMode(1,3,1)` [0xF0]; sense 0x900/0x902 = rejected, raise the per-take minimum dpi
       `this+0x230[take-1]` and retry with a coarser take). (**confirmed**)
3. **`StartScanSetup` 0x3a3484** computes the window (section 2) and calls `SetWindow(0)`:
   [0x24 SET WINDOW, CDB `24 00 00 00 00 00 00 00 44 00`, 68 data bytes]. Also `SetLineGaps` 0x394b92,
   creates the `CResize` objects, opens debug dumps.
4. Calibration, unless `ReuseBlackAndWhite` 0x39fce2 says the stored dark/white still match (same model, take,
   `TakeOneDpi`, adaptive light, integration time known, and `this[0x444]` valid). For the 848 a match always
   skips calibration because auto-focus-before-white is false. **`StartScanCalibrate` 0x3b1bd6** (protocol 2):
   1. Save x/width; set window to full CCD width: `x = 0`, `width = 7992/take`, `rawWidth = width + 24/take`;
      `SetWindow(0)` [0x24].
   2. `AdjustIntegrationTime(&t, true, true, true)` 0x39e2fe: SET WINDOW [0x24] with integration 0/1,
      `ScanMode(1, 3 or 1, ...)` [0xF0]; on sense 0x900/0x902 iterate CCD shutter (`SetCCDShutterTime`) in 5 %
      steps reading single lines [0x28] until the peak of the central 75 % is below 15251; finally
      `ForcedIntegrationTime`. Details: calibration doc.
   3. `SetWindow(t)` [0x24] (integration time field = t).
   4. `ScanMode(1, 2, 1)` [0xF0 CDB `F0 00 01 01 00 01 00 00 02 00`, 2 bytes out] (light on / white mode,
      **inferred** meaning).
   5. `WhiteCalibration(false)` 0x3a7704: 50 lines (`WhiteCalLines` 0x39d652) via `CReadBuffer` (10 lines per
      READ), lines 0..5 discarded, remaining lines summed per column-channel into `float white[]`
      (`this+0x3ec`) and divided by the count. (**confirmed**)
   6. `ScanMode(0, 2, 1)` [0xF0] (light off, **inferred**). The scanner then reports busy (DF `08 01`)
      for about 0.8 s and FlexColor waits for DF `00 00` (then reads mode page 0x20) before the first
      dark READ; reading earlier returns lit lines (dark average ~4000). (**confirmed** by a
      `tools/re/scsiscan-trace` capture of Windows FlexColor 4.8.9.1 on an 848, which also shows 18 READs
      of 10 lines, i.e. 180 dark lines, at take 4.) `DarkCalibration(&flag)` 0x3a23cc: 60 lines
      (`DarkCalLines` 0x39c096, default `this+0x3da` = 0x3c), lines 0..5 and the last 4 discarded, integer
      average per column-channel into `int dark[]` (`this+0x3dc`, copy in `this+0x3e0`). If min dark (past the
      special pixels) < 3 or max > 800 the flag is 1/2: retry after `ScanMode(0, 3, 1)` (and for flag 2 a drum
      move `MoveMotor(1, 0, 5)`). (**confirmed**)
   7. If adaptive light: read Mainboard mode page integration time `I`, `SetWindow(I * (adaptive + 100) / 100)`.
   8. `FinishDarkAndWhiteCalibration` 0x39b79c builds the gain table (section 4.2).
   9. Restore x/width, `SetWindow(t)` [0x24].
5. **`StartScanLimitDrumVelocity` 0x39fea6** (non-reflective only, needs saved integration time
   `this+0x420`): `N = int(333333 / (TakeOneDpi * yScale * integration / take) + 0.99)`. If `N >= 2`, set
   `this[0x1f9] = 1`, `yScale *= N`, recompute y offset and raw line count (`lines * yScale / ResizeFactor`),
   rebuild the vertical `CResize`, `SetLineGaps`, `SetWindow(0)` [0x24]. The scanner then over-samples
   vertically N times and the host down-samples. (**confirmed**; reading it as a maximum drum speed is
   **inferred**.)
6. **`StartScanCorrection` 0x3b24f6**
   - Optional film detector setup.
   - Final scans only (`this[0x17] == 0`), transmissive, `this[0x1f8]` (auto-focus enabled, default 1):
     `FocusCorrection(&this+0x448)` 0x3a1cce: SET WINDOW for a focus sweep, `ScanCommand(6, 8)`
     [0x1B], read lines, `CalcFocus` sharpness, pick best, stop [0xDB]; the result is added to both CCD and optic
     positions by `SetCurrentPositions`. Then `SetWindow(0)` [0x24]. Preview never focuses. (**confirmed**)
   - **`ScanCommand(1, opt)` 0x39474c** [0x1B SCAN, 6-byte CDB `1B 00 opt 01 01 00`, `opt = 8` if
     `this[0x488] == 0` else 0 (default 0), transfer length 2]. (**confirmed**; direction is device-to-host per
     `CHWInterface::CommandDirectionOut` 0x2e51fe since 0x1B is not in its OUT list.)
   - Pre-fill the line-gap ring: read `2g + 1` lines (`this+0x3d6`) one at a time, synchronously
     [0x28 READ, CDB `28 00 01 00 01 00 len 00` with `len = rawWidth * 6`], each passed through
     `SwapBuffer` and dark subtraction (`AdjustDarkOffset`).
   - Create the async double-buffered `CReadBuffer` (0x38bcca) for the remaining `this+0x34` lines, 20 lines per
     READ maximum (section 3.4).
7. Host loop calls `NextLine` 0x3aa25c per output line (section 4).
8. **`StopScan` 0x3a4d1a** (protocol 2): wait for the outstanding async read, send [0xDB, 6-byte CDB
   `DB 00 00 00 00 00`, no data], `WaitUnitReady`, reset `yScale`/gearing to 1.0, free the `CReadBuffer`,
   return the feeder if any. (**confirmed**)

`CancelFromScanner` 0x391d6a only polls the scan button when model option 0x10 is set (not on the 848); on the
848 cancel comes from the progress object or `_gCancelFromScanner` set in `ReadData`/`DataReady` when a
READ fails with status 2 and sense 0x9F0. (**confirmed**)

### 1.3 Preview versus final

| Aspect | Preview (`ScanPreview`, spec given) | Final (`DoScanNew`) |
|---|---|---|
| `this[0x17]` | 1 | 0 |
| Area | whole frame: x offset 0, crop ignored; y offset = frame Y offset only | crop applied (left/top), frame Y offset + crop top |
| Take | largest take with `4 * 666 / take >= 666`, i.e. **4** (1998 px across the frame) | `FindTakeValue` from requested dpi and resize level |
| Horizontal | scanner delivers `7992/take` px, host `CResize` to 666 | scanner delivers `ScanPixWidth / ResizeFactor` px, host resize to `ScanPixWidth` |
| Vertical | `yScale = this+0x46c = ResizeFactor = 666 / (7992/take)`; SET WINDOW resolution is multiplied by it, so the scanner directly produces `spec.height` lines; `this[0x1f9] = 1` | `yScale = 1` unless the drum-velocity limit raises it; host resizes lines by `ResizeFactor` |
| Line gap | `round(12/take * yScale)` | `12/take` (times `N` after velocity limit) |
| Focus | never | `FocusCorrection` unless reused |
| Output | `CPreviewLineHandler` into offscreen pixmap plus `CImageBuffer` | `CLineCorrection` -> file line handler |

(All **confirmed** from `StartScanPrepare`, `StartScanSetup`, `GetXOffset` 0x38e37a, `GetYOffset` 0x390bf4,
`StartScanCorrection`.)

---

## 2. SET WINDOW (opcode 0x24) as sent to the 848

Built by `SendSCSISetWindow(long x, long y, long w, long h, short take, ulong drumPos, ulong opticPos,
ulong ccdPos, float takeOneDpi, bool reflex, bool flatbed, short precision, short mode, ulong light)`
0x39d738; normal scans go through `SetWindow(ulong light)` 0x39fa88 ->
`SendSCSISetWindow(this+0x40, this+0x44, this+0x38, this+0x34, take, Precision()?2:0, 0, light)` 0x39e242.
`SetWindow` calls `SetCurrentPositions` first, so the motor positions are always recomputed.

CDB: `24 00 00 00 00 00 00 00 44 00` (transfer length 0x44 = 68 bytes, host-to-device). Protocol 2 writes
all multi-byte fields **little-endian** (byte loop `buf[off+i] = v; v >>= 8`), unlike the big-endian layout used for
protocol 0/1 scanners. (**confirmed**)

| Offset | Size | Field (protocol 2) | Value in a normal scan |
|---|---|---|---|
| 0x00-0x05 | 6 | header, zero | 0 |
| 0x06-0x07 | 2 | window descriptor length | `00 3C` (byte 7 = 0x44 - 8) |
| 0x08-0x09 | 2 | window id / reserved | 0 |
| 0x0A-0x0D | u32 LE | scan resolution in 1/10000 dpi (units **inferred**) | `R = trunc(trunc(trunc(takeOneDpi * 10000 / take) * gearing) * yScale)`; the `yScale` factor only when `this[0x1f9]`. `R < 100` throws "SetWindow - dpi too low". In mode 2 the divisor is forced to 1. In mode -1 (flatbed white) `R = WhiteCalLines * 31750`. |
| 0x0E-0x11 | u32 LE | x offset, take-binned CCD pixels | `this+0x40` |
| 0x12-0x15 | u32 LE | y offset, lines at the scan resolution | `this+0x44` |
| 0x16-0x19 | u32 LE | width in pixels (excluding dark reference pixels) | `this+0x38` |
| 0x1A-0x1D | u32 LE | number of lines | `this+0x34 + 1 + this+0x3d6` (image lines + 1 + `2g+1` ring lines) |
| 0x1E-0x2F | 18 | zero | 0 |
| 0x30 | u8 | 1 = transmissive, 0 = reflective | `!reflex` (1 for film) |
| 0x31 | u8 | take (binning factor) | 1..4 |
| 0x32-0x35 | u32 LE | integration time | written only when `light != 0` or mode == 2: `ForcedLightToIntegrationTime(light, take)` 0x3915d8. Otherwise left 0 (scanner keeps its current value, **inferred**). |
| 0x36-0x39 | u32 LE | CCD motor position | `this+0x1e8` |
| 0x3A-0x3D | u32 LE | optic (lens) motor position | `this+0x1e4` |
| 0x3E-0x41 | u32 LE | drum position | `this+0x1ec` |
| 0x42 | u8 | flatbed flag | 0 on the 848 (only base model 2, category 5) |
| 0x43 | u8 | zero | 0 |

`light` encoding (`ForcedLightToIntegrationTime`, **confirmed**): 0 = do not send; 1..1001 = linear
interpolation between `_kIntegrTime[take-1]` = {take1: 8203..262091, take2: 4926..314509, take3: 3592..340718,
take4: 3059..393160}; 1002..2000 = `light - 1000`; > 2000 = raw integration time. `SetWindow(0)` substitutes
`GetFixedWhiteLight` 0x390b32 (39000/take, 55000/take or 36000/take for a few frame models, else 0) and, for
resize level 2 with no fixed light, 0x41A (= integration 50 by the rule above; odd, **inferred** to be a
deliberate low value for that mode).

Mode (`param_13`) values seen: 0 normal, 1 motor/calibration moves, 2 integration test and focus, 3 sweeps,
100 positions forced to 0, -1 flatbed white. (**confirmed** call sites in CScannerSCSI.c.)

---

## 3. Raw data from the scanner

### 3.1 READ command
`ReadData(buf, words, async, consume, type, lines)` 0x390ca4, protocol 2 (**confirmed**):
- CDB `28 00 <type> <lines[15:8]> <lines[7:0]> <flag> <len[23:16]> <len[15:8]> <len[7:0]> 00`.
- `type` = 1 for every image, dark and white read in this flow (data type code, **inferred** name).
- `lines` = number of lines in this transfer; `flag = !consume`: 0 for image reads, 1 for calibration reads
  through a synchronous `CReadBuffer` (meaning **inferred**).
- `len` bytes = `lines * rawWidth * 3 * 2`.
- Async reads (`CHWInterfaceSCSITaskMac::SendCommand` 0x438d4 with completion callback) are used for the image
  stream; completion polled with `DataReady` 0x390e8c / `WaitForData` 0x392ba6.

### 3.2 Line format
- **16-bit samples, pixel-interleaved RGB**: sample index `(x * 3 + c)`, c = 0 R, 1 G, 2 B. (**confirmed**:
  `NextLine` reads `iVar11`, `+1`, `+2` from three different ring lines and writes `out[x*3 + 0..2]`.)
- **Byte order little-endian on the wire** (**confirmed** for the i386 build: no byte swap anywhere between the
  SCSITask buffer and arithmetic; `CScannerSCSIMac::SwapBuffer` 0x4a8b4 only shifts).
- **Scaling**: every sample is shifted right by 2 (`SwapBuffer`, applied once per line, either inside the
  synchronous `ReadData` or in `NextLine` after the async copy), giving 14-bit data 0..16383. All later stages
  clamp to 0x3FFF. (**confirmed**; that the device sends MSB-aligned 16-bit values is **inferred** from the
  shift.)
- **Dark reference pixels at the start of each line**: `special = 24 / take` pixels (`SpecialPixels` 0x394332,
  protocol 2 branch). `rawWidth = this+0x460 = width + special`, clamped to `7992 + special`. Image pixel x is at
  raw index `x + special`. (**confirmed**) They are skipped, not used for dark tracking on the 848
  (`CollectDarkAverage` 0x39026e is a no-op without temperature compensation). (**confirmed**)
- **No per-block header or trailer**: each READ returns exactly `lines * rawWidth * 6` bytes, consumed as
  back-to-back lines (`CReadBuffer::GetLine` 0x38bc16 returns `buf + i * rawWidth * 6`). (**confirmed**)

Bytes per raw line for full-CCD windows: take 1: 8016 px = 48096 bytes (matches the 0xBBE0 line-slot size
allocated in the constructor 0x39a350); take 2: 4008 px = 24048; take 3: 2672 px = 16032; take 4: 2004 px =
12024. (**confirmed** arithmetic)

### 3.3 Trilinear CCD line gap
`SetLineGaps` 0x394b92 (**confirmed**):
```
g = 12 / take                      ; _kTakeValue[row 1][5] = 12, integer division
if this[0x1f9]: g = round(g * yScale)
ringLines (this+0x3d6) = 2g + 1    ; capacity 49 slots
```
Interpretation: the R, G and B rows are 12 take-1 lines apart (108 um at 9 um pitch). (**inferred**)

### 3.4 Read block sizes
- Image stream: `CReadBuffer(this, totalLines = this+0x34, maxLinesPerRead = 20, rawWidth, consume = true,
  async = true)`. Lines per READ = `min(20, MaxBlockSize / (rawWidth * 6))`, `MaxBlockSize` = 0x1F4000
  (2,048,000 bytes, `CHWInterfaceSCSITaskMac` ctor). So 20 lines per READ for every 848 width (take 1 full width:
  961,920 bytes). Two buffers alternate; the next READ is issued as soon as the previous completes. (**confirmed**)
- Ring pre-fill: `2g + 1` single-line synchronous READs. (**confirmed**)
- Dark/white calibration: synchronous `CReadBuffer` with up to 10 lines per READ. (**confirmed**)
- Total lines read = `(2g + 1) + this+0x34`, one less than the SET WINDOW line count; the remainder is discarded
  by the 0xDB stop. (**confirmed** counts; intent **inferred**)
- `BufferFreeSpace` 0x396ae8 for protocol 2: `100 - (MainboardPage.BufferLines - linesRead) * 100 /
  (500000000 / (rawWidth * 6))` percent (constant differs for models 0xC/0xD/0xF). (**confirmed**)

---

## 4. Host-side per-line correction (inside `CScannerSCSI`)

Arrays are indexed by *full-CCD* raw position `(x0 + special + x) * 3 + c` where `x0` = window x offset, because
calibration is always taken over the full CCD width at the scan's take. (**confirmed**)

### 4.1 Dark subtraction (on every raw line, as it is read)
`AdjustDarkOffset` 0x39be22, default branch (**confirmed**):
```
for j in special*3 ..< rawWidth*3:
    raw[j] = max(0, raw[j] - dark[(x0 + special)*3 + (j - special*3)])
```
`dark[]` = per column-channel integer mean of dark lines 6..55 (section 1.2 step 6).

### 4.2 White gain table
`FinishDarkAndWhiteCalibration` 0x39b79c (**confirmed**):
```
white[i] -= dark[i]                                    ; "ReuseOfWhite" default path
target = 17406         (transmissive, base model != 2: the 848)
         16383 / 15665.4  (base model 2, frame 0x13/0x14)
         13500 / 13000 / 15000 (reflective variants)
gain[i] = (white[i] >= 1) ? target * 10000 / white[i] : 10000     ; float, stored in this+0x3ec
pedestal (this+0x3e4) = 35   (protocol 2; times debug "DarkAdjustmentGainFactor")
```
Also stores channel means of the gain (`this+0x434[3]`) and mean dark (`this+0x440`) for later reuse checks.
Note the 848 target exceeds 14-bit full scale: open-gate white maps to about 106 % and clips. (**confirmed**
values; intent **inferred**)

### 4.3 RGB realignment and normalization
`NextLine` 0x3aa25c (**confirmed**). With `k` = number of image lines read so far (`this+0x1c`),
`n = 2g + 1`, ring slots `slot[i] = this+0x248[i]` holding dark-subtracted lines:
```
R comes from slot[(k + 2g) % n]   ; the newest line
G comes from slot[(k + g)  % n]   ; g lines older
B comes from slot[k % n]          ; 2g lines older
(R and B slot choice swap only for base model 2, category 5: not the 848)

for x in 0 ..< width:
    j = (x + special) * 3              ; or mirrored: (rawWidth - 1 - x) * 3, never on the 848
    for c in 0..2:
        v = (raw_c[j + c] * int(gain[x0*3 + j + c])) / 10000 + 35      ; integer math, truncating
        out[x*3 + c] = min(v, 16383)
```
Equivalently: output line `k` takes R from raw line `k + 2g`, G from `k + g`, B from `k`, counting from the
first line read after SCAN. The newest line is then read into `slot[k % n]`.

Debug keys `SkipWhite` (no gain, no pedestal) and `SkipDark` exist. (**confirmed**)

### 4.4 CCD imprint (defective column) repair
`RemoveCCDImprint` 0x3aa162, only when `this[0xa8]` is set (`ScanCCDImprint` found an imprint) and take == 1
(**confirmed**). The imprint is three lists (R, G, B) of absolute CCD column indices; for each column inside the
window `out[x][c] = (out[x-1][c] + out[x+1][c]) >> 1`. This is the scanner's only column correction.

In FlexColor.dll 4.8.9.1 (`RemoveCCDImprint` 0x703518e0, called from `NextLine` 0x7034f760 when `this+0xa8` is
set and the take `this+0x48` is 1) the window column is `x = col - (this+0x47c + this+0x40)`, repaired when
`0 < x < width - 1` (`this+0x38`). `this+0x40` is the SET WINDOW x and `this+0x47c` is where `NextLine` starts
reading each raw line, the dark reference pixels, so a listed column indexes the full take-1 line **counting its
24 dark pixels**. Only the first value of each CCD page pair is used (see scsi-commands.md, page 0x21).
`this+0xa8` comes from a saved preference (`+0x936`) set in the CCD imprint calibration dialog (0x700f8680), not
from the list being non-empty. (**confirmed**) Flexdrum repairs every listed column at every take
(`window_bad_columns` in `crates/flextight/src/lines.rs`).

### 4.5 Resampling and vertical scaling
- Optional vertical pre-resize `this+0x484` (only with film repair or raw mode after a y-scale change):
  `CResize(width, linesIn, width, linesIn / yScale)`. (**confirmed**)
- Main resize `this+0x24`: `CResize(width, linesIn', outWidth = this+0x30, outLines = this+0x2c)` 0x38c3bc.
  Skipped when `ResizeFactor == 1` and `yScale == 1`. `CResize::Reset` 0x38c1a2 first box-averages by an integer
  factor (`CResizeIntegralDown`) to a "best middle size" (0x38bf76), then a spline (`CResizeSpline`,
  `CalcCoef_Aramini_2_3`) to the exact size. (**confirmed** structure; spline coefficients not traced)
- Raw mode (`this[0x6e]`, StartScan `param_7`) bypasses the resize and returns input-resolution lines. (**confirmed**)

### 4.6 After `NextLine` (still before the color pipeline)
- `AddGamma` 0x394eec: `out = LUT[min(v, 16383)]` with `LUT[i] = min(16383, sqrt(i / 16383) * 16383)`
  (built in the constructor with `pow(x, 0.5)`), unless a `NoScannerGamma` file exists. `RemoveGamma` is the
  square. So everything downstream of the scanner layer, including the stored `CImageBuffer` copy, is
  **gamma-2.0 encoded 14-bit RGB**. (**confirmed**)
- `CLineCorrection::Correct` 0x328430 (host image pipeline, outside the scanner layer): `PreCorrect`
  (vignetting / chromatic aberration), per-channel 14-bit tone curves, `ColorMap14bit`, `ApplyYGrad`, optional
  user mirror (`CLineCorrection::Mirror` 0x328384, `CImageDescription::GetMirror`), `CSharpenAndBlur::Sharpen`,
  then the line handler. (**confirmed** order)

### 4.7 Classes in the brief that are not in the scanner path
`CCcdCorrection`, `CVersatileCcdCorrection`, `CSensorColumnCorrection`, `CColumnCorrection`,
`CStitchCorrection`/`CStitchInterface`, `CRawImageBuffer`, `sCCDBufferSpec`, `tagCCDDimension` and
`CLineHandlerCorrection` are referenced only from camera-back code (`CCamera`, `CCaptureFlow` camera paths,
`CX12*`, `CLeica`, `CamaraStat`). Their content (Bayer G1/G2, multi-tap stitch, CTE, flash curves) does not
apply to the Flextight. (**confirmed** by cross-reference grep.) The 848 has no multi-take horizontal stitching:
"takes" are binning factors, not tiles. (**confirmed**: `NoOfTakes` only feeds take selection.)
`CScanLineAnalyzer::Sharpness` 0x38df80 is a service tool (`TMonitorWindow`) computing focus sharpness on
`NextLine` output via `CScannerSCSI::CalcFocus`; not part of normal scans. (**confirmed**)

### 4.8 `CScannerTIFF`
A `CScanner` subclass (vtable 0x60a7e0) that replays a TIFF file (`CImageFileDirectory::GetLine`) through the
same `StartScan`/`NextLine` contract: crop offsets from `GetXOffset`/`GetYOffset` divided by `ResizeFactor`,
the same `CResize`, film-repair hook, and a `<< 2` step that converts 14-bit back to 16-bit in one branch. It is
the "scanner from file" used for rescans and testing without hardware. (**confirmed** structure, purpose
**inferred**) Useful as a model for a simulator back end in the Swift app.

---

## 5. Resolution math for the 848

### 5.1 Take-one dpi (optical setting)
`TakeOneDpi(frame, aperture)` 0x3995d6 (**confirmed**):
```
TakeOneDpi = round(7992 * 2.54 / FrameWidth_cm)
```
`FrameWidth` 0x399144 = `CFrameManager::GetFrameWidth` (per holder/aperture, from the frame definition data,
`CCDType == 1` uses the field at +0x20 or +0x24 by scanner mode); for frame ids >= 100 it is at least
`7992 * 2.54 / (maxOpticDpi[category] + 0.4)`. In true-resolution mode (resize level 3, transmissive, scanner
mode 1) it becomes `max(MinimumTakeResolution, take * ActualResolution)` instead, i.e. the optics zoom to exactly
the requested dpi times the take and the crop is shifted by `MoveCropForTrueResolution` 0x399978. Stored in
`this+0x1f4` by `SetCurrentPositions`.

### 5.2 Take selection and software resize
- Available take count `NoOfTakes(reflex, dpi)` 0x390738: highest `s` in 3..0 with
  `this+0x230[s] <= dpi + 0.5`, plus 1. The 848's thresholds come from `_resRejected` row 0 = {0, 0, 0, 0}
  (rows: model 0xF -> row 2 {1940, 2300, 2700, 3100}; 0xC/0xD -> row 1 {1500, 1900, 2300, 2900}), so all four
  takes {1, 2, 3, 4} start enabled and are narrowed at run time by `CheckTakeResolutionBoundry`. (**confirmed**)
- `MinimumTakeResolution` 0x3950da: from the learned accepted/rejected dpi per take, else
  `round(rejected/10)*10 + 100`, never below `MinimumResolution` (950 when authorized, else
  `7992 * 2.54 / maxFrameWidth`). (**confirmed**)
- `TakeResolution(i)` 0x399a7c = `TakeOneDpi / take[i]`.
- Resize limit (`ResizeLimit` 0x392d2c -> `ChooseResizeLimit` 0x2f7436, table `_kResizeLimit` 0x909560):
  level 1 -> 1.15, level 2 -> 1.60, level 3 -> 1.001 (level 3 falls back to level 1 unless true resolution
  applies). (**confirmed**)
- `FindTakeValue` 0x3940bc: pick the **coarsest** take whose `TakeResolution >= ActualResolution / limit`
  (search from the largest index down, stop at the first that satisfies). So the scanner may deliver up to 15 %
  (level 1) or 60 % (level 2) fewer pixels than requested and the host upsamples. (**confirmed**)
- `RealInputDPI` 0x399b14 repeats that choice and returns `TakeResolution(t)`.
- `ResizeFactor` 0x3913b4 = `ActualResolution / RealInputDPI`, snapped to 1.0 when within 1 %. (**confirmed**)

### 5.3 Window geometry (`StartScanSetup`)
With `F = ResizeFactor` (output px per input px), `yScale = this+0x46c` (**confirmed**):
```
outW  = ScanPixWidth, outH = ScanPixHeight                (final)   | spec.width, spec.height (preview)
F     = ResizeFactor()                                     (final)   | spec.frameWidth / (7992 / take) (preview)
x0    = GetXOffset / F            ; GetXOffset = round(cropLeft_cm * ActualResolution / 2.54), 0 in preview
y0    = GetYOffset * yScale / F   ; GetYOffset = round((frameYOffset_cm + cropTop_cm) * res / 2.54)
                                  ;   res = ActualResolution (final) or PreviewResolution() (preview, no crop)
lines = outH * yScale / F         ; this+0x34
width = round(outW / F)           ; this+0x38
rawWidth = width + 24/take        ; this+0x460
```
Preview example: take 4, F = 666/1998 = 1/3, yScale = F, so `width = 1998`, `lines = spec.height`, SET WINDOW
resolution = `TakeOneDpi * 10000 / 4 / 3`.

### 5.4 Motor positions (`SetCurrentPositions` 0x39f446)
For the 848 (base model 0) the optics model always uses category 0 constants (**confirmed**):
```
m = 0.0009 * dpi / 2.54                         ; CCD pixel / object pixel, dpi = TakeOneDpi
[c0, c1, c2, c3] = CalcOpticalConstants(cat 0)  ; 0x395802, fit through flash focus points
                                                ;   _kFocusPoints 0x4fbcc0 = {3, 16, 7, 18}
                                                ;   using optic positions this+0x194[] and CCD positions this+0xf4[]
ccdPos   (this+0x1e8) = (c0 - 1/m - m - 2) / c2       ; CalcCCDPosP4   0x395c9e
opticPos (this+0x1e4) = (c1 - 1/m - 1) / c3           ; CalcOpticPosP4 0x395bd4
drumPos  (this+0x1ec) = flashPos[idx] + this+0x454    ; idx = 4 for category 4, else 1 (SetCurrentDrumPos 0x39f358)
```
This is a thin-lens model: object distance `u = f(1 + 1/m)`, image distance `v = f(1 + m)`; the lens tracks `u`,
the CCD tracks `u + v`. `CalcPositions` 0x39487a / `CalculatePositions` 0x38faee use the nominal version
(f = 75 mm, 12800/3 motor steps per mm) to extrapolate missing focus points. (**confirmed** formulas, physical
reading **inferred**)

Adjustments applied after the formulas (normal scans, `param_4 == 0`), all **confirmed**:
- frame models 0x1C, 0x1F, 0x3D, 0x2C: both positions -12000;
- descreen level `d`: with `s = (0.0009 * dpi / 2.54)^2`, `ccdPos += (s + 1)/sqrt(s^2 + 1) * d * 500`,
  `opticPos += s/sqrt(s^2 + 1) * d * 500`;
- auto-focus offset `this+0x448` added to both;
- -1000 on both for apertures 0/9/10 when not authorized for feature 2 (or `Focus` debug key, category 0,
  dpi > 5500). Recorded on a real X1 for 24x36x4, frame 10
  ([`supporting-other-models.md`](supporting-other-models.md) section 4).

### 5.5 Raw line counts
`NumberOfRawScanLines` 0x393134 = `ScanPixHeight / ResizeFactor` (no model-specific factor for the 848; the 646 multiplies by 2 and the X1 by 5/3, see [`supporting-other-models.md`](supporting-other-models.md)).
`ScanLinesToMake` 0x39348a = output lines (`this+0x2c`), or input lines in raw mode. (**confirmed**)

---

## Open items / blockers

1. **Frame geometry**: `TakeOneDpi`, offsets and positions all depend on `CFrameManager` frame data (width,
   height, Y offset, category per holder/aperture) loaded by `CFrameManager::ReadFrom` 0x2def38 from a data file
   in the installer. Not extracted yet.
2. **Flash position tables** (`this+0xf4`, `this+0x144`, `this+0x194`): needed for `CalcOpticalConstants` and the
   drum home; owned by the calibration/flash work.
3. **Wire byte order** is proven only by the i386 code path (no swaps). Should be confirmed on hardware with one
   READ.
4. **Sense 0x900/0x902** semantics (resolution/exposure rejection) and the 0xF0 `ScanMode` sub-codes are named
   from usage only.
5. **`CResizeSpline`** coefficients and the integral-down filter are not transcribed; a Swift port can substitute
   any good resampler but output will differ slightly.
6. Integration time when `SetWindow(0)` leaves bytes 0x32..0x35 zero: assumed "keep current". Needs hardware check.
