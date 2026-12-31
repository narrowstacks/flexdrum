//! Holder codes and automatic holder detection (docs/re/frames-and-holders.md).
//!
//! Every Flextight holder carries a 15-bit code strip that the CCD reads in transmitted light: 33
//! cells of 0.08 cm centered across the field. Cells 0 and 32 are bright marks, odd cells are dark,
//! and data bit i is cell 30 - 2i (`CFrameManager::FrameId` 0x2daaf6). The code then maps to the
//! holder's frame through FlexColor's holder table (`_kStdHolderTable`, rows for the 848, whose codes the 646, 949,
//! X1, X5 and 2848 share).

use crate::frames::{self, Frame};
use crate::model::Model;

/// One row of the holder table: what a code means for one aperture of a holder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HolderRow {
    pub code: u16,
    /// Alternate code for the same holder (read from the other end, or an older assignment).
    pub alias: bool,
    /// 1..n; FlexColor's row 0 (whole-holder overview) is implied by `holder_frame`.
    pub aperture_no: u8,
    /// A real opening, as opposed to a logical sub-frame of one opening.
    pub physical: bool,
    /// Y offset of the aperture frame inside the holder, cm.
    pub aperture_offset: f32,
    /// Frame id describing the whole holder (e.g. 55 "60x60 / 60x45").
    pub holder_frame: i32,
    /// Frame id scanned for this aperture.
    pub aperture_frame: i32,
}

const fn row(code: u16, ap: u8, physical: bool, off: f32, holder: i32, aperture: i32) -> HolderRow {
    HolderRow {
        code,
        alias: false,
        aperture_no: ap,
        physical,
        aperture_offset: off,
        holder_frame: holder,
        aperture_frame: aperture,
    }
}

const fn alias(code: u16, holder: i32) -> HolderRow {
    HolderRow {
        code,
        alias: true,
        aperture_no: 1,
        physical: true,
        aperture_offset: 0.0,
        holder_frame: holder,
        aperture_frame: holder,
    }
}

/// Holder codes valid on the 848 (model mask 0x10), from FlexColor 4.8.13's table.
pub const HOLDERS_848: &[HolderRow] = &[
    row(0x7601, 1, true, 0.0, 41, 8),
    row(0x7601, 2, true, 4.5, 41, 0),
    row(0x7602, 1, true, 0.0, 2, 2),
    row(0x7603, 1, true, 0.0, 3, 3),
    row(0x7604, 1, true, 0.0, 40, 1),
    row(0x7604, 2, true, 6.5, 40, 1),
    row(0x7608, 1, true, 0.0, 4, 4),
    row(0x760a, 1, true, 0.0, 55, 1),
    row(0x760a, 2, true, 6.5, 55, 26),
    row(0x7701, 1, true, 0.0, 6, 6),
    row(0x7702, 1, true, 0.0, 37, 37),
    row(0x7703, 1, true, 0.0, 30, 30),
    row(0x7704, 1, true, 0.0, 38, 38),
    row(0x7705, 1, true, 0.0, 12, 12),
    row(0x7706, 1, true, 0.0, 33, 8),
    row(0x7706, 2, true, 3.6, 33, 8),
    row(0x7706, 3, true, 7.2, 33, 8),
    row(0x7706, 4, true, 10.8, 33, 8),
    row(0x7706, 5, true, 14.4, 33, 8),
    row(0x7707, 1, false, 0.2, 10, 0),
    row(0x7707, 2, false, 3.9, 10, 0),
    row(0x7707, 3, false, 7.7, 10, 0),
    row(0x7707, 4, false, 11.5, 10, 0),
    row(0x7708, 1, true, 0.0, 34, 34),
    row(0x7709, 1, false, 0.2, 7, 1),
    row(0x7709, 2, false, 6.0, 7, 1),
    row(0x770a, 1, true, 0.0, 5, 5),
    row(0x770b, 1, false, 0.2, 11, 1),
    row(0x770b, 2, false, 6.2, 11, 1),
    row(0x770b, 3, false, 12.2, 11, 1),
    row(0x770c, 1, false, 0.2, 36, 0),
    row(0x770d, 1, true, 0.0, 35, 35),
    row(0x7715, 1, true, 0.0, 31, 31),
    row(0x7277, 1, true, 0.0, 61, 61),
    row(0x07d3, 1, false, 0.0, 9, 0),
    row(0x07d3, 2, false, 4.0, 9, 0),
    alias(0x770e, 6),
    alias(0x4001, 4),
    alias(0x0837, 4),
    alias(0x6200, 40),
    alias(0x0023, 40),
    alias(0x4810, 6),
    alias(0x0409, 6),
    alias(0x4820, 37),
    alias(0x0209, 37),
    alias(0x4840, 30),
    alias(0x0109, 30),
    alias(0x4880, 2),
    alias(0x0089, 2),
    alias(0x4900, 3),
    alias(0x0049, 3),
    alias(0x7c00, 41),
    alias(0x001f, 41),
];

