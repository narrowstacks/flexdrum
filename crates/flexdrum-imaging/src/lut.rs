//! A develop's color and tone as a 3D LUT in the `.cube` format (docs/roadmap/lut-export.md), for
//! DaVinci Resolve, Photoshop, Affinity Photo, darktable and other apps that apply one.
//!
//! The LUT's input is the scan's log TIFF ([`ScanDocumentExt::export_log_tiff`]): every linear
//! 14-bit scanner sample v stored in 16 bits as `x = ln(v) / ln(16383)` ([`log16`]), untagged. A
//! log encoding spreads the grid evenly over density, where a negative's data is: on linear
//! values the densest third of a negative would fall between the first two grid points. Its
//! output is what an export holds: the develop converted to the output space and encoded with
//! that space's tone curve, 0..1.
//!
//! Only the per-pixel part of a develop fits in a LUT ([`develop::look_engine`]). Neighborhood
//! steps (the classic unsharp mask and color noise filter, dust and scratch repair, the grain
//! filter) and geometry (straightening, turns, mirroring; the log TIFF is oriented like exports)
//! are left out, and the file header says so.
//!
//! The table is sampled by sending the grid through the same engine and color conversion as an
//! export, so at the grid points it is Flexdrum's render. [`check`] measures how far the
//! interpolated LUT strays from that render over a whole scan.

use std::fmt::Write as _;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::ScanDocumentExt;
use crate::cube_look;
use crate::develop::{self, EngineKind};
use crate::document::{SOFTWARE, ScanDocument};
use crate::icc::{self, ColorOptions};
use crate::image::Image;
use crate::negative::NegOutput;
use crate::settings::ImageSetting;
use crate::slide::SlideParams;
use crate::{Error, Result};

/// Grid sizes offered: 33 points per channel works everywhere; 65 is the most Resolve reads.
pub const SIZES: [usize; 2] = [33, 65];

/// The grid size exports use unless told otherwise.
pub const DEFAULT_SIZE: usize = 65;

/// Largest 14-bit sample: open light.
const FULL: f64 = 16383.0;

/// One line naming the input encoding, for headers and the UI.
pub const INPUT_ENCODING: &str = "Flexdrum scanner log: the scan's Log TIFF export";

/// The log encoding of a linear 14-bit scanner sample, 0..1: `ln(v) / ln(16383)`, with 0 read as
/// 1 (the encoding has no zero).
pub fn log_encode(v: u16) -> f64 {
    f64::from(v.clamp(1, 16383)).ln() / FULL.ln()
}

/// The linear 14-bit sample (not rounded) a log-encoded value stands for.
pub fn log_decode(x: f64) -> f64 {
    FULL.powf(x.clamp(0.0, 1.0))
}

/// A 14-bit linear sample as the log TIFF stores it (16 bits).
pub fn log16(v: u16) -> u16 {
    (log_encode(v) * 65535.0).round() as u16
}

/// The domain of most LUTs, 0 to 1.
const UNIT: [[f32; 3]; 2] = [[0.0; 3], [1.0; 3]];

/// How a LUT is read between its grid points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interp {
    Trilinear,
    Tetrahedral,
}

/// A 3D LUT as a `.cube` file holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    pub title: String,
    /// Comment lines of the header, without the `#`.
    pub comments: Vec<String>,
    /// Grid points per channel.
    pub size: usize,
    /// The input values at the first and the last grid point of each channel.
    pub domain: [[f32; 3]; 2],
    /// Output RGB per grid point, red index fastest (the `.cube` order).
    pub table: Vec<[f32; 3]>,
}

/// What a look LUT is made for: its grid and the export color management it reproduces.
#[derive(Clone, Debug, PartialEq)]
pub struct LutOptions {
    /// Grid points per channel, 2 to 256.
    pub size: usize,
    pub color: ColorOptions,
}

impl Default for LutOptions {
    fn default() -> LutOptions {
        LutOptions {
            size: DEFAULT_SIZE,
            color: ColorOptions::default(),
        }
    }
}

