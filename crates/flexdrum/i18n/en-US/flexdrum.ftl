# Flexdrum's user interface text, in US English. This file is the source for every other
# language: add new messages here, then use them with `t!("id")` (see docs/agents/i18n.md).
# Keys name the meaning, area first (menu-file-export, prefs-units-mm). Every variable gets a
# comment saying what it holds.

## Names that are never translated

-app-name = Flexdrum
-flexcolor = FlexColor

## Length units (Settings > View > Units, crop fields, grid)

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

# The size of a crop. $width and $height: numbers in the unit; $unit: a unit abbreviation above.
units-size = { $width } × { $height } { $unit }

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
menu-rating = Rating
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
action-show-welcome-guide = Welcome Guide
action-hide-app = Hide { -app-name }
action-hide-others = Hide Others
action-show-all = Show All
action-quit = Quit { -app-name }

# File menu.
action-open = Open
action-clear-recent = Clear Menu
menu-open-recent = Open Recent
menu-recent-item = { $name } ({ $folder })
menu-recent-missing = { $name } (not found). Find...
# The file dialog for a recent file that is not in its folder now.
status-recent-find = { $name } is not in { $folder } now. Select the file to open it.
menu-recent-none = No recent files
action-save = Save
action-save-as = Save As 3F
action-save-for-flex-color = Save for { -flexcolor } 4.8
action-export-tiff = Export
action-export-to-output = Export to Output Folder
action-export-marked = Export Marked
action-open-in-app = Open in App
action-update-export = Update Export
action-contact-sheet = Contact Sheet
action-export-lut = Export Look as LUT
action-choose-output = Select Output Folder
action-reveal-output = Show Output Folder
action-close-document = Close

# Edit menu.
action-undo = Undo
action-redo = Redo
action-copy-settings = Copy Adjustments
action-paste-settings = Paste Adjustments
action-paste-settings-selectively = Paste Some Adjustments
action-sync-settings = Apply Adjustments to Selected
action-select-all-docs = Select All Documents
action-first-scan = First Scan in the Library
action-last-scan = Last Scan in the Library
action-open-scan = Open the Selected Scan
# Scan works from all crops of the preview again, not only the crops selected with Shift-click.
action-select-all-crops = Select All Crops
status-all-crops-selected = All crops are selected for the scan.
# Crops section, when some crops are selected with Shift-click. $count: selected, $total: all.
crops-picked = Scan: { $count } of { $total } crops
crops-select-all = Select All
crops-use-last = Use Last Crops ({ $count })
crops-use-last-tip = Put the crops of the last scanned preview on this preview.
crops-used-last = { $count ->
    [one] 1 crop from the last preview. Click Scan.
   *[other] { $count } crops from the last preview. Click Scan.
}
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
# Crops the scan open in Edit.
action-crop-scan = Crop Scan
action-accept-crop = Accept Crop
action-swap-crop-orientation = Swap Crop Orientation

# Scanner menu.
action-use-simulator = Use Simulator
action-find-tool = Find a Tool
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
action-make-scanner-profile = Make Scanner Profile

# Image menu.
action-film-positive = Positive
action-film-color-neg = Color Negative
action-film-bw = B&W Negative
action-film-bw-positive = B&W Positive
action-film-auto = Film Type Auto
action-auto-adjust = Auto Adjust
action-reset-edits = Reset Edits
action-reset-crops = Reset Crops
action-reset-rotation = Reset Rotation
action-reset-film-type = Reset Film Type
action-reset-conversion = Reset Conversion
action-reset-dust-marks = Reset Dust Marks
action-reset-roll-fit = Reset Roll Fit
action-reset-everything = Reset Everything
action-pick-scan = Flag
action-reject-scan = Reject
action-unflag-scan = Remove Flag
action-rotate-left = Rotate Left
action-rotate-right = Rotate Right
action-rotate-all-left = Rotate All Crops Left
action-rotate-all-right = Rotate All Crops Right
action-rotate-automatically = Rotate Automatically
action-flip-horizontal = Flip Horizontal
action-rate-none = No Rating
action-rate = { $stars ->
    [one] 1 Star
   *[other] { $stars } Stars
}

# View menu.
action-zoom-in = Zoom In
action-zoom-out = Zoom Out
action-zoom-fit = Fit in Window
action-zoom-to-crop = Zoom to Crop
action-next-crop = Next Crop
action-previous-crop = Previous Crop
action-zoom-actual = Actual Pixels
action-toggle-survey = Survey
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
action-toggle-history = History
action-hide-panels = Hide Panels
status-panels-hidden = Panels are hidden. Press { $key } to show them.
action-mode-scan = Scan
action-mode-library = Library
action-mode-edit = Edit
action-next-document = Next Document
action-previous-document = Previous Document

# Window menu.
action-minimize = Minimize
action-zoom-window = Zoom
action-toggle-full-screen = Enter Full Screen
# Opens the main window again after it was closed (macOS).
action-show-main-window = Main Window

# The Scan item when the preview has no crops. $frame: the holder frame's name (35 mm strip).
scan-whole-frame = Scan whole { $frame }
# The Scan item when the preview has crops. $count: number of crops (3).
scan-crops = { $count ->
    [one] Scan { $count } crop
   *[other] Scan { $count } crops
}
# The Scan button when every crop is already scanned with these settings.
scan-crops-again = { $count ->
    [one] Scan { $count } crop again
   *[other] Scan { $count } crops again
}

## Inspector (the panel on the right)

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
section-light = Light
section-balance = Color balance
section-levels = Levels
section-output-levels = Output levels
section-curves = Curves
section-color = Color
section-negative = Negative
section-lut = LUT
section-noise = Noise reduction
section-sharpening = Sharpening
section-dust = Dust
section-history = History
section-setups = Setups
section-densitometer = Densitometer
section-info = Scan details
section-roll = Roll
section-resolution = Best resolution
# The rail of tools in Edit. The words are under small icons: at most 9 letters fit.
rail-name = Tools
rail-balance = Balance
rail-noise = Noise
rail-sharpening = Sharpen
rail-info = Info
    .tooltip = Scan details, densitometer, roll and linked export
rail-changed-tip = This tool has changes.
# $tool: a tool's name. A screen reader says it.
rail-changed-name = { $tool }, changed
tool-sets = Sets
    .tooltip = Open the tools for a job together, or save the open tools as a set
tool-set-color = Color
tool-set-cleanup = Cleanup
tool-set-save = Save open tools...
tool-set-replace = Replace with open tools
tool-set-rename = Rename
tool-set-delete = Delete
tool-set-name = Name of the set
tool-set-ok = Save
tool-set-cancel = Cancel
tool-set-name-empty = Type a name.
tool-set-name-taken = A different set has this name. Type a new name.
tool-set-no-tools = No tool is open. Open one or more tools first.
# $name: the name of a set of tools.
status-tool-set-saved = Saved the set "{ $name }"
status-tool-set-deleted = Deleted the set "{ $name }"
no-tool-open = Select a tool on the right.
tool-pin-tip = Keep this tool open at the top. Drag its title to change the order.
tool-unpin-tip = Do not keep this tool open at the top
tool-eye-tip = Show the picture without this tool. The file does not change.
tool-eye-switch-tip = Show the picture without this tool. The file does not change, but the switch below changes the file.
tool-eye-off-tip = Show the picture with this tool again
tools-off = Not shown: { $tools }
    .tooltip = The viewer shows the picture without these tools. The file does not change. Click to show them again.
tool-pop-out-tip = Move this tool to a card over the picture
tool-put-back-tip = Put this tool back in the inspector
# Other names that Find a Tool also accepts, FlexColor's too. Not shown.
tool-names-film = film type, conversion, positive, negative, slide, black and white, FlexColor, Print, Flat, faded colors
tool-names-light = exposure, contrast, brightness, tone
tool-names-levels = histogram, black point, white point, end points
tool-names-curves = gradation, gradations, tone curve
tool-names-balance = white balance, temperature, tint, saturation, CMY
tool-names-color = color correction, selective color, hue
tool-names-negative = film base, mask, crosstalk, reference
tool-names-lut = cube, look, lookup table
tool-names-noise = color noise filter, grain, texture
tool-names-sharpening = texture, unsharp mask, USM, sharpen
tool-names-dust = FlexTouch, scratches, spots, dedust, texture
side-names-setups = presets, settings, styles
side-names-history = undo, steps, versions
find-button = Find a tool
    .tooltip = Search the tools, the sliders and the menu commands
find-placeholder = Find a tool, a slider or a command
find-no-match = No tool, slider or command has this name.
find-in-tools = Tool
find-in-toolbar = Toolbar
find-in-hue = { $tool }, in { $hue }
find-in-menu = { $menu } menu
find-no-slider = The { $engine } conversion does not have this slider.
find-only-positives = This slider is for positives.
find-not-now = Not available now
tool-needs-picture = Open a picture to use this tool.
tool-needs-color = This tool is for color pictures.
tool-only-flexcolor = This tool is only for the { -flexcolor } conversion.
tool-not-flexcolor = This tool is for the Print and Flat conversions.
tool-only-negatives = This tool is for negatives.
history-not-in-library = Only pictures in the library have a history.
history-no-picture = Open a picture to see its history.

## Preview and Scan buttons under the inspector

footer-cancel = Cancel
footer-cancel-tooltip = Cancel (Esc)
footer-preview = Preview
footer-scan = Scan
# The Scan button with no crops (the caption under it names the frame).
footer-scan-frame = Scan frame
footer-scan-frame-again = Scan frame again
# Under the Scan button when every crop is already scanned with these settings.
footer-scanned-already = { $count ->
    [one] You scanned this crop with these settings.
   *[other] You scanned these { $count } crops with these settings.
}
footer-no-scanner = No scanner connected.
# What a scan makes. $frame: the holder frame (35 mm strip); $dpi: whole number (3200);
# $size: the 3F files' total size, already formatted (689 MB).
footer-scan-caption = { $frame } · { $dpi } dpi · { $size }

## Status line

status-canceling = Canceling...

## Edit: film, conversion, adjust

# Film type buttons (short).
film-short-positive = Positive
film-short-color-negative = Color neg
film-short-bw-negative = B&W neg
film-short-bw-positive = B&W pos
film-positive = Positive
film-color-negative = Color negative
film-bw-negative = B&W negative
film-bw-positive = B&W positive
film-auto = Auto: select from each preview
# $film: a film type name (Color negative); $why: a film-clue message below (orange film base).
film-auto-picked = Selected { $film } ({ $why }).
film-auto-unsure = Not sure ({ $why }). { $film } stays.
film-auto-waiting = The next preview selects the film type.
# Why Film type Auto selected a film type, in parentheses after it.
film-clue-orange-base = orange film base
film-clue-neutral = neutral film
film-clue-no-mask = no orange mask
film-clue-too-little = not enough film in view
# Parts of a setup summary in the setups list, joined with commas: "Color negative, FlexColor conversion, saturation +12, levels".
setup-part-nothing = Changes nothing
setup-part-engine = { $engine } conversion
setup-part-brightness = brightness { $value }
setup-part-contrast = contrast { $value }
setup-part-saturation = saturation { $value }
setup-part-levels = levels
setup-part-curves = curves
setup-part-straight-curves = straight curves
setup-part-color-correction = color correction
setup-part-no-sharpening = no sharpening
setup-part-sharpening = sharpening { $amount }% at { $radius } px
setup-part-color-noise = color noise filter
setup-part-modern-sharpening = modern sharpening { $amount }% at { $radius } µm
setup-part-lut = LUT ({ $amount }%)
setup-part-noise-reduction = noise reduction (grain { $grain }%, color { $color }%)
# What the status line says when a scanner step fails. $failed is one of the step-failed messages.
step-failed-connect = Cannot connect
step-failed-reconnect = Cannot reconnect
step-failed-holder-read = Cannot read the holder
step-failed-preview = Preview failed
step-failed-scan = Scan failed
step-failed-read-usage = Cannot read the usage log
step-failed-check-focus = Cannot check the focus
step-failed-detail = Cannot scan the detail
step-failed-send-firmware = Cannot send the firmware
step-error = { $failed }: { $error }
step-error-no-scanner = No scanner connected
step-error-no-scanner-why = No scanner connected. { $why }
step-error-nothing-to-reconnect = No scanner to reconnect to
step-error-no-scanner-on-host = { $failed }: the host has no scanner
# Linux on the scanner host refuses the search, or the use of the scanner.
step-error-host-may-not-search = { $failed }: the host found no scanner, and Linux does not let it search for one that was turned on after the computer
step-error-host-may-not-use = { $failed }: Linux does not let the host use its scanner
step-error-unreachable = { $failed } to { $address }: { $why }
# Why a batch job was not scanned, in the queue and the status line.
failure-canceled = canceled
failure-removed = removed
failure-holder-changed = not scanned: the holder changed: { $message }
failure-not-scanned = not scanned: the connection to the scanner was lost
failure-host-lost = the connection to the scanner host was lost: { $why }
failure-incomplete = the image from the scanner host is not complete
# A holder check before a batch job: what the job expected and what is in the scanner.
holder-mismatch = expected { $expected }, found { $found }. Put the correct holder back, then retry the failed jobs
holder-is-none = no holder
holder-is-unreadable = a holder that could not be read
holder-is-named = the { $name } holder
holder-is-unknown = an unknown holder ({ $code })
# Why the connection to the scanner was lost. $error is the error from the driver or the network.
lost-scan = Scan { $job } failed: { $error }
lost-host-link = Lost the connection to the scanner host { $address }: { $error }
# How a color reference lies on the scan, joined with commas: "turned 90 degrees, mirrored, covers 64% of the scan".
registration-turned = turned { $degrees } degrees
registration-mirrored = mirrored
registration-tilted = tilted { $degrees } degrees
registration-covers = covers { $percent }% of the scan

adjust-auto = Auto
adjust-auto-tooltip = Fit levels (or film base and ranges) to the selected crop or the whole image
adjust-apply-sliders = Contrast, brightness, shadow depth
adjust-reset = Reset
adjust-reset-tooltip = Set the selected pictures back to the look of a new scan. Crops, rotation, film type, conversion and dust marks do not change.
adjust-reset-more = Reset one part, or everything
# $action is a menu item, such as "Reset Crops".
status-reset = { $action }: { $count ->
    [one] { $count } picture
   *[other] { $count } pictures
}
# The user changed these pictures while the reset ran, so it left them alone.
status-reset-changed = { $action }: { $count ->
    [one] { $count } picture was not reset, because it changed during the reset.
   *[other] { $count } pictures were not reset, because they changed during the reset.
} Do the reset again.
status-reset-unchanged = { $action }: nothing to reset.
adjust-copy = Copy
adjust-copy-tooltip = Copy adjustments
adjust-paste = Paste
# Why Paste and Paste some are not available, after their tooltips.
adjust-paste-unavailable = Not available: copy the adjustments of a picture first.
adjust-paste-tooltip = Paste adjustments to the selected documents
adjust-paste-some = Paste some...
adjust-paste-some-tooltip = Select the groups of adjustments to paste

# Black and white: the channel gray is made from.
gray-mix-title = Gray from
gray-mix-luminance = Luminance
gray-mix-red = Red
gray-mix-green = Green
gray-mix-blue = Blue

## Edit: color balance

balance-pad = Color balance pad
    .tooltip = Drag across to change the temperature, and up or down to change the tint. Double-click to reset the two.
balance-help = Drag the point on the pad: to the left for a cooler picture, to the right for a warmer one, up for magenta and down for green. The pad and the sliders change the same balance.

    To remove a cast, click Sample neutral and then a gray or white in the picture. With FlexColor, the sliders for each channel are in Levels.

# Faded-dye restoration. $percent: whole number (60).
fade-none = No faded dye found.
fade-cyan = The cyan dye looks faded. About { $percent }% of its density is left.
fade-magenta = The magenta dye looks faded. About { $percent }% of its density is left.
fade-yellow = The yellow dye looks faded. About { $percent }% of its density is left.

## Scan section

scan-connect-first = Connect a scanner to set the holder and the resolution.
scan-zoom-lens = Zoom lens to crop (true resolution)
scan-autofocus = Autofocus before each scan
scan-autofocus-tooltip = { -app-name } finds the best focus on the line of the crop with the most detail. Each scan takes a few seconds longer.
scan-preview-and-scan = Preview and scan
# Why Check focus, Scan detail or Preview and scan is not available, after its tooltip.
scan-unavailable-no-scanner = Not available: connect a scanner first.
scan-unavailable-busy = Not available: wait until the scanner stops.
scan-unavailable-firmware = Not available: import the scanner firmware from { -flexcolor } first.
scan-unavailable-host-firmware-send = Not available: the scanner host has no firmware. Send it from Settings > Connect.
scan-unavailable-host-firmware = Not available: the scanner host has no firmware. Import the firmware from { -flexcolor }, then send it to the host.
scan-unavailable-host-firmware-refused = Not available: the scanner host has no firmware. On the scanner host, run flexctl firmware import.
scan-unavailable-no-preview = Not available: make a preview first.
scan-preview-and-scan-tooltip = Make a preview, then scan immediately. This scans the full frame, or each frame if Detect frames after each preview is on. If detection is not sure, it stops after the preview.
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
resolution-percent = { $percent }% of native
# $low, $high: whole numbers (2040, 3200).
resolution-dpi-range = { $low }-{ $high } dpi
resolution-percent-choice = { $percent }%  ({ $dpi } dpi)
# $resolution: one of the resolution texts above.
resolution-button = Resolution: { $resolution }
# What a choice in the resolution menu means.
resolution-note-native = native
resolution-note-needs-zoom = needs Zoom lens
resolution-note-optical-zoom = optical zoom
# Headings in the resolution menu. A percent choice changes with the holder's native dpi.
resolution-group-fixed = Fixed resolution
resolution-group-percent = Percent of native (changes with the holder)

# The line under the resolution: what Scan would make now. $dpi: a resolution text above;
# $width, $height: pixels; $count: number of crops; $size: total 3F size (689 MB); $time: the
# estimated time (2 min). The line breaks only at "·", so keep "·" between values.
readout-one = { $dpi } · { $width } × { $height } px · { $size } · about { $time }
readout-one-unknown = { $dpi } · { $size } · about { $time }
readout-many = { $dpi } · { $count } crops · { $size } · about { $time }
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
readout-draw-crop = Scans at { $dpi } dpi. To zoom in, draw a crop.
readout-crop-too-wide = Crop too wide for { $asked }: scans at { $dpi } dpi
readout-not-optical = { $asked } is not an optical step: scans at { $dpi } dpi
# The size of the TIFF export of the scan. $depth: bits and color (16-bit RGB); $size: formatted (344 MB).
readout-tiff-size = TIFF { $depth }: { $size }
# Warnings about the size of the files, at the top of the Scan panel.
scan-warning-too-big = Over 2 GiB: { -flexcolor } cannot open this as a 3F
scan-warning-too-many-lines = Over 65500 lines: { -flexcolor } cannot open this as a 3F
scan-warning-big-tiff = Over 4 GiB: the TIFF becomes a BigTIFF, which some older applications cannot open
# $need, $memory: formatted sizes (12 GB): the memory of the scan and of this computer.
scan-warning-memory = Needs about { $need } of memory, and this computer has { $memory }. Scan fewer crops at a time or close documents.
# $free: free space, formatted (2.1 GB).
readout-disk-short = Not enough disk space: { $free } free on the output disk

## Crops section

crops-help = Drag on the preview to add crops. If there are no crops, { -app-name } scans the full frame.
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
# $size: the crop in the unit of Settings, such as "24.0 × 36.0 mm". $x, $y: its place in that unit.
crop-row-place = { $crop }   { $size }   at { $x }, { $y }

## Output section

output-choose-folder = Select output folder...
output-show-folder = Show output folder

## Toolbar and status bar

# The wordmark at the left of the toolbar (a message cannot share a term's name).
app-wordmark = { -app-name }
toolbar-mode-scan = Scan
toolbar-mode-library = Library
toolbar-mode-edit = Edit
# The job pill at the right of the toolbar, shown while the scanner works, in every mode.
job-pill-previewing = Preview
job-pill-scanning = Scanning { $index } of { $total }
job-pill-failed = { $count ->
    [one] 1 scan failed
   *[other] { $count } scans failed
}
job-pill-tooltip = Go to Scan
toolbar-save = Save 3F
toolbar-open-and-save = Open and save
toolbar-open-file = Open 3F or TIFF...
toolbar-save-for-flexcolor = Save for { -flexcolor } 4.8...
toolbar-disconnect = Disconnect
toolbar-reconnect = Reconnect
toolbar-reconnect-waiting = { -app-name } connects again when the scanner is available. Click to try now.
toolbar-reconnect-power-cycle = Turn the scanner off and on. When the scanner is ready, connect again.
# $scanner: a scanner's name (Flextight 848) or a network host (192.168.1.20).
toolbar-connect = Connect { $scanner }
toolbar-connect-network-tooltip = The scanner that you used last, from Settings > Connect > Network scanner
toolbar-pair = Pair With { $host }
toolbar-pair-tooltip = { $host } is a scanner host on this network. Pair with the host to use its scanner.
toolbar-host-tooltip = The scanner host at { $address }
toolbar-host-location-tooltip = The scanner host in { $location }, at { $address }
toolbar-use-simulator = Use simulator
toolbar-find-scanners = Find scanners
toolbar-export = Export
toolbar-export-tooltip = Export...
toolbar-histogram = Histogram
toolbar-filmstrip = Filmstrip
side-setups-tip = Show or hide the list of setups over the picture
side-history-tip = Show or hide the steps of the picture
side-close = Close
inspector-edge = Inspector width
    .tooltip = Drag to change the width. Double-click for the normal width.
toolbar-adjustments-panel = Adjustments panel
toolbar-settings = Settings
toolbar-help = Help
# A scanner whose connection was lost. $scanner: its name (Flextight 848); $serial: its serial.
toolbar-scanner-not-responding = { $scanner } { $serial } (not responding)
toolbar-scanner-disconnected = { $scanner } { $serial } (disconnected)

