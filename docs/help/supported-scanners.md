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

The **Flextight Photo** scans with Flexdrum through a SCSI card on Linux. One person tested it with `flexctl`, at 533, 800, 1600 and 3200 dpi, with the 36x24 and 60x60 frames. The same person also made a preview and a scan in the Flexdrum window. The other frames are not tested yet.

## Not tested

- The Flextight 343, 646, 949, 2848, X1 and X5.
- The Flextight Precision, Precision II, Precision III, Progression and Progression III.
- FireWire on macOS 26 and later. Apple removed its FireWire drivers in macOS 26. Flexdrum has its own path for these versions, but it did not run on a scanner yet.

Flexdrum has a simulator for each of these models. Nobody used Flexdrum with the real scanners yet. On all of these models, Flexdrum scans film only: it does not use the flatbed or the slide feeder.

Flexdrum cannot scan with the Flextight RF yet.

If you have one of these scanners, you can help. Tell us what works on the [issue tracker](https://github.com/narrowstacks/flexdrum/issues).

Tell Flexdrum which scanners you plan to use in **Settings > Connect**. Flexdrum selects a scanner that it finds on this computer. If you clear that scanner in the list, Flexdrum does not select it again until you connect it. If you select a scanner that nobody tested, a warning asks you to turn on the scanner log. The note below each scanner tells you if the scanner works:

- **Tested**: The scanner scans with Flexdrum.
- **Not tested on a real scanner yet**: Flexdrum has the commands for the scanner, but nobody tested them.
- **Flexdrum cannot scan with it yet**: You cannot select the scanner.

## No scanner

The simulator acts as a Flextight 848, or as another scanner that you selected and that Flexdrum can scan with. Select **Scanner > Use Simulator** to try Flexdrum without a scanner.
