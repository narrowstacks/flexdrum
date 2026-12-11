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

## Inspector (the panel on the right)

inspector-tab-scan = Scan
inspector-tab-develop = Develop
inspector-tab-info = Info
# $count: documents picked in the filmstrip, always 2 or more.
inspector-documents-selected = { $count ->
    [one] { $count } document selected
   *[other] { $count } documents selected
}
inspector-apply-to-all = Apply these adjustments to all
inspector-close-selected = Close selected

# Section titles.
section-histogram = Histogram
section-scan = Scan
section-crops = Crops
section-linked-export = Linked export
section-output = Output
section-film = Film
section-conversion = Conversion
section-adjust = Adjust
section-levels = Levels
section-curves = Curves
section-color = Color
section-negative = Negative
section-sharpening = Sharpening
section-dust = Dust
section-history = History
section-setups = Setups
section-densitometer = Densitometer
section-info = Info
section-roll = Roll

## Preview and Scan buttons under the inspector

footer-cancel = Cancel
footer-cancel-tooltip = Cancel (Esc)
footer-preview = Preview
footer-scan = Scan
# The Scan button with no crops (the caption under it names the frame).
footer-scan-frame = Scan frame
# What a scan makes. $frame: the holder frame (35 mm strip); $dpi: whole number (3200);
# $size: the 3F files' total size, already formatted (689 MB).
footer-scan-caption = { $frame } · { $dpi } dpi · { $size }

## Status line

status-canceling = Canceling...

## Develop tab: film, conversion, adjust

# Film type buttons (short).
film-short-positive = Positive
film-short-color-negative = Color neg
film-short-bw-negative = B&W neg
film-short-bw-positive = B&W pos
film-auto = Auto: pick from each preview
# $film: a film type name (Color negative); $why: the reason, in English for now (orange mask).
film-auto-picked = Picked { $film } ({ $why }). Pick another film type to override.
film-auto-unsure = Could not tell ({ $why }): { $film } kept.
film-auto-waiting = The next preview picks the film type.

adjust-auto = Auto
adjust-auto-tooltip = Fit levels (or film base and ranges) to the selected crop or the whole image
adjust-copy = Copy
adjust-copy-tooltip = Copy adjustments
adjust-paste = Paste
adjust-paste-tooltip = Paste adjustments onto the selected documents
adjust-paste-some = Paste some...
adjust-paste-some-tooltip = Choose which groups of adjustments to paste

# Black and white: the channel gray is made from.
gray-mix-title = Gray from
gray-mix-luminance = Luminance
gray-mix-red = Red
gray-mix-green = Green
gray-mix-blue = Blue

# Faded-dye restoration. $percent: whole number (60).
fade-none = No faded dye found.
fade-cyan = Cyan dye looks faded: about { $percent } % of its density left.
fade-magenta = Magenta dye looks faded: about { $percent } % of its density left.
fade-yellow = Yellow dye looks faded: about { $percent } % of its density left.

## Scan section

scan-zoom-lens = Zoom lens to crop (true resolution)
scan-autofocus = Autofocus before each scan
scan-autofocus-tooltip = Sweeps the focus on the crop's most detailed line, as { -flexcolor }'s auto focus on final scan. Adds a few seconds per scan. Not yet checked on a real 848.
scan-preview-and-scan = Preview and scan
scan-preview-and-scan-tooltip = Preview, then scan the crops at once: for holder after holder
scan-size-limit-none = No size limit
# $size: the largest 3F a scan may write, formatted (500 MB).
scan-size-limit = Size limit: { $size }
scan-size-limit-off = No limit

# The selected crop's own film type and conversion. $crop: the crop's number (2).
crop-look-title = Crop { $crop } develops as
# First choice in each dropdown. $choice: the batch's film type or conversion (Print).
crop-look-as-batch = As batch ({ $choice })

# Resolution. $dpi: whole number (3200); $percent: whole number (50).
resolution-native = { $dpi } dpi (native)
resolution-dpi = { $dpi } dpi
resolution-percent = { $percent } % of native
# $low, $high: whole numbers (2040, 3200).
resolution-dpi-range = { $low }-{ $high } dpi
resolution-percent-choice = { $percent } %  ({ $dpi } dpi)
# $resolution: one of the resolution texts above.
resolution-button = Resolution: { $resolution }
# What a choice in the resolution menu means.
resolution-note-native = native
resolution-note-needs-zoom = needs Zoom lens
resolution-note-optical-zoom = optical zoom
resolution-note-lower = lower
resolution-note-of-native = of native

