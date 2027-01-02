# Supporting every Flextight model

What each Flextight needs, and what Flexdrum lacks for it. **Only the 848 and the
Photo have run with Flexdrum.** Everything about the other models comes from FlexColor's code and
firmware files, so each one needs a tester before we claim support.

Sources: FlexColor 4.0.3 (Windows), 4.8.9 (Windows) and 4.8.13 (Mac). "Mac" addresses are in the
4.8.13 i386 binary, 0x70... addresses in the 4.0.3 DLL. Facts are read from code or data unless
marked **I** (inferred).

## 1. Two families

| | Protocol 1 | Protocol 2 |
|---|---|---|
| Models | Precision, Precision II, Precision III, Photo, Progression, Progression III | 848, 646, 343, 949, 2848, RF, X1, X5 |
| INQUIRY | `FlexTight ...`, revision `M...` | `Flextight ...`, revision `R...` |
| Firmware | 64 KB file at every power-on | `oscode.bin` in flash, plus two FPGA files |
| Commands | 10 opcodes, one SET WINDOW runs the scan | mode pages, focus, motor and lamp commands |
| Window fields | big-endian | little-endian |
| Details | [`protocol-1-scanners.md`](protocol-1-scanners.md) | [`scsi-commands.md`](scsi-commands.md), [`scan-flow.md`](scan-flow.md), [`scanner-lifecycle.md`](scanner-lifecycle.md) |

The Flextight 4800 (model 1) is older than both; see section 5.

## 2. Model table

FlexColor's own properties (`_kModelProperties`, Mac 0x4fb100; 4.0.3 0x7043e6c0).

| # | Model | Mask | Base | Max dpi | Min dpi | Transport in the Windows INF |
|---|---|---|---|---|---|---|
| 1 | 4800 | 0x1 | 0 | 4800 | 715 | none |
| 2 | Precision | 0x2 | 0 | 4800 | 715 | SCSI, FireWire bridge |
| 3 | Precision II | 0x4 | 0 | 6300 | 950 | SCSI, FireWire bridge |
| 4 | Precision III | 0x8 | 0 | 6300 | 950 | SCSI, FireWire bridge |
| 5 | 848 | 0x10 | 0 | 8000 | 950 | SCSI, FireWire |
| 6 | Photo | 0x20 | 1 | 3200 | 3200 | SCSI, FireWire bridge |
| 7 | Progression | 0x40 | 2 | 6300, flatbed 3300 | 1200, flatbed 650 | SCSI, FireWire bridge |
| 8 | Progression III | 0x80 | 2 | 6300, flatbed 3300 | 1200, flatbed 650 | SCSI, FireWire bridge |
| 9 | 2848 | 0x100 | 2 | 6800, flatbed 3300 | 1200, flatbed 650 | SCSI, FireWire |
| 10 | 646 | 0x200 | 0 | 6300 | 950 | SCSI, FireWire |
| 11 | 343 | 0x400 | 1 | 3200 | 3200 | SCSI, FireWire |
| 12 | 949 | 0x800 | 0 | 8000 | 950 | FireWire |
| 13 | RF | 0x1000 | 0 | 8000 | 950 | FireWire |
| 14 | X1 | 0x2000 | 0 | 6300 | 950 | FireWire |
| 15 | X5 | 0x4000 | 0 | 8000 | 950 | FireWire |

- Base 0 is the normal zoom scanner, base 1 has fixed optics and a mirrored image, base 2 has a
  flatbed.
- The protocol 1 scanners have SCSI only. The INF also lists them as FireWire devices, under the
  names they have on SCSI, which points to a FireWire to SCSI bridge (**I**).
- An INF entry shows that Imacon planned for it, not that such a unit was sold.

## 3. Protocol 1 models

All use the same commands and scan sequence ([`protocol-1-scanners.md`](protocol-1-scanners.md)).

