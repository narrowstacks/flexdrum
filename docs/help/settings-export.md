---
title: Settings: Export
description: What each setting in the Export pane does.
section: settings
order: 104
---
Go to **Settings > Export**.

## Files

- **Folder**
- **3F files**: Also writes the binary settings that FlexColor versions before 4.x read. This applies only to 3F files that you save for FlexColor.
- **Serial number**: When this is on, each new 3F scan contains the serial number. Settings and the statistics also show it in full. Exported images never contain the serial number.

## File names

- **Presets**
- **Name**
- **Template**
- **If the file exists**
- **Next number**

## Export

- **Format**
- **Negatives**: Scan writes the raw negative, for you to invert in a raw editor. Linear positive writes the inversion of the Print or Flat conversion, before its tone curve. Slides always use Scan.
- **Bit depth**
- **Quality**
- **Size by**: Flexdrum never makes a small image larger.
- **Long edge**
- **Long edge**
- **Long edge**
- **Resolution**
- **8-bit samples**: Dither adds a fine fixed pattern. The pattern hides bands in smooth skies.
- **Output sharpening**: Flexdrum sharpens each export for its own size, after the resize. This sharpening is separate from the sharpening of the image.
- **TIFF compression**
- **Location**: Every export gets the roll and frame details and the place names. GPS coordinates go into the export only when this is on.
- **Round-trip editing**: A TIFF, JPEG, PNG or WebP export holds a link to its scan and setting. An AVIF export gets the link in a small .xmp file next to it. Open a linked export in Flexdrum to get its scan back, then use Update Export to write it again. Exports that have a link keep it when you turn this off.
- **Open exports in**: File > Open in App uses this application. If After exporting is on, each finished export also opens in it.
- **After exporting**

## Credit

- **Byline**: If the roll has no photographer, Flexdrum writes this name as the photographer. The name goes into EXIF Artist, XMP creator and IPTC by-line.
- **Copyright**: If the roll has no copyright notice, Flexdrum writes this text as the notice.
- **Keywords**: Put commas between keywords. Flexdrum adds these keywords to the keywords of the roll and frame in every export.
