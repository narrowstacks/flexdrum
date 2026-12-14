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
4. Select the downloaded .zip file. You can also select the installer (.exe or .mpkg), an installed FlexColor.app or a FlexColor folder.

Flexdrum copies only the firmware files, checks each file and keeps a copy on this computer. You do this one time.

## Network scanners

A scanner host also needs the firmware. If the host has no firmware, Flexdrum can send its copy to the host. See [send firmware to the scanner host](help:network-host).

## On the command line

`flexctl firmware import <download>` does the same import. `flexctl firmware show` shows the imported files.

The simulator works without firmware.
