# Glossary

Domain terms for Flexdrum. Use these names in code, issues and docs.

- **Preview**: a low-resolution (take 4) scan of a whole frame, used to place crops.
- **Frame**: one opening (aperture) of a film holder, with its size in cm.
- **Holder check**: an opt-in setting (off by default; FlexColor has no equivalent). When on, a
  batch reads the holder's code strip before each job, never during a scan. A different holder or
  an empty drum stops the batch ("holder changed") and the jobs not scanned fail and can be
  retried.
- **Crop**: a rectangle on a preview, stored as fractions (0 to 1) of the preview in film
  orientation, plus the quarter turns and mirror of the scan it makes (its output orientation).
- **Scan crop**: the part of a saved scan that shows and exports, stored in the scan's setting in
  FlexColor's keys (cm of the stored image, `fff_format::crop`). At most one; the file keeps the
  whole scan. Made in Edit with **Crop Scan**.
- **Crop look**: a crop's own film type and conversion in a batch ("Crop N develops as"); "As
  batch" takes the preview's. Only the setting saved with the scan changes, never the 3F's pixels.
- **Aspect preset**: the width to height a crop is held to while drawing and resizing (Free,
  Frame, 1:1 ... 65:24), landscape or portrait. **Frame** is the holder frame's nominal picture
  aspect, read from its name (6:7 for 60x70).
- **Skew**: a crop's fine angle in degrees (clockwise as shown), measured by frame detection.
  The crop's rectangle is the box holding the turned picture; development straightens it.
  Flexdrum state (`FlexdrumSkew`), never written to FlexColor's keys.
- **Film type Auto**: a film choice that guesses each preview's film from its colors (orange base:
  color negative; neutral: B&W negative; else positive) and shows what it picked. Picking a film
  type by hand ends it. The 3F's pixels are the same either way.
- **Size limit**: the largest 3F one scan may write (Scan section). A scan over it is taken at a
  coarser take until it fits, or the coarsest.
- **Resolution %**: a share of native (75, 50 or 25 %), FlexColor's Scan 3F resolution; scanned at
  the take at or above it.
- **Preview and scan**: one action that previews and, once the preview lands, scans its crops (or
  the frames found after the preview, or the whole frame): for holder after holder. If detection
  after the preview is on but not sure of the frames, it stops after the preview.
- **Disk space check**: before a scan, batch or batch export, its estimated bytes plus a margin (a
  tenth, at least 1 GB) are compared with the space free on the output folder's disk; short of
  room, a sheet asks first.
- **Batch export**: File > Export Marked: the filmstrip's marked scans exported one after another
  as Normal (the export settings), Preview (a 2048 px JPEG) or DNG, beside the scanner queue.
- **Checked export**: an export read back after writing: its header parses, it names a picture,
  and its data is all inside the file. Only a checked export lets batch export move its source
  3F to the Trash or Recycle Bin (opt-in per batch, never a delete).
- **Film base margin**: how much film base (rebate) Detect Frames keeps around each picture, mm;
  below zero trims into the picture.
- **Display orientation**: how a preview is turned on screen only; Flexdrum state, never written
  to FlexColor's keys. New crops inherit it.
- **Scan request**: what to scan: frame, crop in cm, dpi, zoom, white target.
- **Scan plan**: the take, window and motor positions worked out for a scan request.
- **Batch plan**: the planned jobs (name, request, plan, note) built from one preview's crops.
- **Setting**: FlexColor's Image Setting, the stored correction plus orientation for a document.
- **Film**: what a setting is for: positive, color negative, B&W negative or B&W positive. A B&W
  positive is stored as FlexColor would: a positive (FilmType 0) with a gray Mode.
- **Gray document**: one whose setting has a gray Mode (2 Gray 8, 5 Gray 16, 3 line art); it
  develops to one gray channel and exports one sample per pixel.
