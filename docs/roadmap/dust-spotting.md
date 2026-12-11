# Dust spotting: per-spot edits without re-rendering the scan

Status: done (all four phases landed) | Size: L | Group: Imaging
Depends on: advanced-dust-removal, zoom-and-pan (tiles), #411 (fit view from the whole scan)

## Goal

1. Editing dust (a brush stroke, rejecting a detection, adding a spot) costs about one spot's
   repair and a re-render of the pixels it covers, not a new detection and a full render.
2. Any spot the detector found can be rejected with a click, and restored, so a false detection
   (a star, a specular highlight, a picture edge) never needs a careful Remove stroke.

## What happens today

- Dust repair is the first stage, on linear data in scan pixels (film orientation), before the
  engine. Good: positions do not move with crop, rotation or tone, as Lightroom, darktable and
  RawTherapee all recommend.
- `RepairKey` is (dust settings, brush edits, dpi). Every brush stroke changes the key, so the
  working copy runs detection and fill again on all its pixels (`render_view`), and since #411 the
  whole scan does too in the background, then the whole view renders again.
- Detection is most of the cost: Auto takes 4 to 6 s on a large simulated scan
  (`advanced-dust-removal.md`), the Texture fill 0.6 s on 160 Mpx. A stroke does not change the
  detection at all.
- Rejecting a false detection means painting over it with the Remove brush, which clears pixels,
  not the detection: a stroke that misses an edge pixel leaves part of the spot repaired.

## How others do it (research, 2026-12-10)

- Lightroom / Camera Raw store each spot as parameters (`crs:RetouchAreas`: `SpotType`, `Method`,
  source offset, `Feather`, `Opacity`, `Seed`, a mask) and re-apply every edit on each render;
  Adobe says spot removal "is not designed for hundreds to thousands of corrections". No public
  statement on per-spot region invalidation.
- Lightroom's automatic **Distraction Removal: Dust** (out of Early Access in July 2025) removes
  detected spots, highlights them, and lets the user select one and delete it, refresh its fill,
  or click to add one. Adobe excludes scanned negatives from it ("sharp and white" dust), which is
  what Flexdrum's detector is for.
- When dust settings are pasted, Lightroom re-runs detection on each photo: the setting is copied,
  not the spot list.
- darktable caches the pipeline per stage, keyed by a hash of every module up to it, so an edit
  invalidates only its stage and later; it processes only the region in view. Its heal solves
  Laplace's equation on the source-to-target difference inside the spot (Perez et al. 2003), so a
  spot depends only on its own box, its source and a one-pixel border.
- RawTherapee processes only the spots that overlap the view, plus the spots they depend on.

## Design

### 1. Detection cached apart from edits

- `DetectKey` = (detector, level, dpi, film type for Auto's cues). The detector's marks, and their
  split into spots (connected components, scratches cut into pieces as the Texture fill already
  does), are kept per scan under that key (`RepairCache`).
- Edits never touch it. A change of level or detector detects again, as today.

### 2. Spots, rejections and strokes as edits

- A **spot** is a connected group of marked pixels, identified by its box and pixels.
- `DustEdits` gains **rejections**: points in scan pixels. Applying the edits clears every
  detected spot that holds or touches a rejection point, all of it, after the detector runs.
  Points, not spot numbers, so a rejection survives a level change that grows or shrinks the spot,
  and travels with a pasted setting the way a stroke does.
- The Add and Remove brushes stay for partial edits (part of a scratch, a missed hair).

### 3. Repair per spot, with a dependency reach

- Texture fill: each piece already reads only unmarked pixels and heals on its own. Keep each
  piece's fill under (piece pixels, the marks inside its search window). An edit refills only the
  pieces whose pixels changed or whose search window holds a changed pixel; the rest come from the
  cache. Patch = the kept fills of every spot not rejected.
- FlexColor fill: interpolates along runs and reads its own earlier fills, so its reach is the run
  limit (`2r + 50` rows). Refill the band of rows around a change, bounded by that limit; detection
  still comes from the cache, which is the expensive part.
- Grain filter: independent of the marks except within one pixel of a patched pixel, so it is
  redone only over the changed box plus one pixel.

### 4. Dirty boxes instead of full renders

- An edit yields the boxes of scan pixels whose repaired value changed.
- **Fit view**: update the working copy's repair (`SharedRepair::view_repair`) only for the output
  pixels whose source boxes meet a dirty box, then develop only that part of the view, grown by
  the engine's margin (the same rule `tile::develop_rect` follows), and write it into the rendered
  picture and the dust overlay. Histogram and clip map are refreshed later, when idle (a spot
  barely moves them).
- **Tiles**: drop only the tiles a dirty box meets.
- Target: a stroke or a rejection shows within one frame or two at fit on a 390 MB scan.

### 5. UI

- With the mask shown, clicking a marked spot rejects it: it turns to a dim red outline, its
  pixels are no longer repaired; clicking it again restores it (removes the rejection point).
  One undo step each. Rejected spots show only while the mask is shown.
- The caption counts spots, not pixels: "214 spots, 3 rejected".
- Shift-drag (or a Reject brush mode) rejects every spot under a stroke, for a cluster of false
  detections on a star field.
- `flexctl` reads the same edits; no new flags.

## Phases

1. Detection cached apart from edits (no UI change). A stroke no longer detects again. Done
   (#420).
2. Rejections in `DustEdits` and the click-to-reject UI, using today's full repair. Done (#416):
   rejections are Reject and Restore strokes (`dust_edits::Mode`) that flag whole spots
   `state::REJECTED`; the fill skips flagged marks (`Marks::to_fill`), the overlay outlines them.
3. Per-piece fill cache and dirty boxes in the imaging crate, with tests that the incremental
   patch equals the whole-scan patch after any sequence of edits. Done (#417): `repair::FillCache`
   keeps FlexColor clusters (marks within `REACH` = 12 px share one, found on a 12 px grid; they
   now fill on every core) and texture pieces (with the box their search read), and
   `Patch::changed` gives the dirty boxes. On a simulated 10000 x 8000 scan with 3000 specks the
   texture fill after a stroke takes 12 ms instead of 120 ms; FlexColor's fill of Auto's marks
   was already 6 ms. The app keeps a `FillCache` per image in `RepairCache`.
4. Dirty-box rendering in the viewer: fit view and tiles. Done (#418): at 100 % a dust edit drops
   only the tiles its changed boxes reach (`SharedRepair::changed_output` maps them through skew
   and orientation, grown by both margins); the rest carry over without developing again (a
   stroke inside one tile of six re-develops that one). At fit, the working copy's repair is
   redone only in the bands a change reaches (`tile::view_repair_since`, 15 ms to 2.7 ms on a
   6000 x 8000 scan), and the dust overlay skips clean pixels a word at a time (55 ms to 3 ms). A
   stroke at fit renders in about 20 ms instead of 72 ms, so the fit view still develops whole:
   splicing a developed box into the picture was not worth its complexity at that speed.

## Decided (2026-12-10)

- Reject by clicking a spot with the mask shown; shift-drag rejects every spot under a stroke.
- Speed first: the phases land in the order above, one PR each.
- Rejections are stored as points, not pixels.

## Open questions

- Lightroom's "refresh the fill" (another source) per spot: not planned yet.