impl Lut {
    /// The look of `setting` (see the module docs), titled `title`.
    pub fn look(
        setting: &ImageSetting,
        dark_std_dev: f32,
        title: &str,
        opts: &LutOptions,
    ) -> Result<Lut> {
        let n = opts.size;
        if !(2..=256).contains(&n) {
            return Err(Error::Format(format!("LUT size {n}: use 2 to 256 points")));
        }
        cube_look::require(setting)?;
        let gray = develop::is_gray(setting);
        let conv = opts.color.conversion_for(setting)?;
        // Every grid point as a pixel: red along a row, then green, then blue down the rows.
        let nodes: Vec<u16> = (0..n)
            .map(|i| log_decode(i as f64 / (n - 1) as f64).round() as u16)
            .collect();
        let mut grid = Image::new(n, n * n);
        for (i, px) in grid.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *px = [nodes[i % n], nodes[i / n % n], nodes[i / (n * n)]];
        }
        let mut out = develop::look_engine(setting, dark_std_dev).render(&grid);
        conv.apply(&mut out);
        let table = out
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p.map(|v| f32::from(v.min(16383)) / 16383.0))
            .collect();
        Ok(Lut {
            title: title.to_string(),
            comments: header(setting, title, n, conv.description(), gray),
            size: n,
            domain: UNIT,
            table,
        })
    }

    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        self.table[r + self.size * (g + self.size * b)]
    }

    /// Grid cell and the place in it of an input value of channel `c`.
    fn cell(&self, c: usize, x: f32) -> (usize, f32) {
        let [lo, hi] = [self.domain[0][c], self.domain[1][c]];
        let s = ((x - lo) / (hi - lo)).clamp(0.0, 1.0) * (self.size - 1) as f32;
        let i = (s as usize).min(self.size - 2);
        (i, s - i as f32)
    }

    /// The LUT's output for `rgb`.
    pub fn apply(&self, rgb: [f32; 3], interp: Interp) -> [f32; 3] {
        let (r, fr) = self.cell(0, rgb[0]);
        let (g, fg) = self.cell(1, rgb[1]);
        let (b, fb) = self.cell(2, rgb[2]);
        let c = |dr: usize, dg: usize, db: usize| self.at(r + dr, g + dg, b + db);
        let mix = |p: [f32; 3], q: [f32; 3], f: f32| -> [f32; 3] {
            std::array::from_fn(|i| p[i] + (q[i] - p[i]) * f)
        };
        match interp {
            Interp::Trilinear => {
                let x00 = mix(c(0, 0, 0), c(1, 0, 0), fr);
                let x10 = mix(c(0, 1, 0), c(1, 1, 0), fr);
                let x01 = mix(c(0, 0, 1), c(1, 0, 1), fr);
                let x11 = mix(c(0, 1, 1), c(1, 1, 1), fr);
                mix(mix(x00, x10, fg), mix(x01, x11, fg), fb)
            }
            Interp::Tetrahedral => {
                // From the cell's low corner to its high one, one axis at a time, largest
                // fraction first: the corners of the tetrahedron that holds the point.
                let f = [fr, fg, fb];
                let mut axes = [0, 1, 2];
                axes.sort_by(|&i, &j| f[j].total_cmp(&f[i]));
                let mut step = [0usize; 3];
                let mut prev = c(0, 0, 0);
                let mut out = prev;
                for &a in &axes {
                    step[a] = 1;
                    let next = c(step[0], step[1], step[2]);
                    for i in 0..3 {
                        out[i] += f[a] * (next[i] - prev[i]);
                    }
                    prev = next;
                }
                out
            }
        }
    }

    /// The `.cube` text: the comment header, `TITLE`, `LUT_3D_SIZE`, `DOMAIN_MIN`/`MAX`, then
    /// one output triple per grid point, red fastest.
    pub fn to_cube(&self) -> String {
        let mut s = String::with_capacity(self.table.len() * 28 + 2048);
        for c in &self.comments {
            let _ = writeln!(s, "# {c}");
        }
        let _ = writeln!(s, "TITLE \"{}\"", self.title.replace('"', "'"));
        let _ = writeln!(s, "LUT_3D_SIZE {}", self.size);
        for (name, [r, g, b]) in ["DOMAIN_MIN", "DOMAIN_MAX"].iter().zip(self.domain) {
            let _ = writeln!(s, "{name} {r:?} {g:?} {b:?}");
        }
        for p in &self.table {
            let _ = writeln!(s, "{:.6} {:.6} {:.6}", p[0], p[1], p[2]);
        }
        s
    }

    pub fn write_cube(&self, path: &Path) -> Result<()> {
        let mut w = BufWriter::new(std::fs::File::create(path)?);
        w.write_all(self.to_cube().as_bytes())?;
        w.flush()?;
        Ok(())
    }

    /// Reads a `.cube` 3D LUT (comments, `TITLE`, `LUT_3D_SIZE`, `DOMAIN_MIN`/`MAX` or Resolve's
    /// `LUT_3D_INPUT_RANGE`, then the table).
    pub fn parse_cube(text: &str) -> Result<Lut> {
        let bad = |m: String| Error::Format(format!(".cube: {m}"));
        let mut lut = Lut {
            title: String::new(),
            comments: Vec::new(),
            size: 0,
            domain: UNIT,
            table: Vec::new(),
        };
        let numbers = |words: &[&str]| -> Option<Vec<f32>> {
            let v: Vec<f32> = words.iter().filter_map(|w| w.parse().ok()).collect();
            (v.len() == words.len() && v.iter().all(|v| v.is_finite())).then_some(v)
        };
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.is_empty() {
                continue;
            }
            if let Some(c) = line.strip_prefix('#') {
                lut.comments.push(c.trim().to_string());
                continue;
            }
            let mut words = line.split_whitespace();
            let first = words.next().unwrap_or_default();
            let rest: Vec<&str> = words.collect();
            match first {
                "TITLE" => lut.title = line[5..].trim().trim_matches('"').to_string(),
                "LUT_3D_SIZE" => {
                    lut.size = rest
                        .first()
                        .and_then(|v| v.parse().ok())
                        .filter(|n| (2..=256).contains(n))
                        .ok_or_else(|| bad(format!("bad size in {line:?}")))?;
                }
                "DOMAIN_MIN" | "DOMAIN_MAX" => match numbers(&rest).as_deref() {
                    Some(&[r, g, b]) => {
                        lut.domain[usize::from(first == "DOMAIN_MAX")] = [r, g, b];
                    }
                    _ => return Err(bad(format!("bad domain: {line:?}"))),
                },
                "LUT_3D_INPUT_RANGE" => match numbers(&rest).as_deref() {
                    Some(&[lo, hi]) => lut.domain = [[lo; 3], [hi; 3]],
                    _ => return Err(bad(format!("bad domain: {line:?}"))),
                },
                "LUT_1D_SIZE" => return Err(bad("1D LUTs are not read".into())),
                _ => {
                    let words: Vec<&str> = line.split_whitespace().collect();
                    let v = numbers(&words).ok_or_else(|| bad(format!("unknown line {line:?}")))?;
                    let [r, g, b] = v[..] else {
                        return Err(bad(format!("expected three values: {line:?}")));
                    };
                    lut.table.push([r, g, b]);
                }
            }
        }
        if lut.size == 0 || lut.table.len() != lut.size.pow(3) {
            return Err(bad(format!(
                "{} values for size {}",
                lut.table.len(),
                lut.size
            )));
        }
        if (0..3).any(|c| lut.domain[0][c] >= lut.domain[1][c]) {
            return Err(bad("the domain is empty".into()));
        }
        Ok(lut)
    }
}

