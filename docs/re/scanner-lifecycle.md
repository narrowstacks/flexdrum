# Flextight 848: discovery to "ready to scan", plus calibration

Source: FlexColor 4.8.13 (i386 Carbon), Ghidra decompile in `re/decomp/`, raw binary `re/FlexColor.i386`, firmware in `vendor/flexcolor48/FlexColor.app/Contents/Resources/Firmware/`.

Conventions:

- `this+0xNNN` is a field of `CScannerSCSI` (or `CScannerSCSIMac`, which derives from it). Addresses are function entry points.
- **confirmed** means it was read directly in decompiled code, disassembly, or a table/file dump. **inferred** means a reasoned interpretation.
- Commands are named by method plus opcode. The opcode table and mode page layouts are documented elsewhere.
- Ticks are Mac `TickCount` units, 1/60 s (`CScannerSCSIMac::LoadTimer` 0x4a8d0 / `TimerExpired` 0x4a98e). **confirmed**

## 0. Prerequisites

### 0.1 CDB encoding

`CHWInterface::SendCommand(op, p3, len, buf, ...)` (0x2e50dc) builds the CDB as follows. **confirmed**

| Opcode group | CDB bytes |
|---|---|
| 0 or 6 (6-byte: 0x00-0x1F, 0xC0-0xDF) | `[op, p3>>16, p3>>8, p3, len&0xFF, 0]` |
| Others (10-byte) | `[op, p7, p3>>24, p3>>16, p3>>8, p3, len>>16, len>>8, len, 0]` |

Some callers bypass it with a raw CDB through `CHWInterfaceSCSITaskMac::SendCommand(cdb, len, buf, dir)` (vtable +0x10). Examples are `FlashCommand`, `ScanMode` and `SetCCDShutterTime`.

### 0.2 Mode-page members

These `CModePage*` objects are members of `CScannerSCSI`, all constructed in the ctor (0x39a350). **confirmed**

| Offset | Page |
|---|---|
| `+0x55c` | Mainboard |
| `+0x580` | CCD |
| `+0x5a4` | Conf |
| `+0x5c8` | ExtConf |
| `+0x5ec` | Focus |
| `+0x610` | Drum |
| `+0x634` | MotorConv |
| `+0x658` | ScannerStatus |
| `+0x67c` | Registry |
| `+0x6a0` | MotorTable |

`CModePage::Read(hwi, sel)` and `WriteModePage(page, eFlashPageSelect, bool)` (0x392a66, 3 retries) take a selector of 0, 1 or 2. **inferred**: 0 = live RAM copy, 1 = user flash copy, 2 = factory/backup flash copy. This follows from the enum name `eFlashPageSelect` and from `ReadFlashPositions` falling back from 1 to 2.

## 1. Firmware and FPGA for the 848

### 1.1 Which files

The 848 is Protocol 2: `kModelProperties[5].protocol` = 2 at table 0x4fb100+5*0x58+0x50. **confirmed**

`CScannerSCSI::GetCodeName(eCodeType)` (0x39b1cc) only returns names for Protocol 2. The string literals were recovered from disassembly at 0x4e9f21..0x4e9f58. **confirmed**

| eCodeType | 848 file | 949 / RF / X5 (models 0xc, 0xd, 0xf) | Used by |
|---|---|---|---|
| 0 | `OSCode.BIN` (matches `oscode.bin` on a case-insensitive FS) | same | `DownloadFirmware`, `CodeLoaded` |
| 2 | `P3Main.bit` (main FPGA) | `949Main.bit` | `CheckFPGA(2)` |
| 4 | `P3CCD.bit` (CCD FPGA) | `949CCD.bit` | `CheckFPGA(4)` |
| 6 | `osloader2.bin` | same | `DownloadFirst128K` only |

Lookup order in `CScannerSCSIMac::GetCode` (0x4ac80). **confirmed**

1. `CScannerSCSI::GetCode` (0x39b2ac). It opens the name through a stream-factory path lookup and sets `+0x49b`=2 when found.
2. A Carbon resource `'firm'`. The id is 7 for OS code, 8 or 0xF for main FPGA, 9 or 0x10 for CCD FPGA, and 10 for the loader. The shipped `Localized.rsrc` files contain **no** `'firm'` resources (checked).
3. `Resources/Firmware/<name>`. This sets `+0x49b`=1.

Facts about the shipped files (all **confirmed** by inspection):

- `oscode.bin` is 131072 bytes of x86 real-mode code. At offset 84779 it contains the INQUIRY strings: `Imacon  `, `Flextight 848   `, `R185`, `Flextight 2848  `, and the names of the other protocol 2 models (646, 343, 949, X1, X5, RF): one file serves them all. `oscode184.bin` has `R184` and is not referenced by code.
- `p3main.bit` is a Xilinx bitstream, `p3main.ncd`, part `2s100fg256`, dated 2002/03/08. Its first byte is **0x0A** and the sync word `FF FF FF FF` is at offset 72.
- `p3ccd.bit` is `x3-ccd.ncd`, part `2s50tq144`, dated 2002/08/06. Its first byte is **0x03** and the sync word is at offset 71.
- The first byte of each `.bit` file has been repurposed as a version number (see 1.3).
- **`osloader2.bin` is not shipped.** Only `osloader.bin` (8192 bytes) exists, so the legacy path in 1.4 cannot run from the shipped bundle.

### 1.2 "Is the right OS code running?": `CodeLoaded` (0x38fede)

INQUIRY is 96 bytes and is stored at `this+0x4fc`. The vendor is at `+0x504`, the product at `+0x50c` and the revision at `+0x51c..0x51f`. **confirmed**

1. Set `loaded = true` if `rev[0]` is one of `M R B A 8`, or if the product string at offset 1 (`+0x50d`) equals `FlexTight`. **confirmed**
2. Protocol 2 only:
   - Load `OSCode.BIN` and scan it for `"Flextight 848"`. **confirmed**: the search literal is the 848 name, even for 949/X5.
   - Take the 3 decimal digits at match+0x12, i.e. `185` from `"Flextight 848   \0R185"`, as `gNewVers`. **confirmed**
   - Take `gOldVers` from the 3 digits in `rev[1..3]`. **confirmed**
   - If `gNewVers > 129` and `gOldVers != gNewVers`, set `loaded = false`. **confirmed** This forces a download whenever the scanner runs a different R-version than the shipped file, whether older or newer.