status-not-connected = Not connected
# In place of "Not connected" after the connection to a scanner broke.
status-connection-lost = Connection lost
status-reconnecting = Reconnecting...
# A preview's progress. $task: what it is doing (Previewing 35 mm strip...); $percent: 0 to 100.
status-progress = { $task } { $percent }%

## Empty states

library-empty-title = No scans in the library
library-empty-body = Import folders of 3F or TIFF scans. Each scan that you make or open also goes into the library.
library-import-scans = Import scans...
library-import-folder = Import folder...

## Sheets (dialogs over the window)

sheet-settings = Settings
sheet-about = About
sheet-firmware = Scanner Firmware
sheet-welcome-guide = Welcome Guide
sheet-shortcuts = Keyboard Shortcuts
sheet-paste-adjustments = Paste Adjustments
sheet-unsaved-changes = Unsaved Changes
sheet-update-export = Update Export
sheet-remove-scans = Remove from Library
sheet-source-missing = Source Scan Not Found
sheet-other-scan = Different Scan File
sheet-export = Export
sheet-export-marked = Export Marked
sheet-disk-space = Not Enough Disk Space
sheet-restore-scan = Restore from Backup
sheet-quit-while-busy = Quit { -app-name }?
sheet-close = Close (Esc)

## About

# $version: the app version (0.1.0).
about-version = Version { $version }
about-description = Scanning and film conversion for Flextight scanners. An independent rebuild, not made or approved by Hasselblad.
about-license = Free software under the GNU General Public License, version 3 or later. It has no warranty.
about-ijg = JPEG export is based in part on the work of the Independent JPEG Group.
about-freetype = Portions of this software are copyright The FreeType Project (freetype.org).
about-credits = Credits
# What each project that { -app-name } uses is for, before the name of its author.
about-credit-dust = AI dust detector
about-credit-rotate = Automatic rotation
about-credit-updates-mac = Updates on macOS
about-credit-updates-windows = Updates on Windows
about-credit-window = App window
about-credit-controls = Buttons and fields
about-credit-icons = Icons
about-credit-themes = Color themes
about-credit-contact-font = Font on contact sheets
about-credit-linux-font = Font on Linux
about-credit-color = Color management
about-credit-jxl = JPEG XL files
about-credit-webp = WebP files
about-credit-avif = AVIF files
about-licenses = All Licenses
    .tooltip = Opens a text file with the license of each project that { -app-name } uses.
# $error: the reason from the system.
about-licenses-failed = { -app-name } could not write the license file: { $error }

## Settings

# The accessible name of the ⓘ button beside a setting. $label: the setting's label (Batch fit).
info-about = About { $label }
info-more-in-help = More in Help
prefs-pane-connect = Connect
prefs-pane-scan = Scan
prefs-pane-view = View
prefs-pane-color = Color
prefs-pane-export = Export
prefs-pane-scanner-care = Scanner care
prefs-pane-application = Application
prefs-section-workflow = Workflow
prefs-section-other = Other
prefs-group-appearance = Appearance
prefs-group-help = Help
prefs-search-placeholder = Search settings
prefs-search-none = No settings match.
prefs-pane-notifications = Notifications
prefs-pane-shortcuts = Shortcuts
prefs-pane-shortcuts-title = Keyboard Shortcuts
prefs-pane-developer = Developer
# The performance overlay choices (Settings > Developer).
prefs-perf-overlay-off = Off
prefs-perf-overlay-fps = FPS
prefs-perf-overlay-graph = Graph
prefs-perf-overlay-full = Full

## Settings > Developer

prefs-dev-group-performance = Performance
prefs-dev-overlay = Overlay
    .info = Shows the frame rate and the frame times of the viewer, in its top-left corner. Full also shows tiles, GPU images, memory and background jobs.
prefs-dev-slow-frames = Slow frames
prefs-dev-slow-frames-check = Log viewer frames longer than 50 ms
prefs-dev-group-viewer = Viewer
prefs-dev-tiles = Tiles
    .info = A tile is white when it is ready and red while it renders. Tiles show only when you zoom in past the resolution of the view.
prefs-dev-tiles-check = Outline full-resolution tiles
prefs-dev-redraws = Redraws
prefs-dev-redraws-check = Show each redrawn area in a new color
prefs-dev-group-log = Log
prefs-dev-level = Level
    .info = The log always keeps errors and warnings. Debug and Trace make the file large quickly. At 5 MB, the log starts a new file.
prefs-dev-level-error = Error
prefs-dev-level-warn = Warn
prefs-dev-level-info = Info
prefs-dev-level-debug = Debug
prefs-dev-level-trace = Trace
prefs-dev-detail-for = Detail for
    .info = An area that is off keeps only warnings and errors.
prefs-dev-log-transport = Scanner and transport
prefs-dev-log-imaging = Imaging, files and library
prefs-dev-log-batch = Scanning sessions and batch
prefs-dev-log-ui = Interface
prefs-dev-scsi = SCSI
    .info = The log gets one line for each command, with the length of the reply. The log never keeps image lines.
prefs-dev-scsi-check = Log each command to the scanner
prefs-dev-file = File
prefs-dev-no-log-file = No log file
# $os: macos or other (i18n::os).
prefs-dev-show-log = { $os ->
    [macos] Show Log in Finder
   *[other] Show Log in Folder
}
prefs-dev-open-log = Open Log
prefs-dev-group-bug-reports = Bug reports
prefs-dev-privacy = Privacy
prefs-dev-privacy-check = Remove my home folder, user name and serial number
prefs-dev-diagnostics = Diagnostics
    .info = Diagnostics contain the version, the system, the scanner, the main settings and the recent log. The bundle also contains the settings file and all the logs. Diagnostics contain no image data.
prefs-dev-copy-diagnostics = Copy Diagnostics
prefs-dev-save-diagnostics = Save Diagnostics Bundle...
prefs-dev-scanner-state = Scanner state
    .info = When a scanner connects, { -app-name } reads its calibration and settings pages. { -app-name } never writes them. When the pages change, { -app-name } keeps a copy, with one folder for each serial number. For a first connection, record a full session with `flexctl bringup run` and send it with your bug report.
prefs-dev-show-state-backups = { $os ->
    [macos] Show State Backups in Finder
   *[other] Show State Backups in Folder
}
prefs-dev-recording = Recording
    .info = { -app-name } writes each command to the scanner and each reply to a folder, for a developer who looks into a problem. A change of this setting starts with the next connection: to stop a recording, disconnect the scanner. A recording of a preview is about 75 MB, and a recording of a scan is about as large as its 3F file. A recording contains the pictures and the serial number of the scanner. The setting goes off when you quit { -app-name }.
prefs-dev-recording-check = Record the commands to the scanner
prefs-dev-show-recordings = { $os ->
    [macos] Show Recordings in Finder
   *[other] Show Recordings in Folder
}

status-diagnostics-copied = Diagnostics copied
# $count: files written; $folder: the folder's path.
status-diagnostics-saved = Diagnostics saved: { $count ->
        [one] { $count } file
       *[other] { $count } files
    } in { $folder }
# $error: the system's error message, in English.
status-diagnostics-failed = Cannot save diagnostics: { $error }

## File manager names (platform)

# $os: macos or other (i18n::os).
reveal-in-file-manager = { $os ->
    [macos] Show in Finder
   *[other] Show in folder
}
trash-trash = Trash
trash-recycle-bin = Recycle Bin

## Settings > View and Settings > Color (display)

prefs-viewer-group-color = Display
prefs-viewer-color-management = Color management
    .info = The viewer shows the image in the color space of the export, converted to the display profile. When this is off, you see the developed pixels with no conversion. The histogram always shows the values of the export.
prefs-viewer-manage-display = Show images as they export, matched to the display
prefs-viewer-cache = Cache
    .info = { -app-name } keeps working copies and focus maps of scans here, so a scan opens again without a full read of its file. When the cache is full, the items not used for the longest time go first.
prefs-viewer-preview-color-accuracy = Preview color accuracy
    .info = High is closer to the export, mostly in saturated shadows. When the color settings change, High takes about 3 times longer to prepare. Exports do not change.
prefs-viewer-display-profile = Display profile
prefs-viewer-group-image = Image
prefs-viewer-histogram = Histogram
prefs-viewer-hist = Show the histogram
prefs-viewer-clipping = Clipping
prefs-viewer-clip-lo = Show clipped shadows in blue
prefs-viewer-clip-hi = Show clipped highlights in red
prefs-viewer-crop = Crop
prefs-viewer-labels = Show size and resolution
prefs-viewer-grid = Grid
    .info = The grid spacing uses the unit below. If the unit is pixels, the grid uses the pixels of the scan.
prefs-viewer-grid-2 = Show a grid over the image
prefs-viewer-units = Units
    .info = This unit applies to the place and size of crops, the grid and print sizes. Pixels are the pixels of the finished scan.
prefs-viewer-group-panels = Panels
prefs-viewer-show = Show
prefs-viewer-right = Adjustments
prefs-viewer-strip = Filmstrip
prefs-viewer-group-live-scan = Live scan
prefs-viewer-unscanned-area = Unscanned area
prefs-viewer-effects-quality = Effects quality
prefs-viewer-frame-rate = Frame rate
    .info = Auto runs at 60 fps with full effects and at 30 fps with light effects. Native uses the refresh rate of this screen, { $hz } Hz.
prefs-viewer-scan-line = Scan line
prefs-viewer-glow = Glow around the scan line
prefs-viewer-use-profile = Use profile
# $gb: whole gigabytes (20).
prefs-viewer-cache-size = { $gb } GB
prefs-viewer-choose-display-profile = Select display profile...
prefs-viewer-use-screen-profile = Use the screen's profile
# $origin: one of the prefs-viewer-origin-* texts; $os: macos or other.
prefs-viewer-display-note = { $origin }. { $os ->
    [macos] If you do not select a profile, the profile follows the window to another screen.
   *[other] If this is not the profile of your monitor, select the correct one.
}
prefs-viewer-origin-env = From FLEXDRUM_DISPLAY_PROFILE
# $file: the profile's path.
prefs-viewer-origin-file = File { $file }
prefs-viewer-origin-system = From the window's screen
prefs-viewer-origin-srgb = sRGB (no display profile known)
prefs-viewer-live-none = None
prefs-viewer-live-blur = Blur
prefs-viewer-live-shimmer = Shimmer
prefs-viewer-live-aurora = Aurora
prefs-viewer-live-embers = Embers
prefs-viewer-live-ridgelines = Ridgelines
prefs-viewer-quality-auto = Auto
prefs-viewer-quality-light = Light
prefs-viewer-quality-full = Full
prefs-viewer-rate-auto = Auto
prefs-viewer-rate-native = Native
prefs-viewer-accuracy-standard = Standard
prefs-viewer-accuracy-high = High

# $profile: the display profile's name (Display P3).
status-display-profile = Display profile: { $profile }
# $file: the chosen file's path; $error: why it cannot be used, in English for now.
status-display-profile-failed = Cannot use { $file }: { $error }

## Settings > Scan

prefs-scanning-group-new-documents = New documents
prefs-scanning-holder = Holder
prefs-scanning-detect = Detect the holder automatically
prefs-scanning-batch = Batch
    .info = { -app-name } reads the holder before each job. If the holder changed or is not in the scanner, the batch stops.
prefs-scanning-check-holder = Check the holder before each batch scan
prefs-scanning-photo-engine = Default photo engine
    .info = The conversion that new previews and scans start with. Automatic uses Print for negatives and { -flexcolor } for slides. You can change the conversion of each picture in Edit > Film.
prefs-scanning-photo-engine-automatic = Automatic
prefs-scanning-group-calibration = Calibration
prefs-scanning-every-scan = Every scan
    .info = When this is off, { -app-name } uses the last calibration again, as { -flexcolor } does.
prefs-scanning-cal-every = Calibrate before every scan
prefs-scanning-recalibrate-after-idle = Recalibrate after idle
prefs-scanning-3f-files = Serial number
    .info = When this is on, each new 3F scan contains the serial number. Settings and the statistics also show it in full. Exported images never contain the serial number.
prefs-scanning-serial = Include the scanner's serial number
prefs-scanning-group-simulator = Simulator
prefs-scanning-speed = Speed
prefs-scanning-group-negatives = Negatives
prefs-scanning-batch-fit = Batch fit
    .info = When this is off, { -app-name } fits all frames of a Print or Flat batch together as one roll, after the batch. If a preview of one picture has only one crop, its scan keeps the fit of the preview. When this is on, each scan gets its own fit. A roll fit that you made on the preview always applies.
prefs-scanning-fit-each-scan-alone = Fit each scan on its own
prefs-scanning-group-frame-detection = Frame detection
prefs-scanning-after-preview = After preview
    .info = { -app-name } crops each frame that it finds, ready to scan. If detection is not sure, the preview stays without crops and the status line tells you. Preview and Scan then stops after the preview.
prefs-scanning-detect-after-preview = Detect frames after each preview
prefs-scanning-keep-film-base = Keep film base
    .info = The film base to keep around each detected frame. A value below zero cuts into the picture.
prefs-scanning-skew = Skew
    .info = Skewed frames are straight in { -app-name } and in its exports. Save for { -flexcolor } keeps them skewed, because { -flexcolor } cannot store the angle.
prefs-scanning-straighten = Straighten skewed frames

## Settings > Connect: the scanner

prefs-scanner-group-statistics = Statistics
prefs-scanner-group-scanner = Scanner
prefs-scanner-model = Model
prefs-scanner-model-note = Connect a scanner or the simulator to see its details.
prefs-scanner-model-2 = Model
prefs-scanner-serial-number = Serial number
prefs-scanner-serial-number-note = Partly hidden. See Settings > Export > Serial number.
prefs-scanner-firmware = Firmware
prefs-scanner-connection = Connection
prefs-scanner-calibration = Calibration
prefs-scanner-scanner-counters = Scanner counters
prefs-scanner-holders = Holders
prefs-scanner-resolutions = Resolutions
prefs-scanner-group-maintenance = Maintenance
prefs-scanner-calibrations = Calibrations
prefs-scanner-problems = Problems
prefs-scanner-clean-every = Clean every
    .info = At the first limit that the scanner reaches, { -app-name } shows a reminder above the status bar. The reminder does not count previews. Imacon gives no interval for cleaning. Imacon recommends service after 25,000 scans or 12 months. If all scans go through a feeder, Imacon recommends service after 15,000 scans. For service, previews count as scans.
prefs-scanner-group-statistics-2 = Statistics
prefs-scanner-period = Period
prefs-scanner-simulator = Simulator
    .info = { -app-name } always records simulator passes and marks them. The statistics include them only when this is on.
prefs-scanner-stats-sim = Include the simulator
prefs-scanner-stats-empty-note = No records in this period.
prefs-scanner-scanning-time = Scanning time
prefs-scanner-passes = Passes
prefs-scanner-written = Written
prefs-scanner-per-frame = Per frame
prefs-scanner-breakdown = Breakdown
prefs-scanner-activity = Activity
prefs-scanner-activity-note = Scans dark, previews light.

## Settings > Export

prefs-output-size-by = Size by
    .info = { -app-name } never makes a small image larger.
prefs-output-long-edge = Long edge
prefs-output-long-edge-2 = Long edge
prefs-output-long-edge-3 = Long edge
prefs-output-resolution = Resolution
# $px: pixels on the long edge (6000); $ppi: whole pixels per inch (300).
prefs-output-resolution-note = { $px } pixels on the long edge, at { $ppi } ppi in the file.
prefs-output-group-files = Files
prefs-output-folder = Folder
prefs-output-3f-files = 3F files
    .info = Also writes the binary settings that { -flexcolor } versions before 4.x read. This applies only to 3F files that you save for { -flexcolor }.
prefs-output-max-compat = Maximum { -flexcolor } compatibility
prefs-output-open-scans = Open .fff and .3f
    .info = The application that opens a 3F scan (.fff or .3f) when you double-click it. On macOS and Linux, the button sets { -app-name }. On Windows, the button opens Windows Settings, where you select { -app-name }.
prefs-output-open-scans-button = Make { -app-name } the Default
# Windows: the button only opens Settings > Default apps, where the user selects the application.
prefs-output-open-scans-button-windows = Open Default Apps
prefs-output-open-scans-yes = { -app-name } opens .fff and .3f files.
prefs-output-open-scans-no = Another application opens .fff and .3f files.
prefs-output-open-scans-choose = In Windows Settings, select { -app-name } for .fff and for .3f.
# $error: the reason from the operating system.
prefs-output-open-scans-failed = { -app-name } cannot set the application for 3F scans: { $error }
prefs-output-group-file-names = File names
prefs-output-group-export = Export
prefs-output-format = Format
prefs-output-negatives = Negatives
    .info = Scan writes the raw negative, for you to invert in a raw editor. Linear positive writes the inversion of the Print or Flat conversion, before its tone curve. Slides always use Scan.
prefs-output-bit-depth = Bit depth
prefs-output-quality = Quality
prefs-output-8-bit-samples = 8-bit samples
    .info = Dither adds a fine fixed pattern. The pattern hides bands in smooth skies.
prefs-output-output-sharpening = Output sharpening
    .info = { -app-name } sharpens each export for its own size, after the resize. This sharpening is separate from the sharpening of the image.
prefs-output-tiff-compression = TIFF compression
prefs-output-compress = Compress exports (lossless Deflate)
prefs-output-location = Location
    .info = Every export gets the roll and frame details and the place names. GPS coordinates go into the export only when this is on.
prefs-output-gps = Write GPS coordinates
prefs-output-round-trip-editing = Round-trip editing
    .info = A TIFF, JPEG, PNG or WebP export holds a link to its scan and setting. An AVIF export gets the link in a small .xmp file next to it. Open a linked export in { -app-name } to get its scan back, then use Update Export to write it again. Exports that have a link keep it when you turn this off.
prefs-output-link-exports = Link exports to their scan
prefs-output-open-exports-in = Open exports in
    .info = File > Open in App uses this application. If After exporting is on, each finished export also opens in it.
prefs-output-after-exporting = After exporting
prefs-output-open-after-export = Open each export after it is written
prefs-output-group-credit = Credit
prefs-output-group-color = Exports
prefs-output-color-space = Color space
    .info = { -app-name } converts each export to this color space and attaches the profile. The { -flexcolor } conversion and all slides start from the scanner profile. Negatives on Print and Flat start from sRGB.
prefs-output-rgb-profile = RGB profile
prefs-output-gray-images = Gray images
prefs-output-gray-profile = Gray profile
prefs-output-scanner-profile = Scanner profile
    .info = This profile describes the colors that the scanner sees. The { -flexcolor } conversion and all slides use it. You can make a profile from a target scan, or select an ICC file.
prefs-output-make-profile = Make from Target Scan
prefs-output-make-profile-no-scan = Make from Target Scan (open the scan first)

## Settings > Application: performance

prefs-performance-group-profile = Performance
prefs-performance-profile = Profile
    .info = Auto selects Reduced on Intel with 8 GB or less, or with 4 cores or fewer. Reduced uses less memory and fewer cores. If you select a profile, it replaces all the settings below. If you change a setting below, the profile becomes Custom and keeps your change.
prefs-performance-group-what-it-sets = What the profile sets
prefs-performance-effects-quality = Effects quality
    .info = Reduced sets Light, which has no blurred glows and runs at 30 fps. The same setting is in Settings > View.
prefs-performance-scan-line = Scan line
    .info = Reduced turns off the glow.
prefs-performance-preview-color-accuracy = Preview color accuracy
    .info = Both profiles set Standard, which is faster. The same setting is in Settings > Color.

## Settings > Notifications

prefs-notifications-group-tell-me-when = Tell me when
prefs-notifications-batch = Batch
prefs-notifications-notify-done = A batch finishes
prefs-notifications-failure = Failure
prefs-notifications-notify-failed = A scan fails
prefs-notifications-stall = Stall
    .info = { -app-name } sends this notification after the time in Stalled after.
prefs-notifications-notify-stalled = The scanner makes no progress
prefs-notifications-stalled-after = Stalled after
prefs-notifications-disconnect = Disconnect
prefs-notifications-notify-disconnected = The scanner disconnects during a batch
prefs-notifications-holder = Holder
    .info = This notification works only when Settings > Scan checks the holder before each batch scan.
prefs-notifications-notify-holder = The holder changes during a batch
prefs-notifications-group-how = How
prefs-notifications-window = Window
prefs-notifications-notify-background = Only when { -app-name } is in the background
prefs-notifications-sound = Sound
prefs-notifications-notify-sound = Play the notification sound
prefs-notifications-when-a-batch-ends = When a batch ends
    .info = This sound plays also when the batch notification is off. When both are on, this sound replaces the sound of the notification.
prefs-notifications-finish-sound = Play a sound
prefs-notifications-dock-icon = Dock icon
prefs-notifications-notify-badge = Show the number of failed jobs
prefs-notifications-group-status = Status

## Settings > Export: credit

prefs-profiles-byline = Byline
    .info = If the roll has no photographer, { -app-name } writes this name as the photographer. The name goes into EXIF Artist, XMP creator and IPTC by-line.
prefs-profiles-copyright = Copyright
    .info = If the roll has no copyright notice, { -app-name } writes this text as the notice.
prefs-profiles-keywords = Keywords
    .info = Put commas between keywords. { -app-name } adds these keywords to the keywords of the roll and frame in every export.
prefs-scanning-sim-instant = Instant
prefs-scanning-idle-shorter = Shorter
prefs-scanning-idle-longer = Longer
# $minutes: whole minutes (10).
prefs-scanning-idle-minutes = { $minutes } min
prefs-performance-working = Working size
    .info = The size of the copy of each scan that the viewer develops, with its histogram and clipping. Drafts during a drag are half this size. 1600 px renders about 2 times faster. The change applies to scans that you open or scan after it.
prefs-performance-working-full = 2400 px
prefs-performance-working-reduced = 1600 px
prefs-performance-tiles = Zoom tiles
    .info = The number of full-resolution tiles to keep when you zoom in. Each tile uses about 1 MB. Full also renders the tiles next to the view before you pan.
