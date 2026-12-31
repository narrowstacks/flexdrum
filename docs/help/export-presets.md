---
title: Export and presets
description: Export TIFF, JPEG, DNG and other files, and keep export settings as presets.
section: export
order: 0
elements: export
---
A scan stays a 3F file with its settings. To use the picture in other applications, export it.

![The Export window: presets with checkboxes at the left, the settings at the right, and the two files that it writes at the bottom.](img/export-sheet.webp)

## Export one scan

1. Select **File > Export**.
2. In the list at the left, select a preset, or start from **Default (from Settings)** or **Last used**.
3. Change the settings if necessary: **Format**, **Bit depth**, **Quality**, **Size**, **Sharpening** and **Color space**.
4. Click **Export...** and select where to save the file.

Under the settings, a line shows the folder and the file name that the Save dialog opens on. To use a different folder, click **Change...**. **Result** shows the size of the picture in pixels. For TIFF, PNG, lossless JPEG XL and raw files, it also shows about how large the file is without compression. With compression, the file is smaller. For JPEG, WebP, AVIF and lossy JPEG XL, the size changes with the picture, so it does not show.

**File > Export to Output Folder** exports to the output folder without a question. **File > Export Marked** exports all the scans that you marked in the filmstrip.

## Export from the Library

1. In **Library**, select one or more scans.
2. Right-click one of them and select **Export...**.
3. Select the checkbox of each preset that you want.
4. Click **Export 1 File**. The number is the number of files.

The scans do not open. The files go to the output folder, with names from the file name preset for exports. The queue shows the progress. To change settings such as the size or the format for one export, open the scan and use **File > Export**.

## Export with several presets

One export can write more than one file, for example a full TIFF and a web JPEG.

1. In the list at the left, select the checkbox of each preset.
2. To change the settings of one of them, click its name.
3. Make sure that the folder is correct. To use a different folder, click **Change...**.
4. Click **Export 2 Files**. The number is the number of presets.

**Result** shows the name of each file. If two presets give the same file name, Flexdrum adds the preset name to one of them. There is no Save dialog. If a file exists, the file name preset for exports in **Settings > Export** controls what occurs. The queue shows the progress.

With linked exports, **Update Export** writes only the last of these files again. To update the others, export again.

**File > Export Marked** also has a checkbox for each preset. If you move the 3F files to the Trash (the Recycle Bin on Windows), each 3F moves only after all its exports are complete.

A 3F file is exported alone, so its presets have no checkbox.

## Kinds of export

- **Edited image:** the developed picture, as you see it in the viewer.
- **3F file:** a **Flexdrum 3F** or a **FlexColor 3F**. See [open FlexColor files](help:open-3f-files).
- **Raw:** a linear DNG or 16-bit TIFF. Flexdrum inverts a negative into a linear positive.
- **Raw negative:** the negative as scanned, not inverted, for Negative Lab Pro or a raw editor.

## Presets

The preset **Flat positive** makes a 16-bit TIFF with low contrast and no clipped tones, from negatives and from slides. On color negatives, the holder and open light around the film can clip, so that the picture keeps more of its tones. Use it when you finish the picture in a different application.

To make your own preset:

1. Change the settings.
2. Click **Save as Preset...** and type a name.

Your presets show under **My presets**. If you change a preset, it shows **CHANGED**. Click **Save** to keep the change, or **Revert** to go back.

**Last used** keeps the settings of the last export that was not a saved preset. It is not a preset. To keep it, use **Save as Preset...**.

Flexdrum checks each file on the disk after it writes the file.