3. If both Option and Control are held (`SpecialKeyDown(0)` and `(1)`, Mac override 0x4a8f6), set `loaded = false`. This is a manual force-reload. **confirmed**

### 1.3 FPGA check and download: `CheckFPGA(type)` (0x3a8232) and `DownloadFPGA` (0x3a8130)

`CheckFPGA(type)`:

1. Read the ExtConf mode page (`+0x5c8`, sel 0) until two consecutive reads agree, at most 10 reads. Use `GetMainFPGASWID()` for type 2 or `GetCCDFPGAID()` for type 4. If the reads never stabilise, use 0. **confirmed**
2. Read **1 byte** of the code file. This is the file version: 10 for P3Main, 3 for P3CCD. **confirmed**
3. If `scannerID < fileVersion`, or Option+Control are held and fileVersion is not 0, download:
   - Show a progress dialog (message 0x12/4 or 0x12/5).
   - Load the whole file and call `DownloadFPGA(type, buf, len)`.
   - Return 1. **confirmed**

`DownloadFPGA`:

1. Set the HWI timeout to 30000. **confirmed**
2. Find the first 4-byte `0xFFFFFFFF` at any byte offset and `memmove` the data to start there. This strips the Xilinx `.bit` header. **confirmed**
3. Make one attempt: `DownloadP8000Firmware(buf, len - offset, type)`, then `WaitUnitReady`, then check sense. Errors are only reported, not retried. The loop variable allows a single pass. **confirmed**
4. Restore the timeout to 10000. **confirmed**

Payloads for the 848 (computed from the shipped files):

| File | Bytes sent | 32-bit byte sum |
|---|---|---|
| `p3main.bit` | 97652 | 0x00609DAD |
| `p3ccd.bit` | 69900 | 0x00419567 |

### 1.4 OS code download: `DownloadFirmware` (0x3a8b48)

The Protocol 2 path is **confirmed**:

1. Load `OSCode.BIN` (131072 bytes). Show a progress dialog (message 0x12/3).
2. Let `old` = the three digits `rev[1..3]`.
3. **If `old >= 130` (0x82), the normal path:**
   - `DownloadP8000Firmware(buf, 131072, 6)` (1.5).
   - `WaitUnitReady`.
   - Vendor command **0xD0** with p3=6, CDB `D0 00 00 06 00 00`. **inferred**: "boot/execute code in buffer 6".
   - HWI `Disconnect()` (`CHWInterfaceSCSITaskMac` vtable +0x28) and clear the connected flag `hwi+0x2c`.
   - `LoadTimer(1, 1500)`. That is 25 s, or 2400 ticks = 40 s for model 9 (2848). Spin until it expires, updating progress.
4. **If `old < 130`, the legacy path `DownloadFirst128K` (0x39281c):** this writes flash directly with `FlashCommand` (see 1.6):
   - `osloader2.bin` to sector 0x12;
   - `OSCode.BIN[0..64K)` to sector 1;
   - `OSCode.BIN[64K..128K)` to sector 2;
   - then erase-only sectors 0x0C and 0x09;
   - then 0xD0 6, `Disconnect`, and `WaitTicks(1000)`.
   - If any `GetCode` fails it returns -2 without rebooting. **confirmed**
   - Because `osloader2.bin` is missing (1.1), this path fails with the shipped files. **inferred**: in practice the 848 has always shipped with R >= 130.
5. Both paths: `WaitTicks(330)` (5.5 s), HWI `Connect()` (vtable +0x24), `WaitTicks(20)`.

Non-Protocol-2 scanners use WRITE BUFFER 0x3B through `WriteCodeNew` (0x3905d4) in 4 KB pieces instead. This is not relevant to the 848. **confirmed**

### 1.5 Transfer format: `DownloadP8000Firmware(buf, len, id)` (0x3a7ff2)

**confirmed**:

1. `sum` = 32-bit sum of all bytes.
2. Header: 8 bytes `[len LE32][sum LE32]`. It is sent with WRITE(10) 0x2A, p3 = `(hdrId<<24)|1`, so the CDB is `2A 00 hdrId 00 00 01 00 00 08 00`. `hdrId = id-1`, capped at 0x70 when id > 0x70.
3. Data: WRITE(10) 0x2A with p3 = `(id<<24)|1`, in chunks of at most 0x1000 bytes, sent in order with no offset field. **inferred**: the firmware appends.
4. The return value is the status of the last WRITE.

Buffer ids used with the 848:

| Payload | Header id | Data id |
|---|---|---|
| OS code | 5 | 6 |
| Main FPGA | 1 | 2 |
| CCD FPGA | 3 | 4 |
| Fixed-white flash | 0x70 | 0x81/0x82 (see 4.6) |

### 1.6 Flash primitives (legacy and service)

**confirmed**:

- `FlashCommand(cmd, sector, data)` (0x392696) sends the raw 6-byte CDB `D8 00 cmd sector 00 00` with up to 3 tries, each followed by `WaitUnitReady` and a sense check.
- Data length by sector:
  - 0x00-0x0F and > 0x13: 64 KB
  - 0x10: 32 KB
  - 0x11-0x12: 8 KB
  - 0x13: 16 KB
- **inferred**: this is a boot-block flash part.
- `WriteFlashSector(s, data)` (0x3927ae) sends cmd 0 (**inferred**: erase) and then cmd 2 with data (**inferred**: program).
- On Protocol 2, `WriteFlash(user, factory, ccd)` (0x3ab566) does not use sectors. It writes mode pages: Focus page (positions), CCD page (bad-pixel "imprint" and XCenter), and Conf page (board IDs, ScannerID), with sel 1. Sel 2 (factory) is written only under service authority (`IsAuthorisedTo(1)`) and after a confirm dialog.

## 2. Connect and initialize sequence (848)

### 2.1 Discovery (`CDeviceManager`)

1. `FindDevices(bool, CDeviceID*)` (0x2bba40):
   - Clears the device list.
   - Calls `AddRealDevices` for bus id 0, then bus 5 if `vtable+0x3c()`, then bus 9 if `vtable+0x38()`.
   - Each `AddRealDevices` (0x2bb962) iterates units through `SelectNextUnit`.
   - **inferred**: bus ids 0, 5 and 9 are SCSI, FireWire and USB respectively.
   - **confirmed**
