# DX barcode reading for 35 mm

Status: done-partly (follow-ups listed) | Size: M | Group: Holders and frames
Depends on: auto-frame-detection, roll-cataloging-and-metadata

Implemented (2026-12-06):

- Decoder: `crates/flexdrum-imaging/src/dx.rs`, pure. The preview is reduced to about 12 px/mm
  (5 px per module; below 4.5 px/mm nothing is read) as one density per pixel. Lines are followed
  along the film every 0.2 mm across (at the measured skew, or at 0 and +-1.5 degrees), the
  clock track found by its run lengths (5, 1 x 23, 3 modules, or 5, 1 x 15, 3 for the older
  code) against a running min/max threshold, in either direction and either polarity (dense
  bars on a negative, clear bars on slide film). The data track is sampled at the clock's
  module centers at every offset 0.25 to 2.5 mm to either side (mirrored film puts it on the
  other side); the start, stop and divider modules give its threshold, then the dividers and
  parity must check. Reads of one code from neighboring lines are merged; the product most codes
  name wins, and it is trusted (`DxVote::confident`) only when at least two codes agree and
  disagreeing codes are under a quarter of them. Frame numbers (frame -1 coded 63 and printed
  "00") give each picture its edge number: the codes nearest the picture's middle, counted on by
  a half frame per 19 mm in their reading direction. About 20 ms on a 60x170 preview at 800 dpi.
- Stocks: `dx` and `dx_unverified` lists in `data/stocks.toml` (31 stocks; numbers in the
  January 2009 I3A registry or read on real film are `dx`, community-list-only ones
  `dx_unverified`, shown as "DX number not confirmed"). `StockDb::find_dx` prefers an exact
  number, then part 1 alone. A user's own assignments go to `dx-codes.toml` next to
  `stocks.toml` (`stocks::remember_dx`) and win over the built-in lists; `stocks.toml` itself can
  add `dx` to any stock.
- App (`crates/flexdrum/src/workspace/dx.rs`): every new preview is read in the background, and
  again by Detect Frames at the measured skew; the status line names the code. Under the Roll
  section's Film field: "DX 95-7 on the film (9 codes): Kodak UltraMax 400" with "Use Kodak
  UltraMax 400" (sets the roll's film and its film defaults), "agrees" when it already is, "read
  once, not sure enough to suggest" for a single code, or for an unknown number "Remember DX
  ... as" the roll's typed stock. "Read DX code" for a preview not read yet. The crops' edge
  numbers are listed, and a crop scanned onto the current roll takes its edge number as frame
  number (the roll's next frame counts on from it). A preview with a DX code is 35 mm film, so
  Detect Frames uses the 24x36 picture size whatever holder carries it.
- Frame detection: the negative film base estimate leaves out pixels next to open light, so
  perforations no longer make the whole film width a picture (`detect.rs`, `negative_base`).
- `flexctl dx FILE` (or `--sim-strip`) prints each code (position, DX number, edge number,
  direction, polarity, quality, reads), the vote and its stock, and each detected picture's edge
  number; `flexctl detect --dx` adds the same after the crops.
- Simulator: `SimStrip` `35mm-rebate` (four 35 mm frames on the 60x170 holder so the whole
  width shows, perforations included) with `dx=PART1-PART2` and `dxframe=N`; its own small
  encoder, cross-checked against the decoder by `tests/dx_sim.rs`.
- Tests: encode/decode round trips and every single-bit error caught; synthetic rebates
  (`dx::synth`: film edge, both tracks with the perforations clipping the clock, edge numbers
  between codes, perforations, picture edge) clean, slide film, reversed, mirrored, both at
  once, blur up to 0.1 mm, noise up to 0.08 D, skew up to 1.8 degrees, 400 to 1600 dpi, bars only
  0.3 D over the base, the older code, 1.5 % shrinkage, a fogged stretch, a single code (not
  trusted), plain film and a 100 dpi preview (nothing read), edge numbers past the last code
  and on reversed film. Real film: two crops from Wikimedia Commons (CC BY-SA, see
  `crates/flexdrum-imaging/tests/fixtures/dx/README.md`) read as 83-5 frames 00, 00A, 0, 0A
  (Kodak Gold 200, about 24 px/mm) and 96-14 frames 6, 6A, 7 (a "Kodak 200", about 12 px/mm,
  code clipped at the film edge), also turned and mirrored. Locally (not committed) a Kodak
  BW400CN photo read 79-15 frame 23 (one code in the picture), and a Kodak Elite Chrome slide
  strip with no bar code read nothing. `tests/ui/dx-barcode.txt` previews the simulated strip,
  takes the suggested stock, detects the four frames (edge numbers 7 to 10) and scans two as
  frames 9 and 10.
- Not measured: the acceptance target on the owner's 3F files (none with a visible DX rebate
  were available).