| Model | Firmware | Optics | Notes |
|---|---|---|---|
| Photo | `microcod.dtp` | fixed | 6.344 cm field for every frame, 3200 dpi, mirrored, no reflective |
| Precision | `MICROCOD.3XX` | host sets CCD and optic positions | own default positions, centre pixel 3000 |
| Precision II, III | `MICROCOD.3XX` | same | centre pixel 4000 |
| Progression, Progression III | `Microcod.a3` | same, with a second set for the flatbed | flatbed frames up to A3, foil and flatbed sensors |

None has autofocus, a feeder or holder codes: the user picks the frame.

## 4. Protocol 2 models

All eight have a 7992-pixel, 9 µm CCD, takes 1 to 4, a line gap of 12 / take, and the same
`oscode.bin`. The 949, RF and X5 use `949Main.bit` (v13) and `949CCD.bit` (v5); the others,
including the X1, use `P3Main.bit` (v10) and `P3CCD.bit` (v3).

| Model | What differs from the 848 |
|---|---|
| 646 | Final film scans take 2x the lines, and FlexColor resizes them. Drum home fallback -38000. The slide-position check is inverted |
| X1 | As the 646, with a factor of 5/3. Autofocus runs before the white calibration below 3000 dpi. No reflective holder. Scan button |
| 949 | Longest automatic integration 12000 (848: 25000). Other shutter divisors. A minimum dpi per take. Autofocus before white, and no reuse of the calibration, below 3000 dpi. Slide feeder |
| X5 | As the 949, with integration 8000 and higher minimum dpi per take. Scan button |
| RF | Exposure as the 949. Drum gearing 0.67. Roll feeder, own drum homes, no holder code |
| 343 | Fixed 3200 dpi, mirrored, no focus points or autofocus. Holder code not read. Integration 50000 to 90000. Own holders |
| 2848 | Flatbed path, 8 focus points, lamp 8 in `D4`, packed fixed-white data, 40 s restart after a firmware download |

Values per take (1, 2, 3, 4):

| | 949, RF | X5 | Other models |
|---|---|---|---|
| Shutter divisor (Mac 392350) | 0.6, 0.6, 0.8, 1.0 | same | 1, 1.2, 1.3, 1.5 |
| Minimum dpi (Mac 3919a8) | 1500, 1900, 2300, 2900 | 1940, 2300, 2700, 3100 | 0 |

The integration limits above are for take 1 and are divided by the take (Mac 39d440).

The line factor for the 646 and X1 is in `StartScanSetup` (Mac 3a3484) and `SendSCSISetWindow`
(39d738). It scales the line count, the y offset and the window resolution, for final film scans
only. Why these models need it is unknown.