2. `DetectDevice(hwi)` (0x2bb6b6) **confirmed**:
   - `hwi->CheckDevice` sends INQUIRY 0x12 for 0x60 bytes, CDB `12 00 00 00 60 00`. Status 0 or -0x1eee is accepted (`CHWInterface::CheckDevice` 0x2e51a4).
   - Calls `CScannerSCSI::ValidateDevice` (static, 0x39b3c8):
     - vendor[8..13] must be `Imacon`;
     - `CalcModel` must be non-zero and must not be 1;
     - an optional model-mask filter applies;
     - for Protocol 2 it reads the Conf page and takes `GetScannerID()` (10 chars) as the ID string;
     - the model name comes from `CScanner::ModelName`.
   - `hwi->Disconnect()`, then create a `CDevice` with model, ID string and device folder.
3. **Device folder:** `CDeviceManager::DeviceFolder` (0x2bb4ce) returns `<user data folder>/<message 6/1>/"S " + IDString`. The prefix is `"C "` for cameras. **confirmed** structure; the localized middle component is unresolved.
4. **Selecting the device:** `CDevice::Activate` (0x2ba2a0) calls `SetDeviceFolder` and then `CScannerSCSI::SetHWInterface(hwi)`. Reconnect after the firmware reboot goes through `CDeviceManager::DeviceReconnected` (0x2baf30), which also calls `SetHWInterface`. **confirmed**

### 2.2 `SetHWInterface(hwi)` (0x3b1918)

This is also reached through `FindScanner` (0x3b1bb8) and `StartScan` when `+0x6c4`==0. Steps are **confirmed** unless marked.

| # | Method | Command(s) | Purpose and branches |
|---|---|---|---|
| 1 | `SetHWInterface` | (X1 and X5, option bit 0x10) raw `D2 00 00 00 00 00` on detach | Detach the old HWI. Not the 848. |
| 2 | `CheckDevice` (0x3945f2) | INQUIRY 0x12, 96 bytes | Copies to `+0x4fc` and requires `Imacon`. Calls `SetCCDInfo` (2.3). Protocol 2: reads the ScannerStatus page (`+0x658`, sel 0). |
| 3 | `SetHWInterface` | none | `hwi+0x6a` = debug key `ReportCommands`. `+0x45c` = -2 (RF holder logic only for model 0xd). `+0x6c4` = 1 ("scanner confirmed"). |
| 4 | `CheckFirmware` (0x3ac6f0) | see 2.4 | Firmware version, FPGA, OS download, flash data. |
| 5 | `SetHWInterface` | (X1 and X5) raw `D2 00 00 01 00 00` | Not the 848. |
| 6 | Registration | Conf page read, maybe Registry page write | Runs unless `+0x459` and `HasRegistrationBeenChecked()`. See section 5. |
| 7 | `ReadSerialNo` (0x3b179a) | Conf page read (sel 0) | Caches ScannerID in `+0xec` as "registration checked". |
| 8 | `PreventiveMaintenanceNeeded` (0x398c72) | `EE` NVRAM reads (service record, x3), LOG SENSE page 0x30; `EE` writes if the record is invalid | If due and model != 0xb, shows the maintenance dialog (`vtable+0xb4`). Not a gate (**inferred**). Rule and layouts: scsi-commands.md section 3.4 (**confirmed**). Flexdrum reads the same after connecting but never rewrites the record. |

### 2.3 `SetCCDInfo` (0x3944e2)

**confirmed**:

- `+0x494` (CCD type) = inquiry[0x30]&1, then **forced to 1 for Protocol 2**.
- `+0x64` (model) = `CalcModel(inquiry)`, which gives 5 for the 848.
- `+4` (base model) = `kModelProperties[model]+0x54`, which is **0** for the 848.
- If the model changed or `+0x21e` is set, call `ResetResolutionBoundries(0)`.
- CCD type 1:
  - `+0x6d0` (CCD pixels) = **7992** (0x1F38);
  - `+0x16` (number of takes) = **4** on Protocol 2;
  - `+0x14` (preview pixel width) = **666** (0x29A) on Protocol 2.

`CalcModel` (0x391726) **confirmed**:

- If `rev[0]=='R'`: product `Flextight 848` (13 chars) gives **5**.
  - Siblings: `Flextight X5` 0xF, `X1` 0xE, `RF` 0xD, `949` 0xC, `646` 10, `2848` 9, `346`/`343` 0xB.
- `rev[0]=='L'` and other values select older models 1-4 and 6-8.

The 848 is identified only when the revision starts with `R`. **inferred**: the INQUIRY revision is the `R185`-style string compiled into `oscode.bin`.

### 2.4 `CheckFirmware` (0x3ac6f0)

**confirmed**:

1. **Firmware version `+0x49c`:**
   - if `rev[0]=='R'`, `+0x49c` = `100*d1 + 10*d2 + d3`, giving 185;
   - otherwise `10*rev[1] + rev[3]` (digit values).
2. `+0x499` = `CodeLoaded()` (1.2).
3. **Dark line count `+0x3da`:** 180 when `Precision()` (vtable +0x7c, 0x391036) is true. It is always true on Protocol 2. The value is 60 otherwise, or 30 for model 1 with firmware < 13.
4. **Protocol 2 FPGAs:** unless debug key `LoopForever` is set, run `CheckFPGA(2)` (main), then `CheckFPGA(4)` (CCD). This happens **before** the OS code check.
5. **OS code:** if not loaded:
   - `DownloadFirmware()` (vtable +0xdc, 1.4);
   - `WaitUnitReady(false)`;
   - `CheckDevice()` (re-INQUIRY);
   - recompute `+0x49c` (with the non-`R` formula, a quirk) and `CodeLoaded()`.
6. If loaded and `Precision()`, call `ReadFlashData()` (2.5).

`ConfirmScanner` (0x3ac8d2) repeats `CheckDevice` and then `CheckFirmware` if `+0x6c4` is set. If `CheckDevice` fails it calls `MarkScannerNotFound` (vtable +0xe4). It runs at the start of:

- `StartScan`
- `Calibrate`
- `FixedWhiteCalibration`
- `ScanFixedWhite`
- `PrepareFixedPos`
- `ScanHolder`
- `FrameId`
- `ScannerInfo`
- `SetDrumPos`
- `CalibrateCurve`
- `CCDImprintSweep`
- `ScanExtendedFocus`