/// The holder frame for a code (`HolderID2Frame(code, 1)`), standard holders only.
pub fn holder_frame(code: u16) -> Option<i32> {
    HOLDERS_848
        .iter()
        .find(|r| r.code == code && r.aperture_no == 1)
        .map(|r| r.holder_frame)
}

/// [`resolve`] for any `model`: a standard code names a frame only if the model has that frame.
/// FlexColor's holder table marks each code with exactly the models of its holder frame. The one
/// exception is 120x170 on the X1, which FlexColor accepts as a courtesy.
pub fn resolve_for(model: Model, d: &Detection, custom: &[(u16, Frame)]) -> Option<Frame> {
    let Detection::Code(code) = *d else {
        return None;
    };
    holder_frame(code)
        .and_then(|id| frames::for_model(model).iter().find(|f| f.id == id))
        .copied()
        .or_else(|| custom.iter().find(|(c, _)| *c == code).map(|(_, f)| *f))
}

/// The frame a detection names on an 848: a standard holder first, then the user's custom holders.
/// `None` for an empty drum, an unreadable strip or an unknown code.
pub fn resolve(d: &Detection, custom: &[(u16, Frame)]) -> Option<Frame> {
    resolve_for(Model::F848, d, custom)
}

/// What one read of the code strip found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Detection {
    /// Light everywhere: no holder in the scanner.
    Empty,
    /// Something blocks the light but no valid code was found.
    Unreadable,
    Code(u16),
}

pub const CELLS: usize = 33;
pub const CELL_CM: f32 = 0.08;

/// Which of the 33 cells are bright for a code: marks at 0 and 32, data in even cells.
pub fn strip_cells(code: u16) -> [bool; CELLS] {
    let mut cells = [false; CELLS];
    cells[0] = true;
    cells[CELLS - 1] = true;
    for i in 0..15 {
        cells[30 - 2 * i] = code & (1 << i) != 0;
    }
    cells
}

/// The level of open light in one line of green samples: its brightest pixels, which are bright
/// cells of the strip or an empty drum.
pub fn open_light(green: &[u16]) -> u16 {
    let mut sorted = green.to_vec();
    sorted.sort_unstable();
    sorted
        .get(sorted.len() * 99 / 100)
        .copied()
        .unwrap_or(8000)
        .max(4000)
}

/// Decodes one line of green samples (`white` = the level of open light).
pub fn decode_strip(green: &[u16], white: u16) -> Detection {
    let hi = (f32::from(white) * 0.75) as u16;
    let lo = hi / 2;
    let n = green.len();
    if n < CELLS * 3 {
        return Detection::Unreadable;
    }
    // Empty drum: never three dark pixels in a row in the central half of the line.
    let center = &green[n / 4..3 * n / 4];
    let blocked = center.windows(3).any(|w| w.iter().all(|&v| v < hi));
    if !blocked {
        return Detection::Empty;
    }
    // Start and stop marks: the first bright run from the left, the last from the right.
    let runs = runs_above(green, hi);
    let (Some(first), Some(last)) = (runs.first(), runs.last()) else {
        return Detection::Unreadable;
    };
    let start = (first.0 + first.1) as f32 / 2.0;
    let stop = (last.0 + last.1) as f32 / 2.0;
    let pitch = (stop - start) / (CELLS - 1) as f32;
    if pitch < 2.0 {
        return Detection::Unreadable;
    }
    let min_run = (pitch / 7.0).ceil().max(1.0) as usize;
    let mut bright = [false; CELLS];
    for (k, b) in bright.iter_mut().enumerate() {
        let c = start + k as f32 * pitch;
        let a = (c - pitch / 2.0).max(0.0) as usize;
        let z = ((c + pitch / 2.0) as usize).min(n);
        let cell = &green[a..z];
        let is_bright = longest(cell, |v| v > hi) >= min_run;
        let is_dark = longest(cell, |v| v < lo) >= min_run;
        // Odd cells must be dark separators, the end cells bright marks.
        if (k % 2 == 1 && !is_dark) || ((k == 0 || k == CELLS - 1) && !is_bright) {
            return Detection::Unreadable;
        }
        *b = is_bright;
    }
    let mut code = 0u16;
    for i in 0..15 {
        if bright[30 - 2 * i] {
            code |= 1 << i;
        }
    }
    if code == 0 {
        Detection::Unreadable
    } else {
        Detection::Code(code)
    }
}