The [X1-Scan-ARM](https://github.com/balyves/X1-Scan-ARM) project recorded FlexColor 4.8.13 on a
real X1. `crates/flextight/tests/recorded_x1.rs` compares the driver with those recordings:

- The optics formula and the X1's own focus points give FlexColor's carriage positions within one
  step, for previews and scans with eight holders.
- The eight holder codes and the frame heights are the same, and final scans take 5/3 of the lines.
- For 24x36x4 (frame 10), both carriages sit 1000 steps lower than the formula gives
  ([`scan-flow.md`](scan-flow.md) section 5.4). For 24x36x6 they do not.

On protocol 2 the driver takes the 1000 steps off only for what was recorded: 24x36x4 on the X1.
FlexColor's code also does it for 24x36 and 24x36x2 (frames 0 and 9), and on all protocol 2 models,
so the 848, 646, 949, X5 and 2848 probably need it too (**I**), but no recording shows it.
Autofocus corrects the difference. A preview and a scan without autofocus do not.

Holders: the 646, X1, 949, X5 and 2848 use nearly all of the 848's codes
([`frames-and-holders.md`](frames-and-holders.md)). The exceptions:

- 24x36 frames at 8000 dpi: 848, 949 and X5 only.
- A4 and 4x6 reflective: not the X1 or 2848.
- 120x170: not the 949 or X5.
- Slide holders: not the 646 or 2848. The slide feeder: 949 and X5. The batch feeder: 848, 949 and X5
  ([`feeders.md`](feeders.md)).
- 343: its own codes. RF: roll holders, no code strip. 2848: also flatbed frames, no code strip.

## 5. Flextight 4800

FlexColor still lists it (protocol value 0), but almost every test in the code is "is it protocol
2", so it takes the protocol 1 path. It is recognised only by its boot loader (rev[1] below `3`).
FlexColor then sends it `MICROCOD.3XX`, so afterwards it would identify as a Precision (**I**). It
has no INF entry and no default positions. Do not plan for it until somebody has one.

## 6. What Flexdrum lacks

`Model` in `crates/flextight` holds the per-model table, and `Model::support` says how far each model
is: tested on hardware (the 848 and the Photo), run in its simulator only, or planned.

The protocol 1 scanners scan film (`protocol1.rs`, `sim/protocol1.rs`), the Photo on hardware and the
others in their simulators. Left out:

- prints, and the Progression's flatbed: they need a white calibration that FlexColor stores
- the slide mount and the focus correction per image
- the table of bad CCD columns in flash (`Faul Pixs`), whose format is not decoded
- a Photo with a type 0 CCD, which the driver refuses. The Photo's own frames have no width for it,
  so there is probably none (**I**)

The 646, X1, 949, X5, 343 and 2848 scan in their simulators too. `traits.rs` holds what each does
differently from the 848. Left out:

| Model | Left out |
|---|---|
| RF | all of it: the roll feeder needs a transport path (advance, search for the start of the roll) that is not worked out |
| 2848 | the flatbed |
| 848, 949, X5 | the batch feeder ([`feeders.md`](feeders.md)) |
| 949, X5 | the slide feeder ([`feeders.md`](feeders.md)) |
| X1, X5 | the scan button |
| 646, X1, 343 | the dark level's temperature compensation at takes 1 and 2 |

The line factor of the 646 and X1 also scales the gap between the R, G and B rows (`SetLineGaps`, Mac
394b92). FlexColor's resize filter is not decoded; the driver averages the lines.

### Suggested order

1. **Photo**: done, and tested on hardware (#851). Then the **Precision family** and **Progression**
   film: done, in simulators only.
2. **646, X1, 949, X5, 343** and the **2848**'s film path: done, in simulators only.
3. **RF, and the flatbeds of the 2848 and Progression.** Each needs its own path.

## 7. What would help

**From people with a scanner**, most useful first. The exact read-only commands are in
[`protocol-1-scanners.md`](protocol-1-scanners.md) section 11.

1. The 96-byte INQUIRY of any model that is not an 848 or a Photo. For protocol 1, before and after FlexColor
   loads the firmware.
2. A SCSI trace of FlexColor doing one preview and one small scan. For protocol 2 on Windows,
   `tools/re/scsiscan-trace` makes it. FlexColor on ASPI needs an ASPI logger, which we lack.
3. A 3F or TIFF of the same scan, to compare the pixels.
4. For protocol 1, the factory flash (D800:0000) and the CCD table.

**Other FlexColor files:**

- A FlexColor or ColorFlex version older than 4.0.3, for the Flextight 4800 and to check the
  early Precision path.
- A FlexColor package with `osloader2.bin`.
- Any Imacon service manual or service software for these models, for lamp, drum and calibration
  values.

What we have already covers the code of every other model: 4.0.3 (Windows, with function names)
for all models up to the RF, and 4.8.13 (Mac, with function names) for the X1 and X5. For the X1
there are recordings of FlexColor too (section 4).

## 8. Open questions

- Why the 646 and X1 oversample, and whether they scan correctly without it. The recordings of a real
  X1 show that FlexColor does it, not why.
- Whether FlexColor takes 1000 steps off for 24x36x4 on the 848, 646, 949, X5 and 2848, and for
  24x36 and 24x36x2 on any protocol 2 model (section 4).
- Whether the 343 ignores the carriage positions in the window.
- FlexColor 4.8.9's installer names the 949 FPGA files `main.BIT` and `ccd.BIT` (same bytes), but
  its DLL asks for `949Main.bit` and `949CCD.bit`.
- `osloader2.bin`, which very old protocol 2 firmware (below R130) needs, is in no package we have.