Gaps closed (2026-12-07, #161):

- Leader labels: frames -2 and -3 (coded 62 and 61) are "X" and "XX", the leader running "XX,
  XXA, X, XA, 00, 00A, 0, 0A, 1" (Fuji's US 5,336,873 FIG. 5A; "00" coded 63 was read on real
  Kodak Gold). A roll's next frame counts on along it: "XX", "X", "00", "0", "1"
  (`catalog::next_frame_no`, through `dx::next_leader_label`); before, "00" gave "01".
- Frame code: the optional single-track 3-of-9 code on the other edge (ISO 1007 6.2: seven bars
  and six spaces, wide or narrow, entry a wide bar and narrow space, exit a narrow space and
  narrow bar, three of the nine data elements wide) is read on the same lines as the DX code, by
  run widths against their total (so its size need not be known; narrow 0.15 to 0.8 mm
  accepted), in either direction and polarity, with a quiet zone at each end. The patterns per
  frame are FIG. 5A to 5D of US 5,336,873 (00 to 36A, E, and the end-of-roll alternatives for 12,
  20 and 24 exposures); ISO's own table 5 is not public. The 3-of-9 code has no check, so its
  numbers are used only when two or more codes agree on where frame 0 falls
  (`DxReading::frame_track`), and only when the DX codes carry no frame numbers (the older
  23-bit code, or a masked coded edge). `flexctl dx` lists them as "frame code".
- Coarse previews: the floor is 4.5 px/mm (114 dpi), not 5. Strips rendered at 1600 dpi and
  box-reduced (40 strips each, 160 codes, skew -0.6 to 0.6 degrees): at 4.5 px/mm every code
  reads with 0.04 or 0.08 mm blur; at 4.25, 160 and 148 of 160; at 4.0, 159 and 81 of 160 (with
  0.08 mm blur 23 of 40 strips trusted); at 3.5, 19 and 1 of 160. No wrong code at any of these. The Kodak Gold photo
  box-reduced reads all four codes at 4.25 to 4.75 px/mm at four pixel phases, two to four at 4.0,
  at most one at 3.5; the blurrier "Kodak 200" photo reads one code at 6 px/mm and none at 5 or
  under. Under 4.5 px/mm reading is not
  reliable, so it is not tried (`read_rate_by_resolution`, ignored, reproduces the sweep).

## Goal

Read the DX barcode printed on the rebate of most 35 mm films to identify the film maker and stock
(and the frame number), and fill in the roll's stock automatically, which then picks the stock's
engine preset.

## Background

