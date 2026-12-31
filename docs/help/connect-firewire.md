---
title: Connect a FireWire scanner
description: Cables, adapters and drivers for a Flextight on a modern computer.
section: scanners-help
order: 10
elements: rescan, pref-driver, fw-driver, setup-driver
---
A Flextight connects through FireWire (IEEE 1394). Most modern computers do not have a FireWire port. You need an adapter or a FireWire card.

## Mac

- A Mac with Thunderbolt 3 or 4 possibly works with two Apple adapters: Thunderbolt 3 (USB-C) to Thunderbolt 2, then Thunderbolt to FireWire 800. We did not test this connection.
- Apple removed its FireWire drivers in macOS 26. Flexdrum has its own path for macOS 26 and later, but this path is not tested with a scanner.
- An older Mac can be a scanner host for a newer computer. See [scan from another computer](help:network-host).

## FireWire cards for a PC

A desktop PC needs a PCI Express FireWire card. These cards work with a Flextight:

- cards with a Texas Instruments (TI) FireWire chip
- the StarTech PCI Express FireWire card

## Windows

Windows needs the Hasselblad driver files for the scanner. They are in the FlexColor download for Windows. You do not install FlexColor.

1. Put a FireWire card in the computer.
2. Download FlexColor for Windows, and [import it](help:firmware) in **Settings > Connect**.
3. If Windows has no driver for the scanner, **Settings > Connect** shows **Add the scanner driver**. Click **Add driver**.
4. When Windows asks for permission, click **Yes**. You need the permission of an administrator. If Windows asks about software from Hasselblad, click **Install**.
5. Turn on the scanner. In Device Manager, the scanner shows as an imaging device with the name of the scanner.

If FlexColor is installed on the computer, Windows has the driver, and Flexdrum does not show **Add the scanner driver**.

The driver files give the scanner its name and connect it to the Windows scanner driver (`scsiscan.sys`). Hasselblad does not have its own driver program. Windows checks the Hasselblad signature before it adds the files. The files are not for ARM64 computers.

Flexdrum works with a scanner on a computer that had FlexColor. We did not test **Add driver** with a scanner on a computer that never had FlexColor.

## Linux

Flexdrum reads the scanner through the Linux SCSI generic driver (`/dev/sg*`). This connection is tested with a scanner. Your user account must have permission to read and write the `/dev/sg*` device of the scanner.

## Connect

1. Turn on the scanner. Wait until the scanner is ready.
2. In Flexdrum, select **Scanner > Find Scanners**, or click the scanner in the toolbar.
3. Flexdrum sends the [firmware](help:firmware) and calibrates the scanner.

Do not disconnect the scanner during a scan. The scan stops. If the connection to the scanner stops, the toolbar shows **Reconnect** and the scanner name with "(not responding)". Turn the scanner off and on if necessary, then click **Reconnect**. When Flexdrum connects again, it tells the scanner to return the film holder. If the film holder stays in the scanner, make a preview: the scanner returns the film holder at the end. While Flexdrum waits for the scanner, **Use simulator** is only in the **Scanner** menu.