prefs-performance-tiles-full = 96, ahead
prefs-performance-tiles-reduced = 32
prefs-performance-memory = Scan memory
    .info = The memory for the full pixels of open scans. Past this limit, saved scans that you viewed least recently release their pixels. { -app-name } reads the pixels from the file again when you show the scan. Held partial scans use this limit after the next start.
prefs-performance-memory-full = 1/8 of RAM
prefs-performance-memory-reduced = 1/16 of RAM
prefs-performance-threads = Threads
    .info = The workers that develop, export and finish scans. Half runs at background priority and leaves capacity for the window and the system.
prefs-performance-threads-full = All cores
prefs-performance-threads-reduced = Half, background
prefs-performance-live = Live scan
    .info = How often a scan in progress develops the new rows.
prefs-performance-live-full = 10 a second
prefs-performance-live-reduced = 4 a second
prefs-performance-animation = Animation
    .info = Full pulses the Scan button when a batch starts. On Apple silicon, Full also moves the live effects when another application is in front. Reduced keeps the glow still and stops the effects in the background.
prefs-performance-animation-full = Full
prefs-performance-animation-reduced = Reduced
prefs-performance-jpeg = JPEG
    .info = Optimized makes JPEG exports a few percent smaller, but keeps the full picture in memory, about 3 times its 8-bit size. Streamed uses less memory.
prefs-performance-jpeg-full = Optimized
prefs-performance-jpeg-reduced = Streamed
prefs-performance-profile-auto = Auto
prefs-performance-profile-full = Full
prefs-performance-profile-reduced = Reduced
prefs-performance-profile-custom = Custom
prefs-performance-apple-silicon = Apple silicon
prefs-performance-intel = Intel
# $gb: whole gigabytes of RAM (16).
prefs-performance-memory-gb = { $gb } GB
prefs-performance-memory-unknown = memory not known
# $chip: Apple silicon or Intel; $memory: prefs-performance-memory-*; $cores: CPU cores (10).
prefs-performance-machine = { $chip }, { $memory }, { $cores ->
    [one] { $cores } core
   *[other] { $cores } cores
}
# $auto: the profile Auto picks (Full); $machine: prefs-performance-machine.
prefs-performance-profile-note = Auto selects { $auto } on this computer ({ $machine }).
# Placeholders in the credit fields (Settings > Export).
prefs-output-byline-placeholder = Your name
prefs-output-copyright-placeholder = (c) 2026 Your name
prefs-output-keywords-placeholder = film, scan, 35mm
prefs-output-profile-custom = Custom
prefs-output-profile-none-chosen = None selected
prefs-output-choose-profile = Select profile...
prefs-output-forget-profile = Stop using this profile
# $profile: the output profile's name.
status-output-profile = Output profile: { $profile }
prefs-output-format-tiff-note = Lossless, any size.
prefs-output-format-jpeg-note = 8-bit, for sharing and the web. Maximum 65535 pixels on a side.
prefs-output-format-png-note = Lossless.
prefs-output-format-webp-note = 8-bit, for the web. Maximum 16383 pixels on a side. Gray images become RGB.
prefs-output-format-jxl-note = Quality 100 is lossless. Not all applications open JPEG XL.
prefs-output-format-avif-note = For the web. Always sRGB and RGB, whatever the color space. Slow to encode.
prefs-output-format-dng-note = Linear DNG with the scan data and the color matrices of the scanner profile. No resize, sharpening or conversion.
prefs-output-size-pixels = Pixels
prefs-output-size-percent = Percent
prefs-output-size-print = Print size
# $percent: whole number (50).
prefs-output-percent = { $percent }%
prefs-output-open-with = Open with
prefs-output-default-app = Default application
prefs-output-choose-app = Select application...
prefs-output-use-default-app = Use the default application
prefs-output-full-size = Full size
prefs-output-rounding-round = Round
prefs-output-rounding-dither = Dither
prefs-output-dng-scan = Scan
prefs-output-dng-positive = Linear positive
prefs-output-profile-approximate = { -app-name } cannot find the { -flexcolor } profile "Flextight X1 848 and 646". The { -flexcolor } conversion uses an approximate profile. For the real colors of the scanner, select the profile in your { -flexcolor } installation.
# $path: the profile file's path.
prefs-output-profile-user-copy = Your copy, in { $path }
prefs-output-profile-from = From { $path }
prefs-output-profile-rgb-note = With Custom, exports use this profile. AVIF is always sRGB. DNG is not converted.
prefs-output-profile-gray-note = With Custom, gray exports use this profile. Formats without gray use sRGB.
prefs-output-profile-installed = From { $path }. If the setting of a scan names another installed profile, the scan uses that profile.
prefs-output-choose-scanner-profile = Select scanner profile...
prefs-output-choose-folder = Select folder...
prefs-output-show-folder = Show in file browser
prefs-output-env-dir = FLEXDRUM_OUTPUT_DIR sets this folder. While it is set, a folder that you select here has no effect.
# $profile: the scanner (input) profile's name.
status-scanner-profile = Scanner profile: { $profile }

## Settings > Scanner care: statistics and maintenance

# $error: why the statistics database could not open, in English.
prefs-scanner-stats-unavailable = Statistics are not available: { $error }
prefs-scanner-stats-no-database = Statistics are not available: no database
# $model: the scanner model (Flextight 848).
prefs-scanner-model-simulated = { $model } (simulator)
prefs-scanner-not-reported = Not reported
prefs-scanner-unknown = Unknown
# $when: date and time (Dec 11 14:02).
prefs-scanner-calibration-measured = Measured { $when }
prefs-scanner-calibration-not-measured = Not measured on this connection
prefs-scanner-calibration-every-scan = Measured again before each scan.
# $minutes: whole minutes (10).
prefs-scanner-calibration-reused = Used again, as in { -flexcolor }. Measured again after { $minutes } min with no scan.
# $scanner: the scanner model (Flextight Photo).
prefs-scanner-counters-none = The { $scanner } does not have these counters.
prefs-scanner-counters-unavailable = Not available
# $error: the read error, in English.
prefs-scanner-counters-error = Cannot read the counters: { $error }
prefs-scanner-counters-reading = Reading...
prefs-scanner-counters-reading-note = Read when the scanner connects and when this pane opens.
# Holder counts. $film, $reflective, $custom: numbers of holders.
prefs-scanner-holders-show = Show list
prefs-scanner-holders-hide = Hide list
prefs-scanner-holders-count = { $film } film, { $reflective } reflective
prefs-scanner-holders-count-custom = { $film } film, { $reflective } reflective, { $custom } custom
# $low, $high: whole dpi (100, 8000).
prefs-scanner-resolution-range = { $low } to { $high } dpi
# $dpi: whole dpi (3200), the only resolution of a scanner whose lens does not move.
prefs-scanner-resolution-fixed = { $dpi } dpi
# $dpi: whole dpi (3200); $holder: the holder's name (35 mm strip).
prefs-scanner-resolution-note = Native { $dpi } dpi for the { $holder } holder. Higher with the zoom lens on a crop.

prefs-scanner-period-day = Today
prefs-scanner-period-week = 7 days
prefs-scanner-period-month = 30 days
prefs-scanner-period-all = All time
# A period at the end of a sentence, with its preposition (3 calibrations in the last 7 days).
prefs-scanner-period-day-lower = today
prefs-scanner-period-week-lower = in the last 7 days
prefs-scanner-period-month-lower = in the last 30 days
prefs-scanner-period-all-lower = in total
prefs-scanner-by-resolution = Resolution
prefs-scanner-by-film = Film
prefs-scanner-by-holder = Holder
prefs-scanner-by-stock = Stock
prefs-scanner-by-format = Format
prefs-scanner-by-scanner = Scanner

# Counts below come twice: $count (or $name) as a number to pick the plural, and
# $shown (or $name_shown) as the same number with thousands separators (1,204).
# $period: a prefs-scanner-period-*-lower text.
prefs-scanner-calibrations-in = { $count ->
    [one] { $shown } calibration { $period }
   *[other] { $shown } calibrations { $period }
}
prefs-scanner-none-recorded = None recorded
# $detail: what happened, in English (from the scanner session).
prefs-scanner-event-disconnect = Connection lost: { $detail }
prefs-scanner-event-focus = Focus warning: { $detail }
prefs-scanner-event-error = Error: { $detail }
# $reason: why the pass failed, in English.
prefs-scanner-failed-preview = Failed preview: { $reason }
prefs-scanner-failed-scan = Failed scan: { $reason }
prefs-scanner-no-reason = no reason given
prefs-scanner-problems-summary = { $failed ->
    [one] { $failed_shown } failed pass
   *[other] { $failed_shown } failed passes
}, { $lost ->
    [one] { $lost_shown } lost connection
   *[other] { $lost_shown } lost connections
}, { $errors ->
    [one] { $errors_shown } error
   *[other] { $errors_shown } errors
}, { $focus ->
    [one] { $focus_shown } focus warning
   *[other] { $focus_shown } focus warnings
} { $period }
# $date: date and time of the last cleaning or of the first record (Dec 11 14:02).
prefs-scanner-since-cleaning = { $scans ->
    [one] { $scans_shown } scan
   *[other] { $scans_shown } scans
} and { $days ->
    [one] { $days_shown } day
   *[other] { $days_shown } days
} since the last cleaning on { $date }.
prefs-scanner-since-stats-began = { $scans ->
    [one] { $scans_shown } scan
   *[other] { $scans_shown } scans
} and { $days ->
    [one] { $days_shown } day
   *[other] { $days_shown } days
} since the statistics started on { $date }.
prefs-scanner-no-scans-yet = No scans recorded.
# $status: one of the sentences above.
prefs-scanner-counting-simulator = { $status } The count includes simulator scans while the simulator is connected.
prefs-scanner-mark-cleaned = Mark Cleaned
prefs-scanner-clean-yearly = Every 12 Months, Like Service
prefs-scanner-less-often = Lower limit
prefs-scanner-more-often = Higher limit
# The cleaning interval. $count: scans or days.
prefs-scanner-clean-off-scans = Off (scans)
prefs-scanner-clean-off-days = Off (days)
prefs-scanner-clean-scans = { $count } scans
prefs-scanner-clean-days = { $count } days
# $previews, $scans: durations (1 h 20 min).
prefs-scanner-time-split = Previews { $previews }, scans { $scans }
prefs-scanner-passes-line = { $previews ->
    [one] { $previews_shown } preview
   *[other] { $previews_shown } previews
}, { $scans ->
    [one] { $scans_shown } scan
   *[other] { $scans_shown } scans
}, { $frames ->
    [one] { $frames_shown } frame
   *[other] { $frames_shown } frames
} saved
# $failed, $retried, $canceled: counts with separators.
prefs-scanner-passes-note = { $failed } failed, { $retried } retried, { $canceled } canceled. { $exports ->
    [one] { $exports_shown } file
   *[other] { $exports_shown } files
} exported
# $size: bytes written (12.4 GB); $megapixels: whole number.
prefs-scanner-written-line = { $size } in { $megapixels } megapixels
# $scans, $exports: sizes (12.4 GB).
prefs-scanner-written-split = Scans { $scans }, exports { $exports }
# $percent: one decimal (2.5).
prefs-scanner-failure-rate = { $percent }% of passes failed
prefs-scanner-col-scans = Scans
prefs-scanner-col-frames = Frames
prefs-scanner-col-per-frame = Per frame
prefs-scanner-col-mb-per-frame = MB/frame
# $count: exports, with separators.
prefs-scanner-exports-short = { $count } exp.
prefs-scanner-export-csv = Export CSV...
prefs-scanner-export-json = Export JSON...
prefs-scanner-reset = Reset...
prefs-scanner-reset-confirm = Reset all statistics
prefs-scanner-reset-confirm-note = Click again to delete all recorded passes and events. Cleanings stay.
prefs-scanner-export-note = Exports cover all periods. Only JSON contains calibrations, errors and lost connections. Serial numbers follow Settings > Export > Serial number.

## Library

# $time: the clock time (08:12).
library-when-today = Today { $time }
library-when-yesterday = Yesterday { $time }
status-library-relinked = Library: found { $count ->
    [one] { $count } moved file
   *[other] { $count } moved files
}
# $count: 3F files that were added because they are new in a folder of the library.
status-library-new-files = Library: { $count ->
    [one] { $count } new scan added
   *[other] { $count } new scans added
}
# $added and $moved: how many files, for example 3 and 2.
status-library-new-and-moved = Library: { $added } added, { $moved } moved or renamed
# $error: the library's own error text.
status-library-error = Library: { $error }
status-rating-set = { $count ->
    [one] Rating set to { $stars }.
   *[other] Rating of { $count } scans set to { $stars }.
}
status-rating-cleared = { $count ->
    [one] Rating removed.
   *[other] Rating of { $count } scans removed.
}
status-rating-not-in-library = This picture is not in the library, so it cannot have a rating.
status-flag-picked = { $count ->
    [one] Scan flagged.
   *[other] { $count } scans flagged.
}
status-flag-rejected = { $count ->
    [one] Scan rejected.
   *[other] { $count } scans rejected.
}
status-flag-cleared = { $count ->
    [one] Flag removed.
   *[other] Flags of { $count } scans removed.
}
status-survey-select = Select { $min } to { $max } scans to compare them side by side.
status-library-unavailable = The library is not available: { $error }
library-importing = Importing...
status-library-importing = Importing into the library...
# $file: the file name being read.
library-importing-file = Importing { $done } of { $total } { $file }
status-library-imported = Library: { $added } added, { $updated } updated, { $unchanged } unchanged, { $relinked } relinked, { $skipped } skipped
status-library-import-failed = Import failed: { $error }
# Confirm button of the folder picker for an import.
library-import-button = Import
library-relinking = Looking for moved files...
status-library-relinked-missing = Library: found { $count ->
    [one] { $count } moved file
   *[other] { $count } moved files
}, { $missing } still missing
status-library-relink-failed = Cannot find moved files: { $error }
# Confirm button of the folder picker for finding moved files.
library-search-here = Search Here
# Confirm button of the file picker for a missing file.
library-locate-button = Use This File
# $name: the file that the user selected.
status-library-located = Found { $name }
# $count: other missing files that were found with the file.
status-library-located-more = Found { $name } and { $count ->
    [one] { $count } more file
   *[other] { $count } more files
}
status-library-locate-different = { $name } is not the file of this scan. The picture in the file is different.
status-library-locate-taken = { $name } already belongs to a different scan in the library.
# $count: scans that the user removed from the library.
status-library-removed = { $count ->
    [one] { $count } scan removed from the library. The file stays on the disk.
   *[other] { $count } scans removed from the library. The files stay on the disk.
}
library-checking = Checking the archive...
library-backups-progress = Looking at backups: { $done } of { $total } { $file }
library-check-progress = Checking { $done } of { $total } { $file }
status-library-check-stopped = Archive check stopped after { $checked ->
    [one] { $checked } file
   *[other] { $checked } files
}. { $remaining } left
status-library-checked = Archive checked: { $ok ->
    [one] { $ok } file correct
   *[other] { $ok } files correct
}, { $problems ->
    [0] no problems
   *[other] { $problems } with problems
}{ $skipped ->
    [0] {""}
   *[other] , { $skipped } skipped
}
status-library-backups-looked = Search for backup copies complete
status-library-backups-stopped = Search for backup copies stopped before the end
status-library-backups-partly = Search for backup copies not complete
# $result: one of the archive messages above. $folders: paths, separated by commas.
status-library-backups-missing = { $result }. { $count ->
    [one] Backup folder not available: { $folders }
   *[other] Backup folders not available: { $folders }
}
status-library-check-failed = Archive check failed: { $error }
library-stopping = Stopping...
# Confirm button of the folder picker for a backup folder.
library-use-as-backup = Use as Backup
# The default name of a virtual copy; it is saved in the library.
library-copy-name = Copy { $n }
status-library-copy-made = Made virtual copy { $n }
status-library-file-missing = { $path } is missing. Use Find moved files or Locate in the Library.
library-opening = Opening { $name }...
status-library-opened = Opened { $name }
status-library-open-failed = Cannot open { $path }: { $error }
# The default name of a snapshot; it is saved in the library.
library-snapshot-name = Snapshot { $n }
status-library-snapshot-saved = Snapshot "{ $name }" saved
library-search-placeholder = Search rolls, stocks, captions
library-snapshot-placeholder = Snapshot name
# A history step that goes back to an earlier step or snapshot; $name is its name.
library-restore = Restore: { $name }
library-older-steps = { $count ->
    [one] { $count } older step
   *[other] { $count } older steps
}
library-snapshot = Snapshot
library-snapshot-tip = Keep this state under a name
library-virtual-copy = Virtual copy
library-virtual-copy-tip = A second set of edits for the same scan, with no copy of the file
library-not-opened = Cannot open the library: { $error }
library-title = Library
library-counts = { $scans ->
    [one] { $scans } scan
   *[other] { $scans } scans
} on { $rolls ->
    [one] { $rolls } roll
   *[other] { $rolls } rolls
}
library-missing-files = { $count ->
    [one] { $count } file missing
   *[other] { $count } files missing
}
library-import = Import...
library-import-tip = Add files or folders of 3F and TIFF scans. The files stay where they are.
# On Windows and Linux, where one button is for files and one for folders.
library-import-files-tip = Add 3F and TIFF scans. The files stay where they are.
library-import-folder-tip = Add folders of 3F and TIFF scans. The files stay where they are.
library-relink = Find moved files...
library-relink-tip = Find missing files by their content
library-rolls = Rolls
library-all-scans = All scans
library-film = Film
library-any = Any
library-film-stock = Film stock
library-rating = Rating
library-flag = Flag
library-flag-picked = Flagged
library-flag-rejected = Rejected
# A rating filter: this many stars or more.
library-rating-at-least = { $n }+
library-missing-only = Missing files only
# A filter: files that the archive check found missing, damaged or changed.
library-problems-only = Problems only
library-problems-only-tip = Files that are missing, damaged or changed outside Flexdrum
# The one line that the Library sidebar shows for the archive. Click it to see the details.
library-archive-no-files = Archive: no files
library-archive-not-checked = Archive: not checked
library-archive-partly = Archive: { $checked } of { $files } checked
library-archive-ok = Archive: { $ok } of { $files } OK
library-archive-problems = Archive: { $count ->
    [one] { $count } problem
   *[other] { $count } problems
}
# $oldest: a date and time ("Today 08:12" or "2026-12-18 08:12").
library-health-checked-oldest = { $verified } of { $files } files checked. Oldest check: { $oldest }.
library-health-checked = { $verified } of { $files } files checked.
library-health-last-run = Last full run: { $when }.
# $none, $one, $more: how many files have no, one, and two or more backup copies.
library-health-backups = Files with no backup copy: { $none }, one copy: { $one }, more: { $more }.
library-health-fine = No problems found.
library-health-problems = { $count ->
    [one] { $count } file has a problem:
   *[other] { $count } files have problems:
}
library-health-more = and { $count } more. To see all of them, click Problems only.
library-accept-tip = Accept the file as it is now. After that, { -app-name } cannot restore the old version from a backup.
library-restore-backup = Restore from Backup...
library-restore-tip = Replace this file with its backup copy
# The question of the sheet that opens before a restore.
library-restore-ask = Replace { $name } with its backup copy?
library-restore-copy = Backup copy
library-restore-kept = If the backup copy is damaged, your file does not change. The old file stays in the same folder, with ".before-restore" at the end of its name.
library-restore-run = Restore
library-restoring = Restoring { $name }...
# $kept: the new name of the file that was replaced.
status-library-restored = Restored { $name } from its backup copy. The old file is now { $kept }
status-library-restore-not-needed = { $name } is correct again. Flexdrum did not change it
status-library-restore-stopped = Restore stopped. { $name } did not change
status-library-restore-no-copy = Flexdrum found no good backup copy of { $name }. If the backup disk is not connected, connect it and try again.
status-library-restore-failed = Cannot restore { $name }: { $error }
status-library-restore-open = Close { $name } before you restore it
status-library-restore-in-use = Cannot restore { $name } now, because Flexdrum reads the file. Try again after a moment.
status-library-import-wait = A restore runs now. When it is complete, import the files again.
status-library-restore-wait = Flexdrum restores { $name } now. When the restore is complete, try again.
library-stop = Stop
library-check-all = Check all files
library-check-all-tip = Read all files again and compare them with the records
library-remove = Remove
library-add-backup = Add backup folder...
library-add-backup-tip = A folder with copies of the scans. Matching files count as backups.
library-sort-tip = The order of the scans in the Library and in the filmstrip
library-sort-roll = Roll and frame
library-sort-newest = Newest scan first
library-sort-oldest = Oldest scan first
library-sort-name = File name
library-sort-rating = Highest rating first
library-cells-smaller = Smaller thumbnails
library-cells-larger = Larger thumbnails
library-scan-count =
    { $count ->
        [one] { $count } scan
       *[other] { $count } scans
    }
library-no-match = No scans match.
library-badge-missing = MISSING
library-badge-copy = COPY
library-badge-picked = FLAGGED
library-badge-rejected = REJECTED
library-badge-stack =
    { $count ->
        [one] 1 COPY
       *[other] { $count } COPIES
    }
library-stack-count =
    { $count ->
        [one] The scan and 1 virtual copy
       *[other] The scan and { $count } virtual copies
    }
library-stack-unstack = Show in grid
library-stack-unstack-tip = Show the copies as separate scans in the grid until you restart { -app-name }.
library-stack-close = Close
# In the right-click menu of a scan in the Library.
library-menu-open-stack = Open Stack
library-menu-virtual-copy = Make Virtual Copy
library-menu-export = Export...
library-menu-remove = Remove from Library...
library-detail-hint = Click a scan to see its details. Double-click to open it.
# The scans shown side by side.
survey-title = { $count ->
    [one] Survey · { $count } scan
   *[other] Survey · { $count } scans
}
survey-keys = Click a scan, then press 1 to 5 to rate it, P to flag it or X to reject it.
survey-close = Close
survey-open = Survey { $count } scans
survey-open-tip = Show the selected scans side by side (N)
library-scan = Scan
library-field-roll = Roll
library-field-frame = Frame
library-field-camera = Camera
library-field-caption = Caption
library-field-engine = Conversion
library-field-size = Size
library-size = { $width } × { $height } px, { $dpi } dpi
library-field-shot = Shot
library-field-scanned = Scanned
library-field-edits = Edits
library-edits = { $count ->
    [one] { $count } step
   *[other] { $count } steps
}
library-field-file = File
library-copy-path = Copy Path
status-path-copied = The file path is on the clipboard.
library-field-verified = Verified
library-not-yet = not yet
library-field-backups = Backups
library-backup-copies =
    { $count ->
        [0] no verified copy
        [one] 1 verified copy
       *[other] { $count } verified copies
    }
