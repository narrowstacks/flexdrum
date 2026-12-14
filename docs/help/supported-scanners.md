---
title: Supported scanners
description: Which Flextight models Flexdrum knows, and which are tested with real hardware.
section: scanners-help
order: 0
elements:
---
Flexdrum is in an early stage. We tell you what we tested and what we did not test.

## Tested

The **Flextight 848** scans with Flexdrum through FireWire:

- on Windows, with the Hasselblad scanner driver
- on a Mac with macOS 11 (Big Sur)
- on Linux, through the SCSI generic driver

Previews, final scans, holder reading, autofocus and the detail view work on this scanner.

## Not tested

- The Flextight 343, 646, 949, X1 and X5. Flexdrum knows these models, but nobody tested them. Some of these models possibly need different firmware files.
- FireWire on macOS 26 and later. Apple removed its FireWire drivers in macOS 26. Flexdrum has its own path for these versions, but it did not run on a scanner yet.

If you have one of these scanners, you can help. Tell us what works on the [issue tracker](https://github.com/narrowstacks/flexdrum/issues).

## No scanner

The simulator acts as a Flextight 848. Select **Scanner > Use Simulator** to try Flexdrum without a scanner.
