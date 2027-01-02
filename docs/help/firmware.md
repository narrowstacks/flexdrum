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

Flexdrum copies the firmware files, checks each file and keeps a copy on this computer. It also keeps the scanner profiles. You do this one time. To do it again, click **Import Again** at the same place. When the import is complete, Flexdrum goes back to Settings.

On Windows, select the FlexColor download for Windows. It also has the scanner driver, and Flexdrum keeps a copy of that. See [connect a FireWire scanner](help:connect-firewire).

## Scanner profiles

The FlexColor download also has a color profile for each type of scanner. The FlexColor conversion and all slides use these profiles, and you do not install FlexColor to get them. If a picture uses a profile that Flexdrum could not find before, its colors change after the import.

If you imported the firmware with an earlier version, click **Import Again** and select the same download to get the profiles. An installed FlexColor.app does not contain them, so select the download. If you selected your own profile in **Settings > Color > Scanner profile**, Flexdrum continues to use that one.

## Files for each scanner

One FlexColor download has the files for all scanners, and Flexdrum imports all of them at the same time. If you use another scanner later, its firmware is already there. The import stops if the files for a scanner that you selected in **Settings > Connect** are missing. If you imported the firmware with an earlier version, Flexdrum can have the files for only some scanners. It tells you if you must import again.

- Flextight 343, 646, 848, 2848 and X1: `OSCode.BIN`, `P3Main.bit` and `P3CCD.bit`
- Flextight 949, RF and X5: `OSCode.BIN`, `949Main.bit` and `949CCD.bit`
- Flextight Photo: `microcod.dtp`
- Flextight Precision, Precision II and Precision III: `MICROCOD.3XX`
- Flextight Progression and Progression III: `Microcod.a3`

The Photo, Precision and Progression keep no firmware when they are off. Flexdrum sends the file to the memory of the scanner after each start.

## Network scanners

A scanner host also needs the firmware. If the host has no firmware, Flexdrum can send its copy to the host. See [send firmware to the scanner host](help:network-host).

## On the command line

`flexctl firmware import <download>` does the same import. To make sure that the files for your scanner are there, add its name, for example `--model photo`. `flexctl firmware show` shows the imported files and profiles.

The simulator works without firmware.