fn runs_above(v: &[u16], t: u16) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut start = None;
    for (i, &x) in v.iter().enumerate() {
        match (x > t, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                runs.push((s, i - 1));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        runs.push((s, v.len() - 1));
    }
    runs
}

fn longest(v: &[u16], f: impl Fn(u16) -> bool) -> usize {
    let (mut best, mut cur) = (0, 0);
    for &x in v {
        cur = if f(x) { cur + 1 } else { 0 };
        best = best.max(cur);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::FRAMES_848;

    /// A green line with the strip centered: holder body dark, bright cells at `white`.
    fn line(code: Option<u16>, px_per_cell: f32, len: usize, white: u16) -> Vec<u16> {
        let Some(code) = code else {
            return vec![white; len];
        };
        let cells = strip_cells(code);
        let strip = px_per_cell * CELLS as f32;
        let left = (len as f32 - strip) / 2.0;
        (0..len)
            .map(|i| {
                let k = ((i as f32 - left) / px_per_cell).floor();
                if k >= 0.0 && (k as usize) < CELLS && cells[k as usize] {
                    white
                } else {
                    300
                }
            })
            .collect()
    }

    #[test]
    fn every_848_code_decodes() {
        for r in HOLDERS_848 {
            for ppc in [6.3f32, 25.2, 31.5] {
                let l = line(Some(r.code), ppc, 2000.max((ppc * 40.0) as usize), 15000);
                assert_eq!(
                    decode_strip(&l, 15000),
                    Detection::Code(r.code),
                    "code {:#06x} at {ppc} px/cell",
                    r.code
                );
            }
        }
    }

    #[test]
    fn empty_and_blocked() {
        assert_eq!(
            decode_strip(&line(None, 25.0, 2000, 15000), 15000),
            Detection::Empty
        );
        assert_eq!(decode_strip(&vec![300; 2000], 15000), Detection::Unreadable);
    }

    #[test]
    fn resolve_prefers_standard_holders_over_custom() {
        let mine = *FRAMES_848.iter().find(|f| f.id != 55).unwrap();
        // A custom entry on a standard code loses; on an unknown code it wins.
        let custom = [(0x760a, mine), (0x1234, mine)];
        let std55 = resolve(&Detection::Code(0x760a), &custom).unwrap();
        assert_eq!(std55.id, 55);
        assert_eq!(resolve(&Detection::Code(0x1234), &custom), Some(mine));
        assert_eq!(resolve(&Detection::Code(0x1235), &custom), None);
        assert_eq!(resolve(&Detection::Empty, &custom), None);
        assert_eq!(resolve(&Detection::Unreadable, &custom), None);
    }

    #[test]
    fn a_code_counts_only_on_the_models_that_take_the_holder() {
        let named = |m, code| resolve_for(m, &Detection::Code(code), &[]).map(|f| f.id);
        // 60x60 / 60x45, 120x170, 24x36x6, the 35 mm slide holder, A4.
        for (model, codes) in [
            (Model::F848, [true, true, true, true, true]),
            (Model::F646, [true, true, true, false, true]),
            (Model::X1, [true, true, true, true, false]),
            (Model::F949, [true, false, true, true, true]),
            (Model::X5, [true, false, true, true, true]),
            (Model::F2848, [true, true, false, false, false]),
        ] {
            let found = [0x760a, 0x7705, 0x770c, 0x7715, 0x7608].map(|c| named(model, c).is_some());
            assert_eq!(found, codes, "{model:?}");
        }
    }

    #[test]
    fn codes_map_to_holder_frames() {
        assert_eq!(holder_frame(0x760a), Some(55));
        assert_eq!(holder_frame(0x7707), Some(10));
        assert_eq!(holder_frame(0x0837), Some(4));
        assert_eq!(holder_frame(0x1234), None);
    }
}
