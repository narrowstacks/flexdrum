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

The 3F save hashes the file as it writes it (#365), so the library no longer reads the scan
back to hash it; see "One read after landing" below.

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

Open scans hold full pixels up to a budget, an eighth of installed memory (a sixteenth under
the Reduced performance profile, #352; `memory_budget`'s shares). Past it, the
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

The peak does not move: pixels leave only once their save lands, so the fourth scan's rows arrive while the first three are still held (3 x 689 MB is just under the test Mac's 2 GB budget). On an 8 GB Mac the budget is 1 GB, so each saved scan beyond one leaves as the next save lands. Steady state stays near the budget plus the window's own 300 to 400 MB.

## One memory budget (#374)

`memory_budget::Budget` turns installed memory (`platform::physical_memory`, read once when the
window opens) into every byte budget the app uses, all shares of it in one place:

- full pixels: an eighth. Open scans count, and so do partial rows held in memory and the scan
  in flight (its plan's 16-bit RGB size, from `JobStarted` until it is received). The window
  trims when a scan starts and when a partial is held, as well as when a save lands or the
  selection changes;
- partial rows held in memory before the next partial goes to a spill file: a sixty-fourth
  (256 MB of 16 GB, the old fixed bound), so it shrinks with the pixel budget;
- the batch warning: a batch whose peak (finished scans up to the pixel budget, plus the largest
  once more while it is received and saved) passes half of memory.

The scanner host (`flexctl serve`) keeps its fixed 256 MiB bound (`spill::MEMORY_BOUND`): it is
another process, often another machine, and has no memory budget.

Same build settings and Mac, `tools/bench/batch4.txt`:

| Run | Before (#382) | One budget |
| --- | --- | --- |
| Footprint at the end | 3.14 GB | **2.62 GB** |
| Peak footprint (`time -l`) | 3.29 GB | **3.14 GB** |

The oldest scan now leaves when the third scan's save lands, since the fourth scan, in flight,
counts: 3 x 689 MB of open scans plus 689 MB arriving pass the 2 GB budget. It does not leave
when the fourth scan starts, because the third is still landing then (its pixels are in no
document yet, so they are not counted).


## One read after landing (#365)

The library keeps two hashes of every file: the content hash (SHA-256 of the whole file) and the
scan data hash (over IFD0's strips). It used to read a landed scan back from disk to make them.
Now the 3F writer makes them while it writes: every IFD of a 3F is uncompressed, so where each
directory goes is known before the first byte is written, the writer goes front to back without
going back to fill in pointers, and every byte passes through one `fff_format::hash::FileHasher`
on its way out. The library's own read (`hash_file`, used by fixity checks and imports) feeds the
same hasher, so the values are the same either way (tested), and the file bytes are the same as
before.

Same build settings and Mac, `cargo test -p flexdrum --lib scan_cache::tests::land_a_6x17 --
--ignored --nocapture` under `/usr/bin/time -l` (two runs each):

| Step | Before | After |
| --- | --- | --- |
| Land (view, fit, focus) | 5.29 s, 5.27 s | 5.36 s, 5.39 s (unchanged) |
| Save the 3F | 1.73 s, 1.64 s | 4.72 s, 4.52 s (now hashes) |
| Add to the library | 3.75 s, 3.76 s (reads and hashes 1073 MB) | **6 ms** (takes the save's hashes) |
| Save + library | 5.49 s, 5.40 s | **4.72 s, 4.53 s** |
| Peak memory footprint | 1109 MB, 1107 MB | 1109 MB, 1107 MB (unchanged) |

SHA-256 itself is most of what is left: `sha2` is built without its `asm` feature, so on ARM it
does not use the CPU's SHA instructions.

## The first open of a scan (2026-12-31)

A scan that was not in the cache folder used to show nothing until its whole file was read and
decoded on one core, while the picture before it stayed on the screen. Scans opened from the Library
also never got their view kept, so each session paid for the first open again.

Now `scan_cache::open_quick` shows the small linear preview that the 3F stores in its second image
(`ScanDocument::read_linear_preview`), and the document reads its pixels in the background. The full
view then takes the preview's place and goes to the cache folder. The selected scan loads first, and
the others one at a time after it. The reader decodes an uncompressed strip in 16 MB pieces on all
cores: a 3F holds the whole scan in one strip, so the read by strips never ran in parallel and held
a second copy of the file.

Release build, 4-core cloud VM, real scans, files in the OS file cache (a disk adds its read time).
The decoded pixels are identical before and after.

| Step | 246 MB 3F, before | After | 95 MB 3F, before | After |
| --- | --- | --- | --- | --- |
| Something to show | 651 to 670 ms | **12 ms** | 280 ms | **4 ms** |
| Read all pixels | 624 to 643 ms | **73 to 81 ms** | 260 ms | **30 ms** |
| Read, and make the view | 651 to 670 ms | **100 to 108 ms** | 280 ms | **46 ms** |

Two files are read at once at most, and what they will hold counts in the memory budget. **Auto**
and the other fits do nothing until the full view is there (`workspace/full_view.rs`), so they
always measure the same picture.
