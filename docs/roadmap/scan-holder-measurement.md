# "Scan holder": auto-measure openings for custom holders

Status: planned | Size: M | Group: Holders and frames
Depends on: hardware-bring-up-848, holder-detection-verification

## Goal

Create a custom holder profile by scanning it: read its code, find each opening's position and
size, and generate frames with sensible margins, instead of typing numbers.

## Background

`docs/re/frames-and-holders.md` §3.2 (confirmed):

- `CScannerSCSI::ScanHolder` 0x3ad5f4 reads the code, then `ScanHolderForAperture` 0x3977c0
  sweeps the drum from 1.3 cm (reference 2.9 cm) to find each opening.
- Per opening it stores the physical box and derives a frame: YOffset = start - 0.35 - 2.9 cm
  (snapped to 0 within 0.15), height = length + 0.7 cm, width = width + 0.4 cm, 0.1 cm steps.
- More than one opening adds an overview entry; a valid physical code (0x1000..0x4FFF) is reused,
  otherwise a virtual code is allocated.
- Flexdrum state: `crates/flextight/src/profiles.rs` (`ProfileStore`, stable ids, FlexColor import)
  and the editor in `crates/flexdrum/src/holder_editor.rs`; no scanning path yet.

## Implementation ideas

- Driver: `Scanner::scan_holder() -> HolderScan { code: Option<u16>, openings: Vec<Opening> }`
  where `Opening { start_cm, length_cm, width_cm }`. Read a low-resolution full-width, full-length
  transmission image of the empty holder (one take-4 pass) rather than FlexColor's sweep, and find
  openings as connected bright regions (simple, and the image is useful to show the user).
- Geometry rules from FlexColor as defaults (0.35 cm ends, 0.4 cm width), editable before saving.
- Editor: "Scan holder" button; shows the scanned image with detected openings outlined, lets the
  user merge/split openings, then creates the profile through `ProfileStore`.
- Store the measured physical boxes in the profile (FlexColor's `PhysicalOffset/Width/Height`) so
  the holder diagram is drawn from measurements.

## Open questions and risks

- The holder must be empty; a holder with film gives wrong openings. Detect film (shared test with
  aperture probing) and warn.
- Drum length limits per code range (`CustomHolderMaxApertureHeight`) still apply.

## How to test

- Unit: opening finder on synthetic holder images (1, 2, 5 openings, slanted edges).
- Simulator: give `Sim848` a holder mask function; scan holder must produce the mask's openings.
- Offscreen UI: extend `tests/ui/custom-holder.txt` with a scan-holder flow.
- Hardware: scan each standard holder the owner has as if custom and compare with the standard
  table (`frames-and-holders.md` §1.3); differences under 1 mm.

## Acceptance criteria

- Scanning a standard holder reproduces its table geometry within 1 mm per edge.
- A created profile is detected automatically on next insertion when the holder has a usable code.
