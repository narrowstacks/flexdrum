---
title: Scanner firmware
description: Where the Flextight firmware comes from, and how to import it into Flexdrum.
section: get-started
order: 30
elements:
---
A Flextight gets its firmware from the computer each time it starts. The firmware comes from FlexColor, the Hasselblad software. Hasselblad owns the firmware, so Flexdrum does not include it.

Flexdrum never writes to the flash memory of the scanner.

## Import the firmware

1. Download FlexColor from Hasselblad. The Mac download and the Windows download both work, on all computers.
2. In Flexdrum, go to **Settings > Connect** and find **Firmware**. The Welcome Guide shows the same step.
3. Click **Import the download**.
4. Select the downloaded .zip file. You can also select the installer (.exe or .mpkg), one firmware file, an installed FlexColor.app or a FlexColor folder. On Windows and Linux, click **Select folder** to select a folder.

Flexdrum copies only the firmware files, checks each file and keeps a copy on this computer. You do this one time.

## Files for each scanner

Flexdrum imports the files for the scanners that you selected in **Settings > Connect**. If you select another scanner later, Flexdrum tells you when you must import its files too. One FlexColor download has the files for all scanners:

- Flextight 343, 646, 848, 2848 and X1: `OSCode.BIN`, `P3Main.bit` and `P3CCD.bit`
- Flextight 949, RF and X5: `OSCode.BIN`, `949Main.bit` and `949CCD.bit`
- Flextight Photo: `microcod.dtp`
- Flextight Precision, Precision II and Precision III: `MICROCOD.3XX`
- Flextight Progression and Progression III: `Microcod.a3`

The Photo, Precision and Progression keep no firmware when they are off. Flexdrum sends the file to the memory of the scanner after each start.

## Network scanners

A scanner host also needs the firmware. If the host has no firmware, Flexdrum can send its copy to the host. See [send firmware to the scanner host](help:network-host).

## On the command line

`flexctl firmware import <download>` does the same import for the Flextight 848. For another scanner, add its name, for example `--model photo`. `flexctl firmware show` shows the imported files.

The simulator works without firmware.
