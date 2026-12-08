//! The DX film edge code on 35 mm film (docs/roadmap/dx-barcode-reading.md): a two-track bar
//! code exposed along the rebate between the perforations and the film's edge, naming the film
//! (DX number part 1, the product, and part 2, its generation) and, on films made since about
//! 1990, the frame number with half-frame marks.
//!
//! Layout (Kodak's US patent 4,965,628, Wikipedia "DX encoding", zxing-cpp's
//! `ODDXFilmEdgeReader`): 31 modules along the film, two tracks side by side. The clock track
//! is a 5-module bar, 23 alternating single modules and a 3-module bar; the data track under it
//! reads, one bit per module:
//!
//! ```text
//! 0-5    101010   start
//! 6-12   part 1   product, 7 bits MSB first (1..127)
//! 13     0
//! 14-17  part 2   generation, 4 bits
//! 18-23  frame    6 bits (0..63)
//! 24     half     1 for the half-frame ("A") mark
//! 25     0
//! 26     parity   even parity over part 1, part 2, frame and half
//! 27-30  0101     stop
//! ```
//!
//! The older code without a frame number has 23 modules: the clock is 5, 15 single, 3, and the
//! data `101010`, part 1, `0`, part 2, parity, `0101`.
//!
//! Reading: the rebate is followed along lines (at the film's skew), the clock is found by its
//! run lengths (so the scale and direction need not be known), and the data track beside it is
//! sampled at the clock's module centers, on either side (mirrored film), with the start and
//! stop modules giving the threshold. Codes are read on either edge and in either direction;
//! neighboring reads of one code are merged, and a product is trusted only when several reads
//! agree.
//!
//! Some films also carry a single-track 3-of-9 frame code on the other edge ([`FrameMark`]),
//! read on the same lines; its numbers are used when the DX codes carry none.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::density::{self, DensityScale};
use crate::helpers::median_high;
use crate::image::Image;

/// Modules in the code with a frame number, and in the older code without one.
pub const MODULES: usize = 31;
pub const MODULES_SHORT: usize = 23;
/// Nominal width of one module, mm.
pub const MODULE_MM: f32 = 0.41;
/// Distance between consecutive codes (a half frame, four perforations), cm.
pub const CODE_PITCH_CM: f32 = 1.9;
/// The picture on film that carries DX codes (35 mm, 24 x 36 mm), cm across and along.
pub const PICTURE_CM: (f32, f32) = (2.4, 3.6);
/// Reads of one product that must agree before it is suggested.
pub const MIN_AGREE: usize = 2;

/// A DX product number: part 1 (the product, 1..=127) and part 2 (its generation, 0..=15).
/// In a stock's list part 2 may be left out to match every generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DxProduct {
    pub part1: u8,
    pub part2: Option<u8>,
}

impl DxProduct {
    pub fn new(part1: u8, part2: u8) -> DxProduct {
        DxProduct {
            part1,
            part2: Some(part2),
        }
    }

    /// Whether a decoded product is this one (any generation when part 2 is left out).
    pub fn matches(&self, code: DxProduct) -> bool {
        self.part1 == code.part1 && (self.part2.is_none() || self.part2 == code.part2)
    }
}

impl fmt::Display for DxProduct {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.part2 {
            Some(g) => write!(f, "{}-{g}", self.part1),
            None => write!(f, "{}", self.part1),
        }
    }
}

impl FromStr for DxProduct {
    type Err = String;

    /// `"115-10"`, or `"115"` for any generation.
    fn from_str(s: &str) -> Result<DxProduct, String> {
        let bad = || format!("DX number {s:?}: expected PART1-PART2 such as 115-10");
        let (a, b) = match s.trim().split_once('-') {
            Some((a, b)) => (a, Some(b)),
            None => (s.trim(), None),
        };
        let part1: u8 = a.trim().parse().map_err(|_| bad())?;
        let part2 = match b {
            Some(b) => Some(b.trim().parse::<u8>().map_err(|_| bad())?),
            None => None,
        };
        if part1 == 0 || part1 > 127 || part2.is_some_and(|g| g > 15) {
            return Err(bad());
        }
        Ok(DxProduct { part1, part2 })
    }
}

impl Serialize for DxProduct {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for DxProduct {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<DxProduct, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// One decoded code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DxCode {
    /// Always has part 2.
    pub product: DxProduct,
    /// Frame number (the older code has none).
    pub frame: Option<u8>,
    /// The half-frame ("A") mark between two frames.
    pub half: bool,
}

impl DxCode {
    /// The frame as a signed number: frames before 0 are coded by binary subtraction
    /// (ISO 1007), so 63 is -1, which Kodak prints "00".
    pub fn frame_signed(&self) -> Option<i8> {
        self.frame.map(|f| {
            if f >= LAST_FRAME {
                f as i8 - 64
            } else {
                f as i8
            }
        })
    }

    /// Half frames from frame 0: frame times two, plus one for the "A" mark.
    fn index(&self) -> Option<i32> {
        self.frame_signed()
            .map(|f| 2 * i32::from(f) + i32::from(self.half))
    }

    /// The frame as the edge print shows it: "12", "12A", "00" for frame -1.
    pub fn frame_label(&self) -> Option<String> {
        self.index().and_then(index_label)
    }

    /// Clock and data modules along the film, start first; one module per entry, true for a
    /// bar (exposed). None for an invalid product.
    pub fn modules(&self) -> Option<(Vec<bool>, Vec<bool>)> {
        let p1 = self.product.part1;
        let p2 = self.product.part2.unwrap_or(0);
        if p1 == 0 || p1 > 127 || p2 > 15 || self.frame.is_some_and(|f| f > 63) {
            return None;
        }
        let bits = |v: u8, n: usize| (0..n).rev().map(move |i| v >> i & 1 == 1);
        let mut payload: Vec<bool> = bits(p1, 7).collect();
        payload.push(false);
        payload.extend(bits(p2, 4));
        if let Some(f) = self.frame {
            payload.extend(bits(f, 6));
            payload.push(self.half);
        }
        let parity = payload.iter().filter(|b| **b).count() % 2 == 1;
        let mut data = vec![true, false, true, false, true, false];
        data.extend(payload);
        if self.frame.is_some() {
            data.push(false);
        }
        data.push(parity);
        data.extend([false, true, false, true]);
        let n = data.len();
        let clock = (0..n)
            .map(|i| i < 5 || i >= n - 3 || (i - 5) % 2 == 1)
            .collect();
        Some((clock, data))
    }

    /// Decodes the data modules of a long (31) or short (23) code, read start first.
    pub fn decode(data: &[bool]) -> Option<DxCode> {
        let long = match data.len() {
            MODULES => true,
            MODULES_SHORT => false,
            _ => return None,
        };
        let n = data.len();
        let fixed_ok = data[..6] == [true, false, true, false, true, false]
            && data[n - 4..] == [false, true, false, true]
            && !data[13]
            && (!long || !data[25]);
        if !fixed_ok {
            return None;
        }
        let num = |a: usize, len: usize| {
            data[a..a + len]
                .iter()
                .fold(0u8, |v, &b| (v << 1) | u8::from(b))
        };
        let payload_end = if long { 25 } else { 18 };
        let ones = data[6..payload_end].iter().filter(|b| **b).count();
        let parity = data[n - 5];
        if (ones % 2 == 1) != parity {
            return None;
        }
        let part1 = num(6, 7);
        if part1 == 0 {
            return None;
        }
        let product = DxProduct::new(part1, num(14, 4));
        Some(if long {
            DxCode {
                product,
                frame: Some(num(18, 6)),
                half: data[24],
            }
        } else {
            DxCode {
                product,
                frame: None,
                half: false,
            }
        })
    }
}

impl fmt::Display for DxCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.product)?;
        if let Some(l) = self.frame_label() {
            write!(f, " frame {l}")?;
        }
        Ok(())
    }
}

/// Coded frame numbers from this up are before frame 0.
const LAST_FRAME: u8 = 60;

/// Edge print of the frames before frame 0, nearest first: the leader runs "XX, XXA, X, XA,
/// 00, 00A, 0, 0A, 1" (Fuji's US patent 5,336,873, FIG. 5A); 00 is coded 63 (frame -1).
const LEADER: [&str; 3] = ["00", "X", "XX"];

/// The edge print of a half-frame index: "12", "12A", "00" for frame -1, "X" for -2, "XX" for
/// -3 (each with "A" for the half frame); None before that.
fn index_label(idx: i32) -> Option<String> {
    let a = if idx.rem_euclid(2) == 1 { "A" } else { "" };
    match idx.div_euclid(2) {
        f if f >= 0 => Some(format!("{f}{a}")),
        f => LEADER.get((-f - 1) as usize).map(|l| format!("{l}{a}")),
    }
}