/// The header lines: what the LUT applies to, what it gives, the develop it holds and what it
/// leaves out.
fn header(s: &ImageSetting, title: &str, size: usize, output: &str, gray: bool) -> Vec<String> {
    let mut h = vec![
        format!("Flexdrum look LUT: {title}"),
        format!(
            "Input: {INPUT_ENCODING} (16-bit RGB, untagged, oriented like the exports). Each \
             sample x = ln(v) / ln(16383), v the linear 14-bit scanner value (16383 = open \
             light, 0 read as 1). Do not apply it to other files: TIFF, JPEG and DNG exports \
             are encoded differently."
        ),
        format!(
            "Output: {output}, encoded with its tone curve, 0..1{}. Assign that profile to the \
             result.",
            if gray { " (R = G = B: gray)" } else { "" }
        ),
    ];
    h.extend(engine_lines(s));
    h.push(
        "Not in the LUT (they look at neighboring pixels or move them): sharpening, color noise \
         filter, dust and scratch repair, grain filter, straightening, turns and mirroring."
            .into(),
    );
    h.push(format!(
        "Grid: {size} points per channel; trilinear or tetrahedral interpolation."
    ));
    h.push(format!("Made by {SOFTWARE}."));
    h
}

/// [`engine_lines`] of a slide on Print or Flat.
fn slide_lines(s: &ImageSetting, p: &SlideParams) -> Vec<String> {
    let three = |v: [f32; 3]| format!("{:.4} {:.4} {:.4}", v[0], v[1], v[2]);
    let mut lines = vec![
        match p.output {
            NegOutput::Print { contrast } => format!("Engine: Print, contrast {contrast:.2}."),
            NegOutput::Flat => "Engine: Flat.".into(),
        },
        format!("Black {}, white {}.", three(p.black), three(p.white)),
        format!(
            "Exposure {:+.2} stops, balance {}, saturation {:.2}.",
            p.exposure,
            three(p.balance),
            p.saturation
        ),
    ];
    lines.extend(tone_line(s));
    lines.extend(levels_line(s));
    if let Some(v) = develop::shadow_recovery(s).filter(|v| *v > 0.0) {
        lines.push(format!("Dark detail: {:.0} %.", v * 100.0));
    }
    if p.fade.restore > 0.0 {
        lines.push(format!(
            "Restore faded dyes: {:.0} %.",
            p.fade.restore * 100.0
        ));
    }
    if develop::is_gray(s) {
        lines.push(format!("Gray mix: {:?}.", develop::gray_mix(s)));
    }
    lines
}

