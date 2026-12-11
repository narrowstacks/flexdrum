# Flexdrum's user interface text, in US English. This file is the source for every other
# language: add new messages here, then use them with `t!("id")` (see docs/agents/i18n.md).
# Keys name the meaning, area first (menu-file-export, prefs-units-mm). Every variable gets a
# comment saying what it holds.

## Names that are never translated

-app-name = Flexdrum
-flexcolor = FlexColor

## Length units (Settings > Viewer > Units, crop fields, grid)

# Unit names in Settings.
units-mm-name = Millimeters
units-cm-name = Centimeters
units-inch-name = Inches
units-pixels-name = Pixels

# Unit abbreviations after a number ("12.5 mm").
units-mm = mm
units-cm = cm
units-inch = in
units-pixels = px

# A grid spacing choice in Settings. $value: the spacing as a number (6.35); $unit: a unit
# abbreviation above (mm).
units-grid-spacing = { $value } { $unit }

## Crop place and size fields (inspector)

# $unit: the length unit's abbreviation (mm).
crop-entry-place = Place { $unit }
crop-entry-size = Size { $unit }
# The pixel fields when lengths are already in pixels.
crop-entry-size-px = Size px
crop-entry-output-px = Output px
# $dpi: the scan's optical resolution, a whole number (3200).
crop-entry-optical-dpi = { $dpi } dpi optical
