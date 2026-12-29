---
title: Color and color management
description: Selective color in the Develop tab, and how Flexdrum shows and exports color.
section: film
order: 20
elements: section-color
---
## Selective color

The **Color** section of the **Develop** tab is the FlexColor selective color correction.

1. Select a hue. To find the hue of a color in the picture, use the picker.
2. Add or remove each color in that hue.

## How Flexdrum shows color

With **Settings > Color > Color management** on, Flexdrum converts the picture through the color space of the export and then through the display profile. So the viewer shows the colors that the export will have. The histogram always shows the values of the export.

When color management is off, the viewer shows the developed values with no conversion. Use this only to compare.

**Preview color accuracy** sets how finely Flexdrum samples the color conversion of the preview. **High** is closer to the export, mostly in saturated shadows. Exports do not change.

## How Flexdrum exports color

Flexdrum converts each export to the color space in **Settings > Color > Color space**, and attaches the profile to the file. The FlexColor engine and all slides start from the scanner profile. Negatives on Print and Flat start from sRGB.

For all the color settings, see [Settings: Color](help:settings-color).