/// The Print tone sliders, when one is set.
fn tone_line(s: &ImageSetting) -> Option<String> {
    let t = develop::print_tone(s).filter(|t| !t.is_neutral())?;
    let [h, sh, w, b] = [t.highlights, t.shadows, t.whites, t.blacks].map(|v| v * 100.0);
    Some(format!(
        "Tone: highlights {h:+.0}, shadows {sh:+.0}, whites {w:+.0}, blacks {b:+.0}."
    ))
}

/// The Print levels, when they change the picture.
fn levels_line(s: &ImageSetting) -> Option<String> {
    let l = develop::print_levels(s).filter(|l| !l.changes_nothing())?;
    let three = |v: [i64; 3]| format!("{} {} {}", v[0], v[1], v[2]);
    Some(format!(
        "Levels: shadow {}, highlight {}, midtone {:.0}, neutral point {}.",
        three(l.shadow),
        three(l.highlight),
        (l.gamma - 1.0) * 100.0,
        three(l.gray)
    ))
}

fn engine_lines(s: &ImageSetting) -> Vec<String> {
    if let Some(p) = develop::slide_params(s) {
        return slide_lines(s, &p);
    }
    let Some(p) = develop::negative_params(s) else {
        return vec![
            "Engine: Classic (FlexColor 4.8): the setting's levels, curves, color map and \
             lightness."
                .into(),
        ];
    };
    let three = |v: [f32; 3]| format!("{:.4} {:.4} {:.4}", v[0], v[1], v[2]);
    let mut lines = vec![
        match (develop::engine(s), p.output) {
            (EngineKind::Print, NegOutput::Print { contrast }) => {
                format!("Engine: Print, contrast {contrast:.2}.")
            }
            _ => "Engine: Flat.".into(),
        },
        format!(
            "Film base (transmittance, R G B): {}{}.",
            three(p.base),
            if p.rebate_base {
                ", sampled from the rebate"
            } else {
                ", estimated"
            }
        ),
        format!("Density min {}, max {}.", three(p.d_min), three(p.d_max)),
        format!(
            "Exposure {:+.2} stops, balance {}, crosstalk {:.2}.",
            p.exposure,
            three(p.balance),
            p.crosstalk
        ),
    ];
    lines.extend(tone_line(s));
    lines.extend(levels_line(s));
    if let Some(l) = develop::creative_lut(s).filter(|l| l.amount > 0.0) {
        let percent = l.amount * 100.0;
        lines.push(format!("Creative LUT: {}, {percent:.0} %.", l.name));
    }
    if develop::is_gray(s) {
        lines.push(format!("Gray mix: {:?}.", develop::gray_mix(s)));
    }
    lines.push(match &p.roll {
        Some(r) if r.follow => format!(
            "Roll look: roll {}, film base and density ranges fitted over {} frames. It fits \
             every frame of the roll that uses the roll fit and these adjustments.",
            r.id, r.frames
        ),
        _ => "Frame look: fitted on this frame alone; other frames need their own LUT.".into(),
    });
    lines
}

/// How far a LUT's render strays from Flexdrum's, CIE76 Delta E over the pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Accuracy {
    pub mean: f64,
    pub p99: f64,
    pub max: f64,
    pub pixels: usize,
}

impl std::fmt::Display for Accuracy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Delta E mean {:.2}, 99th percentile {:.2}, max {:.2} over {} pixels",
            self.mean, self.p99, self.max, self.pixels
        )
    }
}