# The line under the resolution: what Scan would make now. $dpi: a resolution text above;
# $width, $height: pixels; $count: number of crops; $size: total 3F size (689 MB); $time: the
# estimated time (2 min).
readout-one = { $dpi } · { $width } x { $height } px · { $size } · ~{ $time }
readout-one-unknown = { $dpi } · { $size } · ~{ $time }
readout-many = { $dpi } · { $count } crops · { $size } · ~{ $time }
readout-nothing = Nothing to scan with these settings.
# Hints under the line. $dpi, $asked: whole numbers (3200); $count: number of crops.
readout-zoom-off = Up to { $dpi } dpi with zoom
readout-zoom-on = Zoom: up to { $dpi } dpi on a centered crop
readout-off-center-one = Crop off center: no zoom, scans at { $dpi } dpi
readout-off-center-many = { $count } crops off center: scanned without zoom
readout-over-limit-one = Over the size limit even at { $dpi } dpi, the lowest step
readout-over-limit-many = { $count } crops over the size limit even at the lowest step
readout-lowered-one = Lowered to { $dpi } dpi to fit the size limit
readout-lowered-many = { $count } crops lowered to fit the size limit
readout-draw-crop = Draw a crop to zoom in: scans at { $dpi } dpi
readout-crop-too-wide = Crop too wide for { $asked }: scans at { $dpi } dpi
readout-not-optical = { $asked } is not an optical step: scans at { $dpi } dpi
# $free: free space, formatted (2.1 GB).
readout-disk-short = Not enough disk space: { $free } free on the output disk

## Crops section

crops-help = Drag on the preview to add crops. Without crops the whole frame is scanned.
crops-landscape = Landscape
crops-portrait = Portrait
crops-rotate-all-left = Rotate all crops left
crops-rotate-all-right = Rotate all crops right
crop-rotate-left = Rotate this crop's scan left
crop-rotate-right = Rotate this crop's scan right
crop-remove = Remove crop
# Aspect presets that are words (ratios such as 4:3 show as they are).
aspect-free = Free
aspect-frame = Frame
# A crop in the list. $crop: its number (1); $width, $height: output size in cm, one decimal
# (4.5); $x, $y: its place on the film in cm, one decimal.
crop-row-place = { $crop }   { $width } x { $height } cm   at { $x }, { $y }

## Output section

output-choose-folder = Choose output folder...
output-show-folder = Show output folder

## Toolbar and status bar

# The wordmark at the left of the toolbar (a message cannot share a term's name).
app-wordmark = { -app-name }
toolbar-mode-scan = Scan
toolbar-mode-library = Library
toolbar-save = Save 3F
toolbar-open-and-save = Open and save
toolbar-open-file = Open 3F or TIFF...
toolbar-save-for-flexcolor = Save for { -flexcolor } 4.8...
toolbar-disconnect = Disconnect
toolbar-reconnect = Reconnect
toolbar-reconnect-waiting = Waiting for the scanner to come back. Connect again now
toolbar-reconnect-power-cycle = Turn the scanner off and on, wait until it is ready, then connect again
# $scanner: a scanner's name (Flextight 848) or a network host (192.168.1.20).
toolbar-connect = Connect { $scanner }
toolbar-connect-network-tooltip = The scanner host in Settings > Scanning > Network scanner
toolbar-use-simulator = Use simulator
toolbar-find-scanners = Find scanners
toolbar-export = Export
toolbar-export-tooltip = Export...
toolbar-histogram = Histogram
toolbar-filmstrip = Filmstrip
toolbar-adjustments-panel = Adjustments panel
toolbar-settings = Settings
# A scanner whose connection was lost. $scanner: its name (Flextight 848); $serial: its serial.
toolbar-scanner-not-responding = { $scanner } { $serial } (not responding)
toolbar-scanner-disconnected = { $scanner } { $serial } (disconnected)

status-not-connected = Not connected
status-reconnecting = Reconnecting...
# A preview's progress. $task: what it is doing (Previewing 35 mm strip...); $percent: 0 to 100.
status-progress = { $task } { $percent }%

## Empty states

library-empty-title = No scans in the library yet
library-empty-body = Import folders of 3F or TIFF scans. Every scan you make or open joins the library too.
library-import-scans = Import scans...