library-file-missing = The file is missing.
library-locate = Locate...
library-locate-tip = Select the file at its new place. Flexdrum also finds the missing files that moved with it.
library-remove-from = Remove from library...
# $count: the selected scans.
library-remove-scans = { $count ->
    [one] Remove the selected scan from the library?
   *[other] Remove the { $count } selected scans from the library?
}
library-remove-scans-note = The files stay on the disk. The library deletes the edits, the ratings, the snapshots and the virtual copies. You cannot undo this step.
# The one line that the Library sidebar shows for the folders it follows. Click it to see them.
library-folders = Folders: { $count }
library-folders-note = New 3F files in these folders join the library automatically.
library-folder-remove-tip = The scans of this folder stay in the library. New files in the folder do not join.
library-open = Open
library-snapshots = Snapshots

## Exposure report

status-report-error = Exposure report: { $error }
# The suggested file name of the exported CSV; $roll is the roll's name.
report-csv-name = { $roll } exposure.csv
status-report-saved = Exposure report saved to { $path }
status-report-not-saved = Exposure report not saved: { $error }
report-button = Exposure report
report-button-tip = Shadow, mid and highlight density of each frame, and which frames are thin or dense
# Goes back from the report to the grid of scans.
report-back = Scans
report-title = Exposure report: { $roll }
report-export-csv = Export CSV...
report-measuring = Measuring the frames...
report-none = No report.
report-band-thin = thin
report-band-normal = normal shadows
report-band-dense = dense
# Densities are D (optical density) over the film base.
report-frame-tip = Frame { $frame }: shadow { $shadow }, mid { $mid }, highlight { $highlight } D over the base. Click to open.
report-axis-base = base
report-legend-highlights = Highlights (99th percentile)
report-legend-mid = Mid (median)
report-legend-shadows = Shadows (1st percentile)
report-legend-base = Frame's own film base
report-legend-note = D over the roll's film base, channel mean
report-chart = Density by frame
report-col-frame = Frame
report-col-shadow = Shadow
report-col-mid = Mid
report-col-highlight = Highlight
report-col-range = Range
report-col-band = Band
report-col-base = Base
report-col-clipped = Clipped
report-frames = Frames
report-base-from-rebate = from the rebate of { $count ->
    [one] { $count } frame
   *[other] { $count } frames
}
report-base-estimated = estimated from the clearest film
# $source: report-base-from-rebate or report-base-estimated.
report-base-note = Film base { $red } / { $green } / { $blue } D (R / G / B), { $source }. Shadows under { $thin } D are thin, and shadows over { $dense } D are dense.

## Export sheet

export-size-full = Full size
export-size-long = Long edge
export-size-short = Short edge
export-size-percent = Percent
export-size-fit = Fit in box
export-size-fit-tip = Set a width and a height. The picture fits in them and keeps its proportions.
export-summary-flexcolor = { $width } × { $height } px, { -flexcolor } 3F
export-summary-flexdrum = { $width } × { $height } px, { -app-name } 3F
export-summary-dng = { $width } × { $height } px, linear DNG
export-summary-linear-tiff = { $width } × { $height } px, linear TIFF 16-bit
# $format: a file format such as JPEG; $bits: 8 or 16.
export-summary = { $width } × { $height } px, { $format } { $bits }-bit
export-summary-lossless = { $width } × { $height } px, { $format } { $bits }-bit, lossless
export-summary-quality = { $width } × { $height } px, { $format } { $bits }-bit, quality { $quality }
export-too-large = { $format } can have at most { $max } pixels on a side. Make the size smaller.
export-group-start = Start from
export-group-edited = Edited image
export-group-raw = Raw
export-group-3f = 3F file
export-group-user = My presets
export-name-empty = Type a name.
export-name-builtin = A built-in preset has this name. Type a different name.
export-lossless = Lossless
# The first preset: the export choices in Settings > Export as they are.
export-preset-settings = Default (from Settings)
# The settings of the last export that used no saved preset as it is. Not a preset.
export-preset-last-used = Last used
export-preset-last-used-tip = The settings of the last export that was not a saved preset. To keep them, use Save as Preset.
export-preset-name = Preset name
export-preset-saved = Saved preset { $name }.
export-preset-deleted = Deleted preset { $name }.
export-badge-changed = CHANGED
export-revert = Revert
export-revert-tip = Go back to the saved preset.
export-revert-last-used-tip = Go back to the last used settings.
export-kind = Kind
export-3f-flexdrum = { -app-name } 3F
export-3f-flexcolor = { -flexcolor } 3F
export-3f-flexcolor-note = { -flexcolor } 4.8 can open this file.
export-3f-flexdrum-note = Keeps all { -app-name } settings.
export-3f-type = Type
export-raw-dng = DNG
export-raw-dng-tip = A linear DNG with the scanner's color matrices.
export-raw-tiff = Linear TIFF
export-raw-tiff-tip = A 16-bit linear TIFF, for tools that do not read DNG.
export-raw-note = { -app-name } inverts a negative into a linear positive. Slides are as scanned. No resize, sharpening or color conversion.
export-raw-negative-note = The negative as scanned, not inverted. Use this file in Negative Lab Pro or a raw editor.
export-file-type = File type
export-result = Result
# $size: such as "340 MB". The size of the pixels without compression. Compression makes the file smaller.
export-size-bound = File size: about { $size } without compression
# $folder: such as ~/Pictures/Flexdrum/2026-043; $file: such as 2026-043_03.tif
export-dest = To { $folder } as { $file }
# $count: how many files; $folder: such as ~/Pictures/Flexdrum/2026-043
export-dest-several = { $count } files to { $folder }
export-dest-change-several-tip = Set the folder for the files.
export-preset-tick-tip = Export with this preset too. Each preset writes its own file.
export-3f-alone = A 3F file is exported alone. Clear the checkboxes of the other presets first.
export-dest-change = Change...
export-dest-change-tip = Set the folder that the Save dialog opens in.
export-dest-prompt = Select a folder
export-cancel = Cancel
export-export = Export...
export-changed-not-saved = Changed, not saved
export-save = Save
export-save-preset = Save as Preset...
export-save-preset-tip = Keep these settings as a named preset.
export-delete-preset = Delete Preset
export-format = Format
export-bits = { $bits }-bit
export-bit-depth = Bit depth
export-quality = Quality
export-size = Size
export-sharpening = Sharpening
export-color-space = Color space
export-avif-srgb = AVIF is always sRGB.
export-space-settings = As in Settings

## Batch export

export-unlinked-note = exported without a link
status-batch-nothing = Nothing to export. Mark scans in the filmstrip first.
status-batch-reading =
    { $count ->
        [one] Reading { $count } scan to export...
       *[other] Reading { $count } scans to export...
    }
status-batch-exporting =
    { $count ->
        [one] Exporting { $count } file...
       *[other] Exporting { $count } files...
    }
status-exporting = Exporting { $name }...
status-exported = Exported { $path }
status-export-failed = Export of { $name } failed: { $error }
# A status line with a note added after it.
status-with-note = { $status }. { $note }
# $note: what happened to the source file, such as "source moved to the Trash: ...", in the same sentence.
status-with-source-note = { $status }, { $note }
status-batch-done-failed = Batch export complete, { $failed } failed. See the Log tab of the queue.
batch-start-and-move =
    { $sources ->
        [one] Export { $count }, then move { $sources } 3F file to the { $trash }
       *[other] Export { $count }, then move { $sources } 3F files to the { $trash }
    }
# $count: files to write, each document once for each selected preset.
batch-start =
    { $count ->
        [one] Export { $count } File
       *[other] Export { $count } Files
    }
# $names: up to four document names, with commas.
batch-documents =
    { $count ->
        [one] { $count } document: { $names }
       *[other] { $count } documents: { $names }
    }
batch-documents-more =
    { $count ->
        [one] { $count } document: { $names } and { $more } more
       *[other] { $count } documents: { $names } and { $more } more
    }
# The same for scans selected in the Library.
batch-scans =
    { $count ->
        [one] { $count } scan: { $names }
       *[other] { $count } scans: { $names }
    }
batch-scans-more =
    { $count ->
        [one] { $count } scan: { $names } and { $more } more
       *[other] { $count } scans: { $names } and { $more } more
    }
# $preset: what the preset writes; $suffix: the end of the file names.
batch-preset-suffix = { $preset }. File names end in { $suffix }
# One line for each preset when more than one is selected. $name: the preset; $what: what it writes.
batch-preset-line = { $name }: { $what }
batch-where = To { $folder }, with names from the file name preset for exports (Settings > Export).
batch-move-sources = Move each source 3F to the { $trash } after its exports are checked
batch-no-sources = No document in this batch has a 3F file on disk.
batch-move-note = { $sources } of { $count } documents have a 3F. If an export fails, its 3F stays. The { $trash } keeps the 3F files until you empty it.
batch-move-note-unlinked = { $note } These exports have no link to their 3F.
batch-move-off = The 3F files stay where they are.

## Save and LUT export

lut-exporting = Exporting look as LUT...
# Delta E: the color difference between the LUT and the app's own render.
status-lut-exported = Exported the look LUT { $file } with its input { $input } (Delta E to the { -app-name } render: mean { $mean }, max { $max })
status-lut-failed = LUT export failed: { $error }
status-saved = Saved { $path }
status-save-failed = Save failed: { $error }
# Confirm button of the output folder picker.
output-choose = Select
status-output-dir = New scans go to { $folder }

## Paste, close and disk space sheets

# $groups: the groups of adjustments pasted, such as "tone, color".
status-pasted = Pasted { $groups } to { $changed ->
    [one] { $changed } document
   *[other] { $changed } documents
}
status-pasted-skipped = Pasted { $groups } to { $changed ->
    [one] { $changed } document
   *[other] { $changed } documents
}. Crops not changed on { $skipped } with a different frame size (see Paste Adjustments Selectively)
paste-intro = Adjustments of { $from }, to { $count ->
    [one] { $count } selected document
   *[other] { $count } selected documents
}.
paste-any-frame = Paste crops to frames of a different size
paste-any-frame-note = Crops go only from a preview to other previews. Orientation goes between previews, or between scans.
paste-apply = Paste
# A list of names with how many more are not shown.
names-and-more = { $names } and { $more } more
close-unsaved = { $total ->
    [one] This document has changes that are not saved. If you close it, the changes are lost.
   *[other] { $count } of { $total } documents { $count ->
        [one] has
       *[other] have
    } changes that are not saved. If you close them, the changes are lost.
}
close-not-saved = { $count ->
    [one] A scan could not be saved. If you close it, you lose the scan. To save it to a different folder, select Keep Open, then use Save As 3F.
   *[other] { $count } scans could not be saved. If you close them, you lose the scans. To save them to a different folder, select Keep Open, then use Save As 3F for each one.
}
close-keep-open = Keep Open
close-discard = Close Without Saving
status-disk-short = Not enough disk space: about { $need } necessary, { $free } free
disk-scan-anyway = Scan Anyway
disk-export-anyway = Export Anyway
# $what: "scan" or "export". $need, $free and $spare are sizes such as "1.2 GB".
disk-short = { $what ->
        [scan] This scan
       *[export] This export
    } writes about { $need }. The disk of { $folder } has { $free } free. We recommend that { $spare } stays free after that. If the disk becomes full, the output is incomplete.
# $what: scan, or export for an export or a batch of exports.
disk-short-help = { $what ->
    [scan] Make some space free, select a different output folder (Settings > Export), or scan fewer crops or at a lower resolution.
   *[export] Make some space free, or export to a different disk.
}
status-disk-canceled = Canceled. Not enough disk space.

## Linked exports (round trip)

status-export-error = Export failed: { $error }
status-roundtrip-no-link = This document has no linked export. Export it, or open an export.
status-roundtrip-checking = Checking { $name }...
status-roundtrip-gone = The linked export is not there. Export again.
status-roundtrip-paused = Update stopped. Possibly another application changed the export.
status-roundtrip-updating = Updating { $name }...
status-roundtrip-updated = Updated { $name } ({ $width } × { $height } px)
status-roundtrip-update-failed = Update failed: { $error }
status-roundtrip-unlinked = Unlinked the export
status-roundtrip-opening = Opening the source of { $name }...
# Why the source scan of an export cannot be opened.
roundtrip-why-offline = { $name } is in the library, but its file is missing
roundtrip-why-missing = it is not in the library and not at its recorded path
status-roundtrip-source-missing = The source scan of { $name } is not available
# A history step: the setting an export was made with.
roundtrip-step = From export { $name }
# $setting: what happened to the scan's setting.
status-roundtrip-opened = Opened { $name } from { $export }. { $setting ->
        [loaded] Its setting is loaded.
        [same] The scan already has its setting.
       *[too-large] Its setting was too large for the file, so the scan keeps its own setting.
    }
# Confirm button of the file picker that points to a source scan.
roundtrip-use-scan = Use This Scan
roundtrip-edited-outside = Another application changed the picture in { $name }. If you update the export, those changes are lost. Keywords, ratings and other metadata stay.
roundtrip-unknown-writer = { -app-name } has no record that it wrote { $name } on this computer. If another application changed the picture, an update removes those changes. Keywords, ratings and other metadata stay.
roundtrip-replace-anyway = Replace Anyway
roundtrip-update-anyway = Update Anyway
roundtrip-save-new = Save as New File...
# Added after a file path: the start of the file's content hash.
roundtrip-content-hash = { " " }(content { $hash }...)
roundtrip-source-missing = { $name } comes from a scan that is not available: { $why }.
roundtrip-source-missing-help = If the scan is on a drive that is not connected, connect the drive and open the export again. After Find Moved Files, also open the export again.
roundtrip-find-moved = Find Moved Files...
roundtrip-locate = Locate Scan...
# $name: the file that the user selected. $export: the file name of the export.
status-roundtrip-other-scan = { $name } is not the recorded scan of { $export }
roundtrip-other-scan = { $name } is not the file that { $export } comes from. It can be a different scan, or the same scan with settings that were saved later.
roundtrip-different-scan = { $name } is a different scan from the one that { $export } comes from.
roundtrip-other-scan-help = If you use a different scan, Update Export replaces the picture in the export with that scan.
roundtrip-use-anyway = Use Anyway
roundtrip-unlink-tip = Stop the link to this export. The file stays on the disk.
roundtrip-linked-note = { $format } export. Update Export renders this scan again into the file and keeps its keywords and ratings.

## Scanner firmware

firmware-damaged = The stored firmware is damaged ({ $error }). Import it again.
status-firmware-needed = Import the scanner firmware from { -flexcolor } first.
firmware-starting = Starting
# $status: the firmware set's state, such as "Verified".
status-firmware = Scanner firmware: { $status }
status-firmware-imported = Scanner firmware imported
# $step: what the import is doing now.
firmware-step = { $step }...
# $scanner: the scanners the firmware is for (Flextight 848, Flextight X1). $files: the firmware files and their versions.
firmware-installed = { $scanner } firmware, { $status }: { $files }
# $scanner: the scanners with no firmware (Flextight Photo). $files: the files they need (microcod.dtp).
firmware-missing = No firmware for { $scanner }. Import { $files }.
# $scanners: scanners that are not selected, but whose firmware is stored too (Flextight Photo).
firmware-other-scanners = Also imported: the firmware for { $scanners }.
firmware-all-scanners = Also imported: the firmware for all other Flextight scanners.
# $source: the download or folder the firmware came from.
firmware-from = From { $source }
firmware-open-downloads = Open Hasselblad Downloads
firmware-intro = A Flextight needs its firmware from { -flexcolor }, the Hasselblad software. { -app-name } does not include the firmware. The import copies only the firmware to this computer, for all scanners at the same time.
firmware-download = Download { -flexcolor }
firmware-download-note = The Mac download and the Windows download both work on all computers.
firmware-import = Import the download
firmware-import-note = Select the downloaded .zip as it is, the installer (.exe or .mpkg), or an installed { -flexcolor }.app or { -flexcolor } folder.
firmware-import-again = Import Again...
firmware-choose-installer = Select installer...
# Beside "Select installer...", on Windows and Linux.
firmware-choose-folder = Select folder...
firmware-simulator-note = No scanner? The simulator works without firmware.
firmware-use-simulator = Use simulator
firmware-done = Done
firmware-later = Later
firmware-reimport = Import Again...
prefs-firmware-group = Scanner firmware
    .info = A real scanner needs the firmware to connect. The simulator works without firmware. { -app-name } copies the firmware from your own { -flexcolor } download and never includes it.

## The scanners the person plans to use (the welcome guide and Settings > Connect)

scanner-models-group-numbered = Numbered models and X series
scanner-models-group-older = Photo, Precision and Progression
scanner-models-tested = Tested
scanner-models-untested = Not tested on a real scanner yet
# Below a scanner that is plugged in and turned on.
scanner-models-found = Found on this computer
scanner-models-planned = { -app-name } cannot scan with it yet
# $count: how many scanners. $names: their names, such as "Flextight X5, Flextight 949".
scanner-models-warning = { $count ->
    [one] { $names } is not tested on a real scanner yet, so some functions can fail. Tell us how it works for you.
   *[other] These scanners are not tested on a real scanner yet, so some functions can fail: { $names }. Tell us how they work for you.
}
prefs-scanners-group = Your scanners
prefs-scanners-models = Models
    .info = { -app-name } shows the correct holders and resolutions for the scanners that you select here, and makes sure that it has their firmware. When it finds a scanner on this computer, it selects that scanner for you. Until you connect a scanner, the holders and resolutions are for the first one that you selected. If you connect another scanner, { -app-name } adds it to the list. One scanner always stays selected. The note below each name tells you if { -app-name } can scan with it.
prefs-scanners-select = Select each scanner that you plan to use.

## Welcome guide (one question at a time)

# $step: 1 to 8. $steps: 8 with a scanner, 5 with no scanner. $name: the question, by its key.
setup-kicker = Step { $step } of { $steps } · { $name ->
    [connection] Connection
    [scanners] Scanners
    [firmware] Firmware
    [pairing] Pairing
    [sharing] Sharing
    [output] Output
    [extras] Downloads
    [appearance] Appearance
    [logging] Log
   *[files] Files
}
setup-kicker-done = Done
setup-kicker-notice = Before you start
setup-notice-title = { -app-name } is beta software.
setup-notice-beta = Not finished
    .note = { -app-name } can have errors, and parts of it can change. Keep a copy of files that you cannot replace.
setup-notice-unofficial = Not official software
    .note = { -app-name } is an independent project. Hasselblad did not make or approve it.
setup-notice-risk = No warranty
    .note = As far as the law permits, the people who make { -app-name } are not responsible for damage to your scanner, film, files or computer.
setup-notice-report = If you find a problem, report it on GitHub.
setup-notice-issues = Open GitHub Issues
setup-agree-beta = I agree that { -app-name } is beta software and is not official.
setup-agree-risk = I agree that I use { -app-name } at my own risk.
setup-status = Status
setup-again-note = Help > Welcome Guide opens this again.
setup-back = Back
setup-skip = Skip
setup-skip-note = You can do this later in Settings.
setup-continue = Continue
setup-connection-title = Where is your Flextight?
setup-choice-local = On This Computer
    .note = Connected by FireWire or SCSI.
setup-choice-share = On This Computer, for Others
    .note = I scan from another computer on my network.
setup-choice-network = On Another Computer
    .note = That computer shares its scanner.
setup-choice-none = No Scanner Now
    .note = Open files or use the simulator.
setup-scanners-title = Which Flextight do you have?
setup-scanners-body = Select each scanner that you plan to use. If a scanner is connected and turned on, { -app-name } selects it for you. { -app-name } then uses the correct firmware and shows the correct holders and resolutions.
setup-fw-title = Add the scanner firmware.
setup-fw-body = The scanner needs firmware from Hasselblad { -flexcolor }. Select the { -flexcolor } .zip file or installer, for Mac or Windows. { -app-name } copies the firmware for all scanners from it and checks each file.
setup-fw-body-network = The scanner host needs firmware from Hasselblad { -flexcolor }. Select the { -flexcolor } .zip file or installer, for Mac or Windows. { -app-name } checks the files and sends them to the host.
setup-fw-select = Select file...
setup-fw-host-not-connected = Pair with the scanner host first. Then { -app-name } can send the firmware to it.
setup-fw-host-idle = { -app-name } is not connected to the scanner host.
setup-fw-host-connecting = { -app-name } connects to the scanner host...
# $why: a sentence without its period, such as "Cannot connect: the host has no scanner".
setup-fw-host-failed = { $why }. Turn on the scanner on that computer, then click Connect Again. { -app-name } then finds the model.
setup-fw-host-again = Connect Again
# $step: what the import does now.
setup-busy-firmware = { -app-name } reads the installer: { $step }...
setup-busy-pairing = { -app-name } waits for the host...
setup-busy-sending = { -app-name } sends the firmware to the host...
setup-busy-files = { -app-name } changes the file setting...
# $name: the scanner, such as "Imacon Flextight 848".
setup-scanner-connected = Connected: { $name }
setup-scanner-none =
    { -app-name } found no scanner.
    Turn on the scanner, then click Find Scanners.