- **Gray mix**: how the Print and Flat engines make gray from their three developed channels:
  luminance (FlexColor's `RGBToGray` weights, the default) or a single red, green or blue channel.
  Stored in Flexdrum's `FlexdrumGrayMix` key. The classic engine always uses luminance.
- **Engine**: what renders a setting: Classic (FlexColor 4.8, shown as "FlexColor" in the UI and
  `classic` in file names), Flat or Print (density-based, for negatives and positives). The UI and
  the help call it the **conversion**.
- **Levels**: the classic engine's Shadow and Highlight (black and white points), per channel or
  for all three, in FlexColor's 8-bit units (the stored 14-bit value over 64).
- **Midtone**: FlexColor's gamma control, shown as (Gamma - 1) x 100, so 100 is neutral.
- **Shadow depth**: FlexColor's Lightness key, a lift of the darkest tones (0 is off).
- **Auto %**: how much of the histogram Auto clips at each end; 0 is FlexColor's default 0.8 %,
  below zero leaves room instead of clipping.
- **Remove cast**: whether Auto (and the black and white pickers) set each channel's end
  separately, neutralizing a cast there, or keep the channels' spread.
- **Neutral point**: the classic engine's gray (the Gray key): the 8-bit color the gray picker
  read, which the render makes neutral.
- **Neutral preset**: a saved neutral (a classic neutral point, or Print and Flat balance
  offsets) applied to other pictures; app settings, not a FlexColor key.
- **Setup**: FlexColor's name for a named setting to start from or apply. A **full setup** is a
  whole setting whose paste groups are applied; a **tool setup** holds one tool's keys
  (sharpening, a curve, slider values) and sets only those. The **default** setups for positive
  and negative film are what new previews, and scans of crops with their own film type or
  conversion, start from, with the film and engine picked for them. A **film stock's setup**
  replaces the default for pictures on that stock.
- **Gradation curves**: FlexColor's seven tone curves (RGB, R, G, B, C, M, Y; up to 10 points,
  0 to 255), stored in the Gradations key for every engine. Print and Flat apply them after
  their develop.
- **Tone finder**: the curves' picker; it marks where a clicked tone of the picture enters the
  shown curve, so a point can be added there.
- **Auto Adjust**: fits levels (classic) or film base and ranges (Print, Flat) on the selected
  crop of a preview, or the whole image, keeping the other adjustments. **Auto on each new
  crop** runs it when a crop is drawn.
- **Input profile**: the ICC profile that describes the classic engine's output as scanner device
  RGB: FlexColor's "Flextight X1 848 & 646" from the user's install, or Flexdrum's labeled
  approximate stand-in.
- **Output space**: the color space an export is converted to and tagged with (sRGB, Adobe RGB,
  ProPhoto, Display P3, or no conversion; gray gamma 1.8/2.2 for gray documents), or a custom
  RGB or gray ICC profile the user chose.
- **Credit**: the default byline, copyright and keywords from Settings > Output that every export
  carries. The roll's own byline and copyright win; keywords are added to the roll's and frame's.
- **Display profile**: the monitor's ICC profile the viewer converts to after the output space
  (macOS: the window's screen; elsewhere sRGB or a chosen file). The densitometer never uses it.
- **Linear DNG**: a DNG export for raw editors. Its content is either the scan (the calibrated
  linear data; for a negative, a raw negative the editor inverts, white balanced on the film
  base) or a negative's linear positive (the Flat/Print engine's scene-linear result before any
  output curve).
- **Look LUT**: a develop's per-pixel color and tone (engine, adjustments, output space) as a
  `.cube` 3D LUT for other apps. Sharpening, dust repair and orientation are not in it. A
  **roll look** is one made from a frame that follows its roll fit.
- **Creative LUT**: a `.cube` 3D LUT from elsewhere, laid over the finished Print or Flat picture of a
  color negative (the LUT section). Its input is sRGB, unlike a look LUT's.
- **Log TIFF**: a look LUT's input: the uncorrected scan as a 16-bit TIFF with each linear
  sample v stored as `ln(v) / ln(16383)`.
- **Raw histogram**: the histogram of the linear scan data before development (shown beside the
  default Output histogram), to judge exposure and the film base. Like the output histogram it
  counts only the selected crop when there is one.
- **Before**: the left half of before/after: the setting as last saved (or opened), or the
  defaults for the document's film type with its orientation kept.
- **Development**: turning linear scan data into a corrected, oriented image using a setting.
- **Adjustments**: the user-facing slider values for the engine in use.
- **Paste group**: one of the parts of copied adjustments that Paste Adjustments Selectively moves
  on its own: tone, color, film and engine, sharpening, dust and grain, crops, orientation.
  Mirrors FlexColor's grouping of `ImageCorrection` keys.
