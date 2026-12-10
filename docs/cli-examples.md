# flexctl scripting examples

Realistic workflows for [flexctl](cli.md). The longer ones are scripts in
[`examples/scripts/`](../examples/scripts/); the short ones are inline here. Everything was run
against the built-in simulator, with files the simulator generated, using `flexctl 0.1.0`.

## Setup

Build the tool and tell the scripts where it is:

```sh
cargo build -p flexctl
export FLEXCTL=$PWD/target/debug/flexctl      # the scripts use plain `flexctl` if unset
```

Keep experiments away from your real library and settings with a throwaway config folder:

```sh
export FLEXDRUM_CONFIG_DIR=$(mktemp -d)
```

The scripts need `bash` and `jq` (`roll_summary.py` needs only `python3`). Their file names:

| Script | What it does |
|---|---|
| `scan-roll.sh` | Scans a strip as separate frames with the simulator and adds roll data. |
| `convert-folder.sh` | Batch-converts 3F files to TIFF and JPEG. |
| `inspect-folder.sh` | One summary line per 3F file. |
| `focus-check.sh` | Fails when a scan has a focus warning. |
| `roll-exposure.sh` | Exposure table and verdict of a roll, with `jq`. |
| `roll_summary.py` | The same report read from Python. |
| `library-queries.sh` | Imports a folder into a library and queries it. |
| `contact-sheet.sh` | Imports a roll and writes a contact sheet. |

The first script makes the sample files the others use.

## Scan a roll with the simulator

```sh
examples/scripts/scan-roll.sh roll 2026-001
```

The simulator holds a synthetic six-frame 35mm negative strip (`FLEXDRUM_SIM_STRIP=35mm`, set by
the script). The script does the steps you would do with a real strip:

1. A coarse scan of the whole holder (`scan --frame 24x36x6 --dpi 400`).
2. `flexctl detect` on that scan, which prints a crop per frame.
3. One scan per crop at 1500 dpi with the Print engine (`scan --crop L,T,W,H`).
4. `roll set` on each file for the camera, stock and frame number.
5. `roll sheet` over all frames, a record of the roll. Every frame already shares one roll because
   step 4 gives them all the same `--roll-id`.

Result: `roll/frame-01.fff` to `frame-06.fff` and `roll/roll.json`.

The part worth copying is turning the `detect` result into crops. `detect --json` lists the
frames with `left`, `top`, `width` and `height` in cm, which is what `--crop` wants:

```sh
flexctl detect preview.fff --json |
  jq -r '.frames[] | select(.blank | not) | "\(.index) \(.left),\(.top),\(.width),\(.height)"'
# 1 0.411,0.302,2.401,3.599
# 2 0.411,4.101,2.401,3.599
# ...
```

With a real scanner, run `SIM= examples/scripts/scan-roll.sh roll 2026-001` (an empty `SIM` drops
`--sim`). That path is untested on hardware.

To scan something other than the test chart or the strip, point the simulator at an image. Any
3F or TIFF works, for example a TIFF exported earlier:

```sh
FLEXDRUM_SIM_IMAGE=conv/frame-03.tif flexctl scan --sim --frame 24x36 --dpi 800 -o again.fff
```

## Inspect a folder of scans

```sh
examples/scripts/inspect-folder.sh roll
```

```
file                         pixels         dpi  film           roll
frame-01.fff                 1489x2232     1575  ColorNegative  roll 2026-001 (R4F645F80), frame 1
frame-02.fff                 1489x2232     1575  ColorNegative  roll 2026-001 (R4F645F80), frame 2
...
```

`inspect --json` gives the same facts as named fields (`width`, `height`, `dpi`, the `settings`
list with the `current` one marked, `roll` and `frame`), so `jq` picks out what you need. The text
output stays the default for reading.

## Batch-convert 3F files to TIFF

```sh
examples/scripts/convert-folder.sh roll converted
# converted 6, skipped 0, failed 0
```

For each `.fff` under the input folder it writes a 16-bit TIFF and a 1600 px JPEG with
`convert --keep-settings`, so each file is rendered exactly as saved. (Without `--keep-settings`,
`convert` derives a fresh correction and takes the film type from the file, or from `--film`.)
The script skips files that already have a TIFF, logs failures per file and exits 1 if any failed,
so it can be run again.

