# FlexColor 4.8.13 Flextight SCSI command layer

Source: Ghidra decompile of the i386 slice (`re/decomp/*.c`) plus `otool`/`xxd` spot checks of `re/FlexColor.i386`. Addresses are function entry points in the i386 image.

Evidence tags: **C** = confirmed (read directly from code or data), **I** = inferred (interpretation, naming, or cross-function reasoning). Offsets are hex unless stated otherwise.

## 0. Things that matter most for the 848

- Model 5 ("Flextight 848") has **Protocol 2**, **base model 0**, model mask `0x10`, option bits `0x7` (no option `0x10`, so no scan-button `D2`/`D3` commands). **C** (`_kModelProperties` @ `0x4fb100`, stride `0x58`: mask +0x00, options +0x08 (u16), scanner mode +0x0C, protocol +0x50, base model +0x54; same values in the copy @ `0x4fb720`).
- Every code path that branches on `Protocol()==2` is the one the 848 takes. Most `READ BUFFER (3C)`/`WRITE BUFFER (3B)`/flash-address paths are for Protocol 1 scanners only. **C**
- Device-side multi-byte values in vendor CDB payloads and mode pages are **little-endian**. **I**, but strongly supported: SET WINDOW payload, motor position, focus/drum pages, integration time and FPGA download header are all built or parsed byte-by-byte LSB-first (endian-neutral code), and the CCD page default X center is written as bytes `A0 0F` = 4000, half of the 7992-pixel line (`0x1f38`, `SetCCDInfo` 003944e2). Plain `u16` page accessors read native (LE on i386).
- The "minimum inter-command delay" (`CHWInterface+0x68`, ms) is **0 for scanners**. It is only set by `CCameraHW::SetLog` (0x19) and `CCameraHW::SetProtocol` (0 or 2). No scanner code writes it. **C** (otool scan for 16-bit stores to `0x68(...)`).
- Sense errors are recorded as `(sense[2] << 8) | sense[12]` (full byte 2 including FM/EOM/ILI bits, then ASC; ASCQ dropped). **C** (`CheckSense` 0004348c).

## 1. Opcode table

### 1.1 CDB construction rules

`CHWInterface::SendCommand(eHwiCommand op, u32 addr, u32 len, void* buf, bool async, u8 byte1)` @ 002e50dc builds the CDB, then calls the transport's `SendCommand(u8* cdb, u32 len, void* buf, bool async)` (vtable +0x10). **C**

| CDB size | Selected when | Layout |
|---|---|---|
| 6 | `op>>5` is 0 or 6 (0x00-0x1F, 0xC0-0xDF) | `[0]=op [1]=addr>>16 [2]=addr>>8 [3]=addr [4]=len&0xFF [5]=0`. `byte1` argument is ignored. **C** |
| 10 | otherwise | `[0]=op [1]=byte1 [2..5]=addr BE32 [6..8]=len BE24 [9]=0`. **C** |

Many vendor commands bypass this helper and hand a raw CDB to vtable+0x10 directly; those are listed with their literal bytes. The transport always sends 6 or 10 bytes based on `op>>5` (`CHWInterfaceSCSITaskMac::SendCommand` 000438d4), so for group-7 opcodes (0xE0-0xFF) it sends 10 bytes even if the caller only filled 6 (see `EF`). **C** The LUN (`this+0x10`, if >0) is OR-ed into byte 1 bits 5-7. **C**