So **firmware and FPGA are re-verified before every scan**. **confirmed**

### 2.5 `ReadFlashData` (0x3ac550): per-unit optical calibration from the scanner

**confirmed** unless marked:

1. `GetCCDImprint(false)` (0x3a9c46): reads the CCD page (`+0x580`, sel 1). `GetNumberOfBadPixels` sets the size of the bad-pixel list; the list itself goes to `+0x8c`/`+0x9c`/`+0xa2`.
2. Read the Registry page (`+0x67c`, sel 0).
3. `ReadFlashPositions(false)`, and if that fails, `ReadFlashPositions(true)` (0x3aaf7e). These fill 20 slots of (CCDpos, OpticPos, Value):
   - Read the CCD page; slot 15 Value = `GetXCenter()`, the optical center pixel.
   - Read the Focus page. It must hold exactly `FocusPositions()` = **4** entries (0x395602: 4 because model != 0xb and base model != 2).
   - Entry k goes to slot `kFocusPoints[0][k]` = **{3, 16, 7, 18}** as (`GetCCDPos`, `GetOpticPos`, `GetDPI`).
   - Constants: slot 1 Value = **15500**, slot 4 Value = **-7000**, slot 10 Value = 0.
   - Read the Conf page. If ScannerID differs from the cached `+0x4d5`, clear the cached flash header. Set the info texts MainboardID, CCDBoardID and ScannerID.
4. Copy the slots into `+0xf4[20]` (CCD motor position), `+0x194[20]` (optic/lens motor position) and `+0x144[20]` (Value). `GetResPos(i)` = `+0x144[i]/100`, which is the dpi at which that slot was measured.
5. `ValidatePositions` (0x391290):
   - For each default-table entry for the model whose resolution field is 0 (848 slots 3, 7, 15, 16, 18), require `|flash - default| * 10 <= default`, i.e. within 10%.
   - If validation fails, `DefaultMotorPositions(false)` replaces only out-of-range values and alert 0x14/7 is shown once.
6. If both reads fail and the user confirms dialog 3, `DefaultMotorPositions(true)` and **`WriteFlash(true, true, false)` write the defaults into scanner flash**. A rebuild should never do this automatically.

### 2.6 Other readiness helpers

All **confirmed**:

- **`UnitReady(&b, tur)` (0x391f34):**
  - `tur` = TEST UNIT READY 0x00.
  - Otherwise vendor **0xDF**, 2 bytes in (`DF 00 00 00 02 00`): ready when byte0 == 0 and HWI status == 0; byte1 is returned. On failure it waits 15 ticks.
- **`WaitUnitReady` (0x392094):**
  - Loops on `UnitReady`, honoring progress cancel. HWI status 7 or 4 sets global cancel.
  - Every 7 polls it checks sense keys 0x6000/0x8000 (`TestSenseKey`) and shows message 0x15/0x13. **inferred**: an operator action is needed.
- **`TestScannerReady` (0x38fdba):** 0xDF, returns the 16-bit status. If byte0 != 0 it waits 5 ticks.
- **`HomeDrum` (0x39ec0c), Protocol 2:** `ScanMode(4, 0, 1)` (raw `F0` CDB via 0x3925c4, which first spins on 0xDF), then spins on `TestScannerReady() == 0`.
- **`InitDrum` (0x39ea48):**
  - `SendSCSISetWindow` with width 0 and mode 2 (Precision), `WaitUnitReady`.
  - Full-width window (7992 px, 1 line), `WaitUnitReady`.
  - Two `ReadData` of one line, `WaitUnitReady`.
  - Window mode 3.
  - Called before service and fixed-white scans (`Calibrate`, `PrepareFixedPos`, `CalibrateLight` for Protocol 1).
- **`GetDrumHome` (0x393764):**
  - Drum page `GetDrumHome()` with sel 0, then sel 2.
  - Fallback for model 5 is **26500** (0x6784) steps; the flatbed home fallback is 44000.
- **`CalibrateDrumPos` (0x3b5202):** only called from the service window `TServicePositionWindow`. Not part of connect.
- **`InitSettings` (0x38fc34):** **no callers** in the binary (dead code). It only zeroes UI-side state.

### 2.7 Ready to scan

After 2.2, the scanner has the right FPGA bitstreams and OS code, knows its 4 calibrated optical positions and center pixel, and has its bad-pixel list in RAM. **confirmed**

`StartScan` (0x3b2922) then runs:

1. `ConfirmScanner`
2. `StartScanPrepare`
3. `StartScanSetup`
4. `ReuseBlackAndWhite`, otherwise `StartScanCalibrate` (section 4)
5. `StartScanLimitDrumVelocity`
6. `StartScanCorrection` (autofocus)

## 3. Model 5 (848) constants

### 3.1 Model properties

`kModelProperties[5]` at 0x4fb100 + 5*0x58 is duplicated byte-identically at 0x4fb720. **confirmed** dump:

| Offset | Value | Meaning |
|---|---|---|
| +0x00 | 0x10 | model mask (bit 5). **confirmed** (`ModelMask`) |
| +0x04 | 1 | unknown |
| +0x08 | 7 | option bits 1, 2, 4 (`ModelHasOption`). Bit 0x10 (X1 and X5 scan button, `D2`) is absent. **confirmed** from the code that tests them: 2 = slide position, 4 = feeder, 8 = slide feeder frames. Bit 1 is used only by the UI; its meaning is unknown. |
| +0x0C | 1 | ScannerMode (`GetScannerMode`). **confirmed** |
| +0x10..0x2C | 8000, 0, 8000, 8000, 8000, 0, 0, 0 | max optical dpi per eFrameCategory 0..7. **confirmed** via `MinimalWidth` 0x394f40 |
| +0x30..0x4C | 950, 0, 950, 950, 950, 0, 0, 0 | min optical dpi per category. **confirmed** via `MaximalWidth`/`MinimumResolution` |
| +0x50 | 2 | Protocol. **confirmed** |
| +0x54 | 0 | base model. **confirmed** |

Derived values (**confirmed** formulas):