/// Renders linear `scan` both ways and compares them: Flexdrum's render with `setting` (its
/// per-pixel part, converted as `color` says) against `lut` on the scan as its log TIFF holds
/// it. Delta E is taken in Lab through the output profile.
pub fn check(
    scan: &Image,
    setting: &ImageSetting,
    dark_std_dev: f32,
    color: &ColorOptions,
    lut: &Lut,
    interp: Interp,
) -> Result<Accuracy> {
    let conv = color.conversion_for(setting)?;
    let mut want = develop::look_engine(setting, dark_std_dev).render(scan);
    conv.apply(&mut want);
    let want: Vec<[f64; 3]> = want
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| p.map(|v| f64::from(v.min(16383)) / 16383.0))
        .collect();
    let got: Vec<[f64; 3]> = scan
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| {
            let x = p.map(|v| f32::from(log16(v)) / 65535.0);
            lut.apply(x, interp).map(f64::from)
        })
        .collect();
    let (a, b) = (icc::lab(conv.icc(), &want)?, icc::lab(conv.icc(), &got)?);
    let mut de: Vec<f64> = a
        .iter()
        .zip(&b)
        .map(|(p, q)| {
            ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
        })
        .collect();
    de.sort_by(f64::total_cmp);
    let n = de.len().max(1);
    Ok(Accuracy {
        mean: de.iter().sum::<f64>() / n as f64,
        p99: de.get((n - 1) * 99 / 100).copied().unwrap_or(0.0),
        max: de.last().copied().unwrap_or(0.0),
        pixels: de.len(),
    })
}

/// What [`export`] wrote and how well the LUT matches Flexdrum's render of the scan.
#[derive(Clone, Debug)]
pub struct LutReport {
    pub lut: Lut,
    /// Tetrahedral interpolation on the scan downscaled to 1024 pixels a side.
    pub accuracy: Accuracy,
}

/// Writes the look of a document's current setting to `path` as a `.cube`, and checks it
/// against the document's own render (downscaled: the LUT is per pixel).
pub fn export(
    doc: &ScanDocument,
    path: &Path,
    title: &str,
    opts: &LutOptions,
) -> Result<LutReport> {
    let setting = doc.current();
    let lut = Lut::look(&setting, doc.dark_std_dev(), title, opts)?;
    lut.write_cube(path)?;
    let accuracy = check(
        &doc.image.load()?.downscale(1024),
        &setting,
        doc.dark_std_dev(),
        &opts.color,
        &lut,
        Interp::Tetrahedral,
    )?;
    Ok(LutReport { lut, accuracy })
}

/// Where the log TIFF that goes with a LUT at `cube` is written: beside it, `<name> log.tif`.
pub fn input_path(cube: &Path) -> std::path::PathBuf {
    let stem = cube.file_stem().unwrap_or_default().to_string_lossy();
    cube.with_file_name(format!("{stem} log.tif"))
}

