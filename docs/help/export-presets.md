---
title: Export and presets
description: Export TIFF, JPEG, DNG and other files, and keep export settings as presets.
section: export
order: 0
elements: export
---
A scan stays a 3F file with its settings. To use the picture in other applications, export it.

![The Export window: presets at the left, the settings at the right, and the result at the bottom.](img/export-sheet.webp)

## Export one scan

1. Select **File > Export**.
2. In the list at the left, select a preset, or start from **Default (from Settings)** or **Last used**.
3. Change the settings if necessary: **Format**, **Bit depth**, **Quality**, **Size**, **Sharpening** and **Color space**.
4. Click **Export...** and select where to save the file.

Under the settings, a line shows the folder and the file name that the Save dialog opens on. To use a different folder, click **Change...**. **Result** shows the size of the picture in pixels. For TIFF, PNG, lossless JPEG XL and raw files, it also shows about how large the file is without compression. With compression, the file is smaller. For JPEG, WebP, AVIF and lossy JPEG XL, the size changes with the picture, so it does not show.

**File > Export to Output Folder** exports to the output folder without a question. **File > Export Marked** exports all the scans that you marked in the filmstrip.

## Kinds of export

- **Edited image:** the developed picture, as you see it in the viewer.
- **3F file:** a **Flexdrum 3F** or a **FlexColor 3F**. See [open FlexColor files](help:open-3f-files).
- **Raw:** a linear DNG or 16-bit TIFF. Flexdrum inverts a negative into a linear positive.
- **Raw negative:** the negative as scanned, not inverted, for Negative Lab Pro or a raw editor.

## Presets

The preset **Flat positive** makes a 16-bit TIFF with low contrast and no clipped tones, from negatives and from slides. Use it when you finish the picture in a different application.

To make your own preset:

1. Change the settings.
2. Click **Save as Preset...** and type a name.

Your presets show under **My presets**. If you change a preset, it shows **CHANGED**. Click **Save** to keep the change, or **Revert** to go back.

**Last used** keeps the settings of the last export that was not a saved preset. It is not a preset. To keep it, use **Save as Preset...**.

Flexdrum checks each file on the disk after it writes the file.