One-liner for a single file, with 8-bit sRGB output for the web:

```sh
flexctl convert roll/frame-01.fff --keep-settings \
  --export web/frame-01.jpg --output-space srgb --long-edge 2400 --output-sharpening standard
```

Name outputs from the roll data instead of the input name. With a template, the output path is a
folder:

```sh
flexctl convert roll/frame-01.fff --keep-settings \
  --name-template "{roll}_{frame_no:2}" --export out --export-format jpeg
# wrote out/2026-001_01.jpg
```

Preview the names for a whole folder first, without writing anything:

```sh
flexctl names show roll/*.fff --name-template "{roll}_{frame_no:2}" --ext jpg
# roll/frame-01.fff	2026-001_01.jpg
```

Other exports, from the same `convert` run: `--dng out.dng` for a raw editor, `--lut look.cube`
for video software, and `--flexcolor -o file.fff` for a strict FlexColor 3F.

## Check focus

```sh
examples/scripts/focus-check.sh roll/*.fff tilt.fff
# roll/frame-01.fff: ok
# tilt.fff: right edge softer than left edge: film may be bowed (ratio 0.66)
```

`flexctl focus` exits 0 even when it warns, unless you give `--fail-on-warning`: then a warning
exits 3. The script uses that exit code, takes the message from `--json`, and exits 1 if there was
a warning. Make a scan with a soft edge for testing with
`FLEXDRUM_SIM_FOCUS_TILT=0.3 flexctl scan --sim --frame 60x60 --dpi 800 -o tilt.fff`.

## Roll exposure report with jq

```sh
examples/scripts/roll-exposure.sh roll/frame-*.fff
```

```
verdict: unknown
pushed:  false
frame	shadow	mid	highlight
1	0.43657628	0.88864803	1.2765979
...
thinnest: 3
densest:  1
```