/// The half-frame index of an edge print label ("12A" is 25, "00" is -2, "XA" is -3).
pub fn label_index(label: &str) -> Option<i32> {
    let l = label.trim();
    let (base, half) = match l.strip_suffix('A') {
        Some(b) => (b, 1),
        None => (l, 0),
    };
    let frame = match LEADER.iter().position(|x| *x == base) {
        Some(i) => -(i as i32) - 1,
        None if !base.is_empty() && base.bytes().all(|b| b.is_ascii_digit()) => {
            base.parse().ok()?
        }
        None => return None,
    };
    Some(2 * frame + half)
}

/// The whole frame after a leader label ("XX" gives "X", "00" and "00A" give "0"); None for
/// frame 0 on and anything that is not edge print.
pub fn next_leader_label(label: &str) -> Option<String> {
    let idx = label_index(label).filter(|i| *i < 0)?;
    index_label(2 * (idx.div_euclid(2) + 1))
}

/// What reading knows besides the pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxOptions {
    /// Size of the image on the film, cm (across, along).
    pub size_cm: (f32, f32),
    /// The film's skew when known (frame detection's), degrees clockwise as shown.
    pub skew_deg: Option<f32>,
}

/// One code found on the film.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxMark {
    pub code: DxCode,
    /// Middle of the clock track, cm from the image's top-left.
    pub center: (f32, f32),
    /// The code reads from the bottom of the image up (the film runs the other way).
    pub reversed: bool,
    /// Bars are clear on a dense rebate (slide film), not dense on a clear base.
    pub clear_bars: bool,
    /// 0..1: how cleanly the data modules split into bars and spaces.
    pub quality: f32,
    /// Neighboring reads merged into this one.
    pub reads: usize,
}

/// One frame-number code: the optional single-track 3-of-9 code on the edge across from the
/// DX code (ISO 1007 6.2), one per half frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameMark {
    /// Half frames from frame 0 (frame times two, plus one for "A"); None for the end of roll
    /// ("E").
    pub index: Option<i32>,
    /// Middle of the code, cm from the image's top-left.
    pub center: (f32, f32),
    /// The code reads from the bottom of the image up.
    pub reversed: bool,
    pub clear_bars: bool,
    /// Neighboring reads merged into this one.
    pub reads: usize,
}

impl FrameMark {
    /// The frame as the edge print shows it ("12A", "00", "E").
    pub fn label(&self) -> String {
        self.index
            .and_then(index_label)
            .unwrap_or_else(|| "E".into())
    }
}

/// The 3-of-9 frame-number code (Fuji's US patent 5,336,873, FIG. 5A to 5D): seven bars and six
/// spaces, each narrow (0) or wide (1, twice as wide). The entry is a wide bar and a narrow
/// space, the exit a narrow space and a narrow bar; between them five bars and four spaces of
/// which three are wide. Rows are (label, the five bars, the four spaces); the last six are the
/// alternative codes that mark the end of 12, 20 and 24 exposure rolls.
const FRAME_CODES: &[(&str, &str, &str)] = &[
    ("00", "00000", "0111"),
    ("00A", "00000", "1011"),
    ("0", "11000", "0001"),
    ("0A", "10100", "0001"),
    ("1", "01100", "0001"),
    ("1A", "10010", "0001"),
    ("2", "01010", "0001"),
    ("2A", "00110", "0001"),
    ("3", "11000", "0010"),
    ("3A", "10100", "0010"),
    ("4", "01100", "0010"),
    ("4A", "11000", "0100"),
    ("5", "11000", "1000"),
    ("5A", "10100", "0100"),
    ("6", "01100", "0100"),
    ("6A", "10100", "1000"),
    ("7", "01100", "1000"),
    ("7A", "10010", "0010"),
    ("8", "01010", "0010"),
    ("8A", "00110", "0010"),
    ("9", "10010", "0100"),
    ("9A", "01010", "0100"),
    ("10", "10010", "1000"),
    ("10A", "01010", "1000"),
    ("11", "00110", "0100"),
    ("11A", "00110", "1000"),
    ("12", "10001", "0001"),
    ("12A", "01001", "0001"),
    ("13", "00101", "0001"),
    ("13A", "00011", "0001"),
    ("14", "10001", "0010"),
    ("14A", "01001", "0010"),
    ("15", "00101", "0010"),
    ("15A", "10001", "0100"),
    ("16", "01001", "0100"),
    ("16A", "10001", "1000"),
    ("17", "01001", "1000"),
    ("17A", "00101", "0100"),
    ("18", "00101", "1000"),
    ("18A", "00011", "0010"),
    ("19", "00011", "0100"),
    ("19A", "00011", "1000"),
    ("20", "10000", "0011"),
    ("20A", "01000", "0011"),
    ("21", "00100", "0011"),
    ("21A", "10000", "0101"),
    ("22", "01000", "0101"),
    ("22A", "10000", "1001"),
    ("23", "01000", "1001"),
    ("23A", "00100", "0101"),
    ("24", "00100", "1001"),
    ("24A", "00010", "0011"),
    ("25", "00010", "0101"),
    ("25A", "00010", "1001"),
    ("26", "10000", "0110"),
    ("26A", "01000", "0110"),
    ("27", "10000", "1010"),
    ("27A", "01000", "1010"),
    ("28", "00100", "0110"),
    ("28A", "00100", "1010"),
    ("29", "10000", "1100"),
    ("29A", "01000", "1100"),
    ("30", "00100", "1100"),
    ("30A", "00010", "0110"),
    ("31", "00010", "1010"),
    ("31A", "00010", "1100"),
    ("32", "00001", "0011"),
    ("32A", "00001", "0101"),
    ("33", "00001", "1001"),
    ("33A", "00001", "0110"),
    ("34", "00001", "1010"),
    ("34A", "00001", "1100"),
    ("35", "11100", "0000"),
    ("35A", "11010", "0000"),
    ("36", "10110", "0000"),
    ("36A", "01110", "0000"),
    ("E", "00000", "1110"),
    ("12", "11001", "0000"),
    ("12A", "10101", "0000"),
    ("20", "01101", "0000"),
    ("20A", "10011", "0000"),
    ("24", "01011", "0000"),
    ("24A", "00111", "0000"),
];

/// Elements of the 3-of-9 code, entry to exit.
const FRAME_ELEMENTS: usize = 13;
/// Narrow element widths accepted, mm (no published size; the reader only needs the ratio).
const FRAME_NARROW_MM: (f32, f32) = (0.15, 0.8);

/// The half-frame index of the nine data elements (bar, space, ... bar; true for wide): Some
/// of an index, or Some(None) for the end of roll; None for no valid code.
fn frame_code_index(data: &[bool]) -> Option<Option<i32>> {
    FRAME_CODES.iter().find_map(|(label, bars, spaces)| {
        let (b, s) = (bars.as_bytes(), spaces.as_bytes());
        let same = (0..9).all(|i| {
            let c = if i % 2 == 0 { b[i / 2] } else { s[i / 2] };
            (c == b'1') == data[i]
        });
        same.then(|| label_index(label))
    })
}

/// Everything read on one image.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DxReading {
    /// Codes top to bottom.
    pub marks: Vec<DxMark>,
    /// Frame-number codes on the other edge, top to bottom.
    pub frames: Vec<FrameMark>,
    /// Resolution read at, pixels per mm (after any reduction); 0 when too coarse to read.
    pub px_per_mm: f32,
}

/// The product most codes agree on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxVote {
    pub product: DxProduct,
    /// Codes that name it.
    pub agree: usize,
    /// Codes that name another product.
    pub disagree: usize,
}

impl DxVote {
    /// Enough codes agree, and few enough disagree, to suggest the stock.
    pub fn confident(&self) -> bool {
        self.agree >= MIN_AGREE && self.disagree * 4 <= self.agree
    }
}

impl DxReading {
    /// The product most codes name, with the count for and against.
    pub fn vote(&self) -> Option<DxVote> {
        let mut counts: Vec<(DxProduct, usize)> = Vec::new();
        for m in &self.marks {
            match counts.iter_mut().find(|(p, _)| *p == m.code.product) {
                Some((_, n)) => *n += 1,
                None => counts.push((m.code.product, 1)),
            }
        }
        let total: usize = counts.iter().map(|c| c.1).sum();
        counts
            .into_iter()
            .max_by_key(|c| c.1)
            .map(|(product, agree)| DxVote {
                product,
                agree,
                disagree: total - agree,
            })
    }