- `MinimalWidth(cat)` = 7992*2.54/(8000+0.4) = **2.537 cm**.
- `MaximalWidth(cat)` = 7992*2.54/(950-0.4) = **21.38 cm**.
- `kMaxApertures` entry 0 (mask 0x21F includes the 848), max widths per category: 0: 12.687, 2: 12.687, 3: 12.687, 4: **21.369** cm. The other per-category row is {28.0, 0, 7.0, 6.2, 30.0}. **inferred**: max lengths.
- `CFrameManager::GetMaxWidth` 0x2da9f4. **inferred** category meanings: 0 = film in holder, 2 = mounted slides, 4 = reflective.

### 3.2 CCD geometry

**confirmed**:

- 7992 active pixels (`+0x6d0`).
- Pixel pitch **0.0009 cm = 9 µm** for CCD type 1. This is the constant used in `CalcPositions`, `CalcOpticPosP4`, `CalcCCDPosP4` and `FocalLength`; type 0 is 12 µm.
- 24 leading special pixels per line on Protocol 2: `SpecialPixels()` = 24/take (0x394332).
- 3 interleaved uint16 channels.
- RGB line gaps: `SetLineGaps` (0x394b92) uses `kTakeValue+5` for row 1, giving **12/take** lines (`+0x3d8`). **inferred**: trilinear row spacing.

### 3.3 Takes (CCD binning) and resolution

**confirmed**:

- `kTakeValue` row 1 (0x4fbca6) = **{1, 2, 3, 4, 6, 12}**. The 848 uses the first `+0x16` = 4: takes 1, 2, 3, 4.
- `TakeOneDpi(frame)` = round(7992*2.54 / FrameWidth). `FrameWidth` is `CFrame+0x24` for CCD type 1 in ScannerMode 1 (`CFrameManager::GetFrameWidth` 0x2deef4).
- `TakeResolution(i)` = TakeOneDpi / kTakeValue[i]. Lens zoom keeps the whole 7992-pixel line across the frame width, and lower output resolutions bin pixels.
- Take resolution boundaries:
  - `_resRejected` row 0 (848) = {0, 0, 0, 0}, so `NoOfTakes` always allows 4.
  - At runtime, `CheckTakeResolutionBoundry` (0x39fb72) learns rejected dpi per take when the scanner returns sense 0x900/0x902. It raises `+0x230[take-1]` and records `+0x21c[take]` (RAM only).
- `MinimumTakeResolution` rounds (boundary/10)*10 + 100.

### 3.4 848 standard frames

From `kStdFrameTable` (0x908620, 0x3c-byte records). Names come from `messages.xml` FrameNames, using the 1-based id at +0x3a. Only rows whose model mask includes 0x10 are listed. "Width" is the optical frame width f6 (`CFrame+0x24`), and dpi = TakeOneDpi.

**confirmed** dump. **inferred**: Length is the f7 field, interpreted as the holder length in cm.

| Frame type | Name | Category | Width cm | Take-1 dpi | Length (f7) |
|---|---|---|---|---|---|
| 0 | 24x36 | 0 | 3.222 | 6300 | 4.0 |
| 32 | 24x36 HiRes | 0 | 2.537 | ~8000 | 4.0 |
| 8 | 36x24 | 0 | 4.060 | 5000 | 2.9 |
| 41 | 24x36 / 36x24 | 0 | 4.060 | 5000 | 8.5 |
| 9 / 10 / 36 | 24x36x2 / x4 / x6 | 0 | 3.222 | 6300 | 8.0 / 15.5 / 23.2 |
| 58 / 59 / 60 | 24x36x2 / x4 / x6 HiRes | 0 | 2.537 | ~8000 | 8.0 / 15.5 / 23.2 |
| 35 / 57 | 24x65, 24x65 HiRes | 0 | 3.222 / 2.537 | 6300 / ~8000 | 7.1 |
| 33 | 36x24x5 | 0 | 4.060 | 5000 | 17.6 |
| 31 | 35 mm Slide | 2 | 4.060 | 5000 | 4.1 |
| 61 | 60 mm Slide | 2 | 6.344 | 3200 | 6.1 |
| 30 | 45x60 | 0 | 5.075 | 4000 | 6.45 |
| 1 | 60x60 | 0 | 6.344 | 3200 | 6.45 |
| 26 | 60x45 | 0 | 6.344 | 3200 | 5.0 |
| 55 | 60x60 / 60x45 | 0 | 6.344 | 3200 | 11.4 |
| 40 / 3 / 37 / 6 / 7 / 34 | 60x60x2 / 60x70 / 60x80 / 60x90 / 60x120 / 60x170 | 0 | 6.344 | 3200 | 12.6 / 7.8 / 8.4 / 9.8 / 12.45 / 17.7 |
| 11 | 60x60x3 | 0 | 6.344 | 3200 | 18.85 |
| 38 | 90x120 | 0 | 8.458 | 2400 | 12.0 |
| 2 | 4"x5" | 0 | 9.950 | 2040 | 12.6 |
| 12 | 120x170 | 0 | 12.687 | 1600 | 17.9 |
| 5 | 4"x6" Reflective | 0, reflex | 9.950 | 2040 | 15.5 |
| 4 | A4 (reflective) | 4, reflex | 21.145 | 960 | 30.0 |
| 13 | Transmission (custom) | 0 | 21.145 | 960 | 25.0 |

`SafeOpticalSettings` (0x39f8c4) also caps the optical setting at **< 6300.4 dpi** in one branch. **confirmed** constant. **inferred**: this is what limits non-HiRes 35 mm frames.

### 3.5 Optical model and motor positions

The 848 has a zoom lens: an optic carriage and a CCD carriage driven by motors. Every resolution maps to a (CCD position, optic position) pair.

- Positions are computed with `CalcCCDPos`/`CalcOpticPos` (0x395d7a/0x395c84). Both always use the **P4** variant; the category is forced to 0 when the base model is 0, as it is for the 848. **confirmed** from disassembly.
- `CalcOpticalConstants(cat, c[4])` (0x395802) fits 4 constants through the 4 calibrated slots `kFocusPoints[0]` = {3, 16, 7, 18}, read from flash, by closed-form elimination. **confirmed**
- With `m = p * dpi / 2.54` (p = 0.0009 cm, the magnification): **confirmed**

```
OpticPos(dpi) = max(0, (c[1] - 1/m - 1) / c[3])
CCDPos(dpi)   = max(0, (c[0] - 1/m - m - 2) / c[2])
```