setup-connect = Connect
setup-share-title = Share your scanner.
setup-share-body = Other computers on your network can then scan with it. On the other computer, install { -app-name }, and select On Another Computer in its Welcome Guide.
setup-pair-title = Which computer has the scanner?
setup-pair-body = Select the computer, then type the code that it shows.
setup-pair-none-found = { -app-name } found no scanner host on this network. On that computer, open Settings > Connect in { -app-name } and turn on Share this scanner.
setup-output-title = Where do your scans go?
setup-output-body = { -app-name } saves scans and exports in this folder.
setup-folder-change = Change...
setup-folder-use = Use This Folder
setup-files-title = Open .fff and .3f files in { -app-name }?
setup-files-body = Then a double-click on a scan opens it in { -app-name }.
setup-files-body-windows = In Windows, you set this in Default Apps. Select { -app-name } there for .fff and for .3f.
setup-files-no = Not Now
setup-extras-title = Machine learning tools: dedusting and image rotation
setup-extras-body = These downloads are optional. They work on this computer and send nothing. You can always download or remove them in Settings > Application.
setup-extras-dust = Finds hairs and lint on negatives that the other detectors can miss. 12 MB.
setup-extras-rotate = Turns new scans upright. 77 MB.
setup-look-title = How do you want { -app-name } to look?
setup-look-body = The preview and the window show each change.
setup-look-theme-note = System uses Dark or Light, as your computer does.
# $effect: the selected effect (Aurora or Embers); $light: the effect shown in its place.
setup-look-effect-light = { $effect } needs full effects. This computer shows { $light } in its place.
setup-log-title = Debug logging: help improve { -app-name }
setup-log-body = The log is a file on this computer, and { -app-name } does not send it. If you find a problem, you can add the log to your report. It helps us find the cause.
# $count: how many scanners. $names: their names, such as "Flextight X5, Flextight 949".
setup-log-unproven = { $count ->
    [one] { $names } is not tested on a real scanner yet. Turn on the scanner log before you use it.
   *[other] These scanners are not tested on a real scanner yet: { $names }. Turn on the scanner log before you use them.
}
setup-log-unknown = If your scanner is not tested yet, turn on the scanner log before you use it.
setup-log-proven = Your scanner is tested. The log can stay as it is.
setup-log-turn-on = Turn On the Scanner Log
setup-log-is-on = The scanner log is on. To report a problem, use Save Diagnostics Bundle in Settings > Developer.
setup-done-title = Ready to scan.
setup-done-title-files = Ready to open files.
setup-done-scanner = Put a holder in the scanner and make a preview.
setup-done-no-scanner = Open a 3F or TIFF file. You can connect a scanner from the toolbar at any time.
setup-notify = Notify me when a batch ends
setup-preview = Make a Preview
setup-open-file = Open a File
setup-simulator = Try the Simulator
setup-fact-firmware = Firmware
# $status: the firmware set's state, such as "Verified".
setup-fact-firmware-ok = { $status }
setup-fact-firmware-not-needed = Not necessary for files
setup-fact-models = Your scanners
setup-fact-scanner = Scanner
# $name: the simulated scanner's name.
setup-fact-scanner-simulator = { $name } (simulator)
setup-fact-scanner-none = None
setup-fact-scanner-not-connected = Not connected
setup-fact-output = Output folder
setup-fact-files = .fff and .3f files
setup-fact-files-ok = Open in { -app-name }
setup-fact-files-not-now = Not now
setup-fact-not-set = Not set
# The scanner host tells its scanner's model when it connects.
setup-fact-models-host = From the scanner host
setup-fact-log-scanner = Scanner commands
setup-fact-log-short = No scanner commands
setup-fact-look = Appearance
# $theme: the theme's name; $style: Flat or Rich.
setup-fact-look-ok = { $theme }, { $style }
prefs-welcome-guide = Welcome guide
    .info = The welcome guide asks for the scanner, its connection and firmware, the output folder and the application for 3F files, one question at a time.
prefs-welcome-guide-button = Open Welcome Guide

## Scanner firmware on a scanner host

firmware-host-step = Send to the scanner host
firmware-host-note = { -app-name } sends the firmware from this computer. The host checks the firmware before it keeps it.
firmware-host-note-done = This step is complete. To replace the firmware, run flexctl firmware import on the scanner host.
firmware-host-note-refuses = The scanner host does not accept firmware from this application. On the scanner host, import the firmware with flexctl firmware import.
firmware-send-to-host = Send to Host
firmware-sending = Sending firmware...
# $status: the firmware set's state on the host, such as "Verified".
status-firmware-sent = The scanner host has the firmware: { $status }
# $error: why the host did not keep the firmware.
firmware-host-refused = The scanner host did not keep the firmware: { $error }
status-host-firmware-needed = The scanner host has no scanner firmware. Send the firmware from this computer.
# $scanner: the scanner on the host (Flextight 848). $files: the firmware files and their versions on the scanner host.
firmware-host-installed = Scanner host: { $scanner } firmware, { $status }: { $files }
firmware-host-none = The scanner host has no firmware.
prefs-host-firmware = Scanner host firmware

## File name presets

# The default name of a new file name preset; it is saved in Settings.
names-new-preset-name = New preset
status-names-deleted = Deleted the name preset "{ $name }"
status-names-skipped = Not exported: { $path } exists, and the preset "{ $preset }" skips existing files
names-same-as-above = same name as above, gets a number
names-next-scans = Next scans
names-selected-document = Selected document
# $vars: template variables in braces; $first: the first variable's name, without braces.
names-no-value = No value for { $vars }, so it stays empty. Give a fallback, for example {"{"}{ $first }|none{"}"}.
names-tag-scans = scans
names-tag-exports = exports
# A preset name with what it is used for, such as "FlexColor (scans, exports)".
names-preset-tags = { $name } ({ $tags })
names-new = New
names-new-tip = A new preset from the template of this preset
names-duplicate = Duplicate
names-duplicate-tip = Copy this preset to edit it
names-delete = Delete
names-delete-tip = Delete this preset
names-use-scans = Use for scans
names-use-scans-tip = Batch scans get their names from this preset
names-use-exports = Use for exports
names-use-exports-tip = Exports and Save As get their names from this preset
names-built-in = You cannot change a built-in preset. Duplicate it to edit the copy.
names-preview-empty = Select a preview or a scan to see its file name here.
# Keep the variables in braces as they are.
names-template-note = Put variables in braces. {"{"}seq:4{"}"} writes 42 as 0042. {"{"}date:%Y%m%d{"}"} formats a date. {"{"}stock|none{"}"} gives a fallback. A / makes a subfolder.
names-hide-vars = Hide variables
names-all-vars = All variables
names-overwrite-confirm = With this preset, a scan or an export replaces a file that has the same name and does not ask first.
names-replace-files = Replace files
names-conflict-counter = The existing file stays. The new file gets a number: "name 2".
names-conflict-skip = The existing file stays. { -app-name } skips the scan or the export.
names-conflict-overwrite = The new file replaces the existing file, but never a file that is open in { -app-name }.
names-seq-note = The next {"{"}seq{"}"}. {"{"}roll_seq{"}"} and {"{"}day_seq{"}"} count for each roll and each day. A counter goes up only when a file is written.
names-presets = Presets
names-name = Name
names-template = Template
names-if-exists = If the file exists
names-next-number = Next number
names-exists-counter = exists: the new file gets a number
names-exists-skip = exists: skipped
names-exists-overwrite = exists: replaced

## Holder editor

# $name: the aperture's name; $width and $length in millimeters.
holder-aperture-label = { $name }  { $width } × { $length } mm
holder-code-invalid = The code is not saved. Type a hex number from 1000 to 4FFF.
holder-overlap = { $first } and { $second } overlap by { $mm } mm
# $pairs: one or more holder-overlap lines, with a period between them.
holder-overlap-note = { $pairs }. Split frames overlap, so no film between them is lost.
holder-deleted = This holder was deleted.
holder-aperture-row = at { $offset } mm, { $width } × { $length }
holder-custom = CUSTOM HOLDER
holder-name = Name
holder-code = Code
# Short for hexadecimal, after the holder code field.
holder-hex = hex
holder-code-note = For automatic detection, type the code on the holder. If the code is empty, select this holder manually.
holder-base-free = Based on { $frame }. Any width up to { $max } mm.
holder-base-fixed = Based on { $frame }, which has a fixed width.
holder-base-unknown = Unknown base frame.
holder-list-under = LIST UNDER
holder-show-backdrop = Show preview behind apertures
holder-no-backdrop = No preview. Put the holder in the scanner and click Preview.
holder-apertures = APERTURES
holder-add = Add
holder-no-room = No space for another aperture of this length.
holder-split = Split into { $n }
holder-split-tip = Divide this aperture into equal frames that overlap a little
holder-selected = SELECTED APERTURE
holder-offset = Offset
holder-width = Width
holder-length = Length
holder-drag-note = Drag the aperture in the drawing to move it. Drag its bottom edge to change its length.
holder-dismiss = Close
holder-preview-aperture = Preview this aperture
holder-delete = Delete holder

## Holder and frame list

holder-frame-dpi = { $dpi } dpi
holder-edit = Edit holder
holder-custom-group = Custom holders
holder-custom-empty = Your holders and frames show with the standard ones, under the format that you select.
holder-new = New from selected
holder-new-tip = Start a custom holder from the size and position of the selected frame
holder-import = Import { -flexcolor }...
holder-import-tip = Import custom frames and holders from the { -flexcolor } file "FlexColor Frame Preferences.xml"
# $detected: what holder detection found, such as "Holder: 35 mm strip".
holder-note-detected = { $detected }. Preview reads the holder again.
holder-note-auto = Preview reads the code of the holder and selects the frame.
holder-note-manual = Preview uses { $frame }, as selected below.
# $scanner: the scanner model (Flextight Photo).
holder-note-no-code = The { $scanner } does not read the holder. Select the frame below.
holder-title = Holder
holder-auto = Detect holder automatically
holder-pill = Holder: { $frame }
holder-pill-auto = Holder: { $frame } (auto)

## Viewer

status-crop-landscape = Crop orientation: landscape
status-crop-portrait = Crop orientation: portrait
# $undo: the Undo shortcut, or the word Undo when it has none.
status-crop-removed = Crop removed ({ $undo } brings it back)
# $size: centimeters.
status-crop-too-small = A crop must be at least { $size } { $unit } across.
status-crop-scan = Drag on the scan to crop it. The file keeps the full scan.
# After Done. With a change that is not saved yet, with a saved crop, and without a crop.
status-crop-scan-done = Save the file to keep the crop.
status-crop-scan-shown = The viewer shows the crop.
status-crop-scan-none = The scan has no crop.
# The Crop button of the viewer's bar in Edit.
viewer-crop-scan = Crop this scan
viewer-crop-aspect = Aspect ratio of the crop
viewer-crop-done = Done
viewer-crop-done-tip = Accept the crop
viewer-scan-job = Scan { $job }
viewer-scanning = Scanning { $name }
viewer-after = After
viewer-crop-rotate-left = Rotate this crop's scan left
viewer-crop-rotate-right = Rotate this crop's scan right
viewer-crop-flip = Flip this crop's scan left to right
viewer-rendering = Rendering...
viewer-loading-full = The full picture loads. Until then, you see a smaller one.
viewer-loading-failed = Cannot read the full scan: { $error }. You see the small preview stored in the file. If a new try does not help, close the scan and open it again.
viewer-loading-retry = Cannot load the full scan. Try again
viewer-preview-rotate-left = Rotate preview left
viewer-preview-rotate-right = Rotate preview right
viewer-preview-flip = Flip preview left to right
viewer-image-rotate-left = Rotate image left
viewer-image-rotate-right = Rotate image right
viewer-image-flip = Flip image left to right
viewer-zoom-out = Zoom out
# $key: the zoom in shortcut; $modifier: Cmd or Ctrl.
viewer-zoom-in = Zoom in ({ $key }, or { $modifier } + scroll)
viewer-zoom-fit = Fit
viewer-zoom-fit-tip = Fit to view
# The button that shows the picture at its own pixels.
viewer-zoom-actual = 100%
viewer-zoom-actual-tip = Actual pixels
viewer-compare = Before / after (\)
viewer-clip-shadows = Show clipped shadows in blue (J: both)
viewer-clip-highlights = Show clipped highlights in red (J: both)
# The button at the end of the viewer's bar. It opens a menu of more view tools.
viewer-more = More view tools
# The switch in the viewer's bar for a preview of a film strip: "Strip", then two options.
viewer-strip = Strip
viewer-strip-vertical = Vertical
viewer-strip-horizontal = Horizontal
viewer-strip-tip = Show the strip from top to bottom, or from left to right. The crops and the files do not change.
viewer-focus-map = Focus map
viewer-grid = Grid
viewer-histogram = Histogram
viewer-densitometer = Densitometer
viewer-no-scanner = No scanner connected
viewer-no-scanner-hint = Connect a Flextight, or open a 3F or TIFF file.
# Edit with no picture open.
viewer-no-picture = No picture open
viewer-no-picture-hint = Select a scan in the Library, or open a 3F or TIFF file.
viewer-go-to-library = Go to Library
viewer-working = Working...
viewer-no-holder-hint = Put a holder in the scanner, then click Preview. To use a different frame, turn off detection in the Holder menu and select the frame.
viewer-ready = { $scanner } ready
viewer-ready-hint = Make a preview of { $frame }. Then drag on the preview to add crops.
viewer-preview-without-detection = Preview { $frame } without detection
viewer-open = Open...
viewer-before-saved = Saved
viewer-before-defaults = Defaults
viewer-before-reference = Reference
viewer-before = Before
viewer-hist-output = Output
viewer-hist-open = Show the full histogram
viewer-hist-raw = Raw
viewer-hist-linear-saturated = Linear scan data, saturated
viewer-hist-linear = Linear scan data
viewer-hist-shadows-clipped = Shadows { $percent }%
viewer-hist-shadows = Shadows
viewer-hist-highlights-clipped = Highlights { $percent }%
viewer-hist-highlights = Highlights

## Levels and curves

# What Auto corrects on: a crop, or the whole image.
tone-auto-crop = crop { $crop }
tone-auto-scan-crop = the crop
tone-auto-whole = the whole image
status-auto-corrected = Auto corrected on { $what }.
status-auto-own-fit = Auto corrected on { $what }. This picture now has its own fit. To go back to the fit of the roll, select Use roll fit.
status-auto-unchanged = Auto on { $what }: the picture already has the automatic fit.
status-pick-shadow = Click the darkest point. That point becomes black.
status-pick-highlight = Click the lightest point. That point becomes white.
status-pick-curve = Click the picture to mark its tone on the curve.
status-bend-curve = Drag up or down on the picture to move the curve at that tone. Press Esc to stop.
status-pick-hue = Click a color in the picture to correct its hue.
status-tone-marked = Tone { $value } of 255 marked on the curve.
# $hue: a color name such as Red.
status-hue-picked = { $hue } sampled. Its sliders correct this color.
status-shadow-picked = Shadow set from the sampled point.
status-highlight-picked = Highlight set from the sampled point.
status-pick-unchanged = The sampled point does not change the levels.
status-neutral-picked = Neutral point set on the sampled area.
status-neutral-unchanged = The sampled area is already the neutral point.
status-curve-full = A curve has a maximum of { $max } points.
status-curve-outside = The marked tone is not between the black point and the white point
levels-help = The histogram shows the tones before the levels, from 0 to 255. Drag the handles below it, or double-click a handle to reset it. Shadow becomes black and Highlight becomes white. Midtone makes the tones between them lighter or darker. The curves then change the result. With { -flexcolor }, Auto sets Shadow and Highlight from the histogram of the selected crop. On positives, Enhanced shadow detail removes the color from noise near black. On negatives, it makes the inversion wider.
levels-apply = Levels and midtone
levels-rgb = RGB
levels-red = Red
levels-green = Green
levels-blue = Blue
levels-pick-black = Black
levels-pick-black-tip = Click the darkest point to make it black. Hold Alt to set each channel separately.
levels-pick-gray = Gray
levels-pick-gray-tip = Click a gray in the picture to make it neutral
levels-pick-white = White
levels-pick-white-tip = Click the lightest point to make it white. Hold Alt to set each channel separately.
levels-neutral-point = Neutral point { $red } { $green } { $blue }
levels-neutral-clear = Clear
levels-neutral-clear-tip = Remove the neutral point
# The caption over the two sliders Shadow and Highlight: how much Auto cuts off at each end.
levels-auto-percent = Auto %
levels-cast = Remove cast:
levels-cast-shadow = Shadow
levels-cast-highlight = Highlight
levels-enhanced-shadow = Enhanced shadow detail
curves-help = The { -flexcolor } gradation curves, from 0 to 255. Click the curve to add a point, up to 10 points. Drag a point to move it, or double-click it to remove it. The two end points are the black point and the white point. RGB changes all channels. C, M and Y remove from the opposite channel.
# A curve tab whose curve was changed; $channel is RGB, R, G, B, C, M or Y.
curves-tab-edited = { $channel }*
curves-apply = Use the curves
curves-find-tone = Find tone
curves-find-tone-tip = Click the picture to mark that tone on the curve
curves-bend = Bend on picture
    .tooltip = Drag up or down on the picture to move the curve at that tone. Press Esc to stop.
curves-add-point = Add point
curves-add-point-tip = Add a point on the curve at the marked tone
curves-save = Save
curves-save-tip = Save all the curves of this picture as a setup
curves-reset = Reset
curves-reset-tip = Make this curve straight again
curves-marked = Marked tone: { $tone }.
# $input and $output: 0 to 255 on the curve, under the pointer.
curves-readout = Input { $input }, output { $output }
output-levels-help = Minimum and Maximum are the values that Shadow and Highlight get in the picture, from 0 to 255. Use them to keep detail in the paper white or in the darkest ink. Cut-off keeps the tones past the limit at the limit. Round-off spreads the tones evenly between the limit and black or white. Force makes the tones fully black or white.
output-levels-below = Tones below Shadow
output-levels-above = Tones above Highlight
output-levels-cut-off = Cut-off
output-levels-round-off = Round-off
output-levels-force-min = Force black
output-levels-force-max = Force white
output-levels-reset = Reset
output-levels-reset-tip = Set the output levels back to 0 and 255
levels-not-on-flat = Levels is available with the { -flexcolor } and Print conversions. Flat uses Curves.
levels-reset-tip = Set the levels, the midtone and the neutral point back to values that change nothing
# The default name of a saved neutral; it is saved in Settings.
neutral-preset-name = Neutral of { $name }
status-preset-saved = Saved "{ $name }".
status-neutral-applied = Neutral from "{ $name }".
status-preset-no-change = "{ $name }" changes nothing here.
status-preset-deleted = Deleted "{ $name }".
neutral-save = Save neutral
neutral-save-tip = Keep the neutral of this picture as a preset for other pictures
neutral-presets = Neutral presets
tone-auto-on-crop = Auto on each new crop

## Setups

setups-read-failed = Cannot read the setups: { $error }
setups-search = Search setups
setups-name = Setup name
setups-save-failed = Cannot save the setups: { $error }
# The default name of a setup that holds only curves; it is saved in Settings.
setups-curves-name = Curves of { $name }
# A history step: a setup applied to the picture.
setups-step = Setup: { $name }
status-setup-applied = Applied the setup "{ $name }" to { $count ->
    [one] { $count } document
   *[other] { $count } documents
}
setups-saved = Saved the setup "{ $name }"
setups-renamed = Renamed to "{ $name }"
setups-deleted = Deleted the setup "{ $name }"
# $from: a file or folder name, a count of items, or the FlexColor install.
setups-none-found = No setups found in { $from }
setups-imported = Imported { $count ->
    [one] { $count } setup
   *[other] { $count } setups
} from { $from } ({ $new } new)
setups-skipped = { $notice }. { $skipped ->
    [one] { $skipped } file
   *[other] { $skipped } files
} could not be read
setups-flexcolor-missing = { -app-name } cannot find the { -flexcolor } setups on this computer. Use Import... to select a folder or setup files.
setups-from-flexcolor-name = { -flexcolor }
setups-items = { $count ->
    [one] { $count } item
   *[other] { $count } items
}
setups-exported = Exported to { $path }
setups-export-failed = Cannot export to { $path }: { $error }
setups-help = A setup is a named group of settings that you apply to the selected pictures. New positive pictures start from the setup marked +, and new negative pictures from the setup marked -. A setup marked with the short name of a film stock is for new pictures on that stock. { -flexcolor } setups use the { -flexcolor } conversion. With the Print and Flat conversions, a tool setup changes only contrast, saturation, sharpening, color noise and curves.
setups-save-tip = Save the selected picture's adjustments as a setup
setups-mine = My setups
setups-more = { $count } more. Search to make the list shorter.
setups-no-match = No setup matches the search.
setups-from-flexcolor = From { -flexcolor }
setups-from-flexcolor-tip = Import the setups of { -flexcolor } installed on this computer
setups-import-tip = Import { -flexcolor } setup files (.xml, .xml_2) or folders of them
# On Windows and Linux, where one button is for files and one for folders.
setups-import-files-tip = Import { -flexcolor } setup files (.xml, .xml_2)
setups-import-folder-tip = Import folders of { -flexcolor } setup files
setups-origin-built-in = { -app-name }
setups-origin-mine = Saved from a picture
setups-origin-flexcolor = { -flexcolor }
# $origin: where the setup comes from; $summary: what it sets.
setups-summary = { $origin }. { $summary }
setups-ok = Save Name
setups-apply-to = Apply to { $count }
setups-apply = Apply
# $name: the setup under the pointer, which the viewer shows on the picture for now.
setups-preview = With "{ $name }" (not applied)
setups-apply-tip = Apply to the selected pictures. A preview gives the setup to its batch.
setups-default-positive-on = + Positive
setups-default-positive = Positive
setups-default-positive-on-tip = New positive pictures start from this setup. Click to stop.
setups-default-positive-tip = Start new positive pictures from this setup
setups-default-negative-on = - Negative
setups-default-negative = Negative
setups-default-negative-on-tip = New negative pictures start from this setup. Click to stop.
setups-default-negative-tip = Start new negative pictures from this setup
# $stock: the short name of a film stock, such as P400. The setup is the one for this stock.
setups-default-stock-on = For { $stock }
# $stock: the full name of a film stock.
setups-default-stock-on-tip = New pictures on { $stock } start from this setup. Click to stop.
setups-default-stock-tip = Start new pictures on { $stock } from this setup
setups-rename = Rename
setups-export-tip = Save as a { -flexcolor } setup file
# $engine: the engine of the selected picture; $parts: what the setup sets that the engine does not use.
setups-ignored = The { $engine } conversion does not use these parts of the setup: { $parts }.
# $engine: the engine of the selected picture; $classic: the name of the FlexColor engine.
setups-ignored-all = This setup changes nothing with the { $engine } conversion. To use the setup, set Conversion to { $classic }.