    /// The edge number of a picture spanning `along` (cm, top and bottom of the image): from
    /// the codes nearest it, each counting on by a half frame per [`CODE_PITCH_CM`] in its own
    /// reading direction, rounded to the nearest whole or half frame ("12", "12A").
    /// Without frame numbers in the DX codes, the frame-number codes on the other edge are
    /// used when they agree ([`DxReading::frame_track`]).
    pub fn frame_at(&self, along: (f32, f32)) -> Option<String> {
        let center = (along.0 + along.1) / 2.0;
        let product = self.vote().map(|v| v.product);
        let dx: Vec<(f32, i32, f32)> = self
            .marks
            .iter()
            .filter(|m| Some(m.code.product) == product)
            .filter_map(|m| {
                let dir = if m.reversed { -1.0 } else { 1.0 };
                Some((m.center.1, m.code.index()?, dir))
            })
            .collect();
        let near = if dx.is_empty() {
            let (dir, track) = self.frame_track()?;
            track
                .iter()
                .filter_map(|m| Some((m.center.1, m.index?, dir)))
                .collect()
        } else {
            dx
        };
        let mut near: Vec<(f32, i32, f32)> = near
            .into_iter()
            .filter(|m| (m.0 - center).abs() < 3.0 * CODE_PITCH_CM)
            .collect();
        near.sort_by(|a, b| (a.0 - center).abs().total_cmp(&(b.0 - center).abs()));
        let mut est: Vec<f32> = near
            .iter()
            .take(3)
            .map(|&(at, idx, dir)| idx as f32 + dir * (center - at) / CODE_PITCH_CM)
            .collect();
        index_label(median_high(&mut est)?.round() as i32)
    }

    /// The frame-number codes that agree on the numbering: the direction frames count up along
    /// the image (1 down, -1 up) and the codes, when at least [`MIN_AGREE`] agree. One code
    /// is not trusted: the 3-of-9 code has no check digit.
    pub fn frame_track(&self) -> Option<(f32, Vec<FrameMark>)> {
        let marks: Vec<&FrameMark> = self.frames.iter().filter(|m| m.index.is_some()).collect();
        let mut best: Option<(f32, Vec<FrameMark>)> = None;
        for dir in [1.0f32, -1.0] {
            // Where each code puts frame 0, in half frames.
            let zero =
                |m: &FrameMark| m.index.unwrap_or(0) as f32 - dir * m.center.1 / CODE_PITCH_CM;
            for a in &marks {
                let agree: Vec<FrameMark> = marks
                    .iter()
                    .filter(|b| (zero(a) - zero(b)).abs() < 0.35)
                    .map(|b| **b)
                    .collect();
                if best.as_ref().is_none_or(|b| agree.len() > b.1.len()) {
                    best = Some((dir, agree));
                }
            }
        }
        best.filter(|b| b.1.len() >= MIN_AGREE)
    }

    /// Whether frame numbers can be taken from this reading: the DX code is trusted, or the
    /// frame-number codes on the other edge agree.
    pub fn frames_trusted(&self) -> bool {
        self.vote().is_some_and(|v| v.confident()) || self.frame_track().is_some()
    }
}

/// Work resolution, pixels per mm: about 5 pixels a module.
const WORK_PX_PER_MM: f32 = 12.0;
/// Spacing of the lines followed along the film, mm (the clock track is over 1 mm wide).
const LINE_STEP_MM: f32 = 0.2;
/// Coarser than this the modules blur into each other; nothing is read. At 4.5 px/mm (114
/// dpi, under 2 pixels a module) synthetic strips reduced from 1600 dpi read every code and a
/// real photo every code; at 4 px/mm half the codes are lost with 0.08 mm blur
/// (`read_rate_by_resolution`).
const MIN_PX_PER_MM: f32 = 4.5;
/// Module widths accepted, against the nominal.
const MODULE_RANGE: (f32, f32) = (0.7, 1.4);
/// Smallest density step between bars and spaces.
const MIN_CONTRAST: f32 = 0.06;
/// How far beside the clock the data track is looked for, mm.
const DATA_OFFSET_MM: (f32, f32) = (0.25, 2.5);
/// Reads closer than this (along, across; cm) are one code.
const SAME_CODE_CM: (f32, f32) = (0.4, 0.15);
/// The same for frame-number codes: lines cross their full height (about 1.5 mm) at an angle.
const SAME_FRAME_CODE_CM: (f32, f32) = (0.4, 0.3);

/// The density map read from: one value per work pixel.
struct Work {
    w: usize,
    h: usize,
    d: Vec<f32>,
    /// Work pixels per mm (across, along).
    px_mm: (f32, f32),
}

impl Work {
    fn build(image: &Image, size_cm: (f32, f32), min_px_mm: f32) -> Option<Work> {
        let px_mm = (
            image.width as f32 / (size_cm.0 * 10.0),
            image.height as f32 / (size_cm.1 * 10.0),
        );
        if px_mm.0.min(px_mm.1).is_nan() || px_mm.0.min(px_mm.1) < min_px_mm {
            return None;
        }
        let k = |p: f32| (p / WORK_PX_PER_MM).round().max(1.0);
        let (kx, ky) = (k(px_mm.0), k(px_mm.1));
        let (w, h) = (
            (image.width as f32 / kx) as usize,
            (image.height as f32 / ky) as usize,
        );
        let small;
        let src = if kx > 1.0 || ky > 1.0 {
            small = image.downscale_to(w, h);
            &small
        } else {
            image
        };
        let scale = DensityScale::scanner();
        let d = src
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                let v = (f32::from(p[0]) + f32::from(p[1]) + f32::from(p[2])) / 3.0;
                density::from_transmittance(scale.transmittance(v)).clamp(0.0, 4.0)
            })
            .collect();
        Some(Work {
            w: src.width,
            h: src.height,
            d,
            px_mm: (
                src.width as f32 / (size_cm.0 * 10.0),
                src.height as f32 / (size_cm.1 * 10.0),
            ),
        })
    }

    /// Mean density over rows `y0..y1` around column `x` (fractional, a pixel either side);
    /// None off the image.
    fn at(&self, x: f32, y0: usize, y1: usize) -> Option<f32> {
        if x < 1.0 || x > (self.w - 2) as f32 || y1 > self.h || y0 >= y1 {
            return None;
        }
        let (xi, t) = (x.floor() as usize, x.fract());
        let mut s = 0.0;
        for y in y0..y1 {
            let r = &self.d[y * self.w..];
            s += r[xi - 1] * (1.0 - t) * 0.5
                + r[xi] * (0.5 + (1.0 - t) * 0.5)
                + r[xi + 1] * (0.5 + t * 0.5)
                + r[xi + 2] * t * 0.5;
        }
        Some(s / (2.0 * (y1 - y0) as f32))
    }
}

/// A line along the film: column `x0` at row 0, moving `slope` columns per row.
#[derive(Clone, Copy)]
struct Line {
    x0: f32,
    slope: f32,
}

impl Line {
    fn x(&self, y: f32) -> f32 {
        self.x0 + self.slope * y
    }
}

/// A clock track found on a line: where its first and last module edges are (rows, in reading
/// order) and its module count.
struct Clock {
    start: f32,
    end: f32,
    modules: usize,
    contrast: f32,
    /// The bars are the clearer runs (slide film).
    clear_bars: bool,
}

/// Reads every DX code on an image of 35 mm film.
pub fn read(image: &Image, opts: &DxOptions) -> DxReading {
    read_from(image, opts, MIN_PX_PER_MM)
}