- **inferred**: this is the thin-lens conjugate. The object distance is proportional to (1 + 1/m) and the total track to (2 + m + 1/m), and `c` holds offset and steps-per-focal-length terms.
- The P2 variants, `FocalLength` and `PositionIndex`/`BaseIndex` interpolate between neighboring slots. They are used for default slots 0x10-0x13 and on other models. **confirmed**
- `CalcPositions` (0x39487a) uses f = 75 and 12800/3 steps per unit. **confirmed** constants. **inferred**: f = 75 mm and 4266.7 steps/mm, matching the service `Calibrate` (4.8).

`gDefaultMotorPos` (0x9095a0, 24-byte rows) rows for mask 0x7A10 (848, 646, 949, RF, X1, X5). Columns are slot, resolution field, CCDpos, OpticPos, Value. **confirmed** dump:

| Slot | Resolution field | CCD | Optic | Value (dpi x100) |
|---|---|---|---|---|
| 1 | 1 | 0 | 0 | 15500 |
| 3 | 0 | 289000 | 980000 | 576000 (5760 dpi) |
| 4 | 1 | 0 | 0 | -7000 |
| 7 | 0 | 309000 | 514000 | 144000 (1440 dpi) |
| 15 | 0 | 0 | 0 | 4000 (XCenter, pixel) |
| 16 | 0 | 458000 | 816000 | 280000 (2800 dpi) |
| 18 | 0 | 51000 | 203000 | 96000 (960 dpi) |

These defaults are fallbacks only. Real units use the Focus page values from flash.

### 3.6 Other tables

**confirmed** dumps:

- `kFocusPoints` (0x4fbcc0) = {3, 16, 7, 18} and {9, 17, 19, 14} (category 5).
- `kNumberOfFocusPoints` = {4, 4}.
- `kIntegrTime` (min, max) per take: (8203, 262091), (4926, 314509), (3592, 340718), (3059, 393160).
- `kTakeTimeFactor` and `kNoRefLines` exist but are not used by the 848 (4.4).
- `GetAutoFocusRange`: 20000 steps at 800 dpi or more.

## 4. Calibration (848: model 5, Protocol 2, CCD type 1)

Section 4 was traced by a sub-agent pass over the same decompile and spot-checked against the tables above.

### 4.1 When it runs

`StartScan` (0x3b2922) skips calibration if `ReuseBlackAndWhite()` (0x39fce2) is true. That requires all of the following, against a RAM snapshot:

- Protocol 2;
- `+0x6c8`==0 (no black-offset recalibration since);
- `+0x1fa`==0;
- unchanged adaptive light, model, take and dpi;
- snapshot integration time != 0;
- `+0x444` set.

Otherwise it runs `StartScanCalibrate` (0x3b1bd6). `PerformAutoFocusBeforeWhite` (0x394814) is always false for model 5. Calibration is cached **in RAM only** for film. **confirmed**

`StartScanCalibrate`, Protocol 2 film. **confirmed**

1. Full-width window: offset 0, width 7992/take, plus special pixels. `SetWindow(0)`.
2. Temperature compensation is off for the 848 (`UseTempCompensation` 0x38f006). The pre-dark is skipped on Protocol 2.
3. `SetCCDShutterTime(0, 0)`, then `AdjustIntegrationTime(t, true, true, true)` (4.4), then `SetWindow(t)`.
4. `ScanMode(1, 2, 1)` (F0), then `WhiteCalibration` (4.3).
   - On sense 0x900/0x902: `ResetResolutionBoundries(take)`, `ScanMode(4, 0, 1)`, `StopScan`, fail.
5. `ScanMode(0, 2, 1)`, then `DarkCalibration` (4.2), with retries:
   - status 2: `MoveMotor(1, 0, 5)`, `ScanMode(0, 3, 1)`, retry;
   - then alert "Dark calibration values too high!".
6. With adaptive light: `t = intTime * (adaptive + 100) / 100`, then `SetWindow(t)`.
7. `FinishDarkAndWhiteCalibration` (4.5). Set `+0x444`=1 and `+0x6c8`=0. Restore the window.

The reflective path calls `LoadFixedWhite` (4.6) instead of steps 4 and 5. **confirmed**

### 4.2 Black offset and dark

**`UpdateBlackOffset(force)` (0x3a0224)** **confirmed**:

- Reads Mainboard page `GetBlackOffset(0..2)`. 0x800 on all three means uncalibrated.
- Recalibrates when any of these holds:
  - the offsets are uncalibrated;
  - timer 3 expired;
  - it is the first time.
- Recalibration: `ScanMode(0, 1, 1)`. **inferred**: the firmware calibrates the ADC offset.
- Back-off: `n = min(15, n ? 2n : 1)`, then `LoadTimer(3, n*3600)`, i.e. n minutes: 1, 2, 4, 8, 15.
- Sets `+0x6c8`=1, which invalidates the cached white/dark.

**`DarkCalibration(&status)` (0x3a23cc)** **confirmed**:

- The lamp is not switched. **inferred**: darkness comes from the firmware via `ScanMode(0, 2, 1)`. The `ShutDuringDark` debug key sends `SetLight` 0xD4.
- Reads `DarkCalLines()` = **180** lines (`+0x3da`) via READ(10) 0x28 and averages lines 6 .. N-5 per element into `+0x3dc`.
- `+0x3e8` = sqrt(mean per-element variance), which is `GetDarkStdDev`.
- Status, from min/max over elements past `SpecialPixels`: min < 3 gives 1; max > 800 gives 2.
- Applied per line in `AdjustDarkOffset` (0x39be22): `out = max(0, raw - dark[i])`.

### 4.3 White

**`WhiteCalibration` (0x3a7704)**, 848 film. **confirmed**

- Reads **50** lines (`WhiteCalLines` 0x39d652), sums lines with index > 5 (44 lines), and averages into float `white[]` at `+0x3ec`.
- `SmoothCalib` and top-10 sampling apply only to base model 2.

**`WhiteCalibrationCalcInfo` (0x393d10)** **confirmed**:

1. Average 100 pixels around `CenterPixel` (slot-15 XCenter / take) per channel into `+0x400..0x408`.
2. Walk outward on green with a peak that decays by 0.925 per step and up to 10 consecutive misses, stopping below 10% of the center.
3. The resulting illuminated edges go to `+0x3f8`/`+0x3fc`. **inferred**: they are used by `AdjustCropToCalibratedWidth`.