## Roll

roll-field-roll = Roll
roll-field-camera = Camera
roll-field-lens = Lens
roll-field-film = Film
roll-field-ei = Shot at EI
roll-field-next-frame = Next frame
roll-field-format = Format
roll-field-developer = Developer
roll-field-lab = Lab
roll-field-shot = Shot on
roll-field-place = Place
# The photographer.
roll-field-by = By
roll-field-copyright = Copyright
roll-field-keywords = Keywords
roll-field-notes = Notes
roll-field-frame = Frame
roll-field-caption = Caption
roll-hint-ei = box speed
roll-hint-date = YYYY-MM-DD
roll-hint-keywords = street, night
roll-hint-frame-keywords = added to the roll's
status-roll-save-failed = Cannot save the roll: { $error }
status-roll-new = New roll { $roll }. Scans go on this roll until you end it.
# $save: the Save shortcut.
status-roll-assigned = { $count ->
    [one] { $count } scan
   *[other] { $count } scans
} on roll { $roll }. Save ({ $save }) to keep the roll in the files.
# $kind: the film type; $engine: the develop engine's name.
status-roll-stock-defaults = { $stock }: { $kind } with the { $engine } conversion.
# $setup: the name of the setup chosen for the film stock.
status-roll-stock-setup = { $stock }: { $kind } with the { $engine } conversion and the setup "{ $setup }".
# $process: such as C-41; $discontinued: yes or no.
roll-stock-line = { $stock }: { $kind }, ISO { $iso }, { $process }{ $discontinued ->
        [yes] { " " }(discontinued)
       *[no] {""}
    }
roll-stock-defaults = Use film defaults
roll-stock-defaults-tip = Set the film type, conversion and setup of this stock on the selected document
# $setup: the name of the setup chosen for the film stock.
roll-stock-setup = New pictures start from the setup "{ $setup }".
roll-stock-unknown = Not in the stock list.
roll-newer = Newer roll
roll-none = No roll
roll-older = Older roll
roll-new-tip = Start a roll. Scans go on the roll until you end it.
roll-end-tip = End the roll. New scans go on no roll.
roll-none-note = Start a roll to number frames and to put the camera, film and dates into the files.
roll-more = More details
roll-date-format = The date is not saved. Type the full date as YYYY-MM-DD.
roll-scan-on = This scan is on roll { $roll }.
roll-take-off = Remove from roll
roll-scan-on-none = This scan is on no roll.
roll-assign-many = Put { $count } scans on this roll
roll-assign = Put on this roll
# The Roll row in the Scan inspector (issue 752).
roll-row-title = Roll { $roll }
roll-row-none = New scans go on no roll.
roll-row-next = next frame { $frame }
roll-row-change = Change...
roll-row-done = Done

## Densitometer

dens-crop = Crop { $crop }
dens-frame = Frame
status-dens-pins-full = Maximum { $max } points. Remove a point first.
dens-area = Area
# The output (8-bit) values at a point, in the loupe.
dens-out = Out
dens-off-tip = Close the densitometer. The points stay with this picture.
dens-options = Sample size and options
dens-clear = Remove all points and the area
dens-relative = Over film base (net density)
dens-peaking = Focus peaking in the loupe
dens-hide-points = Hide points on the image
dens-base-area = Base (set)
dens-base-estimated = Base (est.)
dens-dmin = Dmin
dens-dmax = Dmax
dens-range = Range
# What the densitometer reads at a point, in words, such as "Highlight, more green".
# $tone: how light the picture is there. $tint: the color it leans to, none for B&W.
dens-reading = { $tone ->
        [white] White, no detail
        [black] Black, no detail
        [highlight] Highlight
        [shadow] Shadow
       *[midtone] Midtone
    }{ $tint ->
        [neutral] , neutral
        [red] , more red
        [green] , more green
        [blue] , more blue
        [cyan] , more cyan
        [magenta] , more magenta
        [yellow] , more yellow
       *[none] {""}
    }
# $reading: dens-reading for the measured area.
dens-area-reading = Area: { $reading }
dens-select-hint = Select a point to see what you can do with it.
dens-spread = Range of the points
dens-spread-tip = The density between the thinnest and the densest point. Use it to compare the contrast of negatives.
dens-by-channel = Density
dens-clipped = The scan is clipped here, so the film is clearer than this value.
dens-too-dense = The film is too dense here for the scanner to measure.
dens-remove = Remove this point
dens-neutralize = Make Neutral
dens-neutral-tip = Remove the color cast, so that this point becomes gray. Use a point that was gray or white.
dens-neutral-off = A B&W picture has no color cast.
dens-black = Set Black
dens-black-tip = Make this point black. Darker parts of the picture have no detail.
dens-white = Set White
dens-white-tip = Make this point white. Lighter parts of the picture have no detail.
dens-level-off = The Flat conversion has no black point and no white point.
dens-curve = Show on Curve
dens-curve-tip = Open Curves and mark the tone of this point there.
dens-set-base = Use as Film Base
dens-set-base-tip = Measure all densities from this point. Use clear film between the frames.
dens-auto-base = Estimate film base again
dens-empty = Click the picture to add a point, up to { $max }. Drag to measure an area. To move the picture, hold Alt and drag.
# $limit: the density past which the scanner reads only noise.
dens-note = R, G and B are the values from 0 to 255 that an export has at the point. D is the density of the film, the mean of the three channels. The sign ≤ means that the scan is clipped. The sign > means past the noise limit, D { $limit }. The densities are for the scanner, not Status M.
dens-frame-note = The density of the full picture, or of the selected crop. Dmin and Dmax are the 1st and 99th percentiles, so dust does not change them. The densities are for the scanner, not Status M.

## The card that makes a scanner profile from the scan of a target

target-title = Scanner profile
target-info = An IT8.7/1 target is a slide with 288 color patches that a laboratory measured. { -app-name } compares the scan of your target with the measured values, and makes a profile for your scanner. The { -flexcolor } conversion and all slides use the scanner profile. Negatives with Print or Flat do not use it.
target-close-tip = Close the scanner profile card. The marks stay on this scan.
target-reference = Select file...
# The button of the file dialog that opens the reference file.
target-reference-prompt = Use
target-reference-none = No reference file
target-reference-hint = Select the reference file of your target. The file has the measured colors, and comes with the target or from the website of its maker.
target-marks-hint = Drag each mark to the center of its patch. The outlines must be fully inside the patches.
# $error: why no profile could be made, in English.
target-failed = No profile from these marks: { $error }
target-error = Color error (Delta E 2000)
target-mean = Mean
target-largest = Largest
target-new-profile = New profile
target-profile-in-use = Profile in use
target-verdict-better = The new profile is more accurate on this target.
target-verdict-worse = The profile in use is as accurate or better on this target.
target-verdict-bad = The error is too large. Check the marks and the reference file.
# $patch: a patch name such as H14. $error: its color error, a number.
target-worst = Largest error of all patches: { $error } at { $patch }
target-clipped = { $count ->
    [one] { $count } patch is clipped in the scan, so its color is not correct.
   *[other] { $count } patches are clipped in the scan, so their colors are not correct.
}
target-film-note = The profile is for the film of this target. For other films, it is approximate.
target-name-placeholder = Flextight
# $target: the name in the target's reference file.
target-default-name = Flextight ({ $target })
target-save = Save and Use
# $profile: the new scanner profile's name.
status-target-saved = Saved the scanner profile { $profile }. { -app-name } uses it now.
# $error: why it failed, in English.
status-target-save-failed = Could not save the scanner profile: { $error }
status-target-reference-failed = Could not read { $file }: { $error }

## Negative

# $area: measured (the densitometer's area), point (its selected point) or picked (the picker's).
status-balanced = Balanced on { $area ->
        [measured] the measured area
        [point] the selected point
       *[picked] the sampled area
    }.
status-balanced-limit = Balanced on { $area ->
        [measured] the measured area
        [point] the selected point
       *[picked] the sampled area
    }, to the limit of the balance sliders.
status-pick-neutral = Click a neutral gray or white in the picture.
status-roll-fit-no-crops = Add crops for the frames first. The roll fit uses the crops.
status-roll-fit-mark = Mark 2 or more scans in the filmstrip (Print or Flat), or open more scans of this roll.
status-roll-other-output = The picture keeps the fit of its roll. To fit the roll again for this conversion, click Fit roll.
# $base: rebate or estimated.
status-roll-fit = Roll { $roll }: { $count } frames share one fit (film base { $base ->
        [rebate] from the rebate
       *[estimated] estimated
    }).
# The button of the file dialog that opens the reference picture.
negative-reference-prompt = Match
negative-the-reference = the reference
negative-matching-to = Matching to { $name }...
status-match-failed = Match to { $name } failed: { $error }
# Delta E: the color difference before and after the match; $registration: how the reference lined up.
status-matched = Matched to { $name }: Delta E { $before } to { $after } ({ $registration }).
status-matched-roll = Matched to { $name } on { $count } frames of the roll: Delta E { $before } to { $after } ({ $registration }).
negative-pick-neutral = Sample neutral
negative-pick-neutral-tip = Click a gray or white in the picture to balance on it
negative-base-rebate = Film base sampled from the rebate.
negative-base-estimated = Film base estimated from the clearest film.
negative-fit-roll = Fit roll
negative-fit-roll-preview-tip = One fit for all crops. Each frame that you scan from these crops uses it.
negative-fit-roll-tip = One fit for the marked scans, so that their frames match. With one scan marked, the fit uses all open scans of its roll.
negative-use-roll-fit = Use roll fit
negative-roll-shared = Roll { $roll }: { $count } frames share this fit.
negative-roll-own = Roll { $roll }: this frame uses its own fit.
negative-roll-none = Not on a roll. Fitted on this image only.
negative-matching = Matching...
negative-match = Match reference...
negative-match-tip = Fit exposure, balance, contrast and crosstalk to a lab scan or photo of this frame
negative-apply-roll = Apply to roll
negative-compare = Compare with reference
negative-compare-tip = Show the reference and the picture next to each other, with a divider that you can move
negative-match-note = A turned, cropped or scaled reference aligns automatically. The match does not copy color edits or sharpening in the reference. If the picture has a LUT, the match removes the LUT.
negative-lut-roll = Export roll look as LUT...
negative-lut = Export look as LUT...
negative-lut-tip = Save the color and tone of this picture as a .cube 3D LUT. The log TIFF for its input goes next to it.
negative-lut-note = Export look as LUT is for Resolve, Photoshop, darktable and other applications. Use the LUT on the log TIFF that { -app-name } saves next to it. The LUT does not contain sharpening or dust repair.

## LUT over the picture

lut-help = Puts the look of a .cube LUT file on the finished picture. Use LUTs for sRGB or Rec.709 pictures. A LUT for log video gives wrong colors.
lut-none = None
lut-load = Load LUT file...
# The button of the file dialog that opens a .cube file.
lut-load-prompt = Use LUT
# $name: the LUT's file name without .cube.
status-lut-loaded = The LUT { $name } is on the picture.
status-lut-load-failed = Could not load { $name }: { $error }
lut-missing = The LUT { $name } is not on this computer. The picture shows without it, and you cannot export the picture. Load the file again, or select None to export without the LUT.

## Info

info-none = No scan information (imported file)
info-scanner = Scanner
info-serial = Serial
info-firmware = Firmware
info-optical-dpi = Optical dpi
info-output-dpi = Output dpi
# The scanner's take: which pass of the scan this is.
info-take = Take
info-integration = Integration
info-shutter = Shutter
info-white-target = White target
info-frame = Frame
info-holder-code = Holder code
info-crop = Crop
# $size: such as "24.0 × 36.0 mm". $left, $top: the place in the same unit.
info-crop-value = { $size } at { $left }, { $top }
info-calibration = Calibration
# $age: how long ago, such as "3 h".
info-calibration-reused-age = Reused, { $age } old
info-calibration-reused = Reused
info-calibration-measured = Measured for this scan
info-autofocus = Autofocus
# $steps: a signed number, such as +12.
info-autofocus-value = lens moved { $steps } steps
info-partial = Partial
info-partial-value = { $rows } of { $planned } rows. The connection was lost.
info-scanned = Scanned
info-software = Software

## Best resolution

best-dpi-help = Finds the lowest dpi that keeps the detail of this scan. A higher dpi than this shows only more grain. Use a sharp scan at the highest dpi, with fine detail and a plain area about as light as the detail. The result is a guide, because grain hides faint detail.
best-dpi-find = Find Best Resolution
best-dpi-find-tip = Measure this scan, or only its crop if it has one. The scan does not change.
best-dpi-measuring = Measuring the detail...
# $dpi: a resolution, such as 3200.
best-dpi-enough = { $dpi } dpi keeps all the detail.
# $dpi: the resolution of this scan, such as 3200.
best-dpi-same = The detail of this scan needs its full { $dpi } dpi.
# $dpi: the resolution of this scan, such as 3200.
best-dpi-beyond = This scan has detail up to its limit of { $dpi } dpi. A higher dpi can show more.
best-dpi-no-dpi = The file does not contain its resolution, so there is no result.
best-dpi-too-small = This scan is too small to measure.
best-dpi-no-detail = This scan does not have sufficient fine detail to measure.
best-dpi-no-plain = This scan has no plain area that is about as light as the detail, so there is no result.
# $error: why the file could not be read.
best-dpi-failed = Could not read the scan: { $error }
best-dpi-axis = Detail above the grain
# $dpi: a resolution, such as 8000.
best-dpi-axis-end = { $dpi } dpi

## Dust

dust-help = The { -flexcolor } detector finds specks that differ from the area around them. Auto finds dust and scratches of all sizes. The { -flexcolor } fill blends neighbors along rows or columns. Texture repairs from film nearby, with its grain. Texture is the default for Auto.
dust-detector-flexcolor = { -flexcolor }
dust-detector-auto = Auto
dust-detector-ai = AI
dust-fill-flexcolor = { -flexcolor }
dust-fill-texture = Texture
dust-brush-add = Add
dust-brush-remove = Remove
dust-size-small = Small
dust-size-medium = Medium
dust-size-large = Large
dust-on = Remove dust
dust-detector = Detector
dust-fill = Fill
dust-show = Show dust mask
    .info = Dust is green, scratches are yellow, brush marks are magenta. Click a spot to reject or restore it. Shift-drag to reject more than one.
# $spots: dust-spots or dust-spots-rejected.
dust-spots-note = { $spots } in this view.
dust-spots-pending = Marks show after the view renders.
dust-spots-hidden = The view does not show Dust now. To see the marks, click the eye in the title.
dust-brush = Brush
dust-brush-previews = Use the brush on scans, not on previews.
dust-brush-hint = Drag over the picture to mark dust or to clear marks.
dust-strokes =
    { $count ->
        [one] { $count } stroke.
       *[other] { $count } strokes.
    }
dust-clear-tip = Remove all brush strokes of this scan
dust-spots =
    { $count ->
        [one] { $count } spot
       *[other] { $count } spots
    }
dust-spots-rejected =
    { $count ->
        [one] { $count } spot, { $rejected } rejected
       *[other] { $count } spots, { $rejected } rejected
    }

## Optional downloads

extra-download = Download
extra-downloading = Downloading...
extra-installed = Installed
extra-not-downloaded = Not downloaded
extra-remove = Remove
extra-hide = Hide
extra-offer-settings = If you hide this, you can always find it in Settings > Application.
# $name: what the download is, for example "AI dust detector".
extra-hidden = { $name } is always available in Settings > Application.
# $name: what the download is. $error: why the download failed.
extra-download-failed = { $name }: the download failed. { $error }
extra-wrong-file = The file is damaged or is not the expected file.
# $name: what the download is. $error: why the file was not deleted.
extra-remove-failed = { $name }: could not remove the file. { $error }
prefs-group-downloads = Optional downloads

## Settings > Application: the command line tool

prefs-group-cli = Command line tool
prefs-cli = flexctl
    .info = flexctl scans, converts and inspects files from a terminal, and shares a scanner with other computers. { -app-name } works without it.
cli-looking = { -app-name } looks for flexctl...
# $version: such as 0.2.0.
cli-installed = Installed: flexctl { $version }. You can use it in a terminal.
# $version: that of flexctl. $app: that of the application.
cli-other-version = flexctl { $version } is installed, but { -app-name } is version { $app }. To update flexctl, run this command in a terminal.
cli-other-copy = flexctl { $version } is installed, but { -app-name } is version { $app }. It came with a different copy of { -app-name }. Update that copy.
cli-not-in-path = flexctl is installed, but a terminal does not find its folder. Run this command, then open a new terminal.
cli-broken = flexctl is installed, but it does not run. To install it again, run this command in a terminal.
cli-missing = A terminal does not find flexctl. To install it, run this command in a terminal.

## AI dust detector

ai-dust-offer = AI dust detector
    .note = The AI detector finds hairs and lint that the other detectors can miss. It is an optional 12 MB download for negatives.
ai-dust-done = The AI dust detector is ready. To use it, select AI in the Dust section.
ai-dust-about = About film-dust
ai-dust-size = Optional, 12 MB. Without it, all other functions work as before.
ai-dust-use = To use it, select AI in the Dust section of a scan.
ai-dust-slides = The AI detector is for negatives only. Auto finds the dust on this slide.
ai-dust-previews = Auto finds the dust on previews. The AI detector works on scans.
# Over a progress bar, with ai-dust-auto-now on a line of its own under it. $percent: a number from
# 0 to 100.
ai-dust-runs = Finding dust with AI: { $percent }%
ai-dust-waits = Finding dust with AI: waiting for the scan
ai-dust-auto-now = Showing marks from Auto for now.
# In place of the count of spots.
ai-dust-soon = The marks from Auto show until the AI marks are ready.
# After an export, in the status bar.
ai-dust-export-auto = The AI dust detector could not run, thus Auto found the dust.
ai-dust-missing = The AI detector is not downloaded. Auto finds the dust until you download it.
# $error: why the detector failed.
ai-dust-failed = The AI detector could not read this scan: { $error }. Auto finds the dust.
prefs-ai-dust = AI dust detector
    .info = The AI detector finds hairs and lint that the other detectors can miss. It also marks the scratches that Auto finds. It works on this computer and sends nothing. It is for negatives, not for slides. A large scan can take some minutes the first time, and { -app-name } keeps the result. The detector is film-dust by gradusnikov, with the MIT license.

## Automatic rotation

auto-rotate-offer = Automatic rotation
    .note = { -app-name } can turn your new scans upright. This is an optional 77 MB download.
auto-rotate-done = Automatic rotation is ready. It turns your next scans upright.
auto-rotate-about = About Deep Image Orientation
auto-rotate-size = Optional, 77 MB. Without it, all other functions work as before.
auto-rotate-use = To turn other scans upright, select Image > Rotate Automatically.
auto-rotate-on = Turn new scans upright
# $turn: how the picture was turned, for example "90° right" (see the message "orient").
auto-rotate-turned = Turned automatically: { $turn }.
auto-rotate-undo = Undo Rotation
auto-rotate-missing = Automatic rotation is not downloaded. You can download it in Settings > Application.
auto-rotate-no-scans = Rotate Automatically works on scans, not on previews.
auto-rotate-runs = Finding which side is up...
auto-rotate-one-turned = The scan is now upright.
auto-rotate-one-upright = The scan is upright already.
auto-rotate-one-unsure = { -app-name } is not sure which side is up, thus the scan did not change.
auto-rotate-many = Turned upright: { $turned }. Upright already: { $upright }. Not sure, thus not changed: { $unsure }.
# $error: why the scan was not looked at.
auto-rotate-failed = Automatic rotation did not work: { $error }
# After "auto-rotate-failed". $turned: how many scans were turned before the error.
auto-rotate-before = . Turned upright before this: { $turned }.
prefs-auto-rotate = Automatic rotation
    .info = { -app-name } finds which side of a new scan is up and turns the scan. If you turned the crop, or if { -app-name } is not sure, the scan does not change. It works on this computer and sends nothing. It cannot find film that is back to front. The network is Deep Image Orientation by Duarte Barbosa, with the MIT license.

## Contact sheet

contact-file = Contact sheet
contact-file-roll = { $roll } contact sheet
contact-busy = Contact sheet...
contact-making = Making a contact sheet...
contact-progress = Contact sheet: frame { $done } of { $total }
contact-done = Contact sheet: { $count ->
    [one] { $count } frame
   *[other] { $count } frames
} in { $files }
contact-from-thumbnails = . { $count } from thumbnails, because the scan files are missing or not readable
contact-left-out = . { $count } left out
contact-no-scans = no scans to show
contact-failed = Contact sheet failed: { $error }
contact-title = Contact Sheet
# The button in the Library sidebar that opens the contact sheet window.
contact-open = Contact sheet...
contact-layout = Layout
contact-paper = Paper
contact-orientation = Orientation
# $scope: roll, all or match.
contact-scope =
    { $scope ->
        [roll] This roll's { $count } scans
        [all] All { $count } scans
       *[match] The { $count } scans that match
    }
contact-layout-35 = 35 mm
contact-layout-120 = 120
contact-layout-custom = Custom
contact-fewer-columns = Fewer columns
contact-more-columns = More columns
contact-columns = { $count } columns
contact-paper-a4 = A4
contact-paper-letter = Letter
contact-paper-a3 = A3
contact-paper-fit = Fit
contact-portrait = Portrait
contact-landscape = Landscape
contact-export = Export...
contact-intro = The sheet also has frame numbers and the details of the roll.
contact-open-tip = Make a PDF or JPEG with small pictures of all the scans that match the Library filter