- Kodak and Fuji (and most other makers) expose a DX bar code along one edge of 35 mm film: a
  clock track and a data track encoding a product number and a generation code, plus frame
  numbers with half-frame marks (Kodak's DX film edge code documentation).
- Roll cataloging plans OCR of the printed edge numbers only (`roll-cataloging-and-metadata.md`,
  "optional OCR of edge numbers"); the barcode is easier to read reliably than printed digits.
- Frame detection finds frames and the rebate (`crates/flexdrum-imaging/src/detect.rs`, `rebate.rs`).
  The 24x36 holders scan the rebate when "keep film base" margin is set.
- The stock database (`stocks.rs`) has names, aliases and engine presets but no DX product codes.

## Implementation ideas

- Locate the rebate strips above and below the frames from the detection result; on the preview
  (or a fast strip scan at about 1000 dpi if the preview is too coarse), find the two-track bar
  pattern by its clock track period.
- Decode the data track bits per Kodak's DX edge code layout into product number and generation;
  check the parity bit; read the frame number track where present.
- Add `dx: Vec<u16>` (product codes) to `Stock` and fill the database for common current stocks.
  Map a decoded code to a stock; if unknown, show the raw code and let the user pick and save it.
- On a successful read: suggest the stock for the roll (one click to accept), and set frame numbers
  from the edge code when they disagree with the auto-increment.
- `flexctl detect --dx` prints decoded codes.

## Open questions and risks

- The DX edge code layout must come from published Kodak documentation; verify every claim against
  real scans before shipping, and keep decoding behind a confidence threshold.
- Rebate is cut off by tight holders and is often fogged or overexposed in the camera; fail quietly.
- Motion picture and some respooled films (ECN-2 stocks) carry KeyKode, not DX; detect and ignore.

## How to test

- Unit: synthetic rebates with known codes, at several dpi, with blur and noise.
- Fixtures: rebate crops from the owner's 3F files of known stocks (Portra, HP5, Gold).

## Acceptance criteria

- On the owner's 35 mm scans with visible rebate, the stock is identified correctly on at least
  90 % of rolls and no wrong stock is suggested with high confidence.

## Decisions

- Product number shown as "part1-part2" (zxing-cpp and Wikipedia's "47-1"), stored the same way
  in `stocks.toml`; part 1 alone matches any generation. A plain number is easier to check
  against the registry than the combined `part1 * 16 + part2`.
- A stock suggestion needs two agreeing codes: one parity bit is weak protection, and a 35 mm
  strip shows two codes per frame. A single code is shown, not offered.
- The stock is suggested, never set without a click; frame numbers are taken automatically when
  the code is trusted, because they only replace the auto-increment the user did not type.
- Learned numbers go to an app-owned `dx-codes.toml`, not into the user's `stocks.toml`, so
  saving never rewrites a file the user edits by hand.
- Codes per stock: the I3A registry or a read on real film counts as confirmed; community lists
  alone are `dx_unverified`. Numbers claimed by two stocks in the sources (Kentmere 100/400
  110-10, Fujicolor C200 / AgfaPhoto Vista 39-1, Fomapan's 87-x) are left out rather than guessed.
- KeyKode (motion picture film) has no DX clock pattern, so it is never decoded; nothing more
  is needed to ignore it.
- Nothing is written to 3F files: the stock reaches the roll (Flexdrum metadata) only through
  the user's click, and frame numbers through the roll as before.

## Sources

- Fuji, US patent 5,336,873, "Photographic film having frame number bar codes" (the 3-of-9
  frame code: element structure and per-frame patterns in FIG. 5A to 5D, and the leader labels
  XX, XXA, X, XA, 00, 00A before frame 0):
  https://patents.google.com/patent/US5336873A/en ; Fuji's EP 0320880 (Code 3 of 9 on the edge
  across from the DX code): https://patents.google.com/patent/EP0320880A2/en
- Kodak, US patent 4,965,628, "Photographic film with latent image multi-field bar code and
  eye-readable symbols" (layout, two codes per frame, frame numbers):
  https://patents.google.com/patent/US4965628A/en
- ISO 1007:1995 free sample (23- and 31-bit codes, exposed bar = 1, minimum 0.50 Status M
  density, parity, frames before 0 by binary subtraction):
  https://cdn.standards.iteh.ai/samples/5472/1b7b6361ae1d4c7eb0e448c0ea694a05/ISO-1007-1995.pdf
- Wikipedia, "DX encoding" (data track fields, the 1990 frame-number version):
  https://en.wikipedia.org/wiki/DX_encoding ; "DX number" (canister number = part1 * 16 +
  part2): https://en.wikipedia.org/wiki/DX_number
- zxing-cpp `ODDXFilmEdgeReader.cpp` (clock 5,1x23,3 and 5,1x15,3, field offsets, dividers,
  parity, the "115-10/11A" example):
  https://github.com/zxing-cpp/zxing-cpp/blob/master/core/src/oned/ODDXFilmEdgeReader.cpp
- I3A, "DX codes for 135-size film", January 2009 (the registry used for confirmed numbers):
  https://mips.di.unimi.it/photofire/archive/additional_material/IIIA_DX_Codes_for_135-size_film_2009.pdf
- The Big Film Database (community list; numbers only there are `dx_unverified`):
  https://thebigfilmdatabase.merinorus.com ; merinorus on the 1990 change:
  https://www.merinorus.com/blog/identifying-manufacturer-35-mm-films/
- alibosworth/35mm-dx-edge-code (31-cell table, Portra 160 = 95-14):
  https://github.com/alibosworth/35mm-dx-edge-code ; NegativeConverter's edge reader:
  https://github.com/lexluthor0304/NegativeConverter/pull/164 ; ricebucket/dx-film-edge-decoder:
  https://github.com/ricebucket/dx-film-edge-decoder
- Geometry, measured on Wikimedia Commons photos (scaled by the 4.75 mm perforation pitch):
  module 0.41 mm (code about 12.7 mm), data track about 0.95 mm from 0.05 mm inside the film
  edge, clock track about 1.37 mm touching it, its inner edge clipped by the perforations
  (bottom of the holes 2.0 mm from the edge), codes 18.7 and 19.8 mm apart in turn. Photos:
  https://commons.wikimedia.org/wiki/File:Kodak_Telegraph_negativ23a.jpg (BW400CN, CC BY-SA 3.0),
  https://commons.wikimedia.org/wiki/File:Kodak_Gold_200-4.png (CC BY-SA 4.0),
  https://commons.wikimedia.org/wiki/File:Negativ-2.jpg (CC BY-SA 3.0),
  https://commons.wikimedia.org/wiki/File:FarbDia.jpg (Elite Chrome slide, no bar code,
  CC BY-SA 3.0). Not used yet: https://commons.wikimedia.org/wiki/File:Dx-film-edge-barcode.jpg
  and https://commons.wikimedia.org/wiki/File:Color_print_film_strip_01_-_negative.jpg (Ektar).