### 4.4 Exposure: integration time and CCD electronic shutter

There is no lamp-intensity calibration on the 848. **confirmed**

- `SetCalibLight` (0x39e816) only sets `+0x48f`=100.
- `CalibrateLight` (0x3a4596) only calls `SetCurrentPositions` on Protocol 2.
- `CheckLight` (0x3a0494) is RF-only.
- `SetLight(on)` (0x392f88) = raw `D4 00 src !on 00 00`, with src 1 = film, 2 = reflective.

**`AdjustIntegrationTime(t, reset, p3, p4)` (0x39e2fe)** **confirmed**:

1. `SetCCDShutterTime(shutter)` and `SendSCSISetWindow(t)`.
2. With shutter 0: `ScanMode(1, p4 ? 3 : 1, p3)`. **inferred**: firmware auto-exposure that writes Mainboard IntegrationTime.
3. Sense 0x900/0x902 means saturated, which enters the shutter loop.
4. Shutter loop: measure the line peak `m` over the central 37.5%. While `m >= 15251`:
   - `shutter += 5` (the boundary table is 0 for the 848);
   - if `shutter > 69`, error 0x11.
5. When `m < 14750`: `shutter = 100 - round(min(100, (100 - shutter) * 15000 / m))`.

**`SetCCDShutterTime(pct, take)` (0x392350)** **confirmed**:

- Opcode 0xE4, CDB `E4 00 00 00 01 00 00 00 0C 00`.
- 12-byte payload of three `[05 04 (0x10|0x20|0x30)+hi lo]` records, one per channel.
- `value = pct * ((intTime/f[take]) - 11) / 64 / 100`, with f = {1.0, 1.2, 1.3, 1.5} for takes 1-4 on the 848.

For film, `SetWindow(0)` keeps the scanner's own integration time. **confirmed**

### 4.5 Gains

**`FinishDarkAndWhiteCalibration` (0x39b79c)** **confirmed**:

- For category-0 frames wider than 11.5 cm: `trim = (1 - 11.5/width) * 7992 / (2*take)`.
- Snapshot `+0x420..0x430` for reuse. Pedestal `+0x3e4` = **35**.
- `white -= dark`, then `CalcInfo`.
- Target **T = 17406** (13000 for reflective on Protocol 2).
- `gain[i] = T*10000/white[i]`, or 10000 if `white < 1`.

Applied in `NextLine` (0x3aa25c):

```
out = min(0x3FFF, (raw - dark) * gain / 10000 + 35)
```

R, G and B are fetched with the line-gap offset. **confirmed**

### 4.6 Fixed white (reflective)

This applies to the 848's reflective frames (4"x6" Reflective, A4: mask includes 0x10, 3.4). It does not apply to film.

**Trigger:** menu "White calibration" (`TColorFlexApplication::WhiteCalibration`), which calls `FixedWhiteCalibration` (0x3afa9c). **confirmed**

- **`FixedWhiteCalibration`:** frame types 5 then 4, retrying `ScanFixedWhite(frame, 1)` up to 3 times, then takes 1, 2, 3, 4. **confirmed**
- **`ScanFixedWhite` (0x3aedba):** **confirmed**
  - window: full width/take at line offset (12000 - 50)/(2*take), 500 lines;
  - `UpdateBlackOffset`, `DarkCalibration`;
  - unity gains;
  - `ScanCommand(1, 0)` (0x1B), averaging lines into `FixedWhiteBuf(frame, take)`.
- **Buffers:** **confirmed**
  - `+0x410` (frame 5) and `+0x414` (frame 4) are uint16 RGB, takes 1-4 of 8016/take px each.
  - Total **100200 bytes** each (`FixedWhiteBufLength` 0x390542).
- **Persistence in scanner flash:** **confirmed**
  - `SaveFixedWhite` (0x3a8480) builds header `[version, 0x3F, 0xF0]` plus LE uint16 data.
  - It is sent through `DownloadP8000Firmware` with header id 0x70 and data ids **0x81** (frame 5) and **0x82** (frame 4).
  - `ReadFixedWhiteBuffer(id)` (0x3a70d6) reads back via `ReadData`. Version (byte 0) must be 3..4, or 3..5 if registry key 4.
  - **Model 5 quirk:** version 3 data starts at offset 1, not 3.
- **Persistence on disk:** **confirmed**
  - `<device folder>/White Calibration`, or `White Calibration Glass` for type 1 (`WhiteCalPath` 0x397d12, `WhiteCalName` 0x3911a4).
  - Text format: the version, then 3 x (16700 lines `R\tG\tB` + one light byte).
  - Creator `cFLX`, type `iPre`.
  - `LoadFixedWhite` (0x3a72c8) reads flash first, then the text file.

### 4.7 Autofocus (per scan)

**Enable:** `AutoFocus()` (0x391b86) = user flag `+0x1f8` for non-reflective scans on Protocol 2. It runs in `StartScanCorrection` (0x3b24f6) after calibration, unless `SetPreFocusCorrection` supplied a value (batch `AutoFocusCropList` 0x3b2aba). **confirmed**

**`FocusCorrection(&corr)` (0x3a1cce)** **confirmed**:

- Requires window width > 80 px.
- Range `R` = `GetAutoFocusRange()`: 20000 steps at 800 dpi or more, else `2*min(CCD-5000, optic-5000, 20000)`.
- `n = R/50` lines.
- Set the window at dpi 2167.4666 with both carriages offset by +R/2 and integration time at least 2600. Then `ScanCommand(6, 8)` (0x1B): the firmware steps both carriages 50 steps back per line on one drum line. **confirmed** on an 848 (2026-12-09): the sweep's sharpness curve has one peak, and moving the sweep's start by 5000 steps moves the peak line by the same 5000 steps.
- The window's `y` is 0 and its drum field is `drumStart + line * 25.4 / dpi * steps_per_mm` (FlexColor.dll 4.8.9.1 0x70354e81 to 0x70354ef7), where steps per mm is the MotorConv page (0x24) u16 at 0x0D divided by the u16 at 0x0B (an 848 reads 1 and 1134). The drum does not move in a sweep, so the drum field picks the film line. **confirmed**: with `y` set to the line and the drum at `drumStart`, an 848 returned dark lines (raw about 30 to 45, the dark level) and no focus curve.
- Each line is one `ReadData(buf, width * 3, 0, 1, 1, 1)`: READ with flag 0 (image data), one line per READ.
- `CalcFocus` per line; best index b. If `1 < b < n-2`, `corr = (n/2 - b) * 50`, else -1.
- End with 0xDB (**inferred**: end scan).
- `corr` (`+0x448`) is added to both carriage targets in `SetCurrentPositions` (0x39f446).

