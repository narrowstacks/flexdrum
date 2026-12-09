# What a scan needs to show (2026-12-09, #353)

Showing a scan used to cost four passes over its full pixels when it landed, and a whole read
of the 3F every time it was reopened. This note records what changed and what it measured.

## What a scan needs to show

The viewer shows the **view** (the scan downscaled to at most 2400 px on the long side); the
film sample (`rebate::sample`), the raw histogram, the fit and the densitometer all read the
view. Only full-resolution tiles, the focus map, dust detection, saves and exports need the full
pixels.

When a scan lands (`scan_cache::land`) the full pixels are now read twice, not four times:

| Pass | Before | Now |
| --- | --- | --- |
| Fit (`ScanLook::fit`) | its own downscale to 1024 px | reads the view |
| View | downscale to 2400 px | same |
| Focus: noise and tile sharpness | every tile | same |
| Focus: peaking | a second pass over every tile | only the tiles judged sharp (the rest have no peaks to draw) |

The 3F save and the library's hashing still read the scan; they are left for a later change.

## The cache folder

A scan saved and registered in the library keeps its view and focus measurements in the cache
folder (`flexdrum_library::Cache`: one folder, one size cap, least recently used out first,
Settings > Viewer > Cache), keyed by the library's scan data hash for the file, the working
size and a format version. Reopening the scan, from the library or File > Open, reads those
instead of the 3F: the document opens with its pixels left in the file
(`ScanDocument::open_unloaded`) and reads them in the background when the selected scan needs
them (`ScanPixels::load`). A settings-only save keeps the key; a file whose pixels changed gets
a new hash, so its old entries are never read (the stat must also match what the library
hashed, or there is no key at all).

## Measurements

Debug build (imaging and file-format crates at opt-level 3, as always), 16 GB M-series dev Mac,
each run under the shared build lock.

| Run | How | Before (89ed05d) | After |
| --- | --- | --- | --- |
| Reopen a 6x17 3F (7992 x 22299, 1073 MB), cold | `cargo test -p flexdrum --lib scan_cache::tests::reopen_a_6x17 -- --ignored --nocapture` | every open | 779 ms, resident +1070 MB (file in the OS file cache; a hard disk adds its read time) |
| Same, cached | same test, second open | (no cache) | **2.5 ms, resident +2 MB**; view identical to the cold open |
| 4 whole-frame scans (sim speed 4) | uitest `tools/bench/batch4.txt`, footprint sampled with `top -stats mem`, peak from `time -l` | peak 3.33 GB, 3.18 GB at the end | peak 3.31 GB, 3.15 GB at the end |

The batch footprint does not move here: every landed scan still holds its full pixels. Letting
saved scans go (they read back from the 3F, and reopen from this cache) is #345.

## Letting saved scans go (#345)

Open scans hold full pixels up to a budget, an eighth of installed memory
(`memory_budget::PIXEL_SHARE`, the one knob the performance profile #352 will turn). Past it, the
full pixels of saved scans not looked at lately leave memory (`ScanPixels::unload`) and read back
exactly from the 3F when the scan is selected again; the view, render and settings stay. The
selected scan stays, and so does any scan whose pixels no file holds exactly: not saved yet,
save failed, saved only in FlexColor's rounded flavor, or file changed on disk.

Same build settings and Mac (16 GB, so a 2 GB budget), `tools/bench/batch4.txt` (preview, then
four whole-frame 689 MB scans, sim speed 4):

| Run | Before (89ed05d) | #353 only | With unload |
| --- | --- | --- | --- |
| Footprint after the 4th scan's save lands | 3.18 GB, never falls | 3.15 GB | **2.44 GB**: the oldest scan's 689 MB left memory the moment the 4th save pushed the four past the 2 GB budget |
| Peak footprint (`time -l`) | 3.33 GB | 3.31 GB | 3.30 GB |

The peak does not move: pixels leave only once their save lands, so the fourth scan's rows arrive while the first three are still held (3 x 689 MB is just under this Mac's 2 GB budget). On an 8 GB Mac the budget is 1 GB, so each saved scan beyond one leaves as the next save lands. Steady state stays near the budget plus the window's own 300 to 400 MB.
