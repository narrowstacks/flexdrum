# Protocol 1 scanners: Flextight Photo, Precision and Progression

How FlexColor drives the older, SCSI-only Flextights, with the **Flextight Photo** (issue #851)
worked out in most detail. For the whole range and what Flexdrum lacks per model, see
[`supporting-other-models.md`](supporting-other-models.md). For the 848 generation (protocol 2),
see [`scsi-commands.md`](scsi-commands.md).

**A real Photo has scanned with Flexdrum** at 533, 800, 1600 and 3200 dpi, in the 36x24 and 60x60 frames
(#851, Linux, Adaptec SCSI card, firmware `M414`). No Precision or Progression has. What the
recordings of those scans showed is marked **R**; the rest comes from code only.

Sources:

- FlexColor 4.0.3 for Windows, `FlexColor.dll` (image base 0x70000000). Addresses such as
  `7027fd20` are in this file. The installer holds Imacon's own linker map for it, so function
  names are real. `just re-extract-win403` and `just re-decompile-win403` rebuild the decompile.
- The scanner firmware images `microcod.dtp` (Photo), `MICROCOD.3XX` (Precision) and
  `Microcod.a3` (Progression), disassembled as 16-bit x86. "Firmware" means this code.

Evidence tags: **R** = seen on a real Photo, **C** = confirmed (read directly from code or data),
**I** = inferred.

## 1. The short version

- The scanner has a small boot loader in ROM. The host sends it a 64 KB program after every
  power-on. **C**
- After that it accepts only ten SCSI commands. One SET WINDOW starts the whole scan: lamp, drum
  move, dark lines, white lines and image lines. The host then only reads lines. **C**
- There are no mode pages, no FPGA downloads and no autofocus command. **C**
- The Photo has fixed optics: its firmware never reads the CCD and optic positions. **C**
- The same firmware files are in FlexColor 4.0.3, 4.8.9 (Windows) and 4.8.13 (Mac),
  byte for byte, and 4.8.13 still has the protocol 1 code. A user needs no special old
  version to get the file. **C**

## 2. Identification

INQUIRY is `12 00 00 00 60 00` and returns 96 bytes. Vendor is `Imacon`. `CalcModel` (702888d0)
uses the revision field, bytes 32 to 35. **C**

| rev[0] | Then | Model |
|---|---|---|
| `R` | product prefix | protocol 2, see `scsi-commands.md` |
| `L` | boot loader is running: byte 59 (0x20 counts as 0) | 0 = Precision family (4800 if rev[1] < `3`), 1 = Photo, 2 = Progression |
| other | rev[1] = `4` | Photo (6) |
| other | rev[1] = `3` | product `FlexTight III`: Precision III (4); else byte 48 bit 0: set = Precision II (3), clear = Precision (2) |
| other | rev[1] = `5` | product `Progression III`: 8; else Progression (7) |

- Note the spelling: these scanners report `FlexTight`, protocol 2 scanners `Flextight`. **C**
- The Photo reports product `FlexTight DTP`, revision `M414`. **R** Its boot loader reports
  `SCSI Loader`, revision `L400`, with byte 59 = 1. **R** The Precision image says
  `FlexTight II` `M333`, the Progression image `FlexTight Prg` `M532`. **C** (firmware headers)
- The firmware is running if rev[0] is one of `M R B A 8`, or the product starts with `FlexTight`
  (`CodeLoaded`). **C**
- Version number = 10 * rev[1] + rev[3], so `M414` is 44. **C**
- The Windows INF lists the boot loader's product names: `SCSI Loader` (its entry is named for the
  Precision II and Photo) and `SCSI Loader (A3)` (Progression). **C**
- The INF lists the Progression as `Progression` and `Progression III`, without `FlexTight`. **C**

INQUIRY bytes that change while the firmware runs (**C** unless noted):

| Byte | Meaning |
|---|---|
| 0 | peripheral type 0x06 (scanner); 0x7F if the CDB has LUN bits set |
| 36 | sensor port 0x310; bit 0 is the drum home sensor (**I**) |
| 37-40 / 41-44 | LE32 lines written to / read from the scanner's buffer (see below) |
| 45 | last opcode |
| 48 | bit 0 = CCD type (section 6) |
| 53 | scan state (section 7) |
| 54 | SCSI phase |

The counters did not match their names in the INQUIRY after two Photo scans (**R**). Bytes 41-44 were
3 more than the image lines the host had read (1842 for 1839, 3681 for 3678), which is one less than
all the lines of the scan with the firmware's own extra ones. Bytes 37-40 were higher by exactly the
lines that fit in the 0x380000-byte buffer (152 and 76). Do not use them to see how full it is.

## 3. Firmware download

`DownloadFirmware` and `WriteCodeNew`. **C**

1. INQUIRY. If the firmware runs already, stop here.
2. Read the 65,536-byte file for the scanner's base model: `microcod.dtp` for the Photo,
   `MICROCOD.3XX` for the Precision family, `Microcod.a3` for the Progression family.
3. Send it as sixteen 0x1000-byte chunks with WRITE BUFFER, command 1, to segment
   `0x3000 + offset/16`, offset 0.
4. Send WRITE BUFFER command 0 with address 0x3001:0x000E and no data. The scanner jumps there.
5. Wait 330 ticks, reconnect, wait 20 ticks, send INQUIRY again. One tick is 17 ms on Windows.

On a real Photo the firmware ran after step 5's first wait, and it still ran for later sessions
without a new download. **R**

WRITE BUFFER is `3B 01 00 00 00 00 LL LL LL 00`. `LL` includes this 10-byte header, which comes
before the data:

| Byte | Field |
|---|---|
| 0 | command |
| 1-2 | segment, big-endian |
| 3-4 | offset, big-endian |
| 5-7 | 0 |
| 8 | flash sector |
| 9 | flags (command 1: bit 0 = write to I/O ports, bit 2 = do not increment the port) |

| Command | Action in the firmware |
|---|---|
| 0x00 | far call to segment:offset |
| 0x01 | write to memory or I/O ports |
| 0x02 | not decoded |
| 0x10, 0x20 | flash identify and flash operations |
| **0x30** | **erase and program a flash sector** |
| **0x50** | **erase a flash sector** |

**Flexdrum must never send 0x30, 0x50, 0x20 or 0x02.** The flash holds the factory calibration.
FlexColor itself writes flash during registration, or when both flash copies are bad. The
download needs only commands 0 and 1, so the driver should not be able to build any other.

## 4. Commands the firmware accepts

The dispatch table is the same in all three images. **C** Anything else is refused: no MODE
SENSE or SELECT, `1B`, `2A`, `D0` or `DB`.

| Op | CDB | Use |
|---|---|---|
| 00 | `00 00 00 00 00 00` | TEST UNIT READY; SCSI status BUSY (8) while busy |
| 03 | REQUEST SENSE | 18 bytes, but key and ASC are always 0, so it says nothing |
| 08 | READ(6) | same as `28`; FlexColor does not use it |
| 12 | `12 00 00 00 60 00` | INQUIRY |
| 24 | `24 00 00 00 00 00 LL LL LL 00` | SET WINDOW (section 5) |
| 25 | GET WINDOW | returns the window buffer; FlexColor does not use it |
| 28 | `28 00 00 00 VV 00 LL LL LL 00` | READ one line |
| 3B | WRITE BUFFER | section 3 |
| 3C | `3C 00 SS SS OO OO LL LL LL 00` | READ BUFFER from real-mode address SSSS:OOOO |
| DF | `DF 00 00 00 02 00` | status: `08 00` while busy, else `00 00` |

**READ.** `VV` tells the firmware the host system, and changes the answer when no line is ready.
FlexColor for Windows sends 0x28 (40) and Mac OS 0x51 (81). **C**

- 30, 40, 50, 95: a short 10-byte reply that starts `FF FF FF FF`.
- Any other value: SCSI status BUSY.

BUSY is cleaner for Flexdrum: a short reply can look like data. Use 0x51, then resend after a
short wait. **I** A real Photo never said BUSY in about 8,000 READs with 0x51: the READ waited for
its line, 743 ms at the longest. **R**

Samples are u16 little-endian, RGB pixel by pixel. Unlike protocol 2 they are not shifted: the
14-bit value is the sample. **C**

**Cancel.** Send two SET WINDOWs filled with zeros (`StopScan`). A window with zero lines cancels
in the firmware. **C**

## 5. SET WINDOW

`SendSCSISetWindow` (7027fd20), checked field by field against the firmware's parser. **C** unless
noted. All fields are **big-endian** (protocol 2 uses little-endian). Length is 0x54 for the Photo
and other "precision 2" scanners, else 0x48. Byte 7 is the length minus 8.

| Offset | Size | Field |
|---|---|---|
| 0A | 4 | resolution, `trunc(dpi at take 1 * 10000 / take)` |
| 0E / 12 | 4 / 4 | x / y |
| 16 / 1A | 4 / 4 | width in pixels / lines. No extra lines for the colour gap are added here |
| 30 | 2 | category: 1 on the Photo, else the flatbed flag |
| 32 | 2 | take |
| 34 | 2 | white plus dark line count, or 2. More than 10 makes the scanner calibrate |
| 36 | 2 | line gap between colours |
| 38 / 3C | 4 / 4 | CCD / optic position. **The Photo's firmware does not read them** |
| 40 | 4 | drum position. FlexColor subtracts 1300 first; the firmware multiplies by 3 |
| 44 | 2 | reflective flag |
| 46 | 2 | mode: bit 1 = the fields from 48 are valid; bit 0 = do not move the drum (**I**) |
| 48 | 1 | light offset, 50 at most |
| 4A / 4B | 1 / 1 | lamp-off / power-off time in minutes; 0 = never. The firmware starts with 15 and 0 |
| 4C | 1 | forced light level, 0 = automatic |
| 4D | 1 | 1 |
| 52 | 2 | dark line count |

## 6. CCD, takes and geometry

INQUIRY byte 48 bit 0 gives the CCD type. **C**

| | Type 1 | Type 0 |
|---|---|---|
| Pixels | 7992, 9 µm | 5984, 12 µm |
| Takes | 1, 2, 3, 4, 6, 12 | 1, 2, 4, 8 |
| Special pixels | 24 / take | 16 / take |
| Line gap | 12 / take | 8 / take |

- The Photo's take 1 is 3200 dpi. With CCD type 1 that gives 3200, 1600, 1067, 800, 533 and
  267 dpi. **C** The one real Photo we know has type 1. **R**
- The Photo's image is **mirrored**. **C** With the driver's correction, film edge text reads the
  right way round, and the film's perforations measure within 1 % in both directions. **R**
- The centre pixel is 4000 by default; a stored value is accepted from 3900 to 4100. **C**
- Default drum position is 23000 for category 0 and 14000 for category 1. **C** The real Photo's flash
  holds the same two. **R**
- At takes 1 and 2 the Photo reads from x = 0 and uses reference pixels at the edge to follow the
  dark level during the scan (rolling average). **C** Over a 6-minute scan at 3200 dpi they rose by
  11 %, and the corrected black of the holder stayed level. **R**
- The white target is 17406, and output is clamped to 14 bits (0x3FFF). **C**

### Window position and size

`StartScanSetup` (70282270), `GetXOffset` (70272d60), `GetYOffset` (7027a0c0). **C**
Positions are in cm; `dpi` is the output resolution (ppi * zoom / 100).

- dpi at take 1 = trunc(7992 * 2.54 / 6.344 + 0.5) = 3200. Take n is that divided by n.
- scale = dpi / dpi of the take, and exactly 1 when it is between 0.99 and 1.01.
- X offset = trunc(X * dpi / 2.54 + 0.5), with X = 6.344 - x1 because of the mirroring. For a
  preview it is 0.
- Y offset = trunc((holder opening offset + y0) * dpi / 2.54 + 0.5).
- x = trunc(24 / take + X offset / scale) (CCD type 1); y = trunc(Y offset / scale).
- lines = trunc(output height / scale); width = trunc(output width / scale + 0.5).
- At takes 1 and 2, x is sent as 0 and each READ is x + width pixels long. The width field stays
  the image width.
- Drum position sent = flash value minus 1300: entry 0 for category 1, else entry 1.

Whether the 6.344 cm field is centred on the CCD is unknown.

### Photo frames

From the frame table (704de360, mask 0x20). Every frame is 6.344 cm wide, also for 35 mm film, so
**35 mm film gets 3200 dpi, the same as 6x6.** Protocol 1 scanners do not report the holder code
(`ScanFrameID` 70288f60 does nothing), so the user must choose the frame. **C**

| Frame | y, cm | Height, cm |
|---|---|---|
| 36x24 | 0 | 2.9 |
| 24x36 | 4.5 | 4.0 |
| 24x65 | 0 | 7.1 |
| 24x36x4 | 0 | 15.5 |
| 60x45 (60x60 / 60x45 holder) | 6.5 | 5.0 |
| 60x45 (60x70 / 60x45 holder) | 7.75 | 5.2 |
| 60x60 | 0 | 6.45 |
| 60x60x2 | 0 | 12.6 |
| 60x70 | 0 | 7.8 |
| 60x80 | 0 | 8.4 |
| 60x90 | 0 | 9.8 |
| 60x180 (category 1) | 0 | 18.6 |
| Standard | 0 | 18.4 |

Three more entries cover the whole of a combined holder: 24x36 / 36x24 (8.5 cm), 60x60 / 60x45
(11.4) and 60x70 / 60x45 (13.0). The longest scan (7043d5b0) is 17.2 cm for category 0 and
18.6 cm for category 1; on the Precision family it is 28 cm, on the Progression 19.5 cm. Openings start at 0.2, 3.9, 7.7 and 11.5 cm in the 24x36x4 holder, and at 0.2, 6.2 and
12.1 cm in the 60x180 one.

## 7. A Photo scan, step by step

Host side (**C**):

1. SET WINDOW, then poll `DF` until ready.
2. Read 180 dark lines. Skip the first 6 and the last 4 in the average. Then poll
   `DF` until ready. FlexColor pauses 30 ticks before it reads the last lines; Flexdrum pauses after
   them, so that the scanner has noticed the last READ when the poll comes.
3. Wait 45 ticks. Read 50 white lines, and skip the first 6.
4. Wait 45 ticks, then poll `DF` until ready. Read 2 * gap + 1 lines to fill the colour-gap buffer. The firmware adds
   2 * gap + 4 lines to the window's lines itself, so they are there.
5. Read the image, one line per READ. Send INQUIRY every 30 lines to see how full the scanner's
   buffer is (0x380000 bytes). Flexdrum does not.

The polls matter. After the last dark and the last white line the firmware sets a busy flag (dtp
3069, 330d), moves, and only then empties its line buffer and clears the flag (1a9e). READ does not
look at the flag, so without the polls it hands out old lines as white or image lines. After the
dark lines the flag can clear before the lamp is set, which the 45 ticks cover. **C**

Times of a real Photo, from recordings of one scan each (**R**):

| | 60x60, 800 dpi | 36x24, 1600 dpi | 36x24, 3200 dpi |
|---|---|---|---|
| SET WINDOW until ready | 1.5 s | 3.3 s | 1.5 s |
| Last dark line until ready | 1.0 s | 2.8 s | 4.0 s |
| Last white line until ready | 2.3 s | 2.8 s | 4.5 s |
| One image line, median | 20 ms | 44 ms | 96 ms |
| Stop until ready | 6.0 s | 3.0 s | 5.0 s |
| Whole scan | 66 s | 112 s | 388 s |

- The 1600 dpi scan came straight after the firmware download, which took 5.7 s more.
- Image lines arrive at 506 KB/s at every take. The host adds less than 1 ms per line, so the
  scanner sets the speed.
- Raw levels: dark 205 to 315 of 16383, brightest white 14,200 to 14,500 (green).

An input on the scanner ends a scan: READ gets CHECK CONDITION until the drum is home (1d55, 17d2,
29d8), then BUSY. **C** The input is its button. **I** (When the scanner is idle, it switches the
lamp or the power.)

Scanner side: INQUIRY byte 53 shows the state. The numbers are **C**. The names come from strings
in the Progression image, and which name goes with which number is **I**.

| State | Work |
|---|---|
| 01 | start |
| 04 | zero the drum |
| 08 | wait for SET WINDOW |
| 0A | read the window |
| 0C | set up the CCD and optics |
| 10, 12 | move to the calibration position |
| 14 | send dark lines |
| 16 | move to the white position |
| 18, 1A, 1C | adjust the light (target 15000) |
| 1D | set the light |
| 1E | send white lines |
| 20 | move the drum to the start |
| 24 | scan |

## 8. Flash

Two copies of a 0x400-byte record: E000:0000 (user) and D800:0000 (factory). FlexColor reads the
user copy first. **C**

| Offset | Content |
|---|---|
| 02C | `IMACON    `, the signature |
| 037 | serial number, 10 characters |
| 042 | 20 entries of 24 characters, `"%7ld,%7ld,%7ld,"`: CCD, optic and drum position |
| 3EA | registration record |
| 400 | after the record: `Faul Pixs`, a text table of bad CCD columns |

## 9. Precision and Progression

They use the same commands, window, CCD types and takes as the Photo. The differences (**C**
unless noted):

- **Optics.** The firmware reads the CCD (38) and optic (3C) positions, so the host must work them
  out. With m = pixel pitch in cm * dpi / 2.54, it is a thin lens:
  CCD = (A - (2 + m + 1/m)) / S1 and optic = (B - (1 + 1/m)) / S2 (702789b0, 70278c30). The four
  constants come from four calibration points in flash.
- **Flash entries** (section 8, each CCD, optic, dpi * 100): 3, 16, 7, 18 for film and 9, 17, 19,
  14 for the flatbed. Entries 0, 1 and 10 are drum positions, 15 is the centre pixel.
- **Dark lines** 180, or 60 for a Precision with firmware below version 30. **White lines** 50, or
  100 for a flatbed frame that is not reflective.
- **Reflective frames** need a white calibration that the user made before and that is stored on
  the host. Without it FlexColor's scan fails with code 5.
- **Progression flatbed.** INQUIRY byte 80 bit 2 = flatbed closed, bit 4 = foil mounted. Without
  the foil, 17066 is added to both positions.
- **White target** 16383 on the Progression, 17406 on the others (70283940).
- **Lens check.** `ValidatePositions` (702835c0) compares each entry's dpi with the default, within
  10 %, and takes the positions as they are.
- `Microcod.a3` also reads window bytes 52 and 55; the use of 55 is not known.
- No protocol 1 model has a feeder, holder codes or autofocus.

Default positions when the flash is empty (704dfef8), as dpi: CCD / optic:

| Models | Positions | Drum |
|---|---|---|
| Precision | 4800: 242250 / 1009850; 2400: 460600 / 869750; 1200: 359350 / 589000; 687: 13950 / 167800 | 25800 |
| Precision II, III | 5760: 299500 / 1000000; 2800: 466000 / 834000; 1440: 316000 / 530000; 960: 60000 / 218000 | 25800 |
| Progression, film | 5760: 131500 / 713624; 2800: 302000 / 552500; 1800: 236400 / 375200; 1440: 154200 / 252600 | 67000 |
| Progression, flatbed | 3200: 847800 / 1146300; 1800: 795700 / 939100; 928: 415500 / 454700; 650: 30000 / 37700 | 16500 |

## 10. Transport

- FlexColor 4.0.3 uses ASPI (`wnaspi32.dll`) or `scsiscan.sys`. **C**
- On Linux a parallel SCSI scanner is a normal `/dev/sg*` device, which is what the
  `flextight-transport` Linux backend opens. No new transport should be needed. **I**
- The scanner answers "not ready" with SCSI status BUSY and no useful sense data. The driver must
  treat BUSY as "ask again", never as an error, and must accept short transfers. **C**

## 11. What a tester can send us

Everything here only reads. It needs Linux and `sg3_utils`. Replace `/dev/sgN` with the scanner's
device (`sg_map -i` lists them; look for `Imacon`).

1. INQUIRY straight after power-on, before any program has used the scanner:
   `sudo sg_raw -r 96 -o inquiry-cold.bin /dev/sgN 12 00 00 00 60 00`
2. The same after FlexColor has loaded the firmware, if the scanner can stay powered while the
   machine changes to Linux: `... -o inquiry-warm.bin ...`
3. Only when the firmware runs (step 2 shows `FlexTight DTP`), the factory flash:
   `sudo sg_raw -r 1024 -o flash.bin /dev/sgN 3c 00 d8 00 00 00 00 04 00 00` and
   `sudo sg_raw -r 4096 -o ccd.bin /dev/sgN 3c 00 d8 00 04 00 00 10 00 00`
4. If FlexColor runs on Windows, a trace of a small scan. `tools/re/scsiscan-trace` does this for
   `scsiscan.sys`, but not for ASPI.

The flash holds the scanner's serial number, so ask for it privately, not in a public issue.

## 12. Open questions

- What the boot loader accepts. Its ROM is not in any package, so the state before the download is
  known only from what FlexColor sends.
- WRITE BUFFER command 2.
- Real timing and light levels of the Precision and Progression.
- Whether the drum starts at the same place each time. The holder's opening was 2.5 mm down in the
  1600 dpi scan, the first after power-on, and 1.1 mm down in the 3200 dpi one. The holder may have
  been put in again between them. Two scans that leave the holder alone would tell.
- What INQUIRY bytes 37 to 44 count (section 2).