## Focus check

focus-too-narrow = The crop is too narrow to check. The crop scans at the planned focus.
focus-no-peak = No clear peak. The checked line has too little detail, or the sharpest position is outside the sweep. Autofocus keeps the planned focus.
focus-at-plan = Sharpest at the planned focus. No correction is necessary.
# $side: above or below.
focus-offset =
    { $side ->
        [above] Sharpest { $steps } steps above the planned focus. With autofocus on, each scan corrects this.
       *[below] Sharpest { $steps } steps below the planned focus. With autofocus on, each scan corrects this.
    }
focus-checking = Checking the focus of crop { $crop }...
focus-status = Crop { $crop }: { $summary }
focus-check = Check focus
focus-check-tip = Find the sharpest lens position for the selected crop. This does not scan the crop.
focus-title = Focus of crop { $crop }
focus-title-failed = Focus check
focus-close = Close
focus-running = Calibration and focus sweep...
focus-axis-planned = planned focus
focus-axis-steps = +{ $steps } steps

## Frame detection

frames-ready-none = Preview ready. No frames found. Draw crops, or scan the full frame.
frames-ready-unsure = Preview ready, but not cropped. Frame detection is not sure of frame { $frames }. Check the preview, then use Detect frames or draw crops.
# Preview and Scan stopped after the preview, because there are no sure frames to scan.
frames-not-scanned-none = Not scanned: no frames found. Draw crops, or click Scan to scan the full frame.
frames-not-scanned-unsure = Not scanned: frame detection is not sure of frame { $frames }. Check the preview, then use Detect frames or draw crops.
frames-ready-found = { $count ->
    [one] Preview ready. Cropped { $count } frame.
   *[other] Preview ready. Cropped { $count } frames.
}
frames-none = No frames found on the preview
frames-unchanged =
    { $count ->
        [one] Found { $count } frame, crops unchanged
       *[other] Found { $count } frames, crops unchanged
    }
frames-added =
    { $count ->
        [one] Found { $count } frame, added { $added }
       *[other] Found { $count } frames, added { $added }
    }
frames-found =
    { $count ->
        [one] Found { $count } frame
       *[other] Found { $count } frames
    }
frames-straightened = , straightened { $degrees }°
frames-blank =
    { $count ->
        [one] , { $count } blank frame left out
       *[other] , { $count } blank frames left out
    }
frames-unsure = , not sure of frame { $frames }
frames-detect = Detect frames
frames-detect-tip = Find the frames on the preview and crop each frame. The new crops replace the crops on the preview.
frames-add-tip = Add crops for detected frames that have no crop
frames-film-base = film base { $mm } mm
frames-margin = { $mm } mm
frames-less-base = Less film base
frames-more-base = More film base

## Adjustments

# $how: upright, flipped or turned. $orient is the crop's orientation.
adjust-crop-orient =
    { $how ->
        [upright] Crop { $crop } scans upright
        [flipped] Crop { $crop } scans { $orient }
       *[turned] Crop { $crop } scans turned { $orient }
    }
adjust-turn-none = No crops to turn
# $way: left or right.
adjust-turned =
    { $way ->
        [left]
            { $count ->
                [one] Turned { $count } crop left
               *[other] Turned { $count } crops left
            }
       *[right]
            { $count ->
                [one] Turned { $count } crop right
               *[other] Turned { $count } crops right
            }
    }
adjust-turned-previews =
    { $way ->
        [left] Turned { $count } crops on { $previews } previews left
       *[right] Turned { $count } crops on { $previews } previews right
    }
adjust-nothing-undo = Nothing to undo
adjust-undone = Undone
adjust-nothing-redo = Nothing to redo
adjust-redone = Redone
adjust-copied = Copied the adjustments of { $name }
adjust-applied = Adjustments applied to { $count ->
    [one] { $count } document
   *[other] { $count } documents
}

## Selective color

color-help = { -flexcolor } selective color correction. Select a hue, then add or remove each color in that hue. A dot marks a hue that has a correction.
color-apply = Color correction and saturation
# $hue: red, green, blue, cyan, magenta or yellow.
color-in-hue =
    { $hue ->
        [red] In red, add:
        [green] In green, add:
        [blue] In blue, add:
        [cyan] In cyan, add:
        [magenta] In magenta, add:
       *[yellow] In yellow, add:
    }
color-pick-hue = Sample hue
color-pick-hue-tip = Click a color in the picture to select its main hue.
color-reset-hue = Reset hue
color-reset-hue-tip = Set the six colors of this hue back to 0
color-picked = Sampled
color-corrected = Corrected

## Scan detail

detail-not-scannable = This crop cannot be scanned, so a detail of it cannot be scanned.
detail-off-screen = The crop is not on screen. Pan to the crop, or zoom out.
detail-cannot = Cannot scan a detail here: { $error }
detail-scanning-crop = Scanning a detail of crop { $crop } at { $dpi } dpi...
detail-scanned = Detail scanned at { $dpi } dpi ({ $width } × { $height } pixels). Zoom in on the detail to see the pixels of the scan.
detail-scan = Scan detail
detail-scan-tip = Scan a small area of the selected crop at its final resolution. If you zoom in, the area is the part on screen.
detail-scanning = Scanning detail at { $dpi } dpi...
detail-label = Detail { $dpi } dpi, { $width } × { $height } px
detail-remove = Remove the detail

## Noise reduction

noise-modern-help = Grain and Color noise make noise weaker. The sizes are on the film, so the result is the same at all resolutions. View at 100% to judge it. If edges become soft, increase Keep detail. If large grain or color spots stay, increase the size.
noise-classic-help = As in { -flexcolor } 4.8. The color noise filter makes the color smooth and does not change the brightness. Small previews do not use the filter. View at 100% to judge it.
noise-color-filter = Color noise filter
noise-grain-filter = Grain filter
    .info = This is the grain filter of { -flexcolor }. The filter works on the scan data, before the conversion. Unlike in { -flexcolor }, it also works with Remove dust off.
# The two ends of the slider that moves the noise reduction to one part of the tones.
noise-light-tones = Highlights
noise-dark-tones = Shadows

## Sharpening

sharpen-modern-help = Sharpens brightness. Radius is on the film, so the result is the same at all resolutions. View at 100% to judge it. Detail that is fainter than Grain limit stays as it is.
sharpen-usm = Unsharp mask
sharpen-classic-help = As in { -flexcolor } 4.8. Grain limit protects fine grain, and Dark limit protects the shadows.

## Filmstrip

# $os: macos or other (i18n::os).
strip-empty = Your previews and scans show here. To select more than one, hold { $os ->
    [macos] ⌘
   *[other] Ctrl
} or Shift and click.
strip-no-crops = no crops
# The Edit mode filmstrip: the scans of the Library's set (no roll picked there) that are not open.
strip-library-all = Library
# Over the open files, after the previews.
strip-files = Files
strip-crops =
    { $count ->
        [one] { $count } crop
       *[other] { $count } crops
    }
strip-saving = saving...
strip-not-saved = NOT SAVED
# $flavor: flexdrum, flexcolor or file. $state: saved, unsaved or none.
strip-file =
    { $flavor ->
        [flexdrum] Flexdrum 3F
        [flexcolor] FlexColor 3F
       *[file] File
    }{ $state ->
        [saved] , saved
        [unsaved] , unsaved
       *[none] {""}
    }
strip-preview-badge = PREVIEW
# In the right-click menu of a Library scan in the filmstrip.
strip-open = Open
strip-crop = Crop { $crop }

## DX code

dx-note = DX { $code }: { $stock }.
dx-note-unknown = DX { $code }: not in the stock list.
dx-note-unsure = DX { $code } (unsure).
dx-remembered = DX { $code } is { $stock } from now on.
dx-save-failed = Cannot save the DX number: { $error }
dx-read = Read DX code
dx-read-tip = Read the DX edge code of the film on the rebate of the preview
dx-none = No DX edge code found on the preview.
dx-codes =
    { $count ->
        [one] { $count } code
       *[other] { $count } codes
    }
dx-unconfirmed = {" "}(DX number not confirmed)
dx-agrees = DX { $code } on the film ({ $reads }) agrees.
dx-names = DX { $code } on the film ({ $reads }): { $stock }{ $unconfirmed }
dx-use = Use { $stock }
dx-use-tip = Set this film stock for the roll. The selected picture gets the film type, conversion and setup of the stock.
dx-unsure = DX { $code }, possibly { $stock }. The reading is not sure.
dx-unknown = DX { $code } on the film ({ $reads }) is not in the stock list.
dx-remember = Remember DX { $code } as { $stock }
dx-edges = Edge numbers of the crops: { $edges }. Scans on the roll get these numbers.

## Holders

holders-backdrop = Preview: { $name }
holders-new-name = Custom holder { $n }
holders-imported = Imported { $count ->
    [one] { $count } custom holder
   *[other] { $count } custom holders
} from { $path }
holders-import-failed = Cannot import { $path }: { $error }

## Appearance

appearance-system = System
appearance-black = Black
appearance-dark = Dark
appearance-medium = Medium
appearance-light = Light
appearance-text-small = Small
appearance-text-normal = Normal
appearance-text-large = Large
appearance-surround-black = Black
appearance-surround-dark-gray = Dark gray
appearance-surround-gray18 = 18% gray
appearance-themes-folder = Show themes folder
appearance-reload-themes = Reload themes
appearance-themes-note = Put theme files (.json) in { $dir }. To make one, see Themes in Help.
appearance-theme-missing = The themes folder has no theme "{ $name }". { -app-name } uses { $theme }.
appearance-own-accent = This theme sets its own accent color, so this setting has no effect.
appearance-surround-note = The area around the picture. We recommend 18% gray to judge color.
appearance-custom-themes = Custom themes
appearance-theme = Theme
appearance-theme-note = Put the pointer on a theme to see it. Themes do not change the viewer or the colors of your pictures.
appearance-group-builtin = Built-in
appearance-group-included = Included
appearance-group-custom = Custom
appearance-accent = Accent color
appearance-text-size = Text size
appearance-surround = Viewer surround
appearance-animations = Animations
appearance-animations-switch = Show animations
appearance-animations-note = If off, nothing moves on the screen, and stacks in the Library open at once.
appearance-style = Style
appearance-style-flat = Flat
appearance-style-rich = Rich
appearance-style-note = Rich adds soft shadows, thin light edges and a ring on Scan during a scan.
appearance-own-style = This theme sets its own style, so this setting has no effect.
accent-amber = Amber
accent-orange = Orange
accent-red = Red
accent-magenta = Magenta
accent-purple = Purple
accent-blue = Blue
accent-teal = Teal
accent-green = Green
accent-graphite = Graphite
accent-system = System

## Scanner connection and scan events

scanner-none = No scanner found. Connect a scanner and turn it on, or use the simulator.
# Linux, with a SCSI card, when the user may not search the bus.
scanner-none-late = No scanner found. If you turned on a SCSI scanner after the computer, see "Problems and solutions" in Help.
# Linux: the scanner is there, but the user may not use it.
scanner-none-access = A scanner is connected, but your user account has no permission to use it. See "Problems and solutions" in Help.
# Linux: nothing gives the user permission to use a scanner on this computer. A title and a button.
scanner-access-title = Set up scanner access
scanner-access-body = Linux does not let your user account use a scanner that is connected to this computer. To change this, run this command one time in a terminal. The command asks for your password. Then click Find Scanners.
# Takes the reminder out of the toolbar.
scanner-access-hide = Hide
    .tooltip = Settings > Connect continues to show this command.
scanner-access-done = Scanner access is set up. Click Find Scanners.
# The same for a scanner host: another computer, that runs flexctl serve on Linux. A title and a button.
scanner-access-host-title = Set up the scanner host
scanner-access-host-body = Linux does not let flexctl find or use a scanner on the scanner host. To change this, run this command one time in a terminal on that computer. The command asks for your password. If a different user runs flexctl serve, add --user and the name of that user. Then restart that computer, start flexctl serve again, and connect.
# Windows, while it has no driver for the scanner.
scanner-none-driver = No scanner found. If a scanner is connected, add its driver in Settings > Connect.
# Windows needs a driver before it can use a scanner. The driver is from Hasselblad. A title and a button.
scanner-driver-title = Add the scanner driver
scanner-driver-body = Windows on this computer has no driver for a Flextight. { -app-name } copied the Hasselblad driver from your { -flexcolor } download. When you add it, Windows asks for the permission of an administrator, and can ask if you trust Hasselblad. You do not install { -flexcolor }.
# The FlexColor download for Mac does not contain the driver.
scanner-driver-import = Windows on this computer has no driver for a Flextight. The driver is in the { -flexcolor } download for Windows, but not in the download for Mac. Import the Windows download to get it.
scanner-driver-add = Add driver
# On the button, while Windows asks for permission and adds the driver.
scanner-driver-adding = Waiting for Windows...
scanner-driver-done = The scanner driver is added. Turn on the scanner, then click Find Scanners.
scanner-driver-restart = The scanner driver is added. Restart the computer, then click Find Scanners.
scanner-driver-refused = Windows did not get the permission, so nothing changed. Try again, or ask an administrator of this computer.
scanner-driver-not-trusted = Windows does not trust the publisher of the driver, so nothing changed. Try again, and click Install if Windows asks about Hasselblad.
# $error: why the import did not copy the driver from the download.
scanner-driver-not-kept = { -app-name } did not keep the driver from the download: { $error }
# $error: what Windows said, in its own words.
scanner-driver-failed = Windows did not add the driver: { $error }
scanner-none-error = No scanner found ({ $error }). Check the scanner and its connection, or use the simulator.
scanner-found = { $count ->
    [one] { $count } scanner found.
   *[other] { $count } scanners found.
}
scanner-looking = Looking for scanners...
scanner-reconnected = Reconnected to { $name } { $serial }.
scanner-retry-failed = {" "}Retry the failed jobs from the queue.
scanner-connected = Connected to { $name } { $serial }
scanner-on-host = {" "}on { $address }
scanner-lost-watching = Connection to the scanner lost. { $reason } { -app-name } connects again when the scanner is available.
scanner-lost = Connection to the scanner lost. { $reason }
scanner-disconnected = Disconnected
holder-detected = Holder: { $name }
holder-empty = No holder in the scanner
holder-unreadable = Holder not recognized
holder-unknown-code = Unknown holder code { $code }
holder-previewing = Detected { $name }. Previewing...
holder-empty-hint = { $what }. Put a holder in the scanner, or turn off holder detection and select a frame manually.
holder-unreadable-hint = { $what }. Remove the holder carefully and make sure that its code strip is clean. Put the holder in again and do the preview again. Or turn off holder detection and select a frame manually.
holder-unknown-hint = { $what }. Add the holder as a custom holder, or turn off holder detection and select a frame manually.
holder-changed = The holder changed. { $message }
doc-preview-name = Preview { $frame }
status-preview-ready = Preview ready. Drag on the image to add crops, then click Scan.
# After a preview, once it has crops. $button: the Scan button's label, as it shows (Scan 2 crops).
status-crops-ready = { $count ->
    [one] { $count } crop. Click { $button }.
   *[other] { $count } crops. Click { $button }.
}
job-warning-recalibrated = recalibrated
job-warning-no-focus-peak = autofocus found no detail, planned focus used
scan-collected = finished on the scanner host while the network was down
scan-collected-saving = Scan { $job } { $collected }. Saving...
scan-collected-note = {" "}({ $collected })
# After "Scan 3 saved to ...", when automatic rotation turned the scan.
scan-turned-note = , turned upright
scan-collected-list =
    { $count ->
        [one] {" "}Scan { $jobs } { $collected }.
       *[other] {" "}Scans { $jobs } { $collected }.
    }
scan-cannot-write = cannot write to { $dir }: { $error }
scan-batch-stopped = { $count ->
    [one] The last scan of the batch did not start.
   *[other] The other { $count } scans of the batch did not start.
}
# $what: scan or partial.
scan-status =
    { $what ->
        [partial] Partial scan { $job }: { $message }
       *[scan] Scan { $job }: { $message }
    }
scan-received =
    { $what ->
        [partial] Partial scan { $job } received, saving...
       *[scan] Scan { $job } received, saving...
    }
scan-not-saved = not saved: { $error }
scan-saved =
    { $what ->
        [partial] Partial scan { $job } saved to { $path }
       *[scan] Scan { $job } saved to { $path }
    }
scan-save-failed =
    { $what ->
        [partial] Partial scan { $job } not saved to { $path }: { $error }
       *[scan] Scan { $job } not saved to { $path }: { $error }
    }
# $why: the reason, in English for now.
status-film-auto-picked = Film: Auto selected { $film } ({ $why }).
status-film-auto-unsure = Film: Auto is not sure ({ $why }). { $film } stays.
partial-received = { $rows } of { $planned } rows received
partial-held = { $rows } of { $planned } rows received, not saved
partial-saving = saving the partial scan
partial-saved = partial scan saved ({ $rows } of { $planned } rows)
partial-failed = partial scan { $error }
partial-not-read = not read back: { $error }
# $scan: the scan as the queue names it, "Crop 1 (60x60-60x45 1)" or its file name.
job-canceled = { $scan } canceled
# $error: why, as a sentence ("Carefully remove the holder...").
job-failed = { $scan } not scanned. { $error }
# A job as the status line names it. $crop: the crop's number on the preview (1); $name: the
# file name the scan gets (60x60-60x45 1).
job-scan-crop = Crop { $crop } ({ $name })

## Notifications

notify-scan-failed = Scan failed
notify-scan-failed-body = { $name }: { $cause }
notify-batch-done = Scan batch complete
notify-stalled-on = on { $name }
notify-stalled-waiting = waiting to start the next frame
notify-stalled = Scanner stalled
notify-stalled-body = No progress { $what } for { $time }.
notify-disconnected = Scanner disconnected
notify-disconnected-body =
    { $count ->
        [one] { $count } frame was not scanned. Connect the scanner again, then retry from the queue.
       *[other] { $count } frames were not scanned. Connect the scanner again, then retry from the queue.
    }
notify-holder-changed = Holder changed
notify-holder-changed-body = { $count ->
    [one] { $count } frame was not scanned. Put the correct holder back and retry.
   *[other] { $count } frames were not scanned. Put the correct holder back and retry.
}
notify-batch-saved =
    { $count ->
        [one] { $count } frame saved in { $time }.
       *[other] { $count } frames saved in { $time }.
    }
notify-batch-failed = { $saved } saved, { $failed } failed in { $time }.
notify-unknown-error = the scanner reported an error
duration-seconds = { $s } s
duration-minutes = { $m } min
duration-hours = { $h } h
duration-hours-minutes = { $h } h { $m } min

## Scan progress

progress-scanning = Scanning { $percent }%
progress-estimating = time left not known yet
progress-under-minute = less than 1 min left
progress-minutes-left = { $m } min left
progress-hours-left = { $h } h { $m } min left

## Documents and scan start

docs-closed = Closed { $count ->
    [one] { $count } document
   *[other] { $count } documents
}
status-not-loaded = No change: { $name } is not fully loaded. Wait until the full picture shows, then try again.
docs-read-failed = Cannot read the full scan of { $name }: { $error }
docs-open = Open
docs-open-failed = Cannot open { $path }: { $error }
# Shown over the window while files from another application are dragged over it.
drop-hint-open = Release to open the scans
drop-hint-import = Release to import into the library
# After a release of files on the window: the files that are not scans, and folders with no scans.
status-drop-skipped = { $count ->
    [one] { $count } item is not a scan and did not open.
   *[other] { $count } items are not scans and did not open.
}
scan-needs-zoom = { $dpi } dpi needs zoom. The resolution is now Native ({ $native } dpi).
scan-reading-holder = Reading the holder...
scan-previewing = Previewing { $frame }...
scan-canceling = Canceling...

## Updates

updates-available-status = { -app-name } { $version } is available. Click Update available.
updates-up-to-date-status = Flexdrum is up to date
updates-failed-status = Cannot check for updates: { $error }
updates-none = This build does not update automatically.
updates-checking = Checking for updates...
updates-available = Flexdrum { $version } is available.
updates-up-to-date = Flexdrum is up to date.
updates-failed = Cannot check: { $error }
updates-check = Check for Updates
# The badge in the status bar.
updates-badge = Update available
# $version: the new version, for example 0.3.0.
updates-get = Get { $version }
sheet-update = Update { -app-name }
# $version: the new version, for example 0.3.0. $ours: this version, for example 0.2.0.
updates-versions = { -app-name } { $version } is available. You have { $ours }.
updates-how-homebrew = You installed { -app-name } with Homebrew. To update it, run this command in a terminal:
updates-how-deb = You installed { -app-name } with the .deb package. Download the new package. Then run this command in the folder of the download:
updates-how-appimage = You use the AppImage. Download the new AppImage. Then run this command in the folder of the download. It puts the new file in place of the old file:
updates-how-other = Update { -app-name } the same way that you installed it. The release page has the new files.
updates-then-restart = Then quit { -app-name } and open it again.
updates-page = Release Page
updates-download = Download
updates-auto = Check for updates automatically

## Network scanner

# $state: ready, pairing, host-old (update flexctl on the host), app-old (update this app) or other-version.
network-found =
    { $state ->
        [host-old] { $name } ({ $address }) - update flexctl on the host
        [app-old] { $name } ({ $address }) - update { -app-name }
        [other-version] { $name } ({ $address }) - another Flexdrum version
        [pairing] { $name } ({ $address }) - pairing
       *[ready] { $name } ({ $address })
    }
network-paired = Paired with { $host } at { $address }. To use its scanner, click Connect.
network-pair-failed = Cannot pair with { $address }: { $error }
network-secret-needed = No valid secret for the scanner host. In Settings > Connect, pair with the host or type its secret (at least { $min } letters and digits).
network-address-placeholder = scanpc.local or 192.168.1.20
network-type-code = Type the { $digits }-digit code that the scanner host shows.
network-pick-host = Select a scanner host or type its address first.
network-pairing-with = Pairing with { $address }...
network-secret-not-saved = {" "}The secret is not saved. See the note at Secret in Settings.
network-none-found = No hosts found. On the computer with the scanner, turn on Share this scanner in Settings > Connect.
network-pairing = Pairing...
network-pair = Pair
network-title = Network scanner
network-on-lan = On this network
    .info = These are computers that share their scanner. Click a host to save it, or to open its saved scanner.
