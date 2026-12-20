---
title: Problems and solutions
description: What to do when Flexdrum does not find the scanner, the firmware, the host or disk space.
section: scanners-help
order: 20
elements:
---
## Flexdrum does not find the scanner

1. Make sure that the scanner is on and ready.
2. Make sure that the FireWire cable and adapters are connected. See [connect a FireWire scanner](help:connect-firewire).
3. Select **Scanner > Find Scanners**.
4. On Windows, make sure that the scanner uses the Hasselblad driver in Device Manager.

## No firmware

The scanner cannot start without its firmware. Import the FlexColor download in **Settings > Connect**. See [scanner firmware](help:firmware).

## The holder is not found

Remove the holder carefully and make sure that its code strip is clean. Put the holder in again and make the preview again. Or select the frame manually in the **Holder** menu.

## A scan fails with a scanner error

The queue and the status line show what to do first. The name and the code of the error come last, for example "Switch error (scanner error 0931)". The status line names the scan by its crop, for example "Crop 1 (60x60-60x45 1)". Do the step, then click **Retry** in the queue.

## Not enough disk space

Make some space free, select a different output folder in **Settings > Export**, or scan fewer crops or at a lower resolution.

## The scanner host does not connect

See [pair with a scanner host](help:pair-network-scanner).

## Report a problem

1. Go to **Settings > Developer** and click **Copy diagnostics**.
2. Open an issue on the [issue tracker](https://github.com/narrowstacks/flexdrum/issues). Write what you did, what you expected and what occurred. Add the diagnostics.