- **Filmstrip badge**: a mark on a filmstrip cell: the negative engine, the 3F flavor
  (FlexColor or Flexdrum) with saved or unsaved, and failed scan jobs.
- **Knob**: one adjustment slider as `flexdrum_imaging::knobs` describes it: label, range, step,
  neutral value, number format, and how it reads and writes a setting. The app builds its
  sliders from that list.
- **Edit history**: one document's undo/redo stack, where one user gesture is one step. For a
  scan in the library each finished step is also a **history step** kept in the library, so undo
  and redo work across closing and relaunching.
- **Library**: the database (`library.sqlite` in the config folder) of rolls, scans, their
  files, thumbnails, history steps and snapshots. It indexes the scan files; they stay the
  source of pixels.
- **Library scan**: one file's pixels with one line of edits in the library. Its first history
  step, **As scanned**, is the file's own setting.
- **Snapshot**: a named state of a library scan ("Print version"); restoring it, like restoring
  any step, adds a step.
- **Virtual copy**: a second library scan of the same file with its own settings, history and
  rating; no pixels are copied.
- **Content hash**: SHA-256 of a scan file; how the library recognizes a file that was moved or
  renamed (**relinking**).
- **Cache folder**: one folder of entries rebuilt from scan files on demand (a saved scan's view
  and focus measurements so far), with one size cap and least-recently-used eviction (Settings >
  Viewer > Cache). Entries are keyed by the scan data hash, so a settings-only save keeps them.
- **Fixity check**: re-hashing library files to find ones whose bytes changed without Flexdrum
  writing them. Read-only. Results per file: verified, **possibly damaged** (other bytes, same
  size and modification time), **metadata changed** (other bytes, same scan data, newer time),
  **changed outside Flexdrum** (other scan data, newer time), or missing.
- **Scan data hash**: SHA-256 over the strips of a file's first image (IFD0, the scan itself),
  kept next to the content hash; the stored preview and settings tags are metadata.
- **Pixel hash**: SHA-256 of an export's encoded image data (a TIFF's strips in order, a JPEG's
  scan, PNG or WebP image chunks), kept for round-trip editing to tell a retouch from a metadata
  edit. Not the scan data hash, which digests each strip on its own.
- **Backup folder**: a folder with copies of scans. A file in it whose hash equals a library
  file's recorded content hash is a **verified backup copy** of it.
- **Acquisition**: one finished scan's pixels plus everything known about how it was made.
- **Dark noise level** (dark std dev): the scanner's dark-signal standard deviation, which drives the classic engine's dark color filter.
- **Density**: `D = -log10(T)` per channel, with T the transmittance relative to open light
  (no film), taken from the linear scan after the pedestal. Scanner density, not Status M.
- **Density scale**: the reference a density is taken against (`DensityScale`). The scanner scale
  is the Density above (densitometer, frame detection); the full scale has no pedestal and takes
  16383 as open light (Print and Flat engines, rebate sampling, dust detection), and reads about
  0.026 D thinner, more where the pedestal matters.
- **Film base**: the density of clear, unexposed film (base plus fog), per channel. Net density
  is density over film base.
- **Bounded reading**: a density the scanner cannot measure exactly: at most the shown value
  when a sample is clipped at full scale, at least the noise limit when the signal is lost in dark
  noise.
- **Rebate**: the clear, unexposed film between and around the pictures; the Print and Flat
  engines sample the film base there when frame detection finds it.
- **Gray line**: the red and blue density that a gray has at each green density on a color
  negative. The Print and Flat fits find it in the picture and take the red and blue ranges from it.
- **Roll fit**: one film base and set of density ranges fitted over every frame of a strip or of
  several scans and shared by them (Flexdrum state in `FlexdrumEngine`), so a roll develops
  alike. A frame can opt out and use its own fit.