**`CalcFocus` (0x395264)** **confirmed**:

- Over a centered 55 mm span: `S = sum(((p[i] - p[i+1])/64)^2)`, normalized by `(max - min)^2`.
- Score = `0.299 R + 0.587 G + 0.114 B`.

`FocusCurve` (0x392e80) is a closed-form 3-point fit used by service sweeps. **confirmed** math, **inferred** caller context.

### 4.8 Service optical calibration (not run by end users)

`CalibrationDialog` calls `InitCalibration` (0x39256c), then `Calibrate` (0x3b0b86), then `WriteFlash`. **confirmed**

`Calibrate`:

1. `SweepCCD` (0x3a90a0) focuses by sweeping the CCD carriage. It accepts the best score if it is > 2000 and lies within 10-90% of the sweep.
2. `CalcDpi` measures magnification against the target `m* = 2.54/(dpi*0.0009)`.
3. While the error is at least 5%, move both carriages by thin-lens deltas: `(m+1)*75*12800/3`. Clamps: optic 2000..1300000, CCD 1000..optic-1000.
4. After the first pass, bisect on the optic position.
5. Results go to slots 3/16/7/18, plus XCenter via `CalcCenterPixel`. `WriteFlash` stores them in the Focus page.
6. Log: `<device folder>/Calibration`.

### 4.9 Persistence summary

| Data | Location | Written by |
|---|---|---|
| Film dark/white/gains | RAM only, `+0x3dc`/`+0x3ec`, snapshot `+0x420..0x430` | each scan unless reused |
| `DarkCal`, `WhiteCal` text dumps | device folder | debug keys `SaveDark`/`SaveWhite` only (`SaveDarkCal` 0x398622, `SaveWhiteCal` 0x398534) |
| `DarkCalibrationPicture.raw`, `AutoFocusData`, `fwdump`, `Calibration` log | device folder | debug or service only |
| Fixed white | scanner flash buffers 0x81/0x82, plus `White Calibration[ Glass]` text | user "White calibration" (reflective) |
| Optical positions, XCenter, bad pixels, board IDs | scanner flash mode pages (Focus, CCD, Conf) | service calibration, or `ReadFlashData` fallback (2.5 step 6) |
| Take-resolution boundaries | RAM only | `CheckTakeResolutionBoundry` |

## 5. Registration and license

**Storage:** **confirmed**

- On Protocol 2, the registration flag lives **in the scanner**: `CModePageRegistry::GetRegistration()` on the Registry page `+0x67c`, via `CheckRegistry(1)` (0x392d84).
- Key 4 is `GetWhiteBarInstalled()`, used only for model 9.
- `RegistrationOK()` (0x392e44) is `CheckRegistry(1)`.
- Older protocols use a byte in the flash header (`+0x4eb == '1'`).

**Flow:** **confirmed**

1. During `SetHWInterface`, if `!CheckRegistry(1)`, call `Register(1)` (0x3aae6c).
2. `Register` reads ScannerID from the Conf page. It uses sel 2 unless the user has service authority.
3. It shows `ShowRegistrationDialog(0, key, id)` (0x10d1fe) via `CScannerSCSIMac::RegistrationDialog`.
4. The code is checked by `ValidateRegNo` (0x2b29dc): a 3-letter prefix (`REG`/`reg` for key 1, `UP3` key 2, `DST` key 3) plus 8 digits, checked by modulus against digits of the scanner ID (table `mFactor` 0x4f42a0). The constants are intentionally not reproduced here.
5. A "web" button opens `http://www.hasselblad.com/member/registration.aspx`.
6. On success: `SetRegistry(1, true, true)`, i.e. `SetRegistration(true)` and `WriteModePage`. This **writes the flag to the scanner**.
7. The serial is then cached in `+0xec`, so the check runs once per scanner per session.

**What it gates:** **inferred** from exhaustive search for `RegistrationOK`/`CheckRegistry` virtual calls: **nothing in the scan path.**

- **Connect:** the dialog is shown only at connect (above), and canceling it is harmless; the code just continues.
- **`DoSetupMenus` (0x8b740):** it calls `RegistrationOK()`, but the result only feeds a dead `GetBaseModel` call.
- **Service window (`TMotorPositionWindow`):** it prints "Registered / Not registered with Imacon" in the report.
- **`FixedWhiteCalibrationVersion` / `ReadFixedWhiteBuffer`:** these use key 4, which only accepts fixed-white version 5. Key 4 is the 2848 white bar.
- **`StartScan`, `StartScanCalibrate`, `Calibrate`:** none of these check registration.

`IsAuthorisedTo(n)` (0x3d9dc2) is a separate in-app service/authority bitmask (`gAuthority`). It is not a license. It gates service features: factory flash writes, `MinimumResolution` override, debug procedures.

## 6. Notes for Flexdrum

- Minimum safe connect path:
  1. INQUIRY: check `Imacon` and `Flextight 848`, rev `Rxxx`.
  2. ExtConf page FPGA IDs versus the first byte of `p3main.bit`/`p3ccd.bit`; download if lower.
  3. Compare the rev digits with `R185` in `oscode.bin`; if different, download (header id 5, data id 6, then 0xD0 6), wait for re-enumeration (25 s or more), reconnect.
  4. Read the CCD, Focus and Conf pages for the optical calibration.
- Never write flash automatically. `ReadFlashData`'s fallback and every `WriteFlash`/`SaveFixedWhite` path modify the scanner's persistent calibration.
- **Blocker:** if a unit reports R < 130, the only download path needs `osloader2.bin`, which is not in the bundle. That path also writes raw flash sectors.
- Mode page layouts (Focus, CCD, ExtConf, Mainboard, Registry, Drum) and the exact meaning of `ScanMode` arguments come from the other agent's work. The selector semantics (0/1/2) are inferred.
