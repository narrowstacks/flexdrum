# Developer options

Settings > Developer holds aids for finding and reporting bugs. Everything in it is off by
default except a log of errors and warnings and the redaction of private details from
diagnostics. The choices are kept in `settings.json` under `dev`.

## Performance

- **Overlay**: Off, FPS, Graph or Full, drawn in the viewer's top left corner on a dark
  translucent plate so it reads on any theme and picture.
  - FPS: viewer frames in the last second and the time since the frame before. "viewer idle"
    when nothing drew for a second.
  - Graph: the last 120 frame intervals, newest on the right; green within 60 fps' 16.7 ms,
    amber within 30 fps', red beyond, with a line at 16.7 ms.
  - Full: the time to build the last viewer frame (and the longest kept), renders per second of
    the viewer, the other regions and the window, tiles ready in view, tiles rendered per second
    and still queued, GPU images alive and made per second, the app's resident memory, the
    background jobs (renders, tile jobs, saves, a scan) and the slow frames counted.
  - The overlay is a view of its own over the viewer, refreshed twice a second, so it never
    draws the viewer itself. A "frame" is a render of the viewer region (`perf::frame`). The
    numbers are taken at each refresh (and when a setting changes), not as it draws, so drawing it
    again shows the same ones.
- **Slow frames**: logs a warning for each viewer frame that takes over 50 ms to build.

The counters behind the overlay (`crates/flexdrum/src/perf.rs`) are relaxed atomic adds and
always on, as the UI test harness's `bench` uses them too. Frame times are recorded only while the
overlay or the slow-frame log is on; off, the check is one atomic load per viewer frame.

## Viewer

- **Tiles**: outlines each full-resolution tile in view with its column and row, white once
  ready, red while it renders.
- **Redraws**: rings each region (viewer, panels, filmstrip, library) in a new color every time
  is asked to draw again, to see which parts a change redraws.

## Log

The log file is `Logs/flexdrum.log` in the config folder
(`~/Library/Application Support/Flexdrum` on macOS, `~/.config/Flexdrum` on Linux,
`%APPDATA%\Flexdrum` on Windows). It rotates at 5 MB and keeps three older
files (`flexdrum.1.log` newest). Show Log in Finder (Show Log in Folder on Windows
and Linux) and Open Log open it.

- **Level**: Error, Warn (default), Info, Debug or Trace, applied at once.
- **Detail for**: areas that get the chosen level: scanner and transport (`flextight*`),
  imaging, files and library, scanning sessions and batch, the interface. Areas switched off,
  and other crates (GPUI and its dependencies), keep only warnings and errors.
- **SCSI**: one line per command sent to the scanner (`flextight::scsi` target), with the reply's
  length and, for replies of 16 bytes or less, its bytes. Image lines, data sent to the scanner
  (calibration, firmware) and longer mode pages (which hold the serial number) are never logged.
  It does not depend on the level.

`RUST_LOG` still prints to stderr as before, independently of the file.

## Bug reports

- **Copy Diagnostics** puts a text report on the clipboard: app version and commit, OS,
  architecture, the connected scanner and its firmware revision, the settings that change
  behavior, and the last 40 lines of the log.
- **Save Diagnostics Bundle** asks for a place and writes a folder with the report (500 log
  lines), `settings.json` and every log file. A network secret in `settings.json` is always
  written as `<removed>`, and a `settings.json` that is not valid JSON is left out.
- **Privacy**, on by default: the home folder becomes `~`, the user name `<user>`, and the serial
  number of each scanner this computer has used `<serial>`, in every file of the bundle and in
  **Copy details**. The serial numbers come from the connected scanner, the statistics and the
  state backups.

No image data is ever included.

## Not done

- A live log pane in the window: the file and Open Log cover it for now.
- Per-frame GPU time: GPUI does not expose it; the overlay shows the build time on the main
  thread and the GPU image uploads instead.
- A zip instead of a folder for the bundle (no archive crate in the app yet).
- A simulator switch: Use Simulator is already in the toolbar and the Scanner menu.
