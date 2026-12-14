---
title: Connect a FireWire scanner
description: Cables, adapters and drivers for a Flextight on a modern computer.
section: scanners-help
order: 10
elements:
---
A Flextight connects through FireWire (IEEE 1394). Most modern computers do not have a FireWire port. You need an adapter or a FireWire card.

## Mac

- A Mac with Thunderbolt 3 or 4 possibly works with two Apple adapters: Thunderbolt 3 (USB-C) to Thunderbolt 2, then Thunderbolt to FireWire 800. We did not test this connection.
- Apple removed its FireWire drivers in macOS 26. Flexdrum has its own path for macOS 26 and later, but this path is not tested with a scanner.
- An older Mac can be a scanner host for a newer computer. See [scan from another computer](help:network-host).

## Windows

1. Put a FireWire card in the computer.
2. Install FlexColor for Windows. We think that its installer adds the Hasselblad scanner driver. We tested only on a computer that already had FlexColor.
3. Turn on the scanner. Make sure that the scanner uses the Hasselblad driver in Device Manager.

## Linux

Flexdrum reads the scanner through the Linux SCSI generic driver (`/dev/sg*`). This path is not tested with a scanner.

## Connect

1. Turn on the scanner. Wait until the scanner is ready.
2. In Flexdrum, select **Scanner > Find Scanners**, or click the scanner in the toolbar.
3. Flexdrum sends the [firmware](help:firmware) and calibrates the scanner.

Do not disconnect the scanner during a scan. The scan stops.
