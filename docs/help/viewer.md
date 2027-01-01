---
title: The viewer
description: Zoom, pan and compare in the viewer.
section: scanning
order: 10
elements: viewer-card, auto-rotate
---
The viewer shows the preview or the scan that you select in the filmstrip. Flexdrum shows the picture with color management, in the colors of your display profile.

Previews stay at the left end of the filmstrip, so you can always select a preview. When there are more scans than the filmstrip can show, scroll the scans to the left or to the right. Use a trackpad or a mouse wheel. The filmstrip moves to show the document that you select. When the filmstrip shows its last document, it moves to show each new scan. When the filmstrip is empty, it is a thin bar with one line of text, so the viewer has more space.

Right-click a picture in the filmstrip to open a menu for that picture: rotate or flip, copy and paste adjustments, reset the edits, export and close. If you selected more than one picture, right-click one of them to use the menu on all of them. **Copy Adjustments** copies only from the picture that you right-click. The menu of a crop turns or deletes that crop. In **Edit**, a Library scan that is not open has a short menu: **Open**, **Rating** and the location of the file.

When you open a large scan for the first time, the viewer shows a small, less sharp picture at once. The full scan loads in the background. You can edit the scan immediately, but **Auto** and other automatic changes work only when the full scan is there. If this takes more than a moment, a spinner shows at the top left until the full picture is ready. If Flexdrum cannot read the full scan, a button with a warning shows there. Click it to read the file again. Flexdrum keeps a working copy, so the scan opens faster the next time.

- Scroll or pinch to zoom. At 100%, each pixel of the scan is one pixel on the screen.
- In the bar, click **Fit** to see all of the picture, or **100%** to see its actual pixels. **100%** is not available when the picture is smaller than the viewer.
- Drag to move the picture when you zoom in.
- Drag on a preview to add a crop. Each crop's number, size and resolution show next to the crop, not on the picture. The selected crop also shows its size in pixels, and its turn and flip buttons.
- Press Z to zoom to the selected crop, and Z again to see all of the picture. Press ] or [ to go to the next or previous crop at the same zoom.

In **Edit**, you can also crop a finished scan. The section **Crop a finished scan** below explains it.

The preview of a film strip shows from left to right, with the first frame on the left, so the frames are larger. Use **Strip** in the bar to change to **Vertical**, and Flexdrum keeps your selection for the next strips. This turns only the view: the crops and the direction of your scans do not change. The place and size fields of a crop always follow the film in the holder. In a horizontal strip, the width of a crop thus goes up and down on the screen.

The bar at the bottom left of the viewer has the zoom, the rotate and flip buttons, before and after, and the clipping overlays. Rotate and flip change a preview only on the screen, and its crops keep their position on the film. The last button (three dots) opens a menu with more tools:

- **Focus map** shows the sharpness across the frame, from red (soft) to green (sharp).
- **Grid** shows lines over the picture.
- **Histogram** shows or hides the histogram.
- **Densitometer** measures points of the picture. See [Densitometer](help:densitometer).

The button has the accent color while the focus map, the grid or the densitometer is on.

Use the **View** menu to show the histogram and the clipping overlays. In Edit, the histogram is a strip at the top of the inspector. Click its bars to show the full histogram, where you can select **Output** or **Raw**. Click its title to go back to the strip. In Scan mode, the histogram starts as one line with a small plot. Click the plot to open the histogram, and click its title to close it again. The corners under the histogram show **Shadows** and **Highlights**. When more than 0.5 % of the pixels are clipped at one end, its corner shows a warning sign and the percentage of clipped pixels. Click a corner to show or hide its clipping overlay.

To see the picture at full size, press Tab or select **View > Hide Panels**. The inspector, the filmstrip, the help panel and the histogram close. In Scan mode, Preview and Scan float at the bottom right of the picture. Press Tab again to show the same panels. When a field or a control has the keyboard focus, Tab moves the focus as usual.

## Automatic rotation

Flexdrum can turn your scans upright. This is an optional 77 MB download. To get it, click **Download** below **Film** in **Edit**, in the Welcome Guide or in **Settings > Application**. If you click **Hide** in **Edit**, automatic rotation is still available in **Settings > Application**. You can also remove it there.

After the download, Flexdrum looks at each new scan and turns it before it saves the file. Some scans do not change:

- A scan of a crop that you turned or flipped keeps your setting.
- If Flexdrum is not sure which side is up, the scan stays as it is. This can occur with abstract pictures, close views, and pictures that look straight down.

If a turn is wrong, open the scan in **Edit** and click **Undo Rotation** below **Film**. After you close the scan, use the rotate buttons of the viewer. To keep the download but not turn new scans, turn off **Turn new scans upright** in **Settings > Application**.

To turn scans that you already have, select them in the filmstrip and select **Image > Rotate Automatically**. Each scan gets one step in its history, so you can undo it.

Automatic rotation works on your computer and sends nothing. It cannot find film that is back to front in the holder. The network is [Deep Image Orientation](https://github.com/duartebarbosadev/deep-image-orientation-detection) by Duarte Barbosa, with the MIT license.

## Crop a finished scan

You can crop a saved scan without a new scan. Open the scan in **Edit**.

1. Click the crop button in the bar at the bottom left of the viewer, or press C. The viewer shows the full scan.
2. Drag on the picture to make the crop. Drag the crop to move it, or drag its handles to change its size.
3. To keep a fixed shape, select an aspect ratio in the bar. The button next to it changes between landscape and portrait.
4. Click **Done**, or press Enter. C and Esc do the same. The viewer shows only the crop.

The crop is one of the adjustments of the scan. The file always keeps the full scan, so you can change or remove the crop at any time. To keep the crop in the file, save the file. Exports, thumbnails and contact sheets show only the crop. **Edit > Undo** goes back one step.

A scan has one crop. To remove it, click the trash button in the bar while you crop, or use **Image > Reset > Reset Crops**. When you paste adjustments to other scans, their crops do not change.

If you crop a scan after you exported it, **Update Export** cannot change the size of the exported file. Export the scan again as a new file.

FlexColor keeps crops in the same place in the file, so each program can read the crop of the other. FlexColor uses a crop only when it is smaller than 90 % of the scan. Flexdrum uses all crops. This is not tested with FlexColor yet.

This topic is not complete.