The verdict is `unknown` here because the synthetic frames have no rebate, so the film base
cannot be measured. Real scans with some rebate around the frames get a plain verdict. The JSON
format is described under `roll report` in [cli.md](cli.md#roll). Some one-liners:

```sh
# Frames with more than 0.05 density above the roll's lowest mid-tone, as labels
flexctl roll report roll/*.fff --json 2>/dev/null |
  jq -r '([.frames[].mid] | min) as $lo | .frames[] | select(.mid > $lo + 0.05) | .label'

# The text report as plain lines
flexctl roll report roll/*.fff --json 2>/dev/null | jq -r '.lines[].text'

# Straight to CSV for a spreadsheet
flexctl roll report roll/*.fff --csv exposure.csv > /dev/null
```

`roll report` also reads a roll straight from the library: `flexctl roll report --library-roll 2026-001`.

The same report in Python, with only the standard library:

```sh
examples/scripts/roll_summary.py roll/frame-*.fff
# verdict: unknown
#   No exposure verdict
# 6 frames, mid density 0.78 to 0.89
#   frame 1: mid 0.89 vs median 0.83
```

## Library queries

```sh
examples/scripts/library-queries.sh roll
```

Imports the folder into a temporary library and runs several queries. The core commands:

```sh
flexctl library import ~/Scans                  # adds new files, relinks moved ones
flexctl library list --rolls                    # id, label, scan count
flexctl library list --rating 4                 # four stars or more
flexctl library list -s portra --from 2026-05-01 --to 2026-05-31
flexctl library list --missing                  # files that moved or were deleted
```

Each scan is a tab-separated line: id, title, stock, film, stars, path. Use `cut -f6` for the path,
or `cut -f1` for the id:

```sh
# Copy the best frames (3 stars or better) somewhere
flexctl library list --rating 3 2>/dev/null | cut -f6 | while read -r f; do cp "$f" best/; done
```

The summary and the `library PATH` header go to stderr, so `2>/dev/null` leaves clean data.

Moved files are found again by content. After moving a folder, run
`flexctl library relink /new/location`.

### Check an archive for silent damage

`library verify` re-hashes files and exits 3 if any changed without Flexdrum writing them (1 is a
failure to run, 2 a usage error). A `cron` line that checks a bit of the archive each night and mails you on failure:

```sh
# crontab: 03:00 daily, at most about 50 GB of files per run
0 3 * * * flexctl library verify --budget-gb 50 || echo "flexctl verify found a problem" | mail -s "scan archive" me@example.com
```

To see it fail, change a byte without changing the file's modification time, then run
`flexctl library verify --all`. The damaged file is listed and the exit code is 3. After you have
dealt with it, `flexctl library accept ID` records the file as it is.

## Contact sheets

```sh
examples/scripts/contact-sheet.sh roll 2026-001 sheets
# 6 frame(s) on 1 PDF file(s)
# 6 frame(s) on 1 JPEG file(s)
```

Contact sheets read from the library, so the script imports first. Writes `2026-001.pdf` (A4,
6 x 6 grid) and `2026-001.jpg` (150 ppi, numbers only). More examples:

```sh
# Square 120 layout on letter paper
flexctl contact-sheet --roll 2026-001 --layout 120 --paper letter -o sheets/120.pdf

# A sheet of your best frames from any roll
ids=$(flexctl library list --rating 4 2>/dev/null | cut -f1 | paste -sd, -)
flexctl contact-sheet --scans "$ids" --no-captions -o best.pdf
```

## Read the film stock from the DX code

A 35 mm scan that shows the whole film width (the 60x170 holder, say) carries the DX edge code.
`flexctl dx` reads the stock and the pictures' edge numbers. The simulator has a strip with a
code on it:

```sh
FLEXDRUM_SIM_STRIP=35mm-rebate,dx=95-13,dxframe=7 \
  flexctl scan --sim --frame 60x170 --dpi 800 --film negative -o strip.fff
```

Set the roll's stock only when the reading is confident, and list the edge numbers:

```sh
stock=$(flexctl dx strip.fff --json | jq -r 'select(.product.confident) | .product.stock // empty')
[ -n "$stock" ] && flexctl roll set strip.fff --stock "$stock"

flexctl dx strip.fff --json | jq -r '.pictures[] | "\(.index) \(.edge_number)"'
# 1 7
# 2 8
# ...
```

## Match a negative to a lab scan

`flexctl match` fits a negative's Print or Flat develop to a picture of the same frame, even
when it is turned or cropped. Look at the result before keeping it:

```sh
flexctl match neg.fff --reference lab.jpg --out-dir compare
# reference: turned 270 degrees, covers 100 % of the scan (score 0.971, ...)
# Delta E over 3570 px: before mean 7.34, p90 12.21, matched mean 3.34, p90 5.84
# ...
flexctl match neg.fff --reference lab.jpg --amount 0.7 --save neg-matched.fff
```

`compare/neg-before.jpg` and `compare/neg-matched.jpg` show the two side by side.

## Update exports after editing the scans

Exports linked to their scan (the app's "Link exports to their scan", or `--link`) can be
re-rendered in place after you change the scan's setting in the app. Keywords and ratings added
in Lightroom or another program stay:

```sh
flexctl convert roll/frame-01.fff --keep-settings --export web/frame-01.jpg --link
# ... edit the scan in Flexdrum ...
for f in web/*.jpg; do flexctl update-export "$f" || echo "skipped: $f" >&2; done
# updated web/frame-01.jpg (1489 x 2232 px) from /full/path/to/roll/frame-01.fff
```

`flexctl export-info FILE` shows what an export was made from and whether it changed since.
`update-export` refuses a file whose pixels were edited elsewhere unless you give `--force`.

## A shell loop over a folder

A plain loop with a failure count is enough for many jobs. This adds a roll label to every scan
in a folder that has none:

```sh
for f in scans/*.fff; do
  if flexctl roll show "$f" | grep -q 'no roll'; then
    flexctl roll set "$f" --roll-id R-2026-014 --label 2026-014 --camera "Pentax 67" --format 120 >/dev/null 2>&1 \
      || echo "failed: $f" >&2
  fi
done
```

Add `--roll-id ID` (the same for every file) to make them one roll: without it each file with no
roll yet gets its own roll id, which `roll sheet` then reports as different rolls.
