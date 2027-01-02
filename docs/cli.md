# flexctl: the command line tool

`flexctl` scans with a Flextight, converts and inspects 3F files, manages rolls and the scan
library, and finds frames and focus problems. It does what the app does, without a window, so it
fits shell scripts and cron jobs. For worked scripts see [cli-examples.md](cli-examples.md).

```sh
cargo run -p flexctl -- --help      # from a checkout
flexctl --help                      # once built or installed
flexctl <command> --help            # every command and flag
flexctl --version
```

Every example here was run against the simulator. Output shown is from `flexctl 0.1.0` and may
differ slightly as the tool changes: `--help` is the authority on flags.

## Contents

- [Scanner or simulator](#scanner-or-simulator)
- [Exit codes and output streams](#exit-codes-and-output-streams)
- [JSON output](#json-output)
- [Environment variables](#environment-variables)
- [Scanner commands](#scanner-commands): `list`, `info`, `capabilities`, `load-fpga`, `frames`, `plan`, `scan`, `preview`, `check-focus`, `firmware`, `bringup`, `serve`, `service`
- [File commands](#file-commands): `convert`, `inspect`, `profile`, `build-profile`
- [Analysis commands](#analysis-commands): `detect`, `dx`, `focus`, `resolve`, `negative`, `match`
- [Round-trip editing](#round-trip-editing): `export-info`, `update-export`
- [Rolls and names](#rolls-and-names): `roll`, `names`
- [Library commands](#library-commands): `library`, `contact-sheet`, `stats`
- [Installing and updating](#installing-and-updating): `self-update`, `licenses`
- [Output options](#output-options-for-scan-and-convert)
- [Driving flexctl from another program](#driving-flexctl-from-another-program)

## Scanner or simulator

Only a few commands touch a scanner: `list`, `info`, `capabilities`, `load-fpga`, `scan`,
`preview`, `check-focus`, `serve`, `bringup run` and `bringup usage`. Everything else reads
files, the library or tables built into the program, and works on any machine.

A built-in simulator stands in for hardware. Give `--sim` to any of those commands. It is a
Flextight 848 unless `--sim-model` names another scanner (`flexctl list --sim` shows them):

```sh
flexctl info --sim
flexctl scan --sim --frame 24x36 --dpi 800 -o test.fff
flexctl scan --sim --sim-model photo --frame 60x60 -o photo.fff
```

By default the simulator scans a test chart. Steer it with environment variables (see below):
`FLEXDRUM_SIM_IMAGE` scans an image you give it, `FLEXDRUM_SIM_STRIP` scans a synthetic film
strip, and `FLEXDRUM_SIM_FOCUS_TILT` tilts the film to test focus checks. Scans take a fraction of
a second; set `FLEXDRUM_SIM_SPEED=1` for realistic timing.

Without `--sim`, `scan` and `info` use the first Flextight found. `--device ID` picks one when
several are connected (ids come from `flexctl list`). The driver has scanned with a real 848 on
Windows and on a Big Sur era iMac, and with a real Photo on Linux; other models and the macOS 26
ASFireWire path are still unverified (see [hardware bring-up](roadmap/hardware-bring-up-848.md)).

**Scanner access on Linux.** Only root may use a SCSI device, or search for a SCSI scanner that was
turned on after the computer, until the system says otherwise. The `.deb` sets that up. For any
other install, run this once:

```sh
curl -fsSL https://raw.githubusercontent.com/narrowstacks/flexdrum/main/packaging/linux/scanner-access.sh | sudo sh
```

It installs a udev rule, and a small script with its polkit policy (the file lists them). Where
`/usr` is read-only (Fedora Silverblue, SteamOS) it installs only the rule, and the search asks for a
password.

Both work only for the person at the computer. For `flexctl` over SSH or as a service (a scanner host
that runs `serve`), end the command with `sudo sh -s -- --host`, also with the `.deb`, then restart
the computer. It adds you (or the user of `--user NAME`) to the group `flexdrum`, which may use the
scanner and search for it without a password, also where `/usr` is read-only.

A Photo, Precision or Progression forgets its firmware when it is turned off. `--microcode FILE`
names the firmware file from the `Firmware` folder of your own FlexColor (`microcod.dtp` for the
Photo, `MICROCOD.3XX` for the Precisions, `Microcod.a3` for the Progressions). It takes only a file that
FlexColor 4.0.3 or 4.8 ships, and refuses a damaged one. The command sends it when the scanner needs
it, into the scanner's memory only:

```sh
flexctl scan --microcode Firmware/microcod.dtp --frame 60x60 --dpi 800 -o photo.fff
```

These scanners have run in their simulators only. They cannot read which holder is in them, so name
the frame, and they have no autofocus.

`--record DIR` (any command, real scanners only) records every command sent to the scanner into
`DIR` (`trace.jsonl` and `trace.bin`, as a bring-up bundle has them), headed by the command line,
to send with a bug report. `bringup run` always records.

## Exit codes and output streams

| Code | Meaning |
|---|---|
| 0 | Success. |
| 1 | The command failed. A line `error: ...` is printed to stderr. |
| 2 | A usage error (unknown flag, missing argument), reported by the argument parser. |
| 3 | The command ran and found a problem: `library verify` found files that changed or are damaged, `focus --fail-on-warning` got a focus warning, a `bringup run` step failed, a `bringup replay` or `fixture` check differed, or `bringup state-diff` found changes. |
| 130 | `scan` or `convert` was stopped by SIGINT (Ctrl-C) or SIGTERM (on Windows: Ctrl-C, Ctrl-Break or closing the console). The scanner was stopped cleanly, the files the run had written were removed, and `canceled` was printed to stderr. A second signal ends the process at once. |

`flexctl` never uses another code. A pipe closed early (`flexctl ... | head`) ends the process
quietly with 141, the code a shell reports for SIGPIPE (by the signal on Unix, by a broken-pipe
check on Windows).

Other commands keep the default signal behaviour: a signal ends them at once.

Streams: results go to stdout, so you can pipe them. Closing the pipe early ends `flexctl` quietly.
Errors about a file start with its path: `error: PATH: I/O: No such file or directory (os error 2)`.
Progress, `wrote PATH` lines, notes and warnings go to stderr. Two exceptions: `focus` prints its
warning to stdout, and every `library` command prints a first line `library PATH` to stderr. Set
`RUST_LOG=debug` for more log output (the default is `warn`).

Progress: `--progress text` (the default) prints one line on stderr that updates in place.
`--progress json` prints one JSON object per line instead, `{"fraction": 0.42, "phase":
"scanning"}`, with `fraction` from 0 to 1 within the phase. The phases are `calibrating`,
`scanning` (at most one line per percent, ending with 1.0) and, for `load-fpga`,
`downloading_firmware`; read unknown phases as progress too, since more may be added.
`--progress` is accepted by every command.

The default output is plain text. The tab-separated and table outputs below are stable enough for
`awk` and `cut`, but for scripts prefer `--json`.

## JSON output

`--json` is on `info`, `capabilities`, `scan`, `preview`, `convert`, `inspect`, `detect`, `dx`,
`focus`, `resolve`, `check-focus`, `library list`, `library verify`, `stats` and `roll report`. It prints
one JSON document on stdout, pretty-printed, instead of the text (progress and notes still go to
stderr, and the exit code is the same). The shape is the same everywhere:

- The top level is always one object. A command that lists things puts them in a named array of
  objects: `frames` (`detect`), `scans` or `rolls` (`library list`), `settings` (`inspect`).
- Field names are `snake_case` and keep their meaning between versions; new fields may be added, so
  read by name. Keys come out sorted, not in the order below.
- Lengths are cm, angles are degrees, times are milliseconds, numbers are rounded to 4 decimals.
  Paths are strings. A value that does not apply is `null`, not absent.

`capabilities`: `id`, `vendor`, `product`, `model`, `simulator`, `max_width_cm`,
`max_height_cm` (the largest transmissive area), `max_zoom_dpi`, `prescan`, `films` (the `--film`
values the model scans) and `frames`: one object per frame with `name` (as `--frame` takes it),
`group`, `width_cm`, `height_cm`, `reflective` and `dpis` (what a scan of the frame delivers
without `--zoom`, native first; a requested `--dpi` gets the lowest that reaches it).

`info`: `vendor`, `product`, `model`, `firmware`, `serial` (null when unreadable, with
`serial_error`), `fpgas` (`main`, `ccd`, or null), `optics` (`factory` or `defaults`),
`firmware_files` (`os`, `main_fpga`, `ccd_fpga`, `needs`; null without `--firmware`).

`scan` and `convert`: `files` (one object per file written, in the order written: `path` as given
or named, `kind` (`fff`, `tiff`, `export`, `linear`, `log`, `lut` or `dng`), `format` (`fff`,
`tiff`, `jpeg`, `png`, `webp`, `avif`, `dng` or `cube`), `width` and `height` (px, as read back
from the file; null for a LUT), `dpi` (as written in the file: an export's print size, else the
scan's scaled with any resize; null for a LUT), `bits` (per sample; null for a LUT)),
`elapsed_ms` (the whole command), `model` (the scanner the scan came from, or null), `film` (as
`--film` spells it), and the scan's `width`, `height` and `dpi`. A `--name-preset` output skipped because the file exists is not listed.

A `scan --json` whose scan fails prints `{"error": {"message": ..., "partial": ...}}` instead
(still exit 1, or 130 when stopped by a signal). `partial` is null when no rows arrived; else
`rows` (received), `planned_rows` and `files` (the 3F `--keep-partial` wrote, in the shape
above; empty without it).

`inspect`: `file`, `width`, `height` (px), `dpi`, `source` (`device_type`, `scanner_model`,
`dark_std_dev`, `frame`, `scanned` as `YYYY-MM-DDTHH:MM`, `application`, `scanner`), `settings`
(one object each: `index`, `current`, `name`, `film`, `mode`, `gray_mix`, `gamma`, `highlight`,
`shadow`, `saturation`, `engine`), `roll` and `frame` (the stored roll and frame, or null),
`provenance` (lines, or null), `compare` (null without `--compare`; else `mean_difference`,
`p99_difference` and `max_difference` per channel in 8-bit levels, the percentages of samples in
each difference band, `mean_signed_difference` and `signed_difference_by_tone`).

`detect`: `width_px`, `height_px`, `width_cm`, `height_cm`, `dpi`, `frame_name`, `film` (`slide` or
`negative`), `nominal_mm`, `margin_mm`, `elapsed_ms`, `overlay`, and `frames`: one object per
frame with `index` (from 1), `left`, `top`, `width`, `height` (the crop, as `scan --crop` takes
it), `picture_width`, `picture_height`, `skew_deg`, `confidence`, `blank`. Not available with
`--dx`.

`dx`: `px_per_mm`, `readable` (false when the image is too coarse to read codes), `elapsed_ms`,
`codes` (one object each: `x_cm`, `y_cm`, `product`, `frame`, `reversed`, `clear_bars`, `quality`,
`reads`), `frame_codes` (the 3-of-9 frame codes on the other edge, one object each: `x_cm`,
`y_cm`, `frame`, `reversed`, `clear_bars`, `reads`), `frames_trusted` (whether edge numbers can be
taken: the DX vote is confident or two frame codes agree), `product` (null without a code; else
`dx`, `agree`, `disagree`, `confident`, `stock`, `stock_confirmed`) and `pictures` (`index`,
`edge_number`, or null; from the DX code, or from the frame codes when the DX codes carry no
frame numbers).

`focus`: `width_px`, `height_px`, `columns`, `rows`, `tile_px`, `judged`, `elapsed_ms`, `map` (one
string of digits per row, as in the text), `explained_across`, `explained_along`, and `warning`:
null, or an object with `message` and `ratio`.

`resolve`: `files`, one object each: `file`, `dpi` (the scan's), `finding` (`enough`, `beyond` or
`unclear`), `useful_dpi` (null unless `enough`), `reason` (null unless `unclear`), `grain_dpi` (or
null), `tiles`, `detailed`, `elapsed_ms` and `spectrum`: one object per band with `dpi`,
`detail` (the detail's power over the grain's) and `grain` (the grain's power over its own at low
frequencies).

`library list`: `scans`, one object each: `id`, `title`, `roll_id`, `roll`, `frame`, `stock`, `film`,
`engine`, `rating` (0 to 5), `width`, `height`, `dpi`, `path`, `missing`. With `--rolls`: `rolls`,
each `id`, `label`, `scans` (a count).

`library verify`: `checked`, `bytes`, `ok`, `new_problems` (found in this run), `remaining`,
`skipped_cloud` (paths), `skipped_offline`, `skipped_busy`, `problems` (every file with a problem
now, not only new ones: `scan_id`, `status`, `path`, `backup_copies`) and `backups` (`files`,
`no_backup`, `one_backup`, `many_backups`). The exit code is 3 when `problems` is not empty.

`stats`: `file`, `period`, `since` (or null for all time), `simulator`, the counts `previews`,
`scans`, `frames`, `failed`, `retries`, `canceled`, `exports`, the sums `preview_seconds`,
`scan_seconds`, `megapixels`, `bytes`, `scan_bytes`, `export_bytes`, the averages
`seconds_per_frame` and `bytes_per_frame` (null without frames), the event counts
`calibrations`, `lost_connections`, `errors`, `focus_warnings`, `last_cleaned`, `by`, and
`breakdown`: one object per group with `label`, `scans`, `frames`, `failed`, `exports`,
`seconds`, `seconds_per_frame`, `bytes`, `bytes_per_frame`. Durations here are seconds, as the
names say.

`roll report --json` predates this and keeps its own shape (see `roll report`).

```sh
flexctl library list --rating 4 --json 2>/dev/null | jq -r '.scans[].path'
flexctl focus scan.fff --json | jq '.warning.message'
```

## Environment variables

The app, `flexctl` and the Python package read the `FLEXDRUM_SIM_*` variables through one function,
`flextight::sim::SimConfig::from_env`. Only the default speed differs: the app's is realistic.

| Variable | Used by | Effect |
|---|---|---|
| `FLEXDRUM_SIM_IMAGE` | `scan --sim` | A 3F or TIFF file the simulator scans instead of its test chart. A warning and the chart are used if it cannot be read, and always from the Python package, which cannot read scan files. |
| `FLEXDRUM_SIM_STRIP` | `scan --sim` | A synthetic strip in its own holder: `35mm`, `120`, `645` (four 6x4.5 pictures in the 60x60x3 holder) or `single`, then options: `positive`, `bw`, `bwpos`, `skew=DEGREES`, `blank=INDEX`, `pitch=CM`. Example: `35mm,positive,skew=1.5,blank=2`. `35mm-rebate` is four 35 mm frames in the 60x170 holder with the whole film width showing; add `dx=PART1-PART2` for a DX edge code and `dxframe=N` for the first picture's edge number (default 1). |
| `FLEXDRUM_SIM_MODEL` | `scan --sim` | The simulated scanner, as `--sim-model`: `848` (the default), `photo`, `precision`, `precision2`, `precision3`, `progression`, `progression3`, or another model's name such as `x5`. |
| `FLEXDRUM_SIM_COLD` | `scan --sim` | `1` starts an older scanner as after power-on, without its firmware. |
| `FLEXDRUM_SIM_HOLDER` | `scan --sim` | The inserted holder by hex code, or `none`. |
| `FLEXDRUM_SIM_FOCUS_TILT` | `scan --sim` | Film tilt: blur in mm at the right edge of the field, for example `0.3`. |
| `FLEXDRUM_SIM_SPEED` | `scan --sim` | `instant` (the default in `flexctl`), `1` (realistic timing), `4x`, `16x`. |
| `FLEXDRUM_CONFIG_DIR` | `library`, `roll`, `names`, `firmware`, `contact-sheet`, `stats`, `serve`, `export-info`, `update-export` | Use this folder instead of the app's config folder (`~/Library/Application Support/Flexdrum` on macOS, `~/.config/Flexdrum` on Linux, `%APPDATA%\Flexdrum` on Windows). It holds `library.sqlite`, `stats.sqlite`, `stocks.toml` and the firmware. Point it at a temporary folder to keep scripts away from your real library. |
| `FLEXDRUM_NO_APP_SETTINGS` | `scan`, `preview`, `convert`, `names` | `1` (or `true`, `yes`, `on`) does what `--no-app-settings` does; `0`, `false`, `no`, `off` or unset does not. |
| `FLEXDRUM_INPUT_PROFILE` | exports, `contact-sheet` | The scanner's ICC input profile. Otherwise a FlexColor install is searched, then an approximate profile is used (a note says so). |

## Scanner commands

### list

```sh
flexctl list [--sim]
```

Lists SCSI devices the transport can see, one per line: id, vendor, product and revision, and
peripheral type, tab separated. When none is attached it prints nothing on stdout and a note on
stderr, and exits 0. When none is a Flextight, Linux first searches its parallel SCSI buses again, for
a scanner that was turned on after the computer; so do the other commands that use a scanner. With
the `.deb`, or after the setup in "Scanner access on Linux", the person at the computer needs no
password for this. Otherwise `flexctl` asks for one when it
runs in a terminal. A script needs one run as root first: `sudo`, the full path of `flexctl`, and `list`.
`--sim` lists the simulated scanners (id, name and `simulated`) instead.

### capabilities

```sh
flexctl capabilities [--sim] [--device ID] [--json]
```

What a scanner can scan: its frames with their sizes and resolutions, the largest area, the zoom
limit and the films. It comes from the model, so the scanner is only identified, never sent a
command, and it needs no firmware. Use it to fill a host program's scan dialog.

### info

```sh
flexctl info [--sim] [--device ID] [--firmware DIR] [--json]
```

Identifies the scanner and reads its configuration: model, firmware revision, serial number,
FPGA versions and whether the optics use factory calibration.

```
scanner   Imacon Flextight 848 (F848)
firmware  R185
serial    SIM0000848
FPGAs     main 10 ccd 3
optics    FlexColor's default positions
```

`--firmware DIR` points at a folder with `OSCode.BIN`, `P3Main.bit` and `P3CCD.bit` and adds
`files` and `needs` lines comparing them with the scanner. Exits 1 with `no Flextight found` when
nothing is connected.

### load-fpga

```sh
flexctl load-fpga [--sim] [--device ID] --firmware DIR
```

Loads the FPGAs from the firmware files in `DIR` (your own FlexColor copy). Volatile: nothing is
written to scanner flash. The scanner needs this after every power-on. See
`flexctl firmware import` for getting the files.

### frames

```sh
flexctl frames [--model MODEL]
```

Lists the frames (holder apertures) of the 848, or of `--model` (`photo`, `precision2`...), with width, height and native resolution. Needs no
scanner. Names are matched case-insensitively; names with spaces or slashes need quoting, for
example `--frame "35 mm Slide"`.

### plan

```sh
flexctl plan [--model MODEL] [--frame NAME] [--dpi N] [--crop L,T,W,H] [--zoom]
```

Shows what a scan would do without scanning: optical resolution, binning, pixel size and file
size. Needs no scanner.

```
$ flexctl plan --frame 24x36 --dpi 1000
field width   3.222 cm
optical dpi   6300 (binning x4 -> 1575 dpi delivered)
pixels        1998 x 2480
size          29.7 MB as 16-bit RGB
```

The scanner can only deliver certain resolutions, so the delivered dpi can differ from `--dpi`.
`scan` says so on stderr (`note: the optics cannot deliver 800 dpi here; scanned at 1575 dpi`).

Geometry options, shared with `scan`:

| Flag | Default | Meaning |
|---|---|---|
| `--frame NAME` | `60x60` | Holder aperture, from `flexctl frames`. |
| `--dpi N` | native for the frame | Output resolution. Rounded to what the optics can do. |
| `--crop L,T,W,H` | whole frame | Crop in cm from the frame's top-left corner. |
| `--zoom` | off | Zoom the lens to the crop for more real resolution. The crop must be centered. |
| `--white-level L` | 1.0624 | Where open light lands, as a fraction of full scale (0 to 2). FlexColor's level clips clear film base; 0.9 keeps it below full scale for programs that invert negatives from the raw scan. |

### scan

```sh
flexctl scan [--sim] [--device ID] [geometry] [output options] [--autofocus] [-o FILE.fff] [--no-serial] [--keep-partial] [--json]
```

Scans to a 3F file and, with the output options below, to TIFF, JPEG, PNG, WebP, AVIF, DNG, LUT
and other exports in the same run. The file is the lossless Flexdrum 3F variant unless you give
`--flexcolor`. `-o` may be left out when another output is given (`--linear`, `--tiff`,
`--export`, `--dng`, `--log` or `--lut`); then no 3F is written, and an export has no scan to
link to. With no output at all, `scan` is a usage error (exit 2).

| Flag | Meaning |
|---|---|
| `-o, --output FILE` | The `.fff` to write. A folder when `--name-preset` or `--name-template` is used. |
| `--autofocus` | Sweep the focus before the scan and move both carriages to the sharpest position, as FlexColor's "auto focus on final scan". Try `check-focus` first to see the sweep. |
| `--no-serial` | Leave the scanner serial number out of the file's metadata. |
| `--keep-partial` | When the scan fails after rows arrived (a lost cable, say), write those rows to the `-o` 3F: as tall as the rows received, marked partial in its provenance (`inspect` shows it), with no exports. The exit code is still 1. Needs `-o`. A stop by signal keeps nothing. |
| `--json` | Print the files written as one JSON object (see [JSON output](#json-output)); on a failed scan, the error. |
| `--sim`, `--device` | See above. |

The scan fits levels (or negative parameters) from the scan itself, so the 3F opens already
corrected. Set `--film` to match what is in the holder, and add `--engine print` or `flat` for
color negatives.

```sh
flexctl scan --sim --frame 60x60 --dpi 800 --film negative --engine print \
  -o neg.fff --export neg.jpg --long-edge 2000
```

### preview

```sh
flexctl preview [--sim] [--device ID] [--frame NAME] [output options] [-o FILE.fff] [--no-serial] [--json]
```

A quick low-resolution pass over the whole frame, as the app's preview (take 4: 800 dpi for
60x60, 1575 dpi for 24x36). Without `--frame` it reads the inserted holder's code strip and
previews the frame it names, printing `frame NAME (from the holder)`. It writes the same outputs
as `scan`, or none: with no output it still runs, which hands the holder back to its loading
position as any scan does (after `check-focus`, say). `--json` and failures are as for `scan`;
there is no `--keep-partial`, crop, resolution or autofocus.

```sh
flexctl preview --film negative --engine print --export holder.jpg
```

### check-focus

```sh
flexctl check-focus [--sim] [--device ID] [geometry] [--start STEPS] [--json]
```

Runs the focus sweep that `scan --autofocus` runs, without scanning: 400 lines of the crop's
middle line, the lens 50 steps further back on each. Prints each line's lens position (carriage
steps from the planned focus) and sharpness as a bar chart, then the correction autofocus would
apply, or `no clear peak` when the crop has too little detail. A clear sweep rises to one peak
and falls off on both sides.

| Flag | Meaning |
|---|---|
| `--start STEPS` | Start the sweep this many steps from the planned focus instead of +10000 (half the range). The peak should stay at the same lens position: a check that the sweep follows the lens. |
| `--json` | `range_steps`, `first_line_steps`, `step`, `offset_steps` (null with no peak) and `lines` (`steps`, `score`). |

### firmware

```sh
flexctl firmware import SOURCE [--model MODEL]... [--root DIR] [--check]
flexctl firmware show [--root DIR]
flexctl firmware add-driver [--root DIR]
```

`import` copies the firmware of every scanner out of a FlexColor download (Mac or Windows, a
`.zip`, an `.exe`, an installed `FlexColor.app` or program folder) after checking it. `--model`
names a scanner whose files must be there (`848`, `x1`, `949`, `photo` and so on), or nothing is
imported; repeat it for more than one. A stored set of a scanner that you do not name is replaced
only by files from a known, current release, and the command says which sets it kept or did not find. Scanners that use the same files share one set. `--check` finds and
verifies the files and writes nothing. `show` prints the imported sets and their folders, or where
to download FlexColor when there is none. `--root` overrides the firmware folder
(default: `Firmware` in the config folder). Both print status, source, and for each file its
name, version, size and SHA-256. Neither needs a scanner. Flexdrum does not ship firmware.

On 64-bit Windows for Intel and AMD processors, `import` also keeps Hasselblad's scanner driver when
the source is the Windows FlexColor. `add-driver` gives it to Windows, so you do not need to install
FlexColor. Windows asks for the permission of an administrator and checks the signature of the
driver. The command does nothing when Windows has a driver for a Flextight already.

### bringup

```sh
flexctl bringup run [--sim] [--device ID] [--out DIR] [--holders A,B] [--preview | --no-preview]
                    [--firmware DIR] [--ignore-firmware] [--extra-probes]
flexctl bringup usage BUNDLE [--sim] [--device ID] [--label TEXT]
flexctl bringup replay BUNDLE [--out DIR] [--previews]
flexctl bringup fixture BUNDLE OUT [--thin]
flexctl bringup state-diff OLD.json NEW.json
```

The hardware bring-up kit. `run` is a guided first-connect session that records everything into
one bundle folder (default `flexdrum-bringup-<date>-<time>`): every SCSI command and reply
(`trace.jsonl`, `trace.bin`), the driver's debug log, INQUIRY, the scanner-state backup (every
mode page FlexColor reads, raw and parsed), usage log samples, a read of each holder you insert
(with the raw strip line as CSV) and, when you say so, a preview per holder (a JPEG; the full
lines are in the trace). It asks for each holder in the terminal; `--holders` gives the labels
instead (the holders must already be in place, as with `--sim`). Only read-only commands and what
FlexColor sends to read a holder and preview are sent; anything that writes flash, NVRAM, mode
pages or firmware is refused before it reaches the scanner. When the firmware files (`--firmware`
or the imported set) are newer than what the scanner runs, holder reads and previews are skipped,
since FlexColor would load the files first. A copy of the state backup is kept in
`Scanners/<serial>/` in the config folder, a new one only when something changed.

`usage` adds a usage log sample to a bundle and prints how each counter moved per hour since the
first sample (to find the unit of the time counters). `replay` runs the session again against the
bundle's recording, with the recorded answers, and exits 3 at the first command the driver now
sends differently; `--previews` rebuilds each preview as a 3F. `fixture` copies a bundle with
the serial number and board ids replaced and checks the copy still replays; `--thin` also makes
it small, with every command kept but the first image lines of each preview and scan repeated in
place of the rest. `state-diff` prints
what changed between two state backups (exit 3 when something did).

The session plan for the first hardware run is
[docs/hardware/bringup-session.md](hardware/bringup-session.md).

### serve

```sh
flexctl serve [--sim] [--lan] [--pair] [--port N] [--secret-file FILE] [--new-secret] [--name NAME] [--no-remote-update] [--no-remote-firmware] [--hold-hours H] [--hold-memory MIB] [--hold-clients N]
```

Runs a scanner host: the scanner attached to this machine (or the simulator with `--sim`) for a
Flexdrum app on another machine, which connects in Settings > Connect > Network scanner. One app
at a time. It listens on 127.0.0.1 only unless `--lan` is given, on port 48848 by default (open
it in the firewall for `--lan`); with `--lan` it also announces itself on the local network
(mDNS) so apps list it, under `--name` (default: the computer's name). Apps must give the host's
secret: a random one is created on the first run, kept in `host-secret` in the config folder (or
`--secret-file`), and printed at start; `--new-secret` replaces it. `--pair` also shows a short
code to type in the app's Settings, so the app receives the secret without copying it; pairing ends when an app
pairs, after a few wrong codes, or after five minutes. The link is encrypted. Scans are written on the app's machine, never
on the host. If the network drops mid-scan, the host finishes that scan and keeps it until the app
reconnects and collects it: for `--hold-hours` (default 12), in memory up to `--hold-memory` MiB
(default 256) and in files past that, for up to `--hold-clients` apps at once (default 4; one
more replaces the one kept longest). Meanwhile the app keeps the rows it received, so it can
save them as a partial scan if the host never comes back. Runs until stopped. See `docs/roadmap/network-scanning.md`.

To reach the host from another network, use a VPN such as Tailscale or WireGuard. `--lan` is
needed there too: without it, the host does not listen on the VPN's address. mDNS usually does not
cross a VPN, so type the host's VPN address in the app. We don't recommend forwarding the port on
a router instead: the link is encrypted and needs the secret, but many scanner hosts are old
machines that no longer get security updates. See
[Scan from outside your network](help/network-host.md#scan-from-outside-your-network).

The host looks for the scanner each time an app connects. It never asks for a password and never
takes one from the app: on Linux, set up access once (Scanner access on Linux, above).

The app and the host only need the same major protocol version, not the same release. When they
differ, the app says which one to update and how. For a standalone `flexctl` (the install script
or `self-update`), the app's Update Host button runs `flexctl self-update` on the host, with the
secret and while no app is connected, and `serve` starts again on the new binary with the same
arguments. `--no-remote-update` refuses that.

When the host has no scanner firmware, the app can send the firmware it imported (Send to Host in
the firmware sheet or in Settings > Connect). The host checks the files as `flexctl firmware
import` does and stores them in its own config folder. It refuses them while it scans, and never
replaces a verified set with files that are not a known release. `--no-remote-firmware` refuses
firmware from apps.

### service

```sh
flexctl service install [the options of serve]
flexctl service status
flexctl service pair
flexctl service remove [--force]
```

Keeps `flexctl serve` running without an open terminal. `install` starts the host now and each time
you log in, for the user who runs it and without an administrator password; to change its options,
install it again. With `--lan` it also prints a first pairing code, and `pair` prints a new one
from any host that runs on this computer. `status` says whether the service is installed and what the host
does. `remove` stops the host and deletes the startup entry, and keeps the secret, the firmware and
the paired computers; it refuses during a scan unless `--force` is given.

| System | Startup entry | Log |
| --- | --- | --- |
| macOS | `~/Library/LaunchAgents/org.flexdrum.host-service.plist` | `Logs/host-service.log` in the config folder |
| Linux | `~/.config/systemd/user/flexdrum-host.service` | `journalctl --user -u flexdrum-host` |
| Windows | the scheduled task "Flexdrum scanner host" | `Logs/host-service.log` in the config folder |

On Linux, `loginctl enable-linger` starts it with the computer, before you log in; the scanner then
needs the setup for scanner hosts (Scanner access on Linux, above). One host runs per computer: it
refuses while Flexdrum shares the scanner (Share this scanner in Settings > Connect), and the
other way around.

## File commands

### convert

```sh
flexctl convert INPUT [output options] [-o OUT.fff] [--keep-settings] [--import flexcolor|linear] [--json]
```

Re-renders or converts a 3F file (from FlexColor or Flexdrum). Every export is optional: with no
output options it only reads the file and reports its size.

| Flag | Meaning |
|---|---|
| `-o, --output FILE` | Write the document again as a 3F (for example with `--flexcolor`, or a new engine or preset). |
| `--keep-settings` | Keep the file's own correction. Without it, `convert` derives a new correction from the film, `--engine` and `--preset`. |
| `--film F` | The film to develop as. Default: the film type stored in the file. A file that stores none (and a TIFF read with `--import`) is developed as positive, with a warning on stderr. |
| `--import flexcolor` | Read a plain TIFF whose pixels are scan data: a 3F that Photoshop re-saved. |
| `--import linear` | Read a TIFF made by `--linear`. |
| `--json` | Print the files written as one JSON object (see [JSON output](#json-output)). |

Without `--keep-settings`, a negative scan stays a negative: the film comes from the file unless
you override it with `--film`. Scripts that render existing files as saved usually want
`--keep-settings`, which keeps the whole correction.

### inspect

```sh
flexctl inspect INPUT [--compare DIR] [--json]
```

Prints what a 3F contains: size and dpi, source device and scan time, each stored setting (the
current one is marked `*`) with film, levels and engine, Flexdrum metadata, the roll and frame,
and provenance. Lines start with a keyword (`image`, `source`, `roll`, `provenance`), so `awk`
can pick them out. The command leaves the full-size pixels on disk, even with `--compare`.
A successful inspection does not check the full-size image for damage.

`--compare DIR` also compares the classic engine with FlexColor's own corrected preview stored
in the file, prints the mean difference per channel and a histogram of differences, and writes
`preview-flexcolor.tif` and `preview-ours-classic.tif` to `DIR`.

### profile

```sh
flexctl profile FILE.tif
```

Prints the description and size of the ICC profile embedded in a TIFF, or `no embedded profile`.

### build-profile

```sh
flexctl build-profile SCAN --target REF.txt --grid "x,y x,y x,y x,y" --gray "x,y x,y" -o OUT.icc [--name NAME]
flexctl build-profile --synthetic -o OUT.icc
```

Builds an ICC input profile for your own scanner from a scan (3F or TIFF) of an IT8.7/1
transparency target. `--target` is the CGATS reference file that ships with the target's batch.
`--grid` gives the pixel centers of patches A1, A22, L1 and L22 in the scan, and `--gray` those
of gray scale patches GS0 and GS23. One color patch in four is held out of the fit, and the report
gives Delta E for both sets, read back through the written profile. `--name` sets the profile's
description (default `Flextight 848 (TARGET NAME)`). `--synthetic` runs the same steps on a
built-in target, to try the command without one:

```
$ flexctl build-profile --synthetic -o synth.icc
target: Flexdrum synthetic IT8.7/1 (288 of 288 patches on the grid)
curves: gamma 2.080 1.970 2.120 on the gamma-2.0 device values
fitted patches:   dE76 mean 0.04, median 0.04, p95 0.07, max 0.16 (222 patches)
                  dE2000 mean 0.03, median 0.02, p95 0.06, max 0.22 (222 patches)
held-out patches: dE76 mean 0.04, median 0.04, p95 0.06, max 0.07 (66 patches)
                  dE2000 mean 0.02, median 0.02, p95 0.04, max 0.04 (66 patches)
wrote synth.icc (Flextight 848 (Flexdrum synthetic IT8.7/1))
```

Use the profile with `--input-profile` or `FLEXDRUM_INPUT_PROFILE`.

## Analysis commands

### detect

```sh
flexctl detect [INPUT] [--sim-strip SPEC] [--margin MM] [--nominal WxH | --no-nominal]
               [--positive true|false] [--dpi N] [--overlay OUT.tif] [--dx | --json]
```

Finds the frames on a preview or scan (3F or TIFF) and prints a crop for each, with skew. Crops
are in cm from the top-left and can be passed straight to `scan --crop`.

```
1998 x 14386 px, 3.22 x 23.20 cm at 1575 dpi, frame 24x36x6, negative film, nominal 24x36 mm
6 frames (0 blank) in 97 ms; crops with +0.0 mm of film base, cm from top-left:
  #    left     top   width  height         picture    skew  conf
  1   0.411   0.302   2.401   3.599    2.401x3.599   +0.00°  1.00
  ...
```

| Flag | Meaning |
|---|---|
| `--sim-strip SPEC` | With no `INPUT`, preview a synthetic strip in the simulator, for example `35mm,skew=1.5,blank=2`. Same syntax as `FLEXDRUM_SIM_STRIP`. |
| `--margin MM` | Keep this much film base around each picture. Negative values trim into the picture. |
| `--nominal WxH` | Nominal picture size across x along the film, mm (for example `24x36`). Default: from the frame name. A strip that shows its own picture length overrules it. |
| `--no-nominal` | Detect from pixels only. |
| `--positive true\|false` | Slide film (dense rebate). Default: from the file's setting. |
| `--dpi N` | Resolution of the input when its own is missing or wrong. |
| `--overlay FILE` | Write an 8-bit TIFF with pictures (green) and crops (yellow) drawn on. |
| `--dx` | Also read the DX edge code and print it after the crops, as `dx` does. Not with `--json`. |
| `--json` | Print JSON instead of the table (see [JSON output](#json-output)). |

### dx

```sh
flexctl dx [INPUT] [--sim-strip SPEC] [--positive true|false] [--dpi N] [--json]
```

Reads the DX edge code on a 35 mm preview or scan whose rebate shows: the film stock (DX
number) and the edge number of each picture. It reads its input as `detect` does (`INPUT` or
`--sim-strip`, `--positive`, `--dpi`) and finds the pictures the same way to number them. Each code is listed with its position, DX number, edge
number, quality and how many lines read it, then the vote and the stock it names:

```
$ flexctl dx --sim-strip 35mm-rebate,dx=95-13,dxframe=7
DX edge code: 9 codes read in 8 ms at 10.5 px/mm
  at   1.56,   1.25 cm  95-13    frame 6A    quality 0.75, 5 reads
  at   1.56,   3.15 cm  95-13    frame 7     quality 0.75, 5 reads
  ...
product 95-13 (9 agree, 0 disagree, confident): Kodak Portra 400 (DX number not confirmed)
  picture 1: edge number 7
  picture 2: edge number 8
  ...
```

The stock is trusted (`confident`) only when at least two codes agree and few disagree. `DX
number not confirmed` marks a number that comes only from community lists. Stocks and their DX
numbers come from `stocks.toml` (see `roll stocks`). Codes need about 4.5 px per mm or more: on a
coarser image `dx` says `the image is too coarse to read DX codes`. The 3-of-9 frame codes on
the film's other edge, when read, are listed as `frame code` lines.

### focus

```sh
flexctl focus [INPUT] [--sim-tilt MM] [--tile PX] [--json] [--fail-on-warning]
```

Measures sharpness across a scan and warns when one side of the frame is softer than the rest,
which suggests bowed film. Prints a map with one digit per tile (0 softest, 9 sharpest, `.` for
tiles with no detail to judge), then a summary and a verdict:

```
position explains 0.57 of the spread across, 0.01 along
warning: right edge softer than left edge: film may be bowed (ratio 0.66)
```

or `uniform: no side of the frame is softer than the rest`. Everything goes to stdout and the exit
code is 0 either way, unless you give `--fail-on-warning`: then a warning exits 3. `--json` prints
the map and the warning as fields (`warning` is null when uniform). With no `INPUT` it
measures the simulator's chart, and `--sim-tilt MM` previews a tilted film. `--tile` sets the tile
side in pixels (default 64; use less for small images).

### resolve

```sh
flexctl resolve INPUT... [--spectrum] [--json]
```

Finds the lowest dpi that still holds the detail of a scan: past it, more pixels only show more
grain. Give it a sharp scan at a high dpi with some fine detail and a plain area (sky, a wall)
about as light as the detail, which shows the grain alone. If the scan has a crop, only the crop
counts. It compares the spectrum of the detailed parts with that of plain parts whose grain is as
strong, and finds where they meet:

```
all detail: 3200 dpi (scanned at 8000 dpi)
grain: half its strength at 5210 dpi
412 of 840 tiles have detail to judge, 950 ms
```

`all detail: 8000 dpi or more` means that the detail goes on to the limit of the scan, and
`unclear` says why there is no answer. The answer is a guide, not a physical limit: grain hides
faint detail, and camera shake, a soft lens or a scan out of focus end the detail early.
`--spectrum` prints the detail over the grain for each band of frequencies, given as the dpi that
just holds it. The exit code is 0 either way.

### negative

```sh
flexctl negative INPUT... --out-dir DIR [--flat] [--long-edge PX] [--crosstalk X] [--wb X,Y]
```

Renders color negatives with the Print engine (or `--flat` for Flat) in several fits for
comparison, as JPEGs named `NAME-plain.jpg`, `-rebate`, `-crosstalk`, `-roll` and `-wb`. Giving
several inputs treats them as one roll. It prints the film base and density range it found for
each fit. `--wb X,Y` picks a white-balance point as fractions of the image and adds the `-wb`
render. `--long-edge` defaults to 1000. `--out-dir` must exist. The `-rebate` fit works best on scans with some
unexposed film base (rebate) in them.

### match

```sh
flexctl match INPUT -r REFERENCE [--flat] [--amount A] [--out-dir DIR] [--save OUT.fff]
```

Fits a negative's Print or Flat develop to a reference picture of the same frame: a lab scan, an
earlier scan or a photo of a print, as JPEG, PNG or TIFF (its embedded color profile is used;
none is read as sRGB). The reference may be turned, mirrored, cropped or scaled; `match` finds
how it lines up first and refuses one that does not fit. It fits exposure, color balance,
contrast (or the density ranges on Flat) and crosstalk, and prints the Delta E before and after:

```
$ flexctl match neg.fff --reference lab.jpg
reference: turned 270 degrees, covers 100 % of the scan (score 0.971, center 0.502,0.498)
Delta E over 3570 px: before mean 7.34, p90 12.21, matched mean 3.34, p90 5.84
matched: exposure +0.007, balance [-0.0047, +0.0000, -0.0015], contrast 0.400, crosstalk 0.649, density ranges [0.922, 0.888, 0.850] (were [0.918, 0.888, 0.853])
warning: Contrast reached the end of its range.
```

A scan on neither engine yet is first fitted with Print, or Flat with `--flat`; positives are
refused. `--amount` takes the match part of the way (0 to 1, default 1). `--out-dir` writes
`NAME-before.jpg` and `NAME-matched.jpg` to compare, and `--save` writes the scan with the
matched setting as a Flexdrum 3F. Without either, nothing is written.

## Round-trip editing

An export (TIFF, JPEG, PNG, WebP or AVIF) linked to its scan records the source 3F, its library
id and hash, the setting and the export choices. Exports are linked when the app's "Link exports
to their scan" setting is on, or with `--link` on `scan`, `preview` and `convert`. These two
commands use that record. Both take `--library DB`; neither creates a library.

### export-info

```sh
flexctl export-info FILE [--library DB]
```

Prints where an export came from, whether the library can find the source, and whether the file
is still as Flexdrum wrote it (metadata edits made by other programs do not count):

```
$ flexctl export-info web.jpg
web.jpg
source path   /Users/me/scans/neg.fff
source scan   1 (in the library that made it)
source hash   21823f69be560a2134693a509077726d1caf2783b28ccce2f6b3ca5b0247ef55
setting       kept in the file (Color negative)
export        JPEG 8-bit, quality 90, 1200 px long edge, output adobe-rgb
size          976 x 1200 px
exported      2026-12-10T06:21:11Z
found source  neg (/Users/me/scans/neg.fff)
export state  as Flexdrum wrote it (metadata edits do not count)
```

Without a library the last two lines are replaced by `no library found; source lookup and export
state skipped`. A file with no record exits 1 with `not a Flexdrum export`.

### update-export

```sh
flexctl update-export FILE [--library DB] [--source SCAN.fff [--any-source]] [--setting library|export] [--force]
```

Re-renders an export in place from its source scan, with the same format, size and color
choices, and keeps the keywords, ratings and other metadata other programs added to it. This is
the command line side of "Edit in Flexdrum" from Lightroom or Capture One.

| Flag | Meaning |
|---|---|
| `--setting library` | Render the scan's current setting in the library, its latest edits (default). |
| `--setting export` | Render the setting stored in the export, the same picture again. |
| `--source FILE` | The source 3F, when neither the library nor the recorded path finds it (a moved archive). |
| `--any-source` | Use the `--source` file, or the file at the recorded path, even when it is not the scan that the export was made from. |
| `--force` | Rewrite the file even when its image data was edited in another program, the library has no record of writing it, or there is no library to check against. |

```
$ flexctl update-export web.jpg
updated web.jpg (976 x 1200 px) from /Users/me/scans/neg.fff
```

When the source cannot be found it exits 1 and suggests connecting the drive, `library relink`
or `--source`. When `--source` names a different scan, it exits 1 and leaves the export as it is;
`--any-source` uses the file anyway. The command compares the scan data, so a scan that you saved
again with new settings is still the same scan. If you saved it in the other flavor, the command
cannot compare it and also stops. It also stops when another scan was saved over the
source file. Exports from Flexdrum 0.1.2 and earlier do not record the scan data: for them, the command
compares the full file, or the record in the library.

## Rolls and names

### roll

`flexctl roll` reads and writes roll and frame metadata stored in scans (camera, stock, dates,
captions, ratings). All subcommands accept `--stocks FILE`, a `stocks.toml` with your own film
stocks (default: `stocks.toml` in the config folder).

| Subcommand | Does |
|---|---|
| `roll show [FILES]...` | Prints the roll and frame stored in each file, and what exports will write. |
| `roll set FILE [fields] [-o OUT] [--new-roll] [--clear]` | Sets roll and frame fields. |
| `roll sheet [FILES]... -o SHEET` | Writes a roll sheet, `.csv` or `.json` by extension. |
| `roll apply SHEET [FILES]... [-o DIR] [--by-order]` | Gives scans the roll of a sheet and its frame rows. |
| `roll stocks [QUERY]` | Lists film stocks, optionally those matching a name. |
| `roll report [FILES]... [--library-roll ROLL]` | Exposure report of a roll's negatives. |

**roll set** fields. Empty text clears a field.

| Roll fields | |
|---|---|
| `--label`, `--camera`, `--lens` | Roll number or name, camera, lens. |
| `--roll-id` | The roll's id, text without spaces. Give the same id to every scan of a roll. |
| `--format` | Film format: `135`, `120`, `4x5`. |
| `--stock` | A name, abbreviation or alias; see `roll stocks`. |
| `--iso`, `--ei` | Box speed; exposure index shot at. |
| `--process`, `--developer`, `--dilution`, `--dev-time`, `--dev-temp`, `--push-pull`, `--lab` | Development. `--push-pull` is stops, `+` pushed and `-` pulled. |
| `--shot-from`, `--shot-to`, `--developed` | Dates, `YYYY-MM-DD`. |
| `--location`, `--lat`, `--lon` | Place name and coordinates. Coordinates go into exports only with `--gps`. |
| `--photographer`, `--copyright`, `--keywords`, `--notes` | Keywords are comma separated. |

| Frame fields | |
|---|---|
| `--frame N` | Frame (edge) number. |
| `--date` | `YYYY-MM-DD[ HH:MM[:SS]]`. |
| `--frame-lens`, `--aperture`, `--shutter` | Shutter as `1/125` or `2`. |
| `--caption`, `--frame-keywords`, `--rating 0..5` | |

`-o FILE` writes the result elsewhere. Flexdrum 3F files are rewritten in place; a FlexColor
file needs `-o` because it is never overwritten in Flexdrum's format. `--new-roll` starts a
fresh roll id instead of editing the scan's own. `--clear` removes roll and frame.

Roll ids: a file with no roll yet gets its own new roll id, even with the same `--label`, because
the label is only a name. To put many scans on one roll, give each the same `--roll-id`:

```sh
for f in roll/*.fff; do flexctl roll set "$f" --roll-id R-2026-001 --label 2026-001; done
```

`--roll-id` on a scan that already has a roll changes its id and keeps the other fields.

**roll sheet and roll apply.** A sheet is a CSV or JSON file with the roll's fields and one row
per frame. `roll sheet` skips scans with no roll and warns when files are on different rolls.
`roll apply` gives each scan the sheet's roll. A scan whose frame number appears in the sheet
takes that row. Any other scan keeps its own frame data under the sheet's roll, and a warning on
stderr says so, so it never inherits another frame's caption or rating. `--by-order` hands the
sheet's unused rows to those scans in file order instead (for scans with no frame numbers).
`-o DIR` writes results to a folder (created if needed; required for FlexColor files); by default
files are changed in place.

**roll report** reads the density of each negative over the film base and gives a verdict:
underexposed, overexposed, possibly pushed, metering that varied, or fog. Give the roll's scans
(in frame order), or `--library-roll ROLL` (a label or id) with optional `--library DB`.
`--csv FILE` also writes the frame table. `--json` prints JSON:

```json
{
  "frames": [
    { "label": "1", "shadow": 0.4366, "mid": 0.8886, "highlight": 1.2766,
      "channels": [[r, g, b], [r, g, b], [r, g, b]],
      "base": null, "clipped": 0.0, "band": null }
  ],
  "base": [0.311, 0.519, 0.776],
  "base_frames": 0,
  "exposure": { "kind": "unknown", "reason": "..." },
  "pushed": false,
  "warnings": [],
  "skipped": [],
  "lines": [ { "kind": "verdict", "text": "..." } ]
}
```

`channels` holds shadow, mid and highlight density as `[r, g, b]` each. `base` is the frame's
film base density, or `null` when no rebate shows. `exposure.kind` is `unknown` when no frame
shows unexposed film base. The scan needs rebate around the frames for a real verdict. `lines` is
the text report, split by kind (`verdict`, `detail`, `note`). Without `--json` the same report is
printed as text.

### names

```sh
flexctl names list
flexctl names vars
flexctl names show [FILES]... [--name-preset NAME | --name-template T] [--conflict P] [--ext E]
```

File naming templates, as used by `--name-preset` and `--name-template` on `scan` and `convert`.
`list` prints the built-in and app presets with templates and conflict policies. `vars` lists
the variables (`{roll}`, `{frame_no:2}`, `{date:%Y%m%d}`, `{seq:4}` and so on). `show` prints
the names the files would get, without writing anything, as `INPUT<TAB>NAME`. `--ext` sets the
extension to show (default `tif`). `--conflict` is `counter` (add a number), `skip` or
`overwrite`.

When `--name-preset` or `--name-template` is given to `scan` or `convert`, every output path
(`-o`, `--tiff`, `--export`...) is a folder, and the file name comes from the template.

## Library commands

The library is a database of your scans (`library.sqlite` in the config folder). The app and
`flexctl` share it. All `library` subcommands take `--library DB` to use another file, and print
`library PATH` to stderr first.

| Subcommand | Does |
|---|---|
| `library import PATHS...` | Adds 3F and TIFF scans and folders (all depths). Unchanged known files are skipped, moved ones are recognized by content and relinked. Prints `N added, N updated, N unchanged, N relinked, N skipped`. |
| `library list [filters]` | Lists scans, newest roll first. |
| `library relink [FOLDERS]...` | Finds missing files near where they were, and under the folders given. |
| `library history SCAN` | Shows a scan's edit history and snapshots (by id from `list`). |
| `library verify` | Re-hashes files and reports ones that changed without Flexdrum writing them. Reads only. |
| `library accept SCAN` | Accepts a file as it is now after a reported change. |
| `library restore SCAN` | Replaces a damaged or changed file with its verified backup copy. |
| `library backups` | Manages backup folders and counts verified copies. |

**library list** prints one scan per line, tab separated: id, title (`ROLL #FRAME`), stock, film,
stars (`*` per star), path. A missing file gets a seventh field, `MISSING`. The summary
(`6 of 6 scans (1 rolls, 0 missing)`) goes to stderr. Filters:

| Flag | Meaning |
|---|---|
| `-s, --search WORDS` | Roll, stock, camera, caption, file name... |
| `--roll R`, `--stock S` | Roll (label or id), film stock. |
| `--film F` | `positive`, `color-negative`, `bw-negative`, `bw-positive`. |
| `--rating N` | At least this many stars. |
| `--from DATE`, `--to DATE` | Shot (or scanned) in `YYYY-MM-DD` range. |
| `--missing` | Only scans whose file is missing (checks every file first). |
| `--problems` | Only scans whose file the last check found missing, damaged or changed. |
| `--rolls` | Print rolls instead: id, label, scan count. |
| `--json` | Print `scans` (or `rolls`) as JSON (see [JSON output](#json-output)). |

**library verify** is for archives and cron. Flags: `--all` (check everything now, not only files
due), `--days N` (due after N days, default the library's setting, 90), `--budget-gb N` (stop after
about N GB, so a large archive spreads over several runs), `--backups` (look for copies in the
backup folders first), `--json` (see [JSON output](#json-output)). A file with different bytes but the same size and modification time is
reported `Possibly damaged`. Files changed or missing since import are reported too. Files saved in
the last 30 seconds are left for later. Exit code 0 when everything is fine, 3 when any file has
a problem. Use `library accept SCAN` after you have looked at a reported file and want to keep it.

**library backups**: `--add DIR` registers a folder of copies, `--remove DIR` forgets one,
`--no-scan` only shows counts without hashing. It then reports how many scans have no verified
backup copy, one, or more.

**library restore** works on a file that `library verify` reported as possibly damaged or changed,
when a backup folder has a copy with the recorded content. It writes the copy to a temporary file
beside the scan, compares its hash with the library's record as it reads the copy and again from
the written file, and only then puts it in place. The old file is never deleted: it stays in the
same folder with `.before-restore` after its name. On any error the scan's file stays as it was.
Close the scan in the app first. Missing files are for `library relink`.

### contact-sheet

```sh
flexctl contact-sheet -o OUT.pdf [--roll R] [filters] [layout options]
```

Makes a contact sheet of a roll (or any set of library scans): a PDF, or JPEG pages, with frame
numbers and the roll's details. The scans must be in the library: run `library import` first.

| Flag | Meaning |
|---|---|
| `-o, --output FILE` | `.pdf`, or `.jpg` (one file per page, numbered when several). `--format pdf\|jpeg` overrides the extension. |
| `--roll R` | The roll (label or id). Without it, every scan matching the other filters. |
| `--scans IDS` | Only these scans, in this order. |
| `-s, --search`, `--stock`, `--film`, `--rating` | Same filters as `library list`. |
| `--masters` | Leave out virtual copies. |
| `--paper` | `a4` (default), `letter`, `a3`, or `fit` (one page as large as the grid). |
| `--landscape` | Landscape pages. |
| `--layout` | `35mm` (6 x 6 frames of 3:2, default) or `120` (4 x 3 square frames). |
| `--columns N`, `--rows N` | A custom grid, 1 to 20 across. Rows default to as many 3:2 rows as fit. |
| `--ppi N` | Resolution of frames and JPEG pages (default 300). |
| `--space` | `srgb` (default), `adobe-rgb`, `prophoto`, `display-p3`. |
| `--quality N` | JPEG quality 1 to 100 (default 90). |
| `--no-captions` | Frame numbers only. |
| `--input-profile FILE` | The scanner's ICC profile. |
| `--library DB` | Another library file. |

It prints `N frame(s) on M PDF file(s)` on success.

### stats

```sh
flexctl stats [--period day|week|month|all] [--by DIMENSION] [--simulator] [--json | --csv]
```

Prints the scanner usage statistics the app records in `stats.sqlite` (Settings > Scanner care):
scanning time, previews, scans, frames saved, exports, megapixels, bytes written, the time and
size per frame, calibrations and problems for the period, then a tab-separated breakdown. It only
reads, and a missing file reads as empty. Scans made with `flexctl scan` are not recorded. The
first line on stderr is `stats PATH`.

| Flag | Meaning |
|---|---|
| `--period P` | `day` (since midnight), `week` and `month` (the last 7 or 30 days, counting today), or `all`. Default `month`. |
| `--by D` | Breakdown by `resolution` (default), `film`, `holder`, `stock`, `format` (counts exports too) or `scanner`. |
| `--simulator` | Count the simulator's passes too; left out by default, as in the app. |
| `--json` | One JSON object (see [JSON output](#json-output)). |
| `--csv` | The period's passes, one line each, as the app's Export CSV writes them. |
| `--stats FILE` | Another statistics file. |

Serial numbers are shown in full only when the app's Settings > Export > Serial number includes them;
otherwise all but the last four characters are hidden.

```sh
$ flexctl stats --by stock
30 days
scanning time	4 min 40 s (previews 30 s, scans 4 min 10 s)
previews	1
scans	3 (1 failed, 1 retried, 0 canceled)
frames saved	2
exports	0
megapixels	80
written	480 MB (scans 480 MB, exports 0 bytes)
per frame	1 min 55 s, 240 MB
calibrations	1
problems	0 lost connections, 0 errors, 0 focus warnings
last cleaned	never

stock	scans	frames	per frame	MB/frame
Portra 400	3	2	1 min 55 s	240
```

## Installing and updating

The app installs `flexctl` too (inside `Flexdrum.app`, with the Windows installer, and in the
Linux `.deb`). **Settings > Application > flexctl** tells you if a terminal finds it and if its version
is the same as the app's, and shows the command that installs or updates it. For a machine that needs only the command line, such as a High Sierra iMac hosting
a scanner with `serve`, install it alone:

```sh
curl -fsSL https://github.com/narrowstacks/flexdrum/releases/latest/download/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://github.com/narrowstacks/flexdrum/releases/latest/download/install.ps1 | iex
```

A downloaded `install.ps1` is signed, so PowerShell's default policy runs it as
`.\install.ps1`; the first run asks whether to trust the publisher.

The script installs to `/usr/local/bin` when it can write there, else `~/.local/bin`
(`%LOCALAPPDATA%\Programs\flexctl` on Windows); `FLEXCTL_INSTALL_DIR` picks another folder. With
Homebrew (macOS or Linux): `brew install --cask narrowstacks/flexdrum/flexctl`.

### self-update

Replaces this `flexctl` with the latest release.

```sh
flexctl self-update                  # install the latest release
flexctl self-update --check          # only say whether one is newer
flexctl self-update --from flexctl-0.2.0-macos.zip   # a release zip copied from elsewhere
flexctl self-update --from https://mirror.example/flexctl-0.2.0-macos.zip
```

- The zip's `flexctl.sig` must match the release key built into this `flexctl`, so a zip from a
  USB stick or a mirror is installed only if it is a real release. `--no-verify` skips that for
  a zip you built yourself; a build without a release key (any `cargo build`) needs it.
- The new binary runs once (`--version`) before it replaces this one, so a zip for another
  system is refused. An older or equal version is refused unless `--allow-downgrade`.
- On macOS and Linux the file is replaced in one step, and a running `serve` keeps going on the
  old copy until it is restarted. On Windows the running `flexctl.exe` is renamed to
  `flexctl.exe.old` and deleted on the next run.
- Copies that something else installed are left to it: inside `Flexdrum.app` and from the
  Windows installer (the app's Check for Updates), Homebrew (`brew upgrade`), and `/usr/bin`
  from the `.deb` (your package manager).
- Downloads use the system `curl`. If it cannot reach GitHub (an old machine, no internet),
  download the zip on another computer from the releases page and use `--from`.
- When the folder is not writable, run it with `sudo` (or from an administrator prompt).

### licenses

Prints the licenses of the projects that `flexctl` and the app use (`THIRD-PARTY-LICENSES.txt`).

```sh
flexctl licenses | less
```

## Output options for scan and convert

These options belong to `scan` and `convert`, and to `preview`. Every export is written from the
same corrected image, and each one is optional.

**Film and development**

| Flag | Default | Meaning |
|---|---|---|
| `--film` | `positive` for `scan`; the file's own for `convert` | `positive`, `negative` (color), `bw` (B&W negative, alias `bw-negative`), `bw-positive`. Picks default settings. |
| `--engine` | `classic` | `classic` (FlexColor 4.8's pipeline), `flat` (density-based, low contrast, unclipped), `print` (density-based with a print-like curve). On positives, `flat` and `print` use the slide engine. |
| `--gray-mix` | `luminance` | How Flat and Print make gray for B&W film: `luminance`, `red`, `green`, `blue`. |
| `--restore-fade AMOUNT` | | Restore faded dyes on a color slide (positive film on the Print or Flat engine): how much of the fitted restoration applies, 0 to 1. Other scans get a note and no change. |
| `--dark-detail AMOUNT` | | Recover the dense shadows of a slide (positive film on the Print engine): how far to lift the detail between the scan's noise and the normal shadows, 0 to 1. Other scans get a note and no change. |
| `--preset FILE\|SETUP` | | Start from a FlexColor preset `.xml` instead of the defaults, or from a setup by its name: one of Flexdrum's own (`Vivid`) or one from the app, also with its folder (`"Film Specific/KODAK/Gold 100"`). A setup gives its film type when `--film` does not. The engine is always `--engine`, and the levels are fitted to the scan. |

**The 3F file**

| Flag | Meaning |
|---|---|
| `--flexcolor` | Strict FlexColor 3F, opens in FlexColor 4.8 exactly as its own files. Without it the lossless Flexdrum format is written. |
| `--max-compat` | With `--flexcolor`: also write the binary settings tag older FlexColor versions read. |

**Exports**

The export flags below start from the app's Settings (read from `settings.json` in the config
folder): a flag you leave out takes the app's value, and a flag you pass wins. With no settings
file the defaults in the tables apply, and they are the app's own. See "Following the app's
settings" below for the list.

| Flag | Default | Meaning |
|---|---|---|
| `--tiff FILE` | | TIFF export. |
| `--bits N` | 16 | Bit depth of `--tiff`. |
| `--export FILE` | | JPEG, PNG, WebP, AVIF, TIFF or DNG, from `--export-format` or the extension. |
| `--export-format` | from extension | `tiff`, `jpeg`, `png`, `webp`, `avif`, `dng`. |
| `--export-bits N` | app (16) | Bit depth for TIFF and PNG; other formats write 8. |
| `--quality N` | app (90) | Lossy quality 1 to 100 (JPEG, WebP, AVIF). |
| `--long-edge PX` | app | Longest side of `--export`; never enlarges. Replaces the app's size setting (pixels or percent). |
| `--ppi N` | app, else the scan's | Pixels per inch written in `--export` (a print size). Without it, the app's print size, else the scan's resolution scaled with any resize. |
| `--output-sharpening` | app (`off`) | `off`, `low`, `standard`, `high`, applied after resizing. |
| `--flat` | off | Make `--export` a flat positive for grading elsewhere: the Flat engine with its ranges widened until nothing clips (on color negatives, nothing of the film: the holder and open light can), no curves or sharpening, in ProPhoto RGB. A setting on the classic engine is fitted for Flat first. Use a 16-bit TIFF. |
| `--link`, `--no-link` | app | Link `--export` to its source scan for [round-trip editing](#round-trip-editing), or not. |
| `--byline`, `--copyright` | app | Written into exports whose roll has none. |
| `--keywords` | app | Added to every export, comma separated. |
| `--linear FILE` | | The uncorrected linear scan as a 16-bit TIFF. |
| `--log FILE` | | The uncorrected scan in the log encoding a LUT takes, 16-bit TIFF. |
| `--lut FILE` | | The color and tone as a 3D LUT (`.cube`) for Resolve, Photoshop, darktable. Sharpening and dust repair are not in it. |
| `--lut-size N` | 65 | Grid points per channel, 2 to 256. 65 is the most Resolve reads. |
| `--dng FILE` | | A linear DNG for raw editors. |
| `--dng-content` | app (`scan`) | `scan` (as calibrated: a raw negative stays a negative) or `positive` (the Flat/Print scene-linear positive, for negatives). |
| `--gps`, `--no-gps` | app (off) | Write the roll's coordinates to exports, or leave them out. Place names always go. |

`--export out.jpg` writes a JPEG; `--export-format` is needed only when the extension does not
say. Exports are written in addition to `--tiff`, so one run can make several files. Every
image output (`--tiff`, `--export`, `--linear`, `--log`, `--dng`) is written beside its target,
read back, and only then put in place, so a bad write never replaces a good file. A `--lut` is
text and is written directly.

**Color and file details**

| Flag | Default | Meaning |
|---|---|---|
| `--output-space` | app (`adobe-rgb`); `none` with `--flexcolor` | RGB export space: `srgb`, `adobe-rgb`, `prophoto`, `display-p3`, `none`. |
| `--gray-output` | app (`gamma22`); `none` with `--flexcolor` | Gray export space: `gamma22`, `gamma18`, `none`. |
| `--output-profile FILE` | | An RGB `.icc` to convert to and embed, instead of `--output-space`. |
| `--gray-profile FILE` | | A gray `.icc` to convert to and embed, instead of `--gray-output`. |
| `--input-profile FILE` | auto | Scanner ICC profile. |
| `--rounding` | app (`round`); `truncate` with `--flexcolor` | How 8-bit samples are made from 14-bit: `truncate`, `round`, `dither`. |
| `--no-compress`, `--compress` | app (compressed) | TIFF without Deflate, or with it (uncompressed with `--flexcolor`). |

**Following the app's settings**

When a flag is absent, flexctl uses the value in the app's Settings instead of a fixed default:

| Setting in the app | Flag that overrides it |
|---|---|
| Export size (pixels or percent), print size (ppi) | `--long-edge` (replaces the size; the ppi stays), `--ppi` |
| Bit depth, quality, output sharpening | `--export-bits`, `--quality`, `--output-sharpening` |
| DNG content, GPS coordinates | `--dng-content`, `--gps` or `--no-gps` |
| Default byline, copyright, keywords | `--byline`, `--copyright`, `--keywords` (an empty value clears it) |
| 8-bit rounding, TIFF compression | `--rounding`, `--compress` or `--no-compress` |
| RGB and gray output space, including a custom profile | `--output-space`, `--gray-output`, `--output-profile`, `--gray-profile` |
| Link exports to their scan | `--link` or `--no-link` |

Where both flags of a pair are given, the last one wins. The format of `--export` still comes from `--export-format` or the file's extension, not from the
app's format. `--flexcolor` keeps FlexColor's rounding, compression and color choices whatever
the app says. A missing, unreadable or partial settings file leaves the defaults for what it does
not hold. Set `FLEXDRUM_CONFIG_DIR` to read another folder's settings.

`--no-app-settings` (or `FLEXDRUM_NO_APP_SETTINGS=1`) turns all of this off, so a command writes
the same files on every machine. It goes before or after the command name. `scan`, `preview`
and `convert` then:

- use the defaults in the tables above, not `settings.json`;
- never link an export to its scan (`--link` is an error) and never open or create the library;
- find only Flexdrum's own setups with `--preset`;
- name files only with the built-in presets, and refuse a template that uses the naming counters
  (`{seq}` and the like), which live in the config folder.

`names` lists and previews with the built-in presets only and no counters. Every other command ignores the flag.
Except LUTs, nothing in the config folder is read or written by these commands then: a picture that
has a LUT from the app's **LUT** section needs it there, or the export stops with an error. (The
scanner's input profile still comes from `--input-profile`, `FLEXDRUM_INPUT_PROFILE` or a FlexColor
install, as before; `scan` never records usage statistics.)

**File names**

| Flag | Meaning |
|---|---|
| `--name-preset NAME` | Name outputs with a preset from the app's Settings (see `names list`). |
| `--name-template T` | Name outputs with a template, for example `"{roll}_{frame_no:2}"`. |
| `--conflict P` | When the file exists: `counter` (default), `skip`, `overwrite`. A preset's `overwrite` only applies when given here too. |

With either name option, every output path you give is a folder.

## Driving flexctl from another program

For a program that runs `flexctl` (a hot folder, a script, an adapter), this is the stable
interface:

- `--no-app-settings`: output that does not depend on the app's saved state, and no writes to its
  config folder.
- `--json` on `scan` and `convert`: one object on stdout with every file written (see
  [JSON output](#json-output)). Notes and `wrote` lines stay on stderr.
- `--progress json`: progress as JSON lines on stderr.
- `capabilities --json`: the frames, resolutions and films to offer before scanning.
- Exit codes: 0 done, 1 failed (`error: ...` on stderr), 2 bad arguments, 130 stopped by a signal.
  Send SIGTERM (or SIGINT) to stop a scan: the scanner stops cleanly and partial files are
  removed. Wait for the process to exit before starting another scan.
- `--keep-partial`: a scan that fails after rows arrived (a lost cable mid-scan) still writes
  them to the `-o` 3F, marked partial, and `--json` reports them in the error object. Without
  it a failed scan writes nothing.

NegPy's Hot Folder loads untagged 16-bit TIFFs as linear scanner data, which is what `--linear`
writes. To scan a negative into a folder NegPy watches, without a 3F, keeping the film base
below full scale so NegPy can measure it:

```sh
flexctl scan --no-app-settings --frame 24x36 --dpi 3200 --white-level 0.9 \
  --linear ~/NegPy/hot/roll12-01.tif --json --progress json
```

Write to a temporary name in the same folder and rename when `flexctl` exits 0 if the watcher
might pick up a file while it is still being written. Add `-o roll12-01.fff` to keep the 3F
too.
