---
title: Make your first scan
description: Put a holder in the scanner, make a preview, add crops and scan.
section: scanning
order: 0
elements: section-crops
---
Before you start, [connect the scanner](help:connect-firewire) and [import the firmware](help:firmware).

Until a scanner is connected, the **Scan** panel does not show the holder, the resolution or the size of the scan.

![The Flexdrum window: the viewer in the middle, the Scan panel at the right, the filmstrip at the bottom.](img/window.webp)

## Preview

1. Put the film in a holder. Put the holder in the scanner.
2. Click **Preview**. Flexdrum reads the code strip on the holder and finds the frames.
3. The preview shows in the viewer. The **Holder** menu in the **Scan** panel shows the holder that Flexdrum found.

If Flexdrum cannot read the holder, remove the holder and make sure that the code strip is clean. You can also select the frame manually in the **Holder** menu.

## Crops

Drag on the preview to add a crop. If there are no crops, Flexdrum scans the full frame. Each crop becomes one scan.

**Detect Frames** replaces the crops with one crop for each picture that it finds on the film. It measures the pictures, so a strip can have more or fewer pictures than the name of the holder shows. For example, you can put four 6x4.5 pictures in the 60x60x3 holder.

To scan only some of the crops, hold Shift and click each crop on the preview. You can also hold Cmd (on a Mac) or Ctrl (on Windows and Linux) and click a crop in the filmstrip. A selected crop shows a check on the preview and its number in the accent color in the filmstrip. The **Scan** button then counts only the selected crops, and the **Crops** section shows, for example, "Scan: 2 of 3 crops". Click a selected crop again with Shift to remove it. To select all crops again, click **Select All** in the **Crops** section, or press Shift+Cmd+A on a Mac or Ctrl+Shift+A on Windows and Linux. After you click **Scan**, all crops are selected again.

When you make a preview of the next holder of the same type, the **Crops** section shows **Use Last Crops** with the number of crops. Click it to put the crops of your last scan on the new preview. Press Cmd+Z on a Mac or Ctrl+Z on Windows and Linux to remove them again.

## Settings for the scan

The holder and the resolution stay at the top of the **Scan** panel, also when you scroll. Below them are the settings that you change for each holder: **Film**, **Crops** and the **Roll** row. The other scan options come last.

- **Resolution** shows the optical steps of the scanner. **Fixed resolution** gives the same dpi in all holders. **Percent of native** changes with the native dpi of the holder. The **Scan** section shows the size of the file and the time for the scan.
- The **Roll** row shows the roll that new scans go on, with its film, camera and next frame number. Click **Change...** to start a roll or to edit it. Flexdrum writes the roll, camera and film into each scan, and gives each scan the next frame number.
- The **Film** section sets the film type. In [Edit](help:modes), the tools set the color and the tone. You can change these settings after the scan.

## Scan

Click **Scan**. The scan rows show in the viewer as they come from the scanner. Flexdrum saves each scan as a 3F file in the output folder. Then you can [export](help:export-presets) a TIFF, JPEG or other file.

After the scan, the crops stay on the preview. If you scanned all the crops with the same settings, the button shows **Scan 2 crops again** (with the number of your crops). If some crops are not scanned, for example because a scan failed, **Scan** scans only those crops. Change a crop or a setting to make a new scan.

**Preview and Scan** does the two steps in one. It scans the full frame. If **Detect frames after each preview** is on in **Settings > Scan**, it scans each frame that Flexdrum finds. If Flexdrum finds no frames or is not sure of them, it stops after the preview and the status line tells you. Draw crops or click **Detect frames**, then click **Scan**.

When **Check focus**, **Scan detail** or **Preview and scan** is gray, it is not available now. Put the pointer on it to see why, for example "make a preview first".

No scanner? Select **Scanner > Use Simulator** to try these steps.