- **Roll**: one roll or sheet batch of film as cataloged: label, camera, lens, film stock, EI,
  development, dates, place, photographer and notes, with an id like the roll fit's. Kept in the
  library (the config folder's `Rolls` JSON files when it cannot be opened) and copied into each
  scan's Flexdrum metadata (`Roll`).
- **Current roll**: the roll new scans join; each crop scanned gets its next frame number. A batch
  of another film type or film size than the roll's last batch starts a new roll; a holder
  change alone does not.
- **Frame number**: a scan's number on its roll (text, e.g. "12" or "12A"), with the frame's own
  caption and overrides (`Frame` in the Flexdrum metadata). Not the holder **Frame** above.
- **Film stock**: an entry of the stock list (`data/stocks.toml` plus the user's `stocks.toml`):
  name, aliases, type, box ISO, process, suggested engine and DX numbers.
- **DX edge code**: the two-track bar code (clock and data) exposed along one edge of 35 mm
  film, below the perforations; it carries the **DX number** and an **edge number**.
- **DX number**: the film's product code on the edge code, part 1 and part 2 ("95-7"; part 2 is
  the generation). Stocks list theirs; ones the user assigns are kept in `dx-codes.toml`.
- **Edge number**: the frame number printed and coded on the film's edge ("12", "12A" for the
  half-frame mark; the leader runs "XX", "X", "00", "0" before frame 1). A crop scanned onto a
  roll takes the edge number under it.
- **Frame code**: the optional single-track 3-of-9 bar code on the edge across from the **DX
  edge code**, carrying only the **edge number** (ISO 1007 6.2).
- **Name preset**: a named file name template (variables like `{roll}`, `{frame_no:2}`,
  `{seq:4}`) with a conflict policy; built-in or the user's. One names batch scans, one exports.
- **Conflict policy**: what a preset does when its file exists: add a number, skip, or replace.
- **Exposure report**: a roll's negatives measured frame by frame (shadow, mid and highlight
  density over the roll's film base) with a plain verdict: normal, underexposed or overexposed
  about N stops, possibly pushed, plus warnings for metering that varied and film base that
  drifts (fog, light leaks). Library > roll > Exposure report, `flexctl roll report`.
- **Thin, normal, dense**: where a frame's shadows sit over the film base in the exposure
  report: thin under 0.06 D, dense over 0.40 D.
- **Roll sheet**: a roll and its frames as CSV or JSON, for logging shots in other apps
  (`flexctl roll sheet` and `apply`).