/// [`export`], and the document's log TIFF (the LUT's input) at [`input_path`].
pub fn export_with_input(
    doc: &ScanDocument,
    path: &Path,
    title: &str,
    opts: &LutOptions,
) -> Result<LutReport> {
    let report = export(doc, path, title, opts)?;
    doc.export_log_tiff(&input_path(path))?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp_lut(n: usize, f: impl Fn([f32; 3]) -> [f32; 3]) -> Lut {
        let table = (0..n * n * n)
            .map(|i| {
                let x = |k: usize| k as f32 / (n - 1) as f32;
                f([x(i % n), x(i / n % n), x(i / (n * n))])
            })
            .collect();
        Lut {
            title: "t".into(),
            comments: vec!["a comment".into()],
            size: n,
            domain: UNIT,
            table,
        }
    }

    #[test]
    fn log_encoding_round_trips() {
        assert_eq!(log16(16383), 65535);
        assert_eq!(log16(1), 0);
        assert_eq!(log16(0), 0);
        for v in [1u16, 2, 37, 400, 5000, 16383] {
            let back = log_decode(f64::from(log16(v)) / 65535.0);
            assert!(
                (back - f64::from(v)).abs() / f64::from(v) < 2e-4,
                "{v} -> {back}"
            );
        }
        assert!((1..16383).all(|v| log16(v) <= log16(v + 1)));
    }

    #[test]
    fn interpolation_is_exact_on_affine_maps() {
        let f = |p: [f32; 3]| {
            [
                0.2 + 0.5 * p[0] - 0.1 * p[2],
                p[1] * 0.9,
                0.3 * p[0] + 0.6 * p[2],
            ]
        };
        let lut = ramp_lut(5, f);
        for p in [
            [0.13, 0.77, 0.4],
            [0.9, 0.1, 0.55],
            [0.5, 0.5, 0.5],
            [1.0, 0.0, 1.0],
        ] {
            for interp in [Interp::Trilinear, Interp::Tetrahedral] {
                let (got, want) = (lut.apply(p, interp), f(p));
                for c in 0..3 {
                    assert!((got[c] - want[c]).abs() < 1e-5, "{interp:?} {p:?}");
                }
            }
        }
    }

    #[test]
    fn tetrahedral_hits_every_tetrahedron_and_grid_points() {
        // A map that is not affine: each tetrahedron interpolates its own corners.
        let f = |p: [f32; 3]| [p[0] * p[1], p[1] * p[2], p[0] * p[2]];
        let lut = ramp_lut(3, f);
        for p in [
            [0.3, 0.2, 0.1],
            [0.3, 0.1, 0.2],
            [0.2, 0.1, 0.3],
            [0.1, 0.2, 0.3],
            [0.1, 0.3, 0.2],
            [0.2, 0.3, 0.1],
        ] {
            let (t, l) = (
                lut.apply(p, Interp::Tetrahedral),
                lut.apply(p, Interp::Trilinear),
            );
            for c in 0..3 {
                assert!((t[c] - l[c]).abs() < 0.05, "{p:?}: {t:?} vs {l:?}");
                assert!((0.0..=0.25).contains(&t[c]), "{p:?}: {t:?}");
            }
        }
        for p in [[0.5, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 0.5, 0.5]] {
            assert_eq!(lut.apply(p, Interp::Tetrahedral), f(p));
        }
    }

    #[test]
    fn cube_round_trips() {
        let lut = ramp_lut(4, |p| [p[2], p[1] * 0.5, p[0]]);
        let text = lut.to_cube();
        assert!(
            text.starts_with("# a comment\nTITLE \"t\"\nLUT_3D_SIZE 4\nDOMAIN_MIN 0.0 0.0 0.0\n")
        );
        // Red runs fastest: the second line of data is the second red step.
        let data: Vec<&str> = text.lines().skip(5).take(2).collect();
        assert_eq!(
            data,
            ["0.000000 0.000000 0.000000", "0.000000 0.000000 0.333333"]
        );
        let back = Lut::parse_cube(&text).unwrap();
        assert_eq!(back.size, 4);
        assert_eq!(back.title, "t");
        for (a, b) in back.table.iter().zip(&lut.table) {
            for c in 0..3 {
                assert!((a[c] - b[c]).abs() < 1e-6);
            }
        }
        assert!(Lut::parse_cube("LUT_3D_SIZE 2\n0 0 0\n").is_err());
        assert!(Lut::parse_cube(&text.replace("DOMAIN_MAX 1.0", "DOMAIN_MAX 0.0")).is_err());
        assert!(Lut::parse_cube(&text.replace("DOMAIN_MAX 1.0", "DOMAIN_MAX nan")).is_err());
        assert!(Lut::parse_cube("LUT_1D_SIZE 2\n0 0 0\n1 1 1\n").is_err());
    }

    /// A table for another domain reads the same colors: here 0..2, twice as many values.
    #[test]
    fn the_domain_scales_the_input() {
        let double = ramp_lut(3, |v| v.map(|v| v * 2.0));
        for domain in [
            "DOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2",
            "LUT_3D_INPUT_RANGE 0 2",
        ] {
            let text = double.to_cube();
            let table = text.split_once("DOMAIN_MAX 1.0 1.0 1.0\n").unwrap().1;
            // A byte order mark, Windows line ends and a comment, as some programs write.
            let text =
                format!("\u{feff}# x\nLUT_3D_SIZE 3\n{domain}\n{table}").replace('\n', "\r\n");
            let lut = Lut::parse_cube(&text).unwrap();
            assert_eq!(Lut::parse_cube(&lut.to_cube()).unwrap(), lut);
            for v in [[0.0, 0.5, 1.0], [0.3, 0.7, 0.1]] {
                let out = lut.apply(v, Interp::Tetrahedral);
                assert!(
                    (0..3).all(|c| (out[c] - v[c]).abs() < 1e-5),
                    "{v:?} {out:?}"
                );
            }
        }
    }
}