- Slide film: latent edge print comes out clear on the black rebate (the Elite Chrome photo);
  ISO makes the code optional outside color negative film and some slide films carry none. No
  real slide with a bar code was found, so clear bars are tested on synthetic film only.

## Follow-ups

- Measure the acceptance target on the owner's 35 mm 3F files with visible rebate.
- The 848's standard 24x36 holders: in the simulator the frame is 3.222 cm wide and the film
  3.5 cm, so the data track (the outer millimetre) is masked and nothing can be read. Check on
  the owner's holders; if so, DX reading needs a wider holder (as the simulator's 60x170) or a
  custom one.
- Confirm the `dx_unverified` numbers (Portra 160/400 current, Ektar, ColorPlus, Pro 400H,
  Ektachrome E100, Lomography, Phoenix) on real film, and add stocks with no number yet
  (CineStill and Vision3 carry KeyKode; Fujicolor 200 by Kodak, Kentmere, Fomapan, Acros).
- A preview at under 4.5 px/mm is not read; a fast strip scan of the rebate at about 1000 dpi
  would cover coarse previews.
- The frame code reader is tested on synthetic film only (no real film with it was found); its
  size and place across the film in the synthetic strip are guesses.
- A wrong 23-bit DX read (81-10 for 115-10, two flipped bits) was seen on synthetic full-width
  film at 800 dpi with 1.2 degrees of skew (#272). Fixed: reads of one code are merged by weight
  (squared quality, the weakest module's margin) instead of by count, so a few clean reads outvote
  marginal ones. Sweep (older code, 800 dpi, skew 1.2, -1.2, 0.6, both mirrors, 40 starts): 16
  wrong merged codes before, 0 after, all 954 read (`dx::tests::older_code_misreads`, ignored).
  A minimum margin per read was tried and dropped: it cost read rate at low resolution (older
  code, 0.08 mm blur, 4.0 px/mm: 111 to 75 of 160) with no wrong reads to remove there. A strip
  whose only reads of a code are marginal and wrong is still possible; a single code is never
  trusted (`DxVote::confident`).
