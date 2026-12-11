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

## Menus and actions (menu bar, Keyboard Shortcuts)

# Menu titles.
menu-app = { -app-name }
menu-file = File
menu-edit = Edit
menu-scanner = Scanner
menu-image = Image
menu-view = View
menu-window = Window
menu-help = Help
# The macOS Services submenu.
menu-services = Services
# A menu item that opens a dialog. $label: the item's name (Settings).
menu-dialog-item = { $label }...
# Windows and Linux names for Quit, Zoom and Enter Full Screen.
menu-exit = Exit
menu-maximize = Maximize
menu-full-screen = Full Screen
# The film conversion engines in the Image menu. $engine: the engine's name (Print).
action-engine-conversion = { $engine } Conversion

# The application menu.
action-about = About { -app-name }
action-check-for-updates = Check for Updates
action-preferences = Settings
action-toggle-help = { -app-name } Help
action-show-shortcuts = Keyboard Shortcuts
action-hide-app = Hide { -app-name }
action-hide-others = Hide Others
action-show-all = Show All
action-quit = Quit { -app-name }

# File menu.
action-open = Open
action-save = Save
action-save-as = Save As 3F
action-save-for-flex-color = Save for { -flexcolor } 4.8
action-export-tiff = Export
action-export-to-output = Export to Output Folder
action-export-marked = Export Marked
action-open-in-app = Open in App
action-update-export = Update Export
action-export-lut = Export Look as LUT
action-choose-output = Choose Output Folder
action-reveal-output = Show Output Folder
action-close-document = Close

# Edit menu.
action-undo = Undo
action-redo = Redo
action-copy-settings = Copy Adjustments
action-paste-settings = Paste Adjustments
action-paste-settings-selectively = Paste Adjustments Selectively
action-sync-settings = Apply Adjustments to Selected
action-select-all-docs = Select All Documents
action-delete-crop = Delete Crop
action-clear-crops = Remove All Crops
action-detect-frames = Detect Frames
action-add-detected-frames = Add Detected Frames
action-nudge-left = Move Crop Left
action-nudge-right = Move Crop Right
action-nudge-up = Move Crop Up
action-nudge-down = Move Crop Down
action-nudge-left-big = Move Crop Left x10
action-nudge-right-big = Move Crop Right x10
action-nudge-up-big = Move Crop Up x10
action-nudge-down-big = Move Crop Down x10
action-cycle-aspect = Next Crop Aspect
action-swap-crop-orientation = Swap Crop Orientation

# Scanner menu.
action-use-simulator = Use Simulator
action-find-scanners = Find Scanners
action-disconnect = Disconnect
action-preview = Preview
action-scan = Scan
action-preview-and-scan = Preview and Scan
action-cancel = Cancel
action-toggle-auto-detect = Detect Holder Automatically
action-resolution-up = Higher Resolution
action-resolution-down = Lower Resolution
action-new-holder = New Holder from Selected Frame
action-import-holders = Import { -flexcolor } Holders

# Image menu.
action-film-positive = Positive
action-film-color-neg = Color Negative
action-film-bw = B&W Negative
action-film-bw-positive = B&W Positive
action-film-auto = Film Type Auto
action-auto-adjust = Auto Adjust
action-rotate-left = Rotate Left
action-rotate-right = Rotate Right
action-rotate-all-left = Rotate All Crops Left
action-rotate-all-right = Rotate All Crops Right
action-flip-horizontal = Flip Horizontal

# View menu.
action-zoom-in = Zoom In
action-zoom-out = Zoom Out
action-zoom-fit = Fit in Window
action-zoom-actual = Actual Pixels
action-toggle-compare = Before / After
action-toggle-histogram = Histogram
action-toggle-clipping = Clipping Overlays
action-toggle-clip-shadows = Clipped Shadows
action-toggle-clip-highlights = Clipped Highlights
action-toggle-focus-map = Focus Map
action-toggle-focus-peaking = Focus Peaking in the Loupe
action-toggle-crop-labels = Crop Details
action-toggle-grid = Grid
action-toggle-left-panel = Holder List
action-toggle-right-panel = Adjustments Panel
action-toggle-filmstrip = Filmstrip
action-next-document = Next Document
action-previous-document = Previous Document

# Window menu.
action-minimize = Minimize
action-zoom-window = Zoom
action-toggle-full-screen = Enter Full Screen

# The Scan item when the preview has no crops. $frame: the holder frame's name (35 mm strip).
scan-whole-frame = Scan whole { $frame }
# The Scan item when the preview has crops. $count: number of crops (3).
scan-crops = { $count ->
    [one] Scan { $count } crop
   *[other] Scan { $count } crops
}