network-saved = Saved scanners
    .info = Pairing with a host saves it here. The toolbar shows a saved scanner when its host is on this network, and always shows the one that you used last. Remove also deletes the secret.
network-saved-none = No saved scanners. Pair with a host, or click Add Scanner.
network-saved-add = Add Scanner
network-saved-connect = Connect
network-saved-connected = Connected
network-saved-edit = Edit
network-saved-remove = Remove
network-saved-no-secret = Not paired. Pair, or type the secret.
network-unnamed = New scanner
network-name = Name
    .info = If you do not type a name, Flexdrum shows the name of the host.
network-name-placeholder = Scan PC
network-location = Location
    .info = Where the scanner is, for example Darkroom or Lab 204. The toolbar shows it when you hold the pointer on the button.
network-location-placeholder = Room or building
network-host = Host
    .info = The host is the computer that has the scanner and shares it. Type its name or address. If its port is not 48848, add the port, for example scanpc.local:5000.
network-secret = Secret
    .info = The host shows its secret when it starts. The connection is encrypted. The host refuses all connections without the secret.
network-pairing-code = Pairing code
    .info = Pairing sets the secret for you. On the host, open Settings > Connect and click New Code. Then type the code that the host shows. A host without { -app-name } uses `flexctl serve --lan --pair`.
network-connecting = Connecting to { $address }...
# Follows network-connecting when the host may sleep.
network-waking = {" "}If it sleeps, this can take { $seconds } seconds.
network-wake = Sleeping host
    .info = When you click Connect, { -app-name } sends a Wake on LAN packet to the host, then waits until it answers. Turn on Wake on LAN in the settings of the host, or in its BIOS. It usually needs a network cable. It works only on the same network.
network-wake-switch = Wake it when I connect
network-wake-unknown = Connect to this host one time while it is on. Then { -app-name } knows how to wake it. An older host must be updated first.
secret-remove-failed = Cannot remove the saved secret from the system credential store ({ $why }). The secret can come back when { -app-name } starts again.
secret-no-store = Cannot save the secret: no credential store is running. Install and start GNOME Keyring, or turn on the Secret Service in KWallet or KeePassXC. The secret works until you quit { -app-name }.
secret-no-keyring = Cannot save the secret: the credential store has no default keyring. Make a keyring in Passwords and Keys (Seahorse), or select a database group for the Secret Service in KeePassXC. The secret works until you quit { -app-name }.
secret-save-failed = Cannot save the secret in the system credential store ({ $why }). The secret works until you quit { -app-name }.

## The menu of the menu bar or tray icon that shares the scanner (crates/flexdrum-host)

# $name: the name that other computers see, for example Studio iMac.
share-title = Scanner sharing
share-scanner = Share this scanner
    .info = Other computers on your network can then scan with the scanner of this computer. A small program shares it, also while { -app-name } is closed. Its icon is in the menu bar or the system tray. A sleeping computer cannot share its scanner. { -app-name } on this computer uses the shared scanner too, but only one computer can use it at a time.
share-switch = Let other computers scan
share-starting = Starting...
share-stopping = Stopping...
share-ready = Ready. Other computers see it as { $name }.
share-needs-firmware = The scanner needs its firmware. Import the firmware files.
share-by-serve = A flexctl serve in a terminal shares the scanner of this computer.
share-by-service = The flexctl service shares the scanner of this computer. To remove it, run flexctl service remove.
share-no-answer = The sharing program does not answer. Try again.
share-program-missing = The sharing program is not installed. Install { -app-name } again.
share-scans = A scan runs. Wait until it is complete.
share-confirm = Another computer uses the scanner. Its scan stops if you stop sharing.
share-confirm-kept = A finished scan waits for another computer. If you stop sharing, the scan is lost.
share-stop-anyway = Stop Sharing
share-keep = Keep Sharing
share-no-tray = Your desktop does not show tray icons, so you cannot see the sharing icon. The sharing works without it.
share-tray-link = Get the AppIndicator Extension
share-login = Start at login
    .info = The sharing then starts when you log in to this computer, without { -app-name }. If you turn off Share this scanner, this stops too.
share-login-switch = Start when I log in
share-name = Shared name
    .info = Other computers see the scanner with this name. If you do not type a name, they see the name of this computer.
share-pairing = Pairing code
    .info = A computer pairs one time, then it connects without a code. Click New Code for each new computer.
share-new-code = New Code
# $minutes: whole minutes that the code still works.
share-code-note = On the other computer, open Settings > Connect in { -app-name }, select { $name }, and type these { $digits } digits. The code works for { $minutes ->
        [one] 1 more minute
       *[other] { $minutes } more minutes
    }.
share-paired = A computer paired.
share-connecting = Connecting to the shared scanner...
share-connect-tooltip = Uses the scanner that this computer shares.

host-ready = { $name }: ready
host-in-use = In use by { $address }
host-in-use-here = In use by { -app-name } on this computer
host-scanning = Scanning: { $percent }%
host-no-scanner = No scanner found. Turn it on.
host-needs-firmware = The scanner needs its firmware. Open { -app-name }.
host-port-taken = Another program uses the network port.
host-failed = Cannot share the scanner: { $error }
host-pair = Pair a Computer...
host-pairing-code = Pairing code: { $code }
host-start-at-login = Start at Login
host-open-app = Open { -app-name }
host-quit = Stop Sharing and Quit
host-quit-scan = Stop the Scan and Quit
host-kept = A finished scan waits for its computer.
host-quit-kept = Delete the Scan and Quit
host-pair-title = Pair a computer
host-pair-text =
    Pairing code: { $code }

    In { -app-name } on the other computer, select { $name }, then type this code. It works for { $minutes } minutes.
host-login-title = Cannot change the start at login

## Scanner host and app versions (the Update Needed sheet)

sheet-host-compat = Update Needed
sheet-pair = Pair With Scanner Host
pair-sheet-cancel = Cancel
pair-sheet-pair = Pair
pair-sheet-type-code = Type the { $digits }-digit code that the host shows.
pair-sheet-start-pairing = On the host, open Settings > Connect and click New Code, or run `flexctl serve --lan --pair`. Then type the code that the host shows.
pair-sheet-state-ready = Pairing mode
pair-sheet-state-waiting = Not in pairing mode
host-compat-status-host-old = The flexctl on the scanner host is too old. Update flexctl on the host.
host-compat-status-app-old = { -app-name } is too old for the scanner host. Update { -app-name }.
host-compat-status-feature = The flexctl on the scanner host cannot do this command. Update flexctl on the host.
# $version: the host's flexctl version, for example 0.1.0, or ? when the host does not tell.
host-compat-host-old = The scanner host has flexctl { $version }, which is too old for this { -app-name }.
# $version: the host's flexctl version, for example 0.2.0. $ours: this app's version, for example 0.1.0.
host-compat-app-old = The scanner host has flexctl { $version }. { -app-name } { $ours } is too old for this host.
# $version: the host's flexctl version, for example 0.1.0.
host-compat-feature = The scanner host has flexctl { $version }, which cannot do this command.
host-compat-how-command = Run this command on the scanner host. Then start flexctl serve again.
host-compat-how-command-remote = Click Update Host. Or run this command on the scanner host, then start flexctl serve again.
host-compat-how-host-app = On the scanner host, open { -app-name } and click Check for Updates. After the update, start flexctl serve again.
host-compat-how-package = On the scanner host, install the new package from the releases page. Then start flexctl serve again.
host-compat-how-unknown = On the scanner host, install the new flexctl from the releases page. Then start flexctl serve again.
host-compat-how-this-app = Click Check for Updates to update { -app-name }.
host-compat-how-this-build = This build does not update automatically. Install a new version of { -app-name }.
host-compat-copy = Copy Command
host-compat-copied = Command copied
host-compat-releases = Open Releases Page
host-compat-update-host = Update Host
host-compat-updating-label = Updating...
host-compat-updating = Updating flexctl on the scanner host...
host-compat-updated = The scanner host has the new flexctl. Connect again after a few seconds.
host-compat-refused-off = The scanner host does not accept updates from { -app-name }. Run the command on the host.
host-compat-refused-busy = The scanner host is in use. Click Update Host again after the scan.
host-compat-refused-managed = A package manager or { -app-name } controls flexctl on the scanner host. Update flexctl on the host manually.
host-compat-not-supported = This flexctl cannot update itself from { -app-name }. Run the command on the scanner host.
# $error: what flexctl said, in English, for example "no network".
host-compat-update-failed = The update failed: { $error }
host-compat-check-updates = Check for Updates

## Cleaning reminder and statistics files

clean-marked = Marked the drum and glass cleaned
# $since: cleaning or start.
clean-due = Clean the drum and glass. { $scans ->
        [one] { $scans } scan
       *[other] { $scans } scans
    }, { $days ->
        [one] { $days } day
       *[other] { $days } days
    } { $since ->
        [cleaning] since the last cleaning.
       *[start] since the statistics started.
    }
clean-mark = Mark Cleaned
clean-later = Later
stats-file-json = Flexdrum statistics.json
stats-file-csv = Flexdrum statistics.csv
stats-exported = Statistics exported to { $path }
stats-not-exported = Statistics not exported: { $error }
stats-reset-done = Statistics reset
stats-reset-failed = Statistics not reset: { $error }

## Queue drawer

drawer-tasks = Tasks
drawer-queue = Queue
drawer-log = Log
drawer-jobs =
    { $count ->
        [one] { $count } job
       *[other] { $count } jobs
    }
# $what: running, queued, ready, done, failed or exporting.
drawer-count =
    { $what ->
        [running] { $count } running
        [queued] { $count } queued
        [ready] { $count } ready
        [done] { $count } done
        [failed] { $count } failed
       *[exporting] { $count } exporting
    }
drawer-retry-failed = Retry failed ({ $count })
drawer-show-file = Show file
drawer-clear-finished = Clear finished
drawer-running = Running
drawer-queued = Queued. Drag to change the order.
drawer-remove-job = Remove from queue
drawer-exports = Exports
drawer-export-waiting = { $format } · waiting
drawer-export-running = { $format } · exporting
drawer-export-checked = { $file } · checked
drawer-ready = Ready to scan
drawer-done = Done
drawer-job-canceled = canceled
drawer-job-removed = removed
drawer-save-partial = Save partial scan
drawer-retry = Retry
# Message details card (issue 755): the whole text of the status line or a failed scan.
details-open = Details
details-status-title = Status message
details-job-title = { $scan } failed
details-scanner = Scanner: { $scanner }
details-holder = Holder: { $holder }
details-plan = Scan: { $plan }
details-time = Time: { $time }
details-copy = Copy details
details-copied = Copied
details-show-log = Show Log
details-close = Close
drawer-empty = Nothing to scan. Make a preview first.
drawer-chip-scanning-of = Scanning { $index }/{ $total }
drawer-chip-scanning = Scanning
# The status bar's queue button. $active: jobs that are queued or running.
drawer-chip-to-go = Queue · { $active } to go
# $ready: crops that are ready to scan and not scanned yet.
drawer-chip-ready = Queue · { $ready } ready
drawer-chip = Queue

## Background tasks and quitting

task-kind-batch-scan = Batch scan
task-kind-scanner = Scanner
task-kind-saving-scans = Saving scans
task-kind-saving = Saving
task-kind-importing-firmware = Importing firmware
task-kind-library = Library
task-kind-reconnecting = Reconnecting
task-kind-exporting = Exporting
task-kind-opening = Opening
task-kind-matching = Matching
task-kind-scanner-profile = Scanner profile
task-batch-detail = { $index } of { $total }
task-working = Working
task-exports-detail =
    { $count ->
        [one] { $count } file
       *[other] { $count } files
    }
task-saving-detail = { $count ->
    [one] { $count } batch scan
   *[other] { $count } batch scans
}
task-reconnecting-detail = Waiting for the scanner
task-none = No background tasks.
task-nothing-running = No tasks
task-count =
    { $count ->
        [one] { $count } task
       *[other] { $count } tasks
    }
quit-stopping = { -app-name } quits after the scanner stops and the scans are saved.
quit-all-done = All tasks are complete.
quit-tasks-running = If you quit, these tasks stop. A scan in progress is canceled, and the other frames of the batch are not scanned.
quit-not-saved = { $count ->
    [one] A scan could not be saved. If you quit, you lose it. To save it to a different folder, select Keep Running, then use Save As 3F.
   *[other] { $count } scans could not be saved. If you quit, you lose them. To save them to a different folder, select Keep Running, then use Save As 3F for each one.
}
quit-without-saving = Quit Without Saving
quit-keep = Keep Running
quit-quit = Quit
quit-stop-and-quit = Stop and Quit
library-accepting-change = Accepting a changed file

## Job log

joblog-saved = saved
joblog-failed = failed
joblog-canceled = canceled
joblog-removed = removed
joblog-exported = exported
joblog-export-failed = export failed
joblog-retry = retry
joblog-empty = No finished scans or batch exports.
joblog-retrying = Retrying { $count ->
    [one] { $count } failed job
   *[other] { $count } failed jobs
}...

## Keys and shortcuts

# Why the system keeps a key combination.
shortcut-reserved =
    { $why ->
        [mac-switch-apps] macOS switches apps with it
        [mac-spotlight] macOS uses it for Spotlight or input sources
        [mac-screenshots] macOS takes screenshots with it
        [mac-force-quit] macOS opens Force Quit with it
        [mac-lock] macOS locks the screen with it
        [mac-cycle-windows] macOS cycles windows with it
        [close-windows] the system closes windows with it
        [switch-windows] the system switches windows with it
        [windows-key] the system keeps Windows key combinations
       *[system] the system keeps it
    }
key-escape = Esc
key-space = Space
key-page-up = Page Up
key-page-down = Page Down
# Modifier key names on Windows and Linux.
key-modifier =
    { $key ->
        [ctrl] Ctrl
        [alt] Alt
        [shift] Shift
        [win] Win
       *[fn] Fn
    }
keys-assigned = { $action } is now { $keys }
keys-reset-all-done = All shortcuts have their default keys again.
keys-file-name = Flexdrum Shortcuts.json
keys-exported = Exported to { $path }
keys-export-failed = Cannot export: { $error }
keys-imported = Imported { $path }
keys-imported-skipped = Imported { $path }. Skipped actions that this version does not have: { $skipped }
keys-import-failed = Cannot import: { $error }
keys-search = Search
keys-import = Import shortcuts...
keys-export = Export shortcuts...
keys-reset-all = Reset All
keys-no-match = No action matches the search.
keys-also = { $keys } is also used by { $actions }
keys-press = Press keys...
keys-none = None
keys-remove = Remove
keys-reset-one = Reset to default
keys-add = Add a shortcut
keys-not-in-fields = Off while you type in a field
keys-used-by = { $keys } is used by { $actions }.
keys-reserved = { -app-name } possibly does not receive { $keys }: { $why }.
keys-use-anyway = Use Anyway
keys-replace = Replace
keys-sheet-search-placeholder = Search actions, menus or keys
keys-customize = Customize...
keys-customize-tip = Change the keys in Settings > Shortcuts.

## Status line odds and ends

# $batch: yes when the crop follows the batch.
crop-look =
    { $batch ->
        [yes] Crop { $crop } scans as { $film }, { $engine } (as the batch)
       *[no] Crop { $crop } scans as { $film }, { $engine }
    }
focusmap-measuring = Measuring focus...
focusmap-no-texture = Focus map: not enough texture to measure
focusmap-even = Focus map: the same across the frame
help-topics = Help topics
help-close = Close help
help-search-placeholder = Search help
help-search-none = No topic contains these words.
help-open-web = Open on the Website
help-pop-out = Open help in a separate window
help-dock = Show help in the main window
help-window-title = { -app-name } Help
help-back = Go back
help-forward = Go forward
help-on-web = This topic is also on the website.
help-code-copy = Copy
help-code-copied = Copied
nav-resolution-native = Resolution: native ({ $dpi } dpi)
nav-resolution = Resolution: { $dpi } dpi
nav-aspect = Crop aspect: { $aspect }
preview-lost-crops = { $count ->
    [one] A crop of the last preview was not scanned and is gone.
   *[other] { $count } crops of the last preview were not scanned and are gone.
}
open-nothing-saved = Nothing saved to open. Export the image first.
open-opened = Opened { $name }
open-opened-in = Opened { $name } in { $app }
bx-source-kept = source kept: { $path }
bx-source-trashed = source moved to the { $trash }: { $path }
bx-source-kept-error = source kept ({ $error }): { $path }
bx-skipped-exists = the file exists and the export preset skips it
bx-same-name = another document of this batch exports to the same name
gauge-small = 35 mm
gauge-medium = medium format
gauge-large = sheet film
roll-film-mismatch = The roll is { $stock } ({ $kind }), but the scans use { $film }.
roll-break-film = film type changed from { $from } to { $to }
roll-break-size = film size changed from { $from } to { $to }
roll-break = New roll: { $what }
tile-preview-resolution = Preview resolution. Scan a crop to see more detail.
library-scan-vanished = scan vanished
prefs-quality-lower = Lower quality
prefs-quality-higher = Higher quality
scanner-usage-not-read = not read yet

## Theme files

theme-err-not-object = a theme file must be a JSON object
theme-err-unknown-base = unknown base "{ $base }" (Black, Dark, Medium or Light)
theme-err-base-type = "base" is the name of a built-in theme
theme-err-name-empty = the name is empty
theme-err-name-long = the name is longer than { $max } characters
theme-err-name-builtin = "{ $name }" is the name of a built-in theme
theme-err-radius = radius.{ $what } { $value } is outside 0 to 24
theme-err-text-size = text size { $size } is outside { $min } to { $max }
# $what: text, muted, disabled or warnings.
theme-warn-contrast = { $what ->
        [muted] muted text on panels is { $ratio }:1 (4.5 is necessary)
        [disabled] unavailable text on panels is { $ratio }:1 (4.5 is necessary)
        [warnings] warnings on panels are { $ratio }:1 (4.5 is necessary)
       *[text] text on panels is { $ratio }:1 (4.5 is necessary)
    }

## Names of shared values

engine-classic = FlexColor
engine-print = Print
engine-flat = Flat
stock-color-negative = Color negative
stock-slide = Slide
stock-bw-negative = B&W negative
stock-bw-positive = B&W positive
stock-inline-color-negative = color negative
stock-inline-slide = slide
stock-inline-bw-negative = b&w negative
stock-inline-bw-positive = b&w positive
output-kind-edited = Edited image
output-kind-3f = 3F file
output-kind-raw = Raw
output-kind-raw-negative = Raw negative
output-kind-edited-tip = The picture with your edits, in the format and size you set.
output-kind-3f-tip = The scan file with its settings. The pixels do not change.
output-kind-raw-tip = A linear DNG. Flexdrum inverts negatives. Slides are as scanned.
output-kind-raw-negative-tip = A linear DNG of the negative as scanned. Flexdrum does not invert it.
fixity-ok = Verified
fixity-damaged = Possibly damaged
fixity-metadata = Metadata changed outside Flexdrum
fixity-changed = Changed outside Flexdrum
fixity-missing = Missing
paste-group-tone = Tone
paste-group-color = Color
paste-group-engine = Film and conversion
paste-group-sharpening = Sharpening and noise
paste-group-dust = Dust and grain
paste-group-crop = Crops
paste-group-orientation = Orientation
paste-group-tone-detail = Brightness, contrast, curves, levels, gamma
paste-group-color-detail = Saturation, color correction and LUT
paste-group-engine-detail = Film type, conversion, exposure and balance
paste-group-sharpening-detail = Unsharp mask, modern sharpener and noise reduction
paste-group-dust-detail = Dust repair and the grain filter
paste-group-crop-detail = The crops drawn on a preview, as fractions of the frame
paste-group-orientation-detail = Rotation, mirroring and straightening
paste-inline-tone = tone
paste-inline-color = color
paste-inline-engine = film and conversion
paste-inline-sharpening = sharpening and noise
paste-inline-dust = dust and grain
paste-inline-crop = crops
paste-inline-orientation = orientation
# $turn: none, right, half or left. $flipped: yes or no.
orient =
    { $turn ->
        [right] 90° right
        [half] 180°
        [left] 90° left
       *[none] {""}
    }{ $turn ->
        [none]
            { $flipped ->
                [yes] flipped
               *[no] {""}
            }
       *[other]
            { $flipped ->
                [yes] , flipped
               *[no] {""}
            }
    }
age-seconds = { $s } s
age-minutes = { $m } min
age-hours = { $h } h
out-sharpen-off = Off
out-sharpen-low = Low
out-sharpen-standard = Standard
out-sharpen-high = High
space-custom = Custom profile
space-unconverted = No conversion
gray-gamma-18 = Gray gamma 1.8
gray-gamma-22 = Gray gamma 2.2
gray-srgb = Gray sRGB curve
band-thin = thin
band-normal = normal
band-dense = dense
hue-red = Red
hue-green = Green
hue-blue = Blue
hue-cyan = Cyan
hue-magenta = Magenta
hue-yellow = Yellow
conflict-counter = Add a number
conflict-skip = Skip
conflict-overwrite = Replace
preset-3f-flexcolor = FlexColor 3F
preset-3f-flexdrum = Flexdrum 3F
# $file: tiff or dng. $inverted: yes or no.
preset-raw =
    { $file ->
        [tiff] linear TIFF
       *[dng] linear DNG
    }, { $inverted ->
        [yes] negatives inverted
       *[no] negatives not inverted
    }
preset-head = { $format } { $bits }-bit
preset-head-lossless = { $format } { $bits }-bit lossless
preset-head-quality = { $format } { $bits }-bit q{ $quality }
preset-long-edge = long edge { $px } px
preset-short-edge = short edge { $px } px
preset-fit = fit { $width } × { $height } px
preset-percent = { $percent }%
preset-full-size = full size
preset-flat = flat