- **Contact sheet**: a roll (or the Library's filtered scans) printed as a grid of frames with
  their frame numbers, captions and the roll's details, as a PDF or JPEG pages
  (`flexctl contact-sheet`).
- **Crosstalk correction**: a neutral-preserving 3x3 matrix on the normalized densities that
  undoes part of the dyes' overlap; its strength is an adjustment of the Print and Flat engines.
- **Reference** (reference picture): a picture of the same frame from elsewhere (a lab scan, an
  earlier scan, a photo of a print) that a negative's develop is matched to. Read once for the
  match; Flexdrum keeps only the fitted adjustments.
- **Reference match**: fitting a Print or Flat develop (exposure, balance, contrast, crosstalk and
  the red and blue density ranges) so its render of the frame looks like a reference. The
  reference is first **registered**: found on the scan whatever its turn, mirroring, slight tilt,
  crop and size. Reported as mean Delta E before and after.
- **Focus map**: sharpness per tile of a scan, measured as the steepest pixel step over local
  contrast and shown relative to the sharpest part of the frame (red soft, green sharp, clear
  where there is too little texture to judge).
- **Soft side**: a third of the frame (an edge, or the center) clearly softer than another, the
  same way all along the frame; the sign of film bowed or not lying flat. Warned after each scan.
- **Focus peaking**: crisp edges tinted in the densitometer's loupe.
- **Job notification**: a text-only message about an unattended batch (done, failed, stalled,
  scanner disconnected), shown by the OS or only recorded in the UI harness. The rules live in
  `flexdrum::notify`; nothing leaves the computer.
- **Batch log**: `flexcolor-log.jsonl` in the output folder, one JSON line per job that ended
  (saved, failed, canceled, removed), shown in the queue popover's Log tab and used to estimate
  how long a job at a given dpi takes.
- **Lost connection**: the scanner went away (cable, power) or stopped answering mid-command.
  Flexdrum closes the connection, fails the running job with the reason and the queued jobs as
  "not scanned", so Retry picks them up after reconnecting.
- **Partial scan**: the rows a scan read before it failed, with the rows it planned. The scan
  interface (`flextight::api`, remote sessions, Python) hands them back with any failure and
  leaves the choice to the caller. The app keeps them only when the connection was lost: the
  failed job offers Save partial scan; the 3F is named like the scan, as tall as the rows
  received, and marked partial in its provenance and the batch log. Nothing is saved unless
  asked (`flexctl scan --keep-partial`).
- **Reconnect**: connecting again to the scanner of a lost connection. After it went away, or
  after a sense error that needs a power cycle, Flexdrum waits for it to come back and reconnects
  by itself; after it stopped answering, the toolbar's Reconnect does it once it has been turned
  off and on.
- **Sense error**: an error code the scanner returns with a failed command (sense key and ASC,
  written like FlexColor as e.g. 0931). Flexdrum shows FlexColor's name for it and what to do.
- **Background task**: work going on besides the window (the scanner, saves, exports, imports,
  waiting for a lost scanner), listed in the queue popover's Tasks tab. Quitting while one that
  would be cut short runs asks first.
- **Simulator fault**: misbehavior the simulator plays on request (busy, sense error, stall,
  unplug, replug) to test the driver and the app without hardware (`SimFaults`).
- **Retry**: queueing a failed job again as a new job with the same plan, name and crop; its log
  line names the job it retries.
- **Stall**: a running batch that has made no progress (no rows, progress step or job change) for
  the stall time in Settings. Judged from time alone; the scanner reports no stall state.
- **Dust mask**: the pixels the dust repair treats as damaged: what the detector (FlexColor's
  test or Auto) marks, with the dust edits applied.
- **Dust edits**: brush strokes over the dust mask that add marks the detector missed or clear
  ones it got wrong, and rejections; one undo step per stroke. Flexdrum state in the setting
  (`FlexdrumDustEdits`), in scan pixels, never written to FlexColor's keys.
- **Spot**: a connected group of detected pixels of the dust mask (8-connected).
- **Rejection**: a dust edit that marks every detected spot it touches as rejected, whole,
  whatever the level makes of it: the spot shows (a dim red outline) but is not repaired. A
  restore undoes it. Stored as a stroke at the clicked point, not as pixels.
- **View**: the downscaled linear copy of a document (at most 2400 px on the long side, 1600 px
  under the Reduced performance profile) that every edit re-renders on screen.
- **Tile**: a 512 px square of a document's full-resolution render, drawn over the view when the
  viewer zooms past the view's resolution, with its own clipping and dust mask overlays; the
  "before" of a before/after has tiles too. Tiles are kept until the setting or display changes.
- **Navigator**: the small picture of the whole image the viewer shows while zoomed in, with the
  part in view outlined; clicking or dragging on it moves the view.
- **100 %** (Actual Pixels): one of the scan's own pixels per screen point.
- **Dust mask**: the per-pixel marks of what the dust repair fills (dust, scratches), made by a
  dust detector and, where edited, by the user's brush strokes. Shown by Show dust mask.
- **Dust detector**: what makes the dust mask: FlexColor (the exact port of FlexColor's local
  test) or Auto (Flexdrum's multi-scale detector).
- **Dust candidate**: a connected group of pixels a detector finds before deciding whether it
  is dust or picture detail (stars, highlights, hair in the picture).
- **Candidate score**: Auto's 0 to 1 judgment of how much a dust candidate looks like dust
  (sharp edge, flat core, contrast against the film around it, length, on B&W a tint against
  the silver). Level sets the least score kept.
- **Infrared cleaning**: dust removal from an extra infrared scan (Digital ICE, iSRD, VueScan
  Infrared clean). Flextight scanners have no infrared channel, so Flexdrum never has one; it
  also fails on silver B&W film.
- **Silver B&W film**: traditional black-and-white film whose image is metallic silver
  (Tri-X, HP5). **Chromogenic B&W film** forms a dye image in C-41 instead (XP2, BW400CN).
- **Inpainting**: filling the pixels of a mask from their surroundings. Flexdrum's run fill is
  FlexColor's; a **grain-aware fill** fills the smooth picture and the grain separately so the
  grain continues across the repair.
- **Dust fill**: how the dust repair fills the dust mask, chosen in the Dust section: **FlexColor**
  (FlexColor's run fill: neighbor means, then interpolation along a row or column) or
  **Texture** (the **texture fill**: each defect healed from a nearby piece of clean film whose
  surroundings match, grain and structure included, blended into its edge). Follows the detector
  unless chosen: FlexColor's detector uses FlexColor's fill, Auto the texture fill.
- **Linked export**: an export (made with the **Link exports to their scan** setting on, which is
  off by default) that records its source scan, setting and export choices in its
  XMP (Flexdrum's namespace) or, for AVIF, a `.flexdrum.xmp` sidecar. **Edit in Flexdrum** opens
  its source scan with that setting; **Update Export** renders again over the same file, keeping
  the metadata other programs added.
- **Export origin**: what a linked export records: source scan id, content hash and path, the
  setting, the export choices and the pixel size.
- **Image data hash**: SHA-256 of an export's encoded picture alone (not its metadata); a changed
  hash means the picture was edited in another program.
- **Developer pane**: Settings > Developer: the performance overlay, tile outlines, the repaint
  flash, the log file and bug report helpers (docs/developer-options.md). Off by default.
- **Performance profile**: Settings > Performance: Auto, Full or Reduced, and the settings it
  sets (working size, zoom tiles, scan memory, threads, live scan rate, animation, JPEG tables,
  effects quality, scan line glow, preview color accuracy), each still changeable. Full is the
  app as it always ran; Reduced makes each lighter for older and low-end computers; Auto picks
  Reduced on an Intel machine with 8 GB or less, or 4 cores or fewer. Changing one of its settings shows
  the profile as **Custom**. Not the ICC profiles above.
- **Performance overlay**: frame rate, a frame time graph and the work behind the viewer's
  frames, in the viewer's corner (Off, FPS, Graph, Full).
- **Viewer frame**: one render of the viewer region; what the overlay's frame rate counts.
- **Log file**: `Logs/flexdrum.log` in the config folder, at the level and areas chosen in the
  Developer pane, rotated at 5 MB.
- **SCSI trace**: a log line for every command sent to the scanner, switched on in the
  Developer pane.
- **Bring-up kit**: `flexctl bringup`, the guided first-connect session for real hardware; it
  sends only read-only commands and what FlexColor sends to read a holder and preview.
- **Bring-up bundle**: the folder one kit session writes: manifest, recorded trace, state backup,
  usage samples, holder reads and previews.
- **Recorded trace** (`trace.jsonl`): every command and reply of a session in full, which a
  **replay** serves back to the driver, failing at the first command that differs.
- **State backup**: a read-only snapshot of a scanner's mode pages (focus points, CCD center,
  defect spans, board ids, firmware), kept per serial number; nothing restores it.
- **Diagnostics**: a text report for bug reports (version, commit, system, scanner, settings,
  recent log); a **diagnostics bundle** is a folder with it, the settings file and the logs.
  Never any image data.
- **Pass** (statistics): one preview, batch scan or export that ended, as Settings > Scanner and
  `flexctl stats` count it. A batch job removed or canceled before the scanner started it is not
  a pass.
- **Frames saved** (statistics): scans saved to a file. **Scans** are batch jobs the scanner ran
  to the end, saved or failed.
- **Scanning time**: scanner seconds of previews and scans, from the scanner starting a pass to
  its end.
- **Simulator usage**: passes and events of the simulated 848, recorded with a flag and left out
  of the statistics unless "Include the simulator" is on.
- **Cleaning reminder**: an opt-in strip over the status bar when the drum and glass are due for
  cleaning (every N scans or days, whichever first); Mark cleaned records a cleaning and starts
  the count again, Later hides it until the next launch.
- **Usage log** (scanner): the counters the scanner keeps itself (LOG SENSE page 0x30): power-on
  time, power-ups, film and reflective scans and their light-on time, feeder and flatbed counts.
  Not Flexdrum's statistics, which count only what Flexdrum did.
- **Service record**: the counters and date of the last service in the scanner's NVRAM. With the
  usage log it gives FlexColor's **service interval** verdict: 25,000 scans (15,000 through a
  feeder) or 12 months, whichever comes first; due over 91 %, overdue over 100 % or after a year.
- **Backfill** (statistics): reading the output folder's batch log into new statistics once, so
  earlier batch jobs count.
- **Units**: the length unit (mm, cm, inch or pixels) for the crop place and size fields, the
  grid spacing and print sizes, chosen in Settings > Viewer. Pixels are the finished scan's.
- **Grid**: evenly spaced lines over the image to check horizons and verticals (View > Grid).
- **Print size** (export): an export size given as a long edge in cm or inches at a resolution in
  ppi, which sets the pixel size and is written to the file as its resolution.
- **Open in App**: opening an export in the application chosen in Settings > Output (File > Open
  in App, or automatically after each export).
- **Finish sound**: an opt-in sound when a batch ends (Settings > Notifications).