fn read_from(image: &Image, opts: &DxOptions, min_px_mm: f32) -> DxReading {
    let Some(work) = Work::build(image, opts.size_cm, min_px_mm) else {
        return DxReading::default();
    };
    let px_per_mm = work.px_mm.1;
    let slope_of = |deg: f32| -deg.to_radians().tan() * work.px_mm.0 / work.px_mm.1;
    // A line within about 0.9 degree of the film's direction stays on a track over a code.
    let angles: Vec<f32> = match opts.skew_deg {
        Some(s) => vec![s],
        None => vec![0.0, -1.5, 1.5],
    };
    let unit = MODULE_MM * px_per_mm;
    let step = (LINE_STEP_MM * work.px_mm.0).max(1.0);
    let mut lines: Vec<Line> = Vec::new();
    for &deg in &angles {
        let slope = slope_of(deg);
        // Lines that cross the image somewhere along it.
        let drift = slope * work.h as f32;
        let (lo, hi) = (drift.min(0.0), drift.max(0.0));
        let mut x0 = -hi;
        while x0 < work.w as f32 - lo {
            lines.push(Line { x0, slope });
            x0 += step;
        }
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(lines.len().div_ceil(16).max(1));
    let narrow = (FRAME_NARROW_MM.0 * px_per_mm, FRAME_NARROW_MM.1 * px_per_mm);
    let (found, frames): (Vec<DxMark>, Vec<FrameMark>) = std::thread::scope(|s| {
        let work = &work;
        let parts: Vec<_> = lines
            .chunks(lines.len().div_ceil(threads).max(1))
            .map(|part| {
                s.spawn(move || {
                    let (mut out, mut frames) = (Vec::new(), Vec::new());
                    for &line in part {
                        let runs = runs(&profile(work, line), unit);
                        for clock in clocks(&runs, unit) {
                            out.extend(data_beside(work, line, &clock));
                        }
                        frames.extend(frame_codes(&runs, narrow).into_iter().map(|mut f| {
                            let y = f.center.1;
                            f.center = (line.x(y) / work.px_mm.0 / 10.0, y / work.px_mm.1 / 10.0);
                            f
                        }));
                    }
                    (out, frames)
                })
            })
            .collect();
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for h in parts {
            let (x, y) = h.join().unwrap_or_default();
            a.extend(x);
            b.extend(y);
        }
        (a, b)
    });
    DxReading {
        marks: merge(found),
        frames: merge_frames(frames),
        px_per_mm,
    }
}

/// Density along a line (a 3-pixel band), NaN off the image.
fn profile(work: &Work, line: Line) -> Vec<f32> {
    (0..work.h)
        .map(|y| work.at(line.x(y as f32), y, y + 1).unwrap_or(f32::NAN))
        .collect()
}

/// Running minimum and maximum over `y - r ..= y + r`.
fn running_extremes(p: &[f32], r: usize) -> (Vec<f32>, Vec<f32>) {
    let n = p.len();
    let pass = |better: fn(f32, f32) -> bool| {
        let mut out = vec![0.0; n];
        let mut q: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        let mut next = 0;
        for (y, o) in out.iter_mut().enumerate() {
            while next < n && next <= y + r {
                while q.back().is_some_and(|&b| !better(p[b], p[next])) {
                    q.pop_back();
                }
                q.push_back(next);
                next += 1;
            }
            while q.front().is_some_and(|&f| f + r < y) {
                q.pop_front();
            }
            *o = q.front().map_or(f32::NAN, |&f| p[f]);
        }
        out
    };
    (pass(|a, b| a < b), pass(|a, b| a > b))
}

/// A profile cut into runs denser and clearer than the local middle.
struct Runs {
    /// Start of each run (sub-pixel) and whether it is the denser; None where there is no
    /// contrast. The last entry is the profile's end.
    edges: Vec<(f32, Option<bool>)>,
    lo: Vec<f32>,
    hi: Vec<f32>,
}

/// Runs on a profile against a running min/max threshold over about 4.5 modules of `unit`
/// pixels.
fn runs(v: &[f32], unit: f32) -> Runs {
    let r = (unit * 4.5).round().max(3.0) as usize;
    let (lo, hi) = running_extremes(v, r);
    // Runs: (start edge, denser than the local middle) with sub-pixel edges; None where there
    // is no contrast.
    let mut edges: Vec<(f32, Option<bool>)> = Vec::new();
    let mut prev: Option<bool> = None;
    let mut prev_t = 0.0;
    for y in 0..v.len() {
        let ok = v[y].is_finite() && hi[y] - lo[y] >= MIN_CONTRAST;
        let t = (lo[y] + hi[y]) / 2.0;
        let state = ok.then(|| v[y] > t);
        if y == 0 || state != prev {
            // Interpolated crossing between y - 1 and y.
            let at = match (prev, state) {
                (Some(_), Some(_)) if y > 0 => {
                    let (a, b) = (v[y - 1] - prev_t, v[y] - t);
                    (y - 1) as f32 + (a / (a - b)).clamp(0.0, 1.0)
                }
                _ => y as f32,
            };
            edges.push((at, state));
            prev = state;
        }
        prev_t = t;
    }
    edges.push((v.len() as f32, None));
    Runs { edges, lo, hi }
}

/// Clock tracks on a profile: runs of bar and space whose lengths are 5, 1 x 23, 3 modules
/// (or 5, 1 x 15, 3), in either direction, with a module near `unit` pixels, with dense bars
/// or clear ones.
fn clocks(runs: &Runs, unit: f32) -> Vec<Clock> {
    let Runs { edges, lo, hi } = runs;
    let mut out = Vec::new();
    for (elements, modules) in [(25usize, MODULES), (17, MODULES_SHORT)] {
        for i in 0..edges.len().saturating_sub(elements) {
            let Some(dense) = edges[i].1 else { continue };
            if (1..elements).any(|k| edges[i + k].1.is_none()) {
                continue;
            }
            let run = |k: usize| edges[i + k + 1].0 - edges[i + k].0;
            let total = edges[i + elements].0 - edges[i].0;
            let u = total / modules as f32;
            if u < unit * MODULE_RANGE.0 || u > unit * MODULE_RANGE.1 {
                continue;
            }
            let (first, last) = (run(0) / u, run(elements - 1) / u);
            let forward = (3.6..6.4).contains(&first) && (2.0..4.0).contains(&last);
            let backward = (2.0..4.0).contains(&first) && (3.6..6.4).contains(&last);
            if !(forward || backward) || forward && backward {
                continue;
            }
            if (1..elements - 1).any(|k| !(0.45..1.75).contains(&(run(k) / u))) {
                continue;
            }
            let (a, b) = (edges[i].0, edges[i + elements].0);
            let mid = ((a + b) / 2.0) as usize;
            let contrast = hi.get(mid).zip(lo.get(mid)).map_or(0.0, |(h, l)| h - l);
            let (start, end) = if forward { (a, b) } else { (b, a) };
            out.push(Clock {
                start,
                end,
                modules,
                contrast,
                clear_bars: !dense,
            });
        }
    }
    out
}

/// 3-of-9 frame-number codes on a profile, in either direction and either polarity, with a
/// narrow element of `narrow` pixels (min, max) and a quiet zone of three narrow elements or
/// more at each end. Each center is (0, the middle row), for the caller to place.
fn frame_codes(runs: &Runs, narrow: (f32, f32)) -> Vec<FrameMark> {
    let e = &runs.edges;
    let n_el = FRAME_ELEMENTS;
    let mut out = Vec::new();
    for i in 1..e.len().saturating_sub(n_el + 1) {
        let Some(dense) = e[i].1 else { continue };
        if (1..n_el).any(|k| e[i + k].1.is_none()) {
            continue;
        }
        // Four wide elements of two narrow and nine narrow ones.
        let n = (e[i + n_el].0 - e[i].0) / 17.0;
        if n < narrow.0.max(1.2) || n > narrow.1 {
            continue;
        }
        let quiet = |k: usize| e[k].1 != Some(dense) && e[k + 1].0 - e[k].0 >= 3.0 * n;
        if !quiet(i - 1) || !quiet(i + n_el) {
            continue;
        }
        let mut wide: Vec<bool> = Vec::with_capacity(n_el);
        for k in 0..n_el {
            match (e[i + k + 1].0 - e[i + k].0) / n {
                w if (0.45..1.5).contains(&w) => wide.push(false),
                w if (1.5..2.8).contains(&w) => wide.push(true),
                _ => break,
            }
        }
        if wide.len() < n_el {
            continue;
        }
        let reversed = !wide[0];
        if reversed {
            wide.reverse();
        }
        let data = &wide[2..n_el - 2];
        if !wide[0] || wide[1] || wide[n_el - 2] || wide[n_el - 1] {
            continue;
        }
        if data.iter().filter(|w| **w).count() != 3 {
            continue;
        }
        let Some(index) = frame_code_index(data) else {
            continue;
        };
        out.push(FrameMark {
            index,
            center: (0.0, (e[i].0 + e[i + n_el].0) / 2.0),
            reversed,
            clear_bars: !dense,
            reads: 1,
        });
    }
    out
}

/// Data modules that are always the same: (index, bar), for codes of `n` modules.
fn known_modules(n: usize) -> Vec<(usize, bool)> {
    let mut k: Vec<(usize, bool)> = (0..6).map(|i| (i, i % 2 == 0)).collect();
    k.push((13, false));
    if n == MODULES {
        k.push((25, false));
    }
    k.extend((n - 4..n).map(|i| (i, (i - (n - 4)) % 2 == 1)));
    k
}

/// The data track beside a clock: tries each offset across on both sides and keeps the
/// cleanest valid decode.
fn data_beside(work: &Work, line: Line, clock: &Clock) -> Option<DxMark> {
    let clear_bars = clock.clear_bars;
    let n = clock.modules;
    let u = (clock.end - clock.start) / n as f32;
    let half = (u.abs() * 0.3).max(0.5);
    let known = known_modules(n);
    let (o0, o1) = (
        (DATA_OFFSET_MM.0 * work.px_mm.0).round() as i32,
        (DATA_OFFSET_MM.1 * work.px_mm.0).round() as i32,
    );
    let mut best: Option<(f32, DxCode)> = None;
    for off in (o0..=o1).flat_map(|o| [o, -o]) {
        let mut vals = Vec::with_capacity(n);
        for i in 0..n {
            let y = clock.start + (i as f32 + 0.5) * u;
            let (y0, y1) = ((y - half).round(), (y + half).round());
            if y0 < 0.0 {
                break;
            }
            let x = line.x(y) + off as f32;
            let Some(v) = work.at(x, y0 as usize, y1 as usize + 1) else {
                break;
            };
            vals.push(if clear_bars { -v } else { v });
        }
        if vals.len() < n {
            continue;
        }
        let mean = |bar: bool| {
            let s: Vec<f32> = known
                .iter()
                .filter(|k| k.1 == bar)
                .map(|k| vals[k.0])
                .collect();
            s.iter().sum::<f32>() / s.len() as f32
        };
        let (on, off_level) = (mean(true), mean(false));
        let step = on - off_level;
        if step < MIN_CONTRAST.max(clock.contrast * 0.3) {
            continue;
        }
        let t = (on + off_level) / 2.0;
        let bits: Vec<bool> = vals.iter().map(|v| *v > t).collect();
        let Some(code) = DxCode::decode(&bits) else {
            continue;
        };
        // The worst module's distance from the threshold, against half the step.
        let q = vals
            .iter()
            .map(|v| (v - t).abs() / (step / 2.0))
            .fold(f32::MAX, f32::min)
            .min(1.0);
        if best.is_none_or(|b| q > b.0) {
            best = Some((q, code));
        }
    }
    let (quality, code) = best?;
    let mid = (clock.start + clock.end) / 2.0;
    Some(DxMark {
        code,
        center: (line.x(mid) / work.px_mm.0 / 10.0, mid / work.px_mm.1 / 10.0),
        reversed: clock.end < clock.start,
        clear_bars,
        quality,
        reads: 1,
    })
}

/// Merges reads of one code (from neighboring lines, angles and offsets): the decode with the
/// most weight (squared quality, so a few clean reads outvote many marginal ones) wins, at the mean position of its reads.
fn merge(found: Vec<DxMark>) -> Vec<DxMark> {
    let mut out: Vec<DxMark> = clusters(found, SAME_CODE_CM, |m| m.center)
        .iter()
        .filter_map(|g| {
            let (code, ms) = most_common(g, |m| m.code, |m| m.quality * m.quality)?;
            Some(DxMark {
                code,
                center: mean_center(&ms, |m| m.center),
                reversed: ms[0].reversed,
                clear_bars: ms[0].clear_bars,
                quality: ms.iter().map(|m| m.quality).fold(0.0, f32::max),
                reads: ms.len(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.center.1.total_cmp(&b.center.1));
    out
}

/// Merges reads of one frame-number code, as [`merge`].
fn merge_frames(found: Vec<FrameMark>) -> Vec<FrameMark> {
    let mut out: Vec<FrameMark> = clusters(found, SAME_FRAME_CODE_CM, |m| m.center)
        .iter()
        .filter_map(|g| {
            let (index, ms) = most_common(g, |m| m.index, |_| 1.0)?;
            Some(FrameMark {
                index,
                center: mean_center(&ms, |m| m.center),
                reversed: ms[0].reversed,
                clear_bars: ms[0].clear_bars,
                reads: ms.len(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.center.1.total_cmp(&b.center.1));
    out
}

/// Reads closer than `near` (along, across; cm) to a group's first, grouped, top to bottom.
fn clusters<T>(mut found: Vec<T>, near: (f32, f32), at: impl Fn(&T) -> (f32, f32)) -> Vec<Vec<T>> {
    found.sort_by(|a, b| at(a).1.total_cmp(&at(b).1));
    let mut groups: Vec<Vec<T>> = Vec::new();
    for m in found {
        let p = at(&m);
        let group = groups.iter_mut().find(|g| {
            let c = at(&g[0]);
            (c.1 - p.1).abs() < near.0 && (c.0 - p.0).abs() < near.1
        });
        match group {
            Some(g) => g.push(m),
            None => groups.push(vec![m]),
        }
    }
    groups
}

/// The value with the most weight in a group and the reads that have it.
fn most_common<T, K: PartialEq + Copy>(
    g: &[T],
    key: impl Fn(&T) -> K,
    weight: impl Fn(&T) -> f32,
) -> Option<(K, Vec<&T>)> {
    let mut tally: Vec<(K, Vec<&T>)> = Vec::new();
    for m in g {
        match tally.iter_mut().find(|t| t.0 == key(m)) {
            Some(t) => t.1.push(m),
            None => tally.push((key(m), vec![m])),
        }
    }
    let total = |t: &(K, Vec<&T>)| t.1.iter().map(|m| weight(m)).sum::<f32>();
    tally
        .into_iter()
        .max_by(|a, b| total(a).total_cmp(&total(b)))
}

fn mean_center<T>(ms: &[&T], at: impl Fn(&T) -> (f32, f32)) -> (f32, f32) {
    let n = ms.len() as f32;
    (
        ms.iter().map(|m| at(m).0).sum::<f32>() / n,
        ms.iter().map(|m| at(m).1).sum::<f32>() / n,
    )
}

#[cfg(test)]
pub(crate) mod synth {
    //! Synthetic 35 mm rebates with DX codes, for tests: the film edge, the two tracks, edge
    //! print, perforations and the edge of the picture, at a given resolution, with skew, blur,
    //! noise, fog, occlusion, either polarity, either edge, reversed or mirrored.

    use super::*;

    /// Across the film from its edge, mm: data track, clock track (the perforations clip its
    /// inner edge), perforations; measured on real Kodak film (see the roadmap item).
    pub const DATA_MM: (f32, f32) = (0.05, 1.0);
    pub const CLOCK_MM: (f32, f32) = (1.0, 2.37);
    pub const PERF_MM: (f32, f32) = (2.01, 4.80);
    const PERF_PITCH_MM: f32 = 4.75;
    const PERF_LEN_MM: f32 = 1.98;
    const PICTURE_MM: f32 = 5.5;
    pub const FILM_MM: f32 = 35.0;
    /// Across the film from the other edge, mm: the 3-of-9 frame-number code (a guess: ISO
    /// 1007's dimensions are not public; between that edge and its perforations).
    pub const SECOND_MM: (f32, f32) = (0.3, 1.8);
    /// Along the film from the DX code's start, mm (a guess).
    const SECOND_AFTER_MM: f32 = 3.0;

    /// The optional 3-of-9 frame-number code on the other edge.
    #[derive(Clone, Copy, Debug)]
    pub struct Second {
        /// Narrow element width, mm (wide ones are twice as wide).
        pub narrow_mm: f32,
        /// Half-frame index of the first code (frame times two, plus one for "A").
        pub first_index: i32,
    }

    #[derive(Clone, Debug)]
    pub struct Rebate {
        pub product: DxProduct,
        /// Frame of the first code; None for the older code without frame numbers.
        pub first_frame: Option<u8>,
        /// The first code's start, mm along the film.
        pub first_mm: f32,
        /// How far across the film is shown, mm from the coded edge (35 for the whole width).
        pub across_mm: f32,
        pub along_mm: f32,
        pub dpi: f32,
        pub skew_deg: f32,
        /// Gaussian blur, mm.
        pub blur_mm: f32,
        /// Noise, density units (one sigma).
        pub noise: f32,
        /// Density of the bars over the base (negative) or the clear bars under the rebate
        /// (slide).
        pub bar_d: f32,
        pub slide: bool,
        /// The film runs the other way along the image.
        pub reversed: bool,
        /// Flipped across (base side up): the coded edge is on the right.
        pub mirrored: bool,
        /// Module width scale (film shrinkage, a wrong dpi).
        pub scale: f32,
        /// Spans along the film (mm) where the rebate is fogged flat (no code).
        pub occluded: Vec<(f32, f32)>,
        /// A frame-number code on the other edge (shown only when `across_mm` reaches it).
        pub second: Option<Second>,
        pub seed: u64,
    }

    impl Default for Rebate {
        fn default() -> Rebate {
            Rebate {
                product: DxProduct::new(115, 10),
                first_frame: Some(10),
                first_mm: 4.0,
                across_mm: 8.0,
                along_mm: 60.0,
                dpi: 1600.0,
                skew_deg: 0.0,
                blur_mm: 0.04,
                noise: 0.03,
                bar_d: 1.0,
                slide: false,
                reversed: false,
                mirrored: false,
                scale: 1.0,
                occluded: Vec::new(),
                second: None,
                seed: 1,
            }
        }
    }

    impl Rebate {
        /// The codes on the film: (start mm along, code), every half frame.
        pub fn codes(&self) -> Vec<(f32, DxCode)> {
            let len = MODULES as f32 * MODULE_MM * self.scale;
            let mut out = Vec::new();
            let mut at = self.first_mm;
            let mut idx = self.first_frame.map_or(0, |f| 2 * u32::from(f));
            while at + len < self.along_mm {
                out.push((
                    at,
                    DxCode {
                        product: self.product,
                        frame: self.first_frame.map(|_| (idx / 2 % 64) as u8),
                        half: self.first_frame.is_some() && idx % 2 == 1,
                    },
                ));
                at += CODE_PITCH_CM * 10.0 * self.scale;
                idx += 1;
            }
            out
        }

        /// The frame-number codes on the other edge: (start mm along, half-frame index), one
        /// per code pitch, those with a 3-of-9 code only.
        pub fn second_codes(&self) -> Vec<(f32, i32)> {
            let Some(sc) = self.second else {
                return Vec::new();
            };
            let pitch = CODE_PITCH_CM * 10.0 * self.scale;
            let len = 17.0 * sc.narrow_mm * self.scale;
            (0..)
                .map(|k| {
                    let at = self.first_mm + SECOND_AFTER_MM * self.scale + k as f32 * pitch;
                    (at, sc.first_index + k)
                })
                .take_while(|(at, _)| at + len < self.along_mm)
                .filter(|(_, idx)| second_elements(*idx).is_some())
                .collect()
        }

        /// Density at a point on the unturned film, mm (across from the coded edge, along).
        /// `second` holds the frame-number codes: start along and element widths (mm, bar
        /// first).
        fn density(
            &self,
            u: f32,
            v: f32,
            codes: &[(f32, Vec<bool>, Vec<bool>)],
            second: &[(f32, Vec<f32>)],
        ) -> f32 {
            if !(0.0..FILM_MM).contains(&u) || !(0.0..self.along_mm).contains(&v) {
                return 0.0;
            }
            let perf = (PERF_MM.0..PERF_MM.1).contains(&u)
                || (FILM_MM - PERF_MM.1..FILM_MM - PERF_MM.0).contains(&u);
            if perf && (v.rem_euclid(PERF_PITCH_MM)) < PERF_LEN_MM {
                return 0.0;
            }
            let (base, flat) = if self.slide { (3.0, 3.0) } else { (0.35, 0.35) };
            if (PICTURE_MM..FILM_MM - PICTURE_MM).contains(&u) {
                // A picture: some texture.
                let t = ((u * 0.7).sin() * (v * 0.3).cos() + 1.0) / 2.0;
                return if self.slide {
                    0.3 + 2.0 * t
                } else {
                    base + 0.2 + 1.2 * t
                };
            }
            if self.occluded.iter().any(|o| (o.0..o.1).contains(&v)) {
                return flat;
            }
            let bar = |d: f32| {
                if self.slide {
                    (base - self.bar_d).max(0.2)
                } else {
                    base + d
                }
            };
            // Edge print next to the perforations: blocky "letters".
            if (PERF_MM.1 + 0.1..PERF_MM.1 + 0.6).contains(&u) {
                let k = (v / 0.8).floor() as i64;
                if k % 7 != 0
                    && !hash(k as u64 ^ self.seed).is_multiple_of(3)
                    && (v / 0.8).fract() < 0.7
                {
                    return bar(self.bar_d * 0.8);
                }
            }
            let module = MODULE_MM * self.scale;
            // The edge number printed between codes ("12", "12A" and an arrow): blocks as tall
            // as both tracks.
            if (DATA_MM.0 + 0.2..CLOCK_MM.1 - 0.5).contains(&u) {
                for (start, clock, _) in codes {
                    let after = v - (start + clock.len() as f32 * module);
                    if (1.0..4.0).contains(&after) && (after / 0.7).fract() < 0.55 {
                        return bar(self.bar_d);
                    }
                }
            }
            if (FILM_MM - SECOND_MM.1..FILM_MM - SECOND_MM.0).contains(&u) {
                for (start, widths) in second {
                    let mut at = *start;
                    for (k, w) in widths.iter().enumerate() {
                        if (at..at + w).contains(&v) && k % 2 == 0 {
                            return bar(self.bar_d);
                        }
                        at += w;
                    }
                }
            }
            for (start, clock, data) in codes {
                let i = ((v - start) / module).floor();
                if i < 0.0 || i as usize >= clock.len() {
                    continue;
                }
                let i = i as usize;
                if (CLOCK_MM.0..CLOCK_MM.1).contains(&u) && clock[i]
                    || (DATA_MM.0..DATA_MM.1).contains(&u) && data[i]
                {
                    return bar(self.bar_d);
                }
            }
            base
        }

        /// The image (linear 14-bit) and its size in cm.
        pub fn render(&self) -> (Image, (f32, f32)) {
            let px_mm = self.dpi / 25.4;
            let (w, h) = (
                (self.across_mm * px_mm).round() as usize,
                (self.along_mm * px_mm).round() as usize,
            );
            let codes: Vec<(f32, Vec<bool>, Vec<bool>)> = self
                .codes()
                .into_iter()
                .map(|(at, c)| {
                    let (k, d) = c.modules().unwrap();
                    (at, k, d)
                })
                .collect();
            let second: Vec<(f32, Vec<f32>)> = self
                .second_codes()
                .into_iter()
                .map(|(at, idx)| {
                    let n = self.second.map_or(0.0, |s| s.narrow_mm) * self.scale;
                    let wide = second_elements(idx).unwrap_or_default();
                    (
                        at,
                        wide.iter().map(|w| if *w { 2.0 * n } else { n }).collect(),
                    )
                })
                .collect();
            let (s, c) = (-self.skew_deg).to_radians().sin_cos();
            let (cx, cy) = (self.across_mm / 2.0, self.along_mm / 2.0);
            // Supersampled 2x2 transmittance.
            let mut t = vec![0f32; w * h];
            for y in 0..h {
                for x in 0..w {
                    let mut acc = 0.0;
                    for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                        let (px, py) = ((x as f32 + sx) / px_mm, (y as f32 + sy) / px_mm);
                        let (dx, dy) = (px - cx, py - cy);
                        let (mut u, mut v) = (cx + dx * c - dy * s, cy + dx * s + dy * c);
                        if self.mirrored {
                            u = self.across_mm - u;
                        }
                        if self.reversed {
                            v = self.along_mm - v;
                        }
                        acc += 10f32.powf(-self.density(u, v, &codes, &second));
                    }
                    t[y * w + x] = acc / 4.0;
                }
            }
            let t = crate::helpers::gaussian_blur(&t, w, h, self.blur_mm * px_mm);
            let mut rng = self.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let scale = DensityScale::scanner();
            let mut img = Image::new(w, h);
            for (i, tv) in t.iter().enumerate() {
                let d = -tv.max(1e-5).log10() + self.noise * gauss(&mut rng);
                let v = scale.pedestal + 10f32.powf(-d) * scale.white;
                for ch in 0..3 {
                    img.data[i * 3 + ch] = v.round().clamp(0.0, 16383.0) as u16;
                }
            }
            (img, (self.across_mm / 10.0, self.along_mm / 10.0))
        }
    }

    /// The 13 elements of the 3-of-9 code for a half-frame index (bar first; true for wide).
    pub fn second_elements(idx: i32) -> Option<Vec<bool>> {
        let (_, bars, spaces) = FRAME_CODES
            .iter()
            .find(|(l, _, _)| label_index(l) == Some(idx))?;
        let (b, s) = (bars.as_bytes(), spaces.as_bytes());
        let mut out = vec![true, false];
        out.extend((0..9).map(|i| if i % 2 == 0 { b[i / 2] } else { s[i / 2] } == b'1'));
        out.extend([false, false]);
        Some(out)
    }

    fn hash(mut h: u64) -> u64 {
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 31;
        h.wrapping_mul(0x94D0_49BB_1331_11EB)
    }

    /// A standard normal sample (xorshift and Box-Muller).
    fn gauss(state: &mut u64) -> f32 {
        let mut next = || {
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
            ((*state >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
        };
        let (a, b) = (next(), next());
        ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::synth::Rebate;
    use super::*;

    /// Reads a rebate and checks every code is found with its product and frame.
    fn check(r: &Rebate, min_found: f32) -> DxReading {
        let (img, size) = r.render();
        let got = read(
            &img,
            &DxOptions {
                size_cm: size,
                skew_deg: None,
            },
        );
        let want = r.codes();
        let vote = got.vote().unwrap_or_else(|| panic!("nothing read: {r:?}"));
        assert_eq!(vote.product, r.product, "{got:?}");
        assert!(vote.confident(), "{vote:?}");
        assert_eq!(vote.disagree, 0, "{got:?}");
        let found = got
            .marks
            .iter()
            .filter(|m| want.iter().any(|(_, c)| *c == m.code))
            .count();
        assert_eq!(found, got.marks.len(), "a wrong code: {got:?}");
        assert!(
            found as f32 >= want.len() as f32 * min_found,
            "{found} of {}: {got:?}",
            want.len()
        );
        for m in &got.marks {
            assert_eq!(m.reversed, r.reversed);
            assert_eq!(m.clear_bars, r.slide);
        }
        if r.second.is_none() {
            assert!(got.frames.is_empty(), "a frame code: {:?}", got.frames);
        }
        got
    }

    fn read_rebate(r: &Rebate) -> DxReading {
        let (img, size) = r.render();
        read(
            &img,
            &DxOptions {
                size_cm: size,
                skew_deg: None,
            },
        )
    }

    #[test]
    fn leader_frames_are_labelled_xx_x_00() {
        let label = |f: u8, half: bool| {
            DxCode {
                product: DxProduct::new(83, 5),
                frame: Some(f),
                half,
            }
            .frame_label()
        };
        assert_eq!(label(63, false).as_deref(), Some("00"));
        assert_eq!(label(62, true).as_deref(), Some("XA"));
        assert_eq!(label(61, false).as_deref(), Some("XX"));
        assert_eq!(label(60, false), None);
        for idx in -6..80 {
            assert_eq!(index_label(idx).and_then(|l| label_index(&l)), Some(idx));
        }
        assert_eq!(label_index("12A"), Some(25));
        assert_eq!(label_index("E"), None);
        for (l, next) in [
            ("XX", "X"),
            ("XXA", "X"),
            ("X", "00"),
            ("00", "0"),
            ("00A", "0"),
        ] {
            assert_eq!(next_leader_label(l).as_deref(), Some(next), "{l}");
        }
        assert_eq!(next_leader_label("0"), None);
        assert_eq!(next_leader_label("12"), None);
        // On film: codes from XX (coded 61) on, counted on past the last code to 00.
        let r = Rebate {
            first_frame: Some(61),
            along_mm: 80.0,
            ..Rebate::default()
        };
        let got = check(&r, 1.0);
        let labels: Vec<String> = got
            .marks
            .iter()
            .filter_map(|m| m.code.frame_label())
            .collect();
        assert_eq!(labels, ["XX", "XXA", "X", "XA"]);
        assert_eq!(got.frame_at((7.6, 8.0)).as_deref(), Some("00"));
    }

    /// Full-width film with the older DX code (no frame numbers) and the 3-of-9 frame code on
    /// the other edge, frames 12, 12A, 13, 13A.
    fn with_second() -> Rebate {
        Rebate {
            first_frame: None,
            across_mm: synth::FILM_MM,
            along_mm: 80.0,
            second: Some(synth::Second {
                narrow_mm: 0.3,
                first_index: 24,
            }),
            ..Rebate::default()
        }
    }

    #[test]
    fn reads_the_frame_code_on_the_other_edge() {
        for (slide, reversed, mirrored, narrow, dpi, skew, blur) in [
            (false, false, false, 0.3, 1600.0, 0.0, 0.04),
            (false, true, false, 0.3, 1600.0, 0.0, 0.04),
            (false, false, true, 0.25, 800.0, 0.9, 0.06),
            (true, true, true, 0.4, 400.0, -0.8, 0.05),
        ] {
            let r = Rebate {
                slide,
                reversed,
                mirrored,
                dpi,
                skew_deg: skew,
                blur_mm: blur,
                second: Some(synth::Second {
                    narrow_mm: narrow,
                    first_index: 24,
                }),
                ..with_second()
            };
            let got = check(&r, 1.0);
            let labels: Vec<String> = got.frames.iter().map(|f| f.label()).collect();
            let mut want = vec!["12", "12A", "13", "13A"];
            if reversed {
                want.reverse();
            }
            assert_eq!(labels, want, "{r:?}: {got:?}");
            assert!(got.frames.iter().all(|f| f.clear_bars == slide));
            assert!(got.frames_trusted());
            let (dir, track) = got.frame_track().unwrap();
            assert_eq!((dir, track.len()), (if reversed { -1.0 } else { 1.0 }, 4));
            // A picture takes the number of the frame code beside it, also past the last.
            let along = 8.0;
            for (at, idx) in r.second_codes() {
                let mid = (at + 2.5) / 10.0;
                let y = if reversed { along - mid } else { mid };
                assert_eq!(got.frame_at((y - 0.5, y + 0.5)), index_label(idx), "{r:?}");
            }
        }
    }

    #[test]
    fn dx_frame_numbers_win_and_a_lone_frame_code_is_not_trusted() {
        // Both codes: the DX code's numbers are used (here they disagree on purpose).
        let r = Rebate {
            first_frame: Some(10),
            ..with_second()
        };
        let got = check(&r, 1.0);
        assert_eq!(got.frames.len(), 4);
        assert_eq!(got.frame_at((0.2, 1.0)).as_deref(), Some("10"));
        // One frame code (and one DX code without a frame number): shown, not used.
        let r = Rebate {
            along_mm: 20.0,
            ..with_second()
        };
        let got = read_rebate(&r);
        assert!(got.marks.iter().all(|m| m.code.frame.is_none()));
        assert_eq!(got.frames.len(), 1);
        assert!(got.frame_track().is_none() && !got.frames_trusted());
        assert_eq!(got.frame_at((0.0, 2.0)), None);
        // Full-width film without the frame code reads none.
        let r = Rebate {
            second: None,
            ..with_second()
        };
        assert!(read_rebate(&r).frames.is_empty());
    }

    /// Read rate against resolution, for choosing [`MIN_PX_PER_MM`]:
    /// `cargo test -p flexdrum-imaging --lib dx::tests::read_rate -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn read_rate_by_resolution() {
        // Rendered at 1600 dpi with optical blur, then box-reduced like a coarse scan.
        for (older, blur) in [(false, 0.04), (false, 0.08), (true, 0.04), (true, 0.08)] {
            for px_mm in [3.5f32, 4.0, 4.25, 4.5, 4.75, 5.0, 6.0, 8.0] {
                let (mut want, mut right, mut wrong, mut trusted) = (0, 0, 0, 0);
                let runs = 40;
                for seed in 0..runs {
                    let r = Rebate {
                        blur_mm: blur,
                        first_frame: if older { None } else { Some(10) },
                        first_mm: 3.0 + seed as f32 * 0.137,
                        skew_deg: (seed % 5) as f32 * 0.3 - 0.6,
                        along_mm: 80.0,
                        seed: seed + 1,
                        ..Rebate::default()
                    };
                    let (img, size) = r.render();
                    let k = r.dpi / 25.4 / px_mm;
                    let img = img.downscale_to(
                        (img.width as f32 / k).round() as usize,
                        (img.height as f32 / k).round() as usize,
                    );
                    let got = read_from(
                        &img,
                        &DxOptions {
                            size_cm: size,
                            skew_deg: None,
                        },
                        0.0,
                    );
                    let codes = r.codes();
                    want += codes.len();
                    for m in &got.marks {
                        if codes.iter().any(|(_, c)| *c == m.code) {
                            right += 1;
                        } else {
                            wrong += 1;
                        }
                    }
                    if got
                        .vote()
                        .is_some_and(|v| v.confident() && v.product == r.product)
                    {
                        trusted += 1;
                    }
                }
                eprintln!(
                    "{} blur {blur} mm, {px_mm} px/mm: {right}/{want} codes, {wrong} wrong, \
                     product trusted on {trusted}/{runs} strips",
                    if older { "older" } else { "31-bit" }
                );
            }
        }
    }

    /// Wrong codes among older 23-bit reads on full-width film, per read and per merged
    /// code: `cargo test -p flexdrum-imaging --lib dx::tests::older_code_misreads -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore]
    fn older_code_misreads() {
        let (mut want, mut right, mut wrong) = (0, 0, 0);
        for seed in 0..40u64 {
            for skew in [1.2f32, -1.2, 0.6] {
                for mirrored in [true, false] {
                    let r = Rebate {
                        first_frame: None,
                        across_mm: 35.0,
                        along_mm: 80.0,
                        dpi: 800.0,
                        skew_deg: skew,
                        mirrored,
                        first_mm: 3.0 + seed as f32 * 0.19,
                        seed: seed + 1,
                        ..Rebate::default()
                    };
                    let got = read_rebate(&r);
                    let codes = r.codes();
                    want += codes.len();
                    for m in &got.marks {
                        if codes.iter().any(|(_, c)| *c == m.code) {
                            right += 1;
                        } else {
                            wrong += 1;
                            eprintln!(
                                "wrong {} reads {} skew {skew} mirrored {mirrored} seed {seed} q {}",
                                m.code, m.reads, m.quality
                            );
                        }
                    }
                }
            }
        }
        eprintln!("older code: {right}/{want} codes read, {wrong} wrong");
    }

    #[test]
    fn the_frame_code_table_is_three_of_nine() {
        let mut seen = std::collections::HashSet::new();
        for (label, bars, spaces) in FRAME_CODES {
            let wide = format!("{bars}{spaces}").matches('1').count();
            assert_eq!((bars.len(), spaces.len(), wide), (5, 4, 3), "{label}");
            assert!(seen.insert((bars, spaces)), "{label} twice");
            assert!(*label == "E" || label_index(label).is_some(), "{label}");
        }
        // 00 to 36A, the end of roll and six end-of-roll alternatives.
        assert_eq!(FRAME_CODES.len(), 2 + 74 + 1 + 6);
        let e = synth::second_elements(label_index("12A").unwrap()).unwrap();
        let s: String = e.iter().map(|w| if *w { '1' } else { '0' }).collect();
        // Bars 1:01001:0 and spaces 0:0001:0, interleaved.
        assert_eq!(s, "1000100001100");
    }

    #[test]
    fn reads_a_clean_negative_rebate() {
        let got = check(&Rebate::default(), 1.0);
        assert_eq!(got.marks.len(), 3);
        assert_eq!(got.marks[0].code.frame_label().as_deref(), Some("10"));
        assert_eq!(got.marks[1].code.frame_label().as_deref(), Some("10A"));
    }

    #[test]
    fn reads_slide_film_reversed_and_mirrored() {
        for (slide, reversed, mirrored) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (true, true, true),
        ] {
            check(
                &Rebate {
                    slide,
                    reversed,
                    mirrored,
                    ..Rebate::default()
                },
                1.0,
            );
        }
    }

    #[test]
    fn reads_through_blur_noise_skew_and_low_resolution() {
        for (dpi, blur, noise, skew, bar) in [
            (1600.0, 0.10, 0.08, 0.0, 1.0),
            (800.0, 0.06, 0.05, 1.2, 0.6),
            (400.0, 0.05, 0.04, -0.8, 1.0),
            (1600.0, 0.04, 0.03, 1.8, 0.3),
        ] {
            check(
                &Rebate {
                    dpi,
                    blur_mm: blur,
                    noise,
                    skew_deg: skew,
                    bar_d: bar,
                    ..Rebate::default()
                },
                0.66,
            );
        }
    }

    #[test]
    fn older_code_without_frame_numbers() {
        let got = check(
            &Rebate {
                first_frame: None,
                ..Rebate::default()
            },
            1.0,
        );
        assert!(got.marks.iter().all(|m| m.code.frame.is_none()));
        assert_eq!(got.frame_at((1.0, 4.6)), None);
    }

    /// Two flipped bits (115-10 as 81-10) pass the older code's one parity bit; on full-width
    /// film at 800 dpi and 1.2 degrees such reads outnumbered the clean ones in a cluster.
    #[test]
    fn older_code_misread_is_outvoted_by_clean_reads() {
        for (seed, skew, mirrored) in [(33, 1.2, false), (34, -1.2, true), (38, 1.2, false)] {
            let r = Rebate {
                first_frame: None,
                across_mm: 35.0,
                along_mm: 80.0,
                dpi: 800.0,
                skew_deg: skew,
                mirrored,
                first_mm: 3.0 + seed as f32 * 0.19,
                seed: seed + 1,
                ..Rebate::default()
            };
            let got = check(&r, 1.0);
            assert!(got.marks.iter().all(|m| m.quality > 0.5), "{got:?}");
        }
    }

    #[test]
    fn shrunk_film_and_partly_fogged_rebate() {
        check(
            &Rebate {
                scale: 0.985,
                occluded: vec![(22.0, 30.0)],
                ..Rebate::default()
            },
            0.5,
        );
    }

    #[test]
    fn a_single_code_is_read_but_not_trusted() {
        let r = Rebate {
            along_mm: 20.0,
            ..Rebate::default()
        };
        let (img, size) = r.render();
        let got = read(
            &img,
            &DxOptions {
                size_cm: size,
                skew_deg: None,
            },
        );
        let v = got.vote().unwrap();
        assert_eq!((v.product, v.agree), (r.product, 1));
        assert!(!v.confident());
    }

    #[test]
    fn plain_film_and_coarse_previews_give_nothing() {
        let r = Rebate {
            occluded: vec![(0.0, 60.0)],
            ..Rebate::default()
        };
        let (img, size) = r.render();
        let o = DxOptions {
            size_cm: size,
            skew_deg: None,
        };
        assert!(read(&img, &o).marks.is_empty());
        let r = Rebate {
            dpi: 100.0,
            ..Rebate::default()
        };
        let (img, size) = r.render();
        let got = read(
            &img,
            &DxOptions {
                size_cm: size,
                skew_deg: None,
            },
        );
        assert!(got.marks.is_empty() && got.px_per_mm == 0.0);
    }

    /// A strip box-reduced from 1600 dpi to `px_mm`, as a coarse preview.
    fn coarse(r: &Rebate, px_mm: f32) -> DxReading {
        let (img, size) = r.render();
        let k = r.dpi / 25.4 / px_mm;
        let img = img.downscale_to(
            (img.width as f32 / k).round() as usize,
            (img.height as f32 / k).round() as usize,
        );
        read(
            &img,
            &DxOptions {
                size_cm: size,
                skew_deg: None,
            },
        )
    }

    #[test]
    fn previews_down_to_4_5_px_per_mm_are_read() {
        let r = Rebate {
            blur_mm: 0.08,
            skew_deg: 0.6,
            along_mm: 80.0,
            ..Rebate::default()
        };
        let got = coarse(&r, 4.5);
        assert!((got.px_per_mm - 4.5).abs() < 0.05, "{}", got.px_per_mm);
        let v = got.vote().unwrap();
        assert!(
            v.confident() && v.product == r.product && v.disagree == 0,
            "{v:?}"
        );
        assert_eq!(got.marks.len(), r.codes().len());
        assert_eq!(got.frame_at((3.9, 4.9)).as_deref(), Some("11"));
        // Under the floor nothing is read.
        assert_eq!(coarse(&r, 4.0).px_per_mm, 0.0);
    }

    #[test]
    fn frame_numbers_for_pictures_count_on_from_the_nearest_codes() {
        let r = Rebate {
            along_mm: 80.0,
            ..Rebate::default()
        };
        let (img, size) = r.render();
        let got = read(
            &img,
            &DxOptions {
                size_cm: size,
                skew_deg: None,
            },
        );
        // Codes start at 4 mm (frame 10), 23 mm (10A), 42 mm (11), 61 mm (11A).
        assert_eq!(got.frame_at((0.2, 1.0)).as_deref(), Some("10"));
        assert_eq!(got.frame_at((3.9, 4.9)).as_deref(), Some("11"));
        // Past the last code, counted on.
        assert_eq!(got.frame_at((7.6, 8.0)).as_deref(), Some("12"));
        // Reversed film counts the other way along the image.
        let rev = Rebate {
            reversed: true,
            ..r
        };
        let (img, size) = rev.render();
        let got = read(
            &img,
            &DxOptions {
                size_cm: size,
                skew_deg: None,
            },
        );
        assert_eq!(got.frame_at((7.0, 8.0)).as_deref(), Some("10"));
    }

    #[test]
    fn product_numbers_parse_and_print() {
        let p: DxProduct = "115-10".parse().unwrap();
        assert_eq!(p, DxProduct::new(115, 10));
        assert_eq!(p.to_string(), "115-10");
        let any: DxProduct = " 95 ".parse().unwrap();
        assert_eq!(any.part2, None);
        assert!(any.matches(DxProduct::new(95, 14)));
        assert!(!p.matches(DxProduct::new(115, 9)));
        for bad in ["", "0-1", "128-1", "12-16", "x-1", "12-"] {
            assert!(bad.parse::<DxProduct>().is_err(), "{bad}");
        }
    }

    #[test]
    fn codes_round_trip_through_their_modules() {
        for (p1, p2, frame, half) in [
            (115, 10, Some(11), true),
            (1, 0, Some(0), false),
            (127, 15, Some(63), true),
            (95, 14, None, false),
        ] {
            let c = DxCode {
                product: DxProduct::new(p1, p2),
                frame,
                half,
            };
            let (clock, data) = c.modules().unwrap();
            let n = if frame.is_some() {
                MODULES
            } else {
                MODULES_SHORT
            };
            assert_eq!((clock.len(), data.len()), (n, n));
            assert_eq!(DxCode::decode(&data), Some(c));
            // Every single flipped bit is caught.
            for i in 0..n {
                let mut bad = data.clone();
                bad[i] = !bad[i];
                assert_ne!(DxCode::decode(&bad), Some(c), "bit {i}");
            }
        }
    }

    #[test]
    fn layout_matches_the_published_example() {
        // zxing-cpp's example 115-10/11A, and the clock 111110 1010... 0111.
        let c = DxCode {
            product: DxProduct::new(115, 10),
            frame: Some(11),
            half: true,
        };
        let (clock, data) = c.modules().unwrap();
        let s = |v: &[bool]| {
            v.iter()
                .map(|b| if *b { '1' } else { '0' })
                .collect::<String>()
        };
        assert_eq!(s(&clock), "1111101010101010101010101010111");
        assert_eq!(&s(&data)[..6], "101010");
        assert_eq!(&s(&data)[6..13], "1110011");
        assert_eq!(&s(&data)[14..18], "1010");
        assert_eq!(&s(&data)[18..25], "0010111");
        assert_eq!(&s(&data)[27..], "0101");
        assert_eq!(c.frame_label().as_deref(), Some("11A"));
    }
}