Notation: `aa` = argument byte, `LL..` = length, all CDB multi-byte fields big-endian (they come from the helper's shifts) unless marked LE.

### 1.2 Standard opcodes

| Op | Name | CDB as sent | Dir / length | Used by (address) | Notes |
|---|---|---|---|---|---|
| 00 | TEST UNIT READY | `00 00 00 00 00 00` | none | `UnitReady(param_2=true)` 00391f34 | Only reached via `WaitUnitReady(true)`, used in the Protocol-1 branch of `WriteFlash` 003ab566. 848 polls with `DF` instead. **C** |
| 12 | INQUIRY | `12 00 00 00 60 00` | in, 0x60 (96) | `CHWInterface::CheckDevice` 002e51a4, called from `CScannerSCSI::CheckDevice` 003945f2 | Success if status 0 or `-0x1EEE` (-7918). **C** That value is probably a legacy SCSI Manager under/overrun code. **I** |
| 1B | SCAN (vendor use) | `1B 00 opt cmd 01 00` | **in**, 2 bytes (zero-filled buffer) | `ScanCommand(cmd, eMoveOptions opt)` 0039474c | `cmd=1` becomes `8` when base model 2 and frame category 5 (not the 848). Followed by `WaitUnitReady`. Callers use (1,0), (1,1), (1,8). Direction is "in" because 0x1B is not in the out-list; standard SCAN is data-out. **C** |
| 1D | SEND DIAGNOSTIC (vendor use) | `1D 00 01 00 00 00` | none | `SDRamTest` 00392b0e (P2 only) | Result is the first queued sense error after `WaitUnitReady`. **C** |
| 24 | SET WINDOW | `24 00 00 00 00 00 LL LL LL 00` | out, 0x44 on P2 (0x48/0x54 on P1) | `SendSCSISetWindow` 0039d738 (wrappers 0039e242, `SetWindow` 0039fa88) | Payload in section 1.4. **C** |
| 28 | READ(10) image/line data | `28 00 TT QQhi QQlo NN LL LL LL 00` | in | `ReadData` 00390ca4 | P2: `TT`=data type (1 = 16-bit image line; fixed-white reads use other codes and `code+0x10`), `QQ`=qualifier (always 1 from callers), `NN = !param_4`. P1: addr = `OSVersion()<<8`, giving `CDB[4]=0x28` on Mac. Length = `count*2` when `TT==1`. Semantics of `TT/QQ/NN`: **I**. Layout: **C** |
| 2A | WRITE(10) firmware/FPGA | `2A 00 TT 00 00 01 LL LL LL 00` | out | `WriteData` 0038fe7e, `DownloadP8000Firmware` 003a7ff2 | Download = one 8-byte header to target `TT-1` (capped at 0x70): `LE32 length, LE32 byte-sum`, then 0x1000-byte chunks to target `TT`. Targets: 6 = OS code, 2 = main FPGA, 4 = CCD FPGA. **C** |
| 3B | WRITE BUFFER | `3B 01 00 00 00 00 LL LL LL 00` | out, payload+10 | `WriteCodeNew` 003905d4 | 10-byte header `[0]=cmd char [1..4]=BE32 address [5..7]=0 [8]=p6 [9]=p7` + payload. Used by P1 firmware download (cmd 1, address `0x3000+off/16`), P1 flash write (cmd '0' (0x30) at 0xE0000000/0xD8000000) and `PowerDown` 00390fe8 (cmd 1, address 0x03180000, 1 data byte 0). `PowerDown` has no callers found. **C** |
| 3C | READ BUFFER | `3C 00 A3 A2 A1 A0 LL LL LL 00` | in | `ReadBuffer` 003900e2, `GetCCDImprint` 003a9c46, `CheckFlashForCCDImprint` 003aad96, `Register` 003aae6c, `ReadFlashPositions` 003aaf7e, `WriteFlash` 003ab566, `ReadSerialNo` 003b179a, `ValidateDevice` 0039b3c8 | Address is a 16-bit real-mode segment, then a 16-bit offset (`protocol-1-scanners.md`), so 0xD8000037 is D800:0037 (0xD8000037 = 10-byte serial, 0xD8000400 = "Faul Pixs" CCD imprint, 0xE0000400, 0xD8000000 len 0x42 = "IMACON    "+serial). All of these are on the non-P2 branch. On P2 the same data comes from mode pages. **C** |
| 4D | LOG SENSE(10) | `4D 00 30 00 00 00 00 00 34 00` | in, 0x34 | `CLogPage::Read` 0032fcca, via `CLogPageInfo` (page 0x30) | Byte 2 = page code with PC bits 0; length BE16 in bytes 7..8. The usage log, section 3.4. Read by Scanner Info (`TScannerInfoWindow::GetData` 000f1e9e) and by `PreventiveMaintenanceScans` 003988aa on connect. Flexdrum reads it on connecting and when Settings > Scanner opens. **C** |
| 55 | MODE SELECT(10) | `55 01 00 SS 00 00 LL LL LL 00` | out, whole page buffer | `CModePage::Write` 00334d08, via `CScannerSCSI::WriteModePage` 00392a66 | `SS` = page select (1 or 2) OR 0x10 when the bool argument is set. Byte 1 = 0x01. Section 3. **C** |
| 5A | MODE SENSE(10) | `5A 00 PP SS 00 00 LL LL LL 00` | in | `CModePage::Read` 0033529c | `PP` = raw page code (no PC bits), `SS` = page select (default 1). Section 3. **C** |

### 1.3 Vendor opcodes

| Op | Our name | CDB as sent | Dir / length | Used by (address) | Notes |
|---|---|---|---|---|---|
| CF | LED control | `CF 00 vv mm 00 00` | none | `TestLED(led, v)` 0039394c (P2) | `mm = 1<<led`, `vv` = state. Callers: led 3/4 (feeder windows), 5/6 (`TestFeederSwitches`), 7 (`SetupScanButton`, v = 1 or 2). **C**. Meaning of `vv`: **I** |
| D0 | Reboot / start code | `D0 00 00 06 00 00` | none | `DownloadFirst128K` 0039281c, `DownloadFirmware` 003a8b48 | Sent after firmware download, followed by `Disconnect()` (release exclusive access) and a wait of 1000 ticks (`DownloadFirst128K`) or 0x5DC ticks (25 s; 0x960 for model 9) (P2 path). **C** |
| D2 | Scan-button enable | `D2 00 00 ee 00 00` | none | `SetHWInterface` 003b1918 | `ee`=1 on attach, 0 on detach. Only if model option 0x10 (X1/X5 class). **Not sent to the 848.** **C** |
| D3 | Read scan button | `D3 00 00 00 02 00` | in, 2 | `ReadScanButton` 00391ca6 | Byte 0 nonzero = pressed. Option 0x10 only, skipped while an async task is in flight (`hwi+0x5d`). **Not sent to the 848.** **C** |
| D4 | Lamp | `D4 00 ll oo 00 00` | none | `SetLight(on)` 00392f88 (P2), `DarkCalibration` 003a23cc | `SetLight`: `ll = reflex(this+0x468) ? 2 : (model==9 ? 8 : 1)`. In `DarkCalibration`: `reflex ? 2 : (base==2 && cat==5 ? 8 : 1)`. `oo` = 1 off, 0 on. **C**. `ll` = lamp select: **I** |
| D8 | Flash command | `D8 00 cc ss 00 00` | out if buffer given | `FlashCommand(cmd, sector, buf)` 00392696, `WriteFlashSector` 003927ae | Data length depends on sector: 0x00-0x0F 0x10000, 0x10 0x8000, 0x11-0x12 0x2000, 0x13 0x4000, >0x13 0x10000. Retries up to 3 times on sense errors. `WriteFlashSector` = cmd 0 (no data), then cmd 2 with data. Only `DownloadFirst128K` uses it (P2 with firmware < 130). **C**. cmd 0 = erase, 2 = program: **I** |
| DB | Abort / stop scan | `DB 00 00 00 00 00` | none | `StopScan` 003a4d1a and many scan loops (`FocusCorrection`, `WhiteCalibrationReflexOnFly`, `ListFrameCrops`, `FrameApertureUsed`, `SweepCCD`, `StartScanCalibrate`, `SearchStartOfRoll`) | P2 only. P1 stops by sending two all-zero SET WINDOWs. **C** |
| DF | Scanner status / busy | `DF 00 00 00 02 00` | in, 2 | `TestScannerReady` 0038fdba, `UnitReady(false)` 00391f34 | Ready when byte 0 == 0 and task status GOOD. Byte 1 bit 7 set makes `WaitUnitReady` show message (0x15,0x13). `TestScannerReady` returns `b0 | b1<<8` and sleeps 5 ticks if busy. `ScanMode` spins on it until 0. **C**. Byte meanings beyond that: **I** |
| E0 | Move motor | `E0 00 oo mm pp 00 00 00 04 00` | out, 4: LE32 target position | `MoveMotor(motor, pos, opt, p4)` 00396c62 | motor 1 becomes 8 under the same base-2/category-5 rule as `1B`. Observed (motor,opt,p4): (1,5,0), (1,3,0), (8,5,0), (8,7,1), (8,7,0), and (8,3,0), (8,7,4) from the feeder windows. Motor 8 is the feeder ([`feeders.md`](feeders.md)). Followed by `WaitUnitReady`. **C** |
| E1 | Read motor position | `E1 00 00 00 ff mm 00 00 04 00` | in, 4: **LE32** | `CurrentMotorPos(motor, flag)` 003956ee (P2) | Result parsed LSB-first. **C** |
| E3 | Read register | `E3 00 RRhi RRlo ww 00 00 00 nn 00` | in, `nn` = 1 or 2 | `ReadRegisterValue(reg, word)` 00393a52 (P2) | `ww`=1 for 16-bit read. The 16-bit result is assembled **big-endian** (`b0<<8|b1`). Only seen with reg 0x31C (feeder switches). **C** |
| E4 | Write register list | `E4 00 00 00 01 00 00 00 LL 00` | out, LL = 4*n | `SetCCDShutterTime` 00392350, `LowLevelPowerDown` 003933e8 (both P2) | Payload is 4-byte records. Shutter: `05 04 1h ll`, `05 04 2h ll`, `05 04 3h ll` (one per channel, 16-bit value added into bytes 2-3, BE). Power-down: `07 03 00 01`. Records = `{device, register, BE16 value}`: **I** |
| EE | NVRAM byte access | write: `EE 00 vv 01 01 aa 00 00 00 00`; read: `EE 00 00 00 01 aa 00 00 01 00` | write none; read in, 1 | `WriteServiceValues` 00397aca, `ReadServiceValues` 003986d0, `ResetLogPage` 003935a4 | One byte per command. Service record = 22 bytes at addresses 4..25: 4x LE32, u8, u8, u16, u16. `ResetLogPage` writes 0xFF to address 0x20. Section 3.4. **C**. Byte 3 = write flag, byte 4 = bank: **I** |
| EF | Motor setup | `EF 00 a b c t ?? ?? ?? ??` | none | `SetupMotor(type, a, b, c)` 0039222a | `a` clamped 0..0x40, `b` 0..0xFF, `c` 0..100, `t` = motor type. Bytes 6-9 are uninitialized stack (the caller builds 6 bytes, the transport sends 10). Only called from `ExecuteDebugProcedure`. **C**. Send zeros for 6-9: **I** |
| F0 | Scan mode | `F0 00 h mm l bb 00 00 02 00` | **out**, 2 zero bytes | `ScanMode(mode, sub, bool)` 003925c4 (P2) | `h = sub>>1`, `l = sub&1`, `mm` = eScanMode, `bb` = bool. Observed (mode,sub): (0,0) (0,2) (1,0) (2,0) (4,0) (5,0), bool always 1. Waits until `DF` reports idle before sending. **C**. Mode meanings: unknown |

`CommandDirectionOut` 002e51fe (C): **out** for `0A 24 2A 3B 55 D8 E0 E2 E4`, and for `F0` unless `CDB[7]==4`. Everything else is **in** when length > 0. `0A` and `E2` are never sent by scanner code (camera only). **C**

## 2. Transport behavior (CHWInterface / CHWInterfaceSCSITaskMac)

**Device matching** (`Initialize` 000446ba, `MatchVendor` 0004457c): IOKit matching on `SCSITaskDeviceCategory = SCSITaskUserClientDevice` plus `Vendor Identification` equal to each of `Imacon`, `Hasselbl`, `ColrCrsp`, `LEICA` (CFStrings @ 0x60d534..). **C** `AddService` 00043da0 assigns bus 9 to FireWire devices (`Physical Interconnect == "FireWire"`), bus 5+ otherwise, and reads LUN/unit from registry properties. **C** The scanner layer still requires INQUIRY vendor bytes 8..13 == `"Imacon"` (section 4), so a 848 that answered `Hasselbl` would be rejected. **C** (Flexdrum deliberately differs and accepts `Hasselbl` for the 848, see `docs/roadmap/small-ideas.md` item 12.)

**Connect/disconnect** (00043c4e / 0004388a): `ObtainExclusiveAccess` (vtable +0x20 of the device interface). Success if `kIOReturnSuccess` or `0xE00002C5` (`kIOReturnExclusiveAccess`). `Disconnect` calls `ReleaseExclusiveAccess` (+0x24) and deletes tasks. **C** (vtable slot names per Apple `SCSITaskDeviceInterface` layout: **I**)

**Send path** (000438d4), in order. **C** unless noted:
1. Auto-`Connect` if not connected. Two cached `SCSITask` objects, one sync (+0x88) and one async (+0x8C), created on demand (`CreateSCSITask`). If the task is active it is aborted first.
2. Zero the 18-byte sense buffer at +0x74. Save CDB (+0x41), length (+0x54), buffer (+0x58) and async flag (+0x5C) for `Resend`.
3. `SetCommandDescriptorBlock(cdb, 6|10)`, LUN OR-ed into byte 1.
4. Single scatter-gather range `{buf, len}`, direction 1 (to target) if `CommandDirectionOut`, else 2 (from target). With len 0 the direction is 0. Prints "Unaligned dataptr!" if `buf & 3`.
5. `SetTimeoutDuration(this+0x3C)`. The default is **10000 ms** (ctor 002e5722). `DownloadFPGA` 003a8130 raises it to 30000 for the download, then restores 10000. **C**
6. Inter-command delay: if `+0x68` (ms) is nonzero, `MPDelayUntil(lastCompletion + delay)`. `lastCompletion` (+0x94) is stamped in `CheckSense`. Always 0 for scanners (section 0). **C**
7. **Sync**: `ExecuteTaskSync(sense, &taskStatus, &count)`. `status(+0x14) = (sense[2] != 0) ? 2 : taskStatus`. Then `CheckSense`, then `CheckCustomBusy(op, buf)` if status==0, then `DataReady = true`. Returns the IOReturn truncated to `short`.
8. **Async**: set completion callback, `DataReady=false`, in-flight flag `+0x5D=1`, `ExecuteTaskAsync`, return 1. `CompletionRoutine` 00043554: `SetDataReady(true)`, clear +0x5D, status = SCSITaskStatus, `CheckSense`, `CheckCustomBusy`, then the user callback. `DataReady()` 000435c6 pumps the CFRunLoop for up to ~1 ms if not ready.

**CheckSense** 0004348c: for async tasks with status 2 it fetches `GetAutoSenseData` into +0x74. If status==2 and `sense[2]!=0` it pushes `(sense[2]<<8)|sense[12]` onto a `vector<long>` sense queue (+0x30). **C**

**CheckCustomBusy** 002e54a6: if `+0x40 == 0` (the SCSITask ctor sets it to 0, so it is always enabled on Mac), opcode is `0x28`, and the first two u16s of the returned data are `0xFFFF 0xFFFF`, then status is forced to **8 (BUSY)**. The scanner signals "line not ready" by returning a READ(10) payload starting with `FF FF FF FF`. **C** (meaning **I**)

**Retry/resend.** **C**
- `CHWInterface::Resend` 002e54ee re-issues the saved CDB, length, buffer and async flag.
- `CScannerSCSI::DataReady` 00390e8c (async scan reads): status 8 → `Resend()` and report "not ready". Status 2 with 16-bit precision on P2: sets cancel-from-scanner if sense 0x09F0 is queued, then returns done.
- `ReadData` sync loop: on status 8, wait 2 ticks and resend, forever. On status 2 it also loops when `Precision()` is false (never on P2).
- `FlashCommand`, `WriteModePage` and `DownloadFPGA`: up to 3 attempts. Each attempt checks for queued sense errors after `WaitUnitReady`. Errors are cleared between attempts and reported on the last one.
- `UnitReady`/`WaitUnitReady` 00392094: poll `DF` (or `00`), sleeping 15 ticks (250 ms, `LoadTimer` uses `TickCount`) between polls. Status 7 or 4 sets cancel-from-scanner. Every 7th failed poll with a progress dialog it checks `TestSenseKey(0x6000)` / `(0x8000)`. The Mac override 0004a928 only acts for base model 2, so this is inert for the 848. Exits on user cancel. The meaning of statuses 4/7 (`DeviceNotPresent` / ?) is **I**.

**Sense reporting** (`ReportSenseErrors` 0039106a): pops each queued code and looks it up in `kKeyInfo` @ 0x4fbe00 (pairs `code, show`): `0400 0401 0525 0800 0900 0901 0902 0910 0911 0912 0920 0921 0932 09F0(silent) 0930 0931`. A code in the table with show=1 displays string list 0x16 entry `index+1`. Unknown codes are formatted as "%d/%d" (key byte, ASC) via string 0x13/9. **C** Sense key 9 (vendor) is the main scanner error class, and 0x09F0 = "canceled at scanner". **I**

The `SenseErrors` list in `English.lproj/messages.xml` has 16 strings, the same count as
`kKeyInfo`, and reading them in table order fits what the code does with the codes it handles
itself (0x0900/0x0902 are the auto-exposure saturation retry, 0x09F0 is the scanner's cancel), so
string list 0x16 is taken to be that group (**I**). Flexdrum shows these names plus what to do
(`crates/flextight/src/sense.rs`); unknown codes read "key/ASC" in decimal like FlexColor's.

| Code | FlexColor message | Flexdrum's advice |
|---|---|---|
| 0400 | FPGA - hardware error | power cycle (connection closed, reconnects when it is back) |
| 0401 | Flash - hardware error | power cycle |
| 0525 | LUN not supported | try again, then power cycle and report |
| 0800 | Target aborted the command | try again, then power cycle |
| 0900 | White calibration over exposed | try again; warm up, light path, power cycle |
| 0901 | White calibration under exposed | as 0900 |
| 0902 | White calibration - value not found | as 0900 |
| 0910 | Black calibration - offset under limit | as 0900 |
| 0911 | Black calibration - offset over limit | as 0900 |
| 0912 | Black calibration - value not found | as 0900 |
| 0920 | Buffer almost full | quit busy programs, scan again or at lower dpi |
| 0921 | Checksum error when downloading code | power cycle; re-import the firmware if it repeats |
| 0932 | Feeder can't find frame position | check the feeder and slide |
| 09F0 | Scan cancelled | silent in FlexColor; Flexdrum ends the scan as canceled |
| 0930 | Feeder can't find magazine position | check the magazine |
| 0931 | Switch error | carefully remove and reinsert the holder, then power cycle |

**Other.** **C**
- Block size: `MaxBlockSize` = 0x1F4000 (2,048,000) on SCSITask (base class 0x100000). `CReadBuffer` ctor 0038bcca sizes P2 multi-line reads to `min(requested, MaxBlockSize / (pixels*6))` lines, double-buffered.
- `ReportCommands` debug key sets `hwi+0x6A`, which logs each opcode.
- Image samples: after a 16-bit `ReadData` (type 1), `CScannerSCSIMac::SwapBuffer` 0004a8b4 shifts each u16 right by 2 (to 14-bit) with **no byte swap on i386**, so the device sends LE u16 samples. **C** for the code, **I** for device order.

## 3. Mode pages

### 3.1 Mechanism (`CModePage`, CModePage.c)

The object holds the page code (+4), fixed data length (+8, 0 = variable), current total size (+0x0C), capacity (+0x10), an 11-byte header scratch (+0x14) and the buffer pointer (+0x20). Buffer size = data length + 8, allocated rounded up to even, or to a 2 KiB multiple for variable pages. **C**

Buffer layout. All offsets below are **buffer offsets**; page data starts at 0x0B. **C**

| Off | Size | Content |
|---|---|---|
| 00 | u16 native (LE) | mode data length = total - 8 |
| 02 | 3 | 0 |
| 05 | u8 | 1 (written on SELECT) |
| 06 | 2 | 0 |
| 08 | u8 | page code |
| 09 | u16 native (LE) | page length = total - 0x0B |
| 0B.. | | page fields |

**Read** (0033529c): **C**
- Page select argument 0 means "1, and fall back to 2".
- For a variable page, first issue MODE SENSE with allocation 0x0C and take `len = u16 @0`. Then (or directly, for fixed pages) MODE SENSE `len+8` bytes, rounded to even.
- If the returned u16 @0 is 0, or `len < 1`: with select 0, retry with select 2; otherwise call `SetDefaultValues()` (vtable +8).

**Write** (00334d08): **C**
- Requires a buffer of at least 12 bytes.
- Rebuilds the header as above and sends MODE SELECT with `CDB[3] = select | (flag ? 0x10 : 0)` and byte 1 = 0x01.
- `WriteModePage` wraps it with 3 retries.

Usage pattern: select 1 is always written, and select 2 only when the user is authorized and confirms "save to flash" (`WriteFlash` 003ab566). `Register` reads Conf from 2 when unauthorized. **C** Select 1 = working (RAM) copy and select 2 = persistent flash copy: **I**. The meaning of the 0x10 flag is unknown.

The scanner owns these page objects (ctor 0039a350): Mainboard +0x55C, CCD +0x580, Conf +0x5A4, ExtConf +0x5C8, Focus +0x5EC, Drum +0x610, MotorConv +0x634, ScannerStatus +0x658, Registry +0x67C, MotorTable +0x6A0. Timing is created on the stack. **C**

### 3.2 Scanner pages

Types: `u8/u16/s16` read native (LE) unless marked; `LE32` = explicit LSB-first byte loop.

**0x20 Mainboard**: len 0x19, buffer 0x21. **C** (accessors 0033449c-003348b0)
- 0B s16 black pixels.
- 0D s16[3] shutter time per channel.
- 13 s16[3] black offset per channel.
- 19 s16 common gain.
- 1B LE32 integration time.
- 1F u16 buffer lines. Used by `BufferFreeSpace` 00396ae8. Before every async `ReadData` the page is re-read to track scanner buffer fill.

**0x21 CCD**: variable. **C** (003346b6-003359d0)
- 0B u16 X center (default 0x0FA0).
- 0D u16 Y center.
- 0F s16[3] bad-pixel count per channel.
- 15.. per channel c: `s16 a_c, s16 b_c`, then `count_c` pairs `(s16, s16)`. After the third channel, one trailing s16.
- Size = `4*sum(counts) + 0x23`. Written LSB-first.
- Read from select 1 or 2 by `GetCCDImprint` 003a9c46.
- Pairs are (column, level), not spans: FlexColor.dll 4.8.9.1 writes its flash copy of the list as
  `"%4i\t%+3i"` per pair, the level clamped to +-999 (0x70350170), and `RemoveCCDImprint` (0x703518e0) uses only
  the column, an index into the full take-1 line counting its dark pixels (scan-flow.md §4.4). The level's meaning
  is unknown. **C**. An 848 (2026-12-08) lists 6, 7 and 5 columns in its user page (levels near +5700 and -150)
  and 1, 1 and 3 in its factory page (levels near +4000 and -61); its listed columns do not stand out in a take-1
  white or dark calibration line.

**0x22 Drum**: len 0x5B, buffer 0x63. All fields LE32 drum motor positions; defaults 0xFFFFFFFF. **C** (0033496c-0033516c)

| Off | Field | Off | Field |
|---|---|---|---|
| 0B | DrumHome | 37 | FlatbedNormalPark |
| 0F | WhiteCal | 3B | SlideFeederLoad |
| 13 | BlackCal | 3F | SlideFeederLoadOffset |
| 17 | NormalPark | 43 | RF60 Home |
| 1B | SlideHome | 47 | RF60 WhiteCal |
| 1F | FeederHome | 4B | RF60 BlackCal |
| 23 | DiasBlackCal | 4F | RF60 NormalPark |
| 27 | DiasWhiteCal | 53 | RF24 Home |
| 2B | FlatbedHome | 57 | RF24 WhiteCal |
| 2F | FlatbedWhiteCal | 5B | RF24 BlackCal |
| 33 | FlatbedBlackCal | 5F | RF24 NormalPark |

**0x23 Focus**: variable. **C** (00333ef0-00335aea)
- 0B u8 N (positions).
- Entries at `0x0C + 12*i`: LE32 CCD position, LE32 optic position, LE32 dpi.
- Size = `12*N + 12`.
- `WriteFlash` stores 4 entries (8 when base model 2).

**0x24 MotorConv**: len 0x17, buffer 0x1F. u16 numerator/denominator pairs. **C** (0033454a-00334646)
- 0B/0D drum.
- 0F/11 CCD.
- 13/15 optics.
- 17/19 feeder.
- 1B/1D filter.

**0x25 ExtConf**: len 0x0F, buffer 0x17. **C** (00334370-0033469a)
- 0B u16 SDRAM size.
- 0D u8 mainboard ID.
- 0E u8 CCD board ID.
- 0F u8 main FPGA SW ID.
- 10 u8 CCD FPGA ID.
- 11 u8 main FPGA HW ID.
- 12 u8 sensor ID.
- 13 u8 line gap.
- 14 u8 CCD temperature.
- 15 u8 outside temperature.
- 16 u8 SCSI ID.
- `CheckFPGA` 003a8232 polls 0F/10 (up to 10 reads until stable) and compares them against the first byte of the FPGA file.

**0x26 Conf**: len 0x2F, buffer 0x37. **C** (00334252-0033521c)
- 0B char[11] Imacon ID (default `----------`).
- 16 char[11] scanner ID = **serial number** (`ReadSerialNo` 003b179a takes 10 chars).
- 21 char[11] mainboard ID.
- 2C char[11] CCD board ID.

**0x27 ScannerStatus**: len 0x0C, buffer 0x14. All u8. **C** (00334102-003341b6)
- 0B table down (==1).
- 0C slide mode (==1).
- 0D feeder type: 0 none, 1 batch feeder, 2 slide feeder ([`feeders.md`](feeders.md)).
- 0E drawer state.
- 0F zoom box state.
- 10 foil mounted (==1).
- 11 bottom drawer out (==1).
- 12 RF red button.
- 13 roll-feeder holder.
- Read on every `CheckDevice` when P2.

**0x28 Timing**: len 0x15, buffer 0x1D. **C** (00334662-00334e06; `UpdatePowerTiming` 003931e6)
- 0B u16 light-off time in **seconds** (UI minutes x 60).
- 0D u16 power-down time (raw UI value).
- Remaining 16 bytes unknown.

**0x29 Registry**: len 6, buffer 0x0E. **C** (00333ff2-00334096)
- 0B flags: bit0 registration, bit1 dust & scratch, bit2 white bar installed (valid only if bit7 clear).
- Setters mask the byte to `&7`. Default 0.

**0x2C MotorTable**: len 4, buffer 0x0F. **C** (00334528)
- 0B u8 flare compensation.
- 0C-0E unknown.
- Read with select 1 only for model 9; written in `WriteFlash` only for base model 2.

Camera-only pages (out of scope; codes collide with the scanner pages, so the meaning of a page code depends on the device): EEPROM 0x24, Memory/Memory2 0x22, Status2/ShortStatus 0x21, DataSelection 0x2B, DebugFeatures 0x2E, Calibration 0x29 (no users). **C** (usage grep)

### 3.3 SET WINDOW payload (P2, 0x44 bytes), `SendSCSISetWindow` 0039d738

**C** for offsets; field meaning from the callers (`SetCurrentPositions` 0039f446) is **I** where noted.

| Off | Size | Value |
|---|---|---|
| 00-06 | | 0 |
| 07 | u8 | 0x3C (= length - 8, window descriptor length) |
| 0A | LE32 | effective resolution `= trunc(takeOneDpi(+0x1F4) * 10000 / div) * f(+0x474) [* f(+0x46C) if +0x1F9]`, where `div = this+0x48` (forced to 1 in mode 2). Throws "SetWindow - dpi too low" if < 100. For mode -1: `WhiteCalLines * 0x7C06`. |
| 0E | LE32 | x (`this+0x40`) **I**: start pixel |
| 12 | LE32 | y (`this+0x44`) **I**: start line |
| 16 | LE32 | width (`this+0x38`) |
| 1A | LE32 | lines (`this+0x34`) + 1 + `this+0x3D6` |
| 30 | u8 | !reflective (`this+0x468`) |
| 31 | u8 | low byte of `this+0x48` (take/subsample factor) **I** |
| 32 | LE32 | integration time from `ForcedLightToIntegrationTime` (only if forced light != 0 or mode 2) |
| 36 | LE32 | CCD motor position (`+0x1E8`) |
| 3A | LE32 | optic (zoom) motor position (`+0x1E4`) |
| 3E | LE32 | drum position (`+0x1EC`) |
| 42 | u8 | 1 if base model 2 and frame category 5 (never for 848) |

Mode 100 zeroes the CCD and optic positions. For base model 2 / category 5 / not-foil, both positions get +0x42AA. **C**

### 3.4 Usage log (LOG SENSE page 0x30) and service record

**Usage log**, `CLogPageInfo` (CLogPageInfo.c). The constructor asks for 0x34 bytes of page 0x30. The
getters read each field as **LE32** (they start at the field's last byte and shift left), at:

| Off | Getter | FlexColor label (Scanner Info) |
|---|---|---|
| 00-03 | (header, never read) | |
| 04 | `GetTransmissionTime` 0032fda4 | "Transm. light on" |
| 08 | `GetReflectiveTime` 0032fdce | "Reflective light on" |
| 0C | `GetTransmissionScans` 0032fdf8 | "Transm. scans" |
| 10 | `GetReflectiveScans` 0032fe4c | "Reflective scans" |
| 14 | `GetTotalPowerUps` 0032fe22 | "Power ups" |
| 18 | `GetPowerOnTime` 0032fe76 | "Power on time" |
| 1C | `GetFlatbedTransmissionTime` 0032fea0 | (not shown) |
| 20 | `GetFlatbedReflectiveTime` 0032feca | (not shown) |
| 24 | `GetFlatbedTransmissionScans` 0032fef4 | (not shown) |
| 28 | `GetFlatbedReflectiveScans` 0032ff1e | (not shown) |
| 2C | `GetFrameFeederScans` 0032ff48 | (not shown) |
| 30 | `GetSlideFeederScans` 0032fd7a | (not shown) |

**C** for offsets and labels (labels from `Localized.rsrc`, view 0x426). FlexColor shows the times
with `ViewSetVal` and no unit, so the unit (seconds, minutes, hours) is **unknown** until read on
hardware (#146). `ResetLogPage` 003935a4 clears the log with an NVRAM write (`EE`, 0xFF to address
0x20), behind authorisation and a confirm; Flexdrum never sends it.

**Service record**, `ReadServiceValues` 003986d0: 22 `EE` reads of NVRAM addresses 4..25, one byte
each. Layout (`WriteServiceValues` 00397aca, `ResetServiceValues` 00398a90): LE32 transmission, reflective,
frame feeder and slide feeder scan counts at the last service, u8 day, u8 month, LE16 year, LE16
postponed days. **C**

**Preventive maintenance** (all **C**):

- `PreventiveMaintenanceScans` 003988aa: each baseline that is negative or above the current log
  counter is replaced by the counter (the log was reset). `scans = (transm + refl) - baselines`,
  `fed = (frame + slide feeder) - baselines`, `with_feeder = min(scans, fed)`, `without = scans - with_feeder`.
  The PM window shows them as "Scans without feeder" (`nssc`) and "Scans with feeder" (`nfsc`).
- `PreventiveMaintenanceNeeded` 00398c72 (called at the end of `SetHWInterface` 003b1918, so on every
  connect): only when the computer's year is 2005..2100. Reads the service record until three reads
  agree; if any counter is 0xFFFFFFFF, the day is not 1..31, the month not 1..12 or the year not
  2005..2100 it **writes** a fresh record (`ResetServiceValues(0)`: current counters, today). Then
  `percent = (with_feeder * 5 / 3 + without) / 250` (the call passes `without` first, `with_feeder`
  second, disassembly at 00398e45), so 100 % is 25,000 scans or 15,000 feeder scans, the figures in
  the Flextight manuals. Needed when `percent > 91` or the date check fails.
- Date check, `CScannerSCSIMac::PreventiveMaintenanceServiceDateExpiredWarning` 0004aa3a: if now is after the
  service date (00:00) and the year <= 2100, `days_left = 365 - whole days since`; the postponed days
  are added only when `days_left + postponed <= 30`; expired when that sum < 1. `PostponeService`
  000d0dc2 writes `30 - days_left` as postponed days ("Postpone the automatic warning for another
  month?").
- PM window, `IPreventiveMaintenanceWindow` 000d0ec8: a message shows when needed or `days_left < 1`:
  over 91 % and (over 100 % or `days_left < 1`) "The scanner is overdue for preventive maintenance!",
  over 91 % otherwise "...is due...", else "Service is recommended!" (Scanner messages 33, 34, 35).
  The indicator is `percent` clamped to 0..125.

Flexdrum reads both (read-only, never the reset or the rewrite) and shows them in Settings > Scanner
(`flextight::usage`).

## 4. INQUIRY and model detection

The 96-byte INQUIRY result is copied to `this+0x4FC` (`CheckDevice` 003945f2). **C**

| Inq byte | Used by | Meaning |
|---|---|---|
| 8..13 | `CheckDevice`, `ValidInquiry` 00392c44, `ValidateDevice` 0039b3c8 | must equal `Imacon` (6-byte compare), else not a scanner. **C** |
| 16..31 | `CalcModel` 00391726 | product string compare (prefix lengths 12-15). **C** |
| 17..25 | `CodeLoaded` 0038fede | `FlexTight` (P1 code-loaded test). **C** |
| 32 | `CalcModel`, `CalcBaseModel` 00392c84, `CheckFirmware` 003ac6f0, `CodeLoaded` | rev[0]: `R` = new family, `L` = legacy; `M R B A 8` = "code loaded" on P1. **C** |
| 33..35 | `CheckFirmware`, `CodeLoaded`, `DownloadFirmware` | firmware version. If rev[0]=='R': `100*d33 + 10*d34 + d35` (ASCII digits). Else `10*d33 + d35`. Stored at `+0x49C`. `GetFirmwareRevision` 00393c46 returns bytes 32..35. **C** |
| 37..39, 41..43 | `BufferFreeSpace` (P1 only) | 24-bit buffer counters. **C** |
| 48 bit0 | `SetCCDInfo`, `CalcModel` | CCD variant flag (`+0x494`), forced 1 on P2. Picks model 3 vs 2 on old units. **C** |
| 59 | `CalcModel`/`CalcBaseModel` when rev[0]=='L' | sub-model byte. **C** |
| 81 | `CScannerSCSIMac::TestSenseKey` | flag for base model 2 only. **C** |

**`CalcModel`, rev[0]=='R'.** Exact product prefix → model. **C**

| Prefix | Model |
|---|---|
| `Flextight 848` | **5** (returned immediately) |
| `Flextight 646` | 10 |
| `Flextight 2848` | 9 |
| `Flextight 346` / `Flextight 343` | 11 |
| `Flextight 949` | 12 |
| `Flextight RF` | 13 |
| `Flextight X1` | 14 |
| `Flextight X5` | 15 |
| anything else | 0 (rejected) |

**`CalcModel`, other rev[0].** `L` → 1/2/6/7 via byte 59 and rev[1]. Else rev[1]: '4' → 6, '5' → 8 if product `Progression III` else 7, '3' → 4 if `FlexTight III` else (inq[48]&1 ? 3 : 2), other → 0. **C**

**Model names** (`CScanner::ModelName` 0038eb5e, jump table 0x4fb6a0). **C**

| Model | Name |
|---|---|
| 1 | Flextight 4800 |
| 2 | Precision |
| 3 | Precision II |
| 4 | Precision III |
| 5 | 848 |
| 6 | Photo |
| 7 | Progression |
| 8 | Progression III |
| 9 | 2848 |
| 10 | 646 |
| 11 | 343 |
| 12 | 949 |
| 13 | RF |
| 14 | X1 |
| 15 | X5 |

**Model properties.** **C**
- Base model is taken from the model table (+0x54) in `SetCCDInfo` 003944e2, not from `CalcBaseModel`. `CalcBaseModel` has no callers in the scanner code; one call in `TPreviewWindow` uses `SetBaseModel`.
- Base models: 2 for models 7/8/9, 1 for models 6/11, 0 otherwise (including the 848).
- Protocol 2 models: 5, 9, 10, 11, 12, 13, 14, 15.
- `ValidateDevice` rejects model 0 and model 1, and models outside an optional mask (`+0xE4`).

**P2 setup from `SetCCDInfo`.** **C**
- Line width `+0x6D0 = 0x1F38` (7992) pixels.
- `+0x14 = 0x29A`, `+0x16 = 4`.

**Attach sequence** (`SetHWInterface` 003b1918 → `CheckFirmware` 003ac6f0 → `ReadFlashData` 003ac550). **C**
1. INQUIRY. `SetCCDInfo`/`CalcModel`. Read ScannerStatus page.
2. Compute firmware version. `CodeLoaded`: on P2 it scans `OSCode.BIN` for "Flextight 848" and compares the 3 digits at +0x12 with inq 33..35. A mismatch with file version > 129 means reload.
3. P2: `CheckFPGA(2)` and `CheckFPGA(4)`. ExtConf IDs are compared against the first byte of `P3Main.bit` / `P3CCD.bit` (`949*.bit` for models 12/13/15). If the scanner's ID is lower, `DownloadFPGA` runs: strip up to the first `FFFFFFFF` dword, then `2A` download.
4. If code is not loaded: `DownloadFirmware`. Version < 130 uses `DownloadFirst128K` (`D8` sectors 0x12 osloader, 1-2 OS code, erase 0x0C/0x09). Otherwise `2A` target 6 with `OSCode.BIN`. Then `D0`, disconnect and wait.
5. `ReadFlashData`: CCD page (select 1), Registry page, positions from CCD/Focus/Conf pages. Then registration check and `ReadSerialNo` (Conf page).
- Firmware sources (`CScannerSCSIMac::GetCode` 0004ac80): resource `'firm'` IDs 7 (OS), 8 (main FPGA), 9 (CCD FPGA), 10 (loader) for the 848. The fallback is `Resources/Firmware/{OSCode.BIN, P3Main.bit, P3CCD.bit, osloader2.bin}`. **C**

## 5. Open questions / blockers

1. **FPGA bitstreams.** If the 848's FPGAs are SRAM-based and come up with ID 0 after power-on, every session needs `P3Main.bit`/`P3CCD.bit`, which are not in the analyzed binary (they live in the resource fork or app bundle). The custom file prefix (version byte at offset 0, payload from the first `FFFFFFFF`) must also be confirmed against real files. **I**
2. **Unknown vendor semantics.** These are encoded exactly but not understood: eScanMode values for `F0`, READ(10) byte 5 (`!param_4`) and qualifier byte 4, MODE SELECT flag 0x10, mode page select 1 vs 2, `DF` byte 1 bits, `1B` move options, `E0` option/p4 bytes. Scan-flow analysis (StartScan/NextLine/calibration) is needed to pin these down.
3. **Endianness: confirmed little-endian for image samples.** The PPC slice's `CScannerSCSIMac::SwapBuffer` (ppc 0x4d7f0) does `lhz`, swaps the two bytes, then `srawi 2`, while the i386 build only shifts. The scanner therefore sends LE u16 samples. Mode page and SET WINDOW fields are built LSB-first in both builds, consistent with an LE device.
4. **`1B` direction** is "in" with 2 bytes even though standard SCAN is data-out. Replicate it as-is; a strict target could reject it. **I**
5. **`EF` bytes 6-9** are uninitialized on the wire. Use zeros. **I**
6. **SCSITaskStatus 4/7** handling in `WaitUnitReady` and the `-7918` "success" code in INQUIRY/MODE SENSE have uncertain provenance. Treat them as "device gone" and "short transfer OK" respectively. **I**
