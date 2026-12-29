//! Match to a reference (docs/roadmap/reference-matching.md): fit the Print or Flat engine's
//! adjustments so Flexdrum's render of a negative looks like a reference picture of the same
//! frame, such as a lab scan, an earlier scan or a photo of a print.
//!
//! Two steps:
//!
//! - **Registration.** The reference may be cropped, turned, mirrored, slightly rotated and at
//!   any resolution. Both pictures are reduced to Lab pyramids (at most [`WORK_SIDE`] pixels);
//!   a coarse search tries the eight quarter turns and mirrorings at many scales and every
//!   shift, scored by normalized cross-correlation (lightness, and color as far as the reference
//!   has it), and the best candidates are refined (scale, angle, position) on the finer levels.
//!   A best score under [`MIN_SCORE`], or a placement covering under [`MIN_COVERAGE`] of the
//!   scan, refuses the match: the reference is probably another frame.
//! - **Fit.** Pixels of the reference that line up with picture on the scan (not clipped, away
//!   from edges, where a slight misregistration would count) are compared in CIE Lab with the
//!   engine's render of the scan at the same place. A Levenberg-Marquardt fit with a robust loss
//!   (dust, retouching and local edits weigh little) moves what the engine can express: exposure,
//!   red and blue balance, contrast (Print) or the green range (Flat), the red and blue density
//!   ranges relative to green, and crosstalk. Sharpening, saturation boosts and local edits in
//!   the reference are left over, and the remaining mean Delta E says how much.

use std::path::Path;

use crate::color::GrayMix;
use crate::icc::{self, OutputSpace};
use crate::image::Image;
use crate::negative::{MAX_CROSSTALK, NegOutput, NegativeParams};
use crate::{Error, Result};

/// Long side of the working pictures (reference and scan), pixels.
pub const WORK_SIDE: usize = 512;

/// Lowest registration score (normalized cross-correlation, -1..1) accepted.
pub const MIN_SCORE: f32 = 0.6;

/// Under this score the match is kept with a warning.
const WARN_SCORE: f32 = 0.8;

/// Fine rotation searched on top of the quarter turns, degrees either way.
const MAX_ANGLE: f32 = 8.0;

/// Scales searched, relative to the reference just fitting inside the scan: from a reference
/// showing under a third of the scan's width to one showing a little more than the scan.
const MIN_FIT: f32 = 0.3;
const MAX_FIT: f32 = 1.35;

/// Least share of the scan's area a reference must cover. Smooth pictures (a gradient, a sky)
/// correlate well with some small patch of almost any scan.
pub const MIN_COVERAGE: f32 = 0.1;

/// Long side of the coarsest search level, pixels.
const COARSE_SIDE: usize = 96;

/// Most samples the fit compares.
const FIT_SAMPLES: usize = 8000;

/// Strength of the pull toward the starting values, in Delta E per sample for a typical move
/// ([`Kind::spread`]).
const PRIOR: f64 = 0.25;

/// A reference picture, reduced to the working size: encoded RGB 0..1 and the profile it is in.
#[derive(Clone, Debug)]
pub struct Reference {
    pub width: usize,
    pub height: usize,
    rgb: Vec<[f32; 3]>,
    icc: Option<Vec<u8>>,
}

impl Reference {
    /// Reads a JPEG, PNG or TIFF (8 or 16 bits, RGB or gray), with its embedded color profile
    /// when it has one (else it is read as sRGB).
    pub fn open(path: &Path) -> Result<Reference> {
        let (img, icc) = decode(path)?;
        Ok(Reference::from_decoded(&img, icc))
    }

    /// [`Reference::open`], and the picture itself at up to `side` pixels on its long side, to
    /// show over the scan ([`Picture::lay`]).
    pub fn open_to_show(path: &Path, side: usize) -> Result<(Reference, Picture)> {
        let (img, icc) = decode(path)?;
        let picture = Picture::from_decoded(&img, icc.as_deref(), side)?;
        Ok((Reference::from_decoded(&img, icc), picture))
    }

    fn from_decoded(img: &image::DynamicImage, icc: Option<Vec<u8>>) -> Reference {
        let rgb = reduced(img, WORK_SIDE).to_rgb32f();
        let (w, h) = (rgb.width() as usize, rgb.height() as usize);
        let px = rgb.pixels().map(|p| p.0).collect();
        Reference::from_rgb(w, h, px, icc)
    }

    /// A reference from encoded RGB pixels (0..1, rows top to bottom) in the profile `icc`
    /// (`None`: sRGB). Reduced to the working size.
    pub fn from_rgb(
        width: usize,
        height: usize,
        rgb: Vec<[f32; 3]>,
        icc: Option<Vec<u8>>,
    ) -> Reference {
        let mut r = Reference {
            width,
            height,
            rgb,
            icc,
        };
        while r.width.max(r.height) > WORK_SIDE {
            r = r.halved();
        }
        r
    }

    fn halved(&self) -> Reference {
        let (w, h) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let mut rgb = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0.0f32; 3];
                let mut n = 0.0;
                for (xx, yy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = (
                        (2 * x + xx).min(self.width - 1),
                        (2 * y + yy).min(self.height - 1),
                    );
                    let p = self.rgb[sy * self.width + sx];
                    for c in 0..3 {
                        acc[c] += p[c];
                    }
                    n += 1.0;
                }
                rgb.push(acc.map(|v| v / n));
            }
        }
        Reference {
            width: w,
            height: h,
            rgb,
            icc: self.icc.clone(),
        }
    }

    /// CIE Lab (D50) of every pixel, and whether the reference's own profile was used (false:
    /// read as sRGB, because it had none or Little CMS refused it).
    fn lab(&self) -> Result<(Vec<[f64; 3]>, bool)> {
        let px: Vec<[f64; 3]> = self.rgb.iter().map(|p| p.map(f64::from)).collect();
        if let Some(p) = &self.icc
            && let Ok(lab) = icc::lab(p, &px)
        {
            return Ok((lab, true));
        }
        Ok((
            icc::lab(&icc::output_profile(OutputSpace::Srgb)?, &px)?,
            false,
        ))
    }
}

/// A picture file's pixels and its embedded color profile.
fn decode(path: &Path) -> Result<(image::DynamicImage, Option<Vec<u8>>)> {
    use image::ImageDecoder;
    let bad = |e: image::ImageError| Error::Format(format!("{}: {e}", path.display()));
    let reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let icc = decoder
        .icc_profile()
        .ok()
        .flatten()
        .filter(|p| !p.is_empty());
    let img = image::DynamicImage::from_decoder(decoder).map_err(bad)?;
    Ok((img, icc))
}

/// `img` with at most `side` pixels on its long side.
fn reduced(img: &image::DynamicImage, side: usize) -> std::borrow::Cow<'_, image::DynamicImage> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let long = w.max(h).max(1);
    if long <= side {
        return std::borrow::Cow::Borrowed(img);
    }
    let (nw, nh) = (
        (w * side / long).max(1) as u32,
        (h * side / long).max(1) as u32,
    );
    std::borrow::Cow::Owned(img.resize_exact(nw, nh, image::imageops::FilterType::Triangle))
}

/// A reference picture to look at: 8-bit sRGB, because it stays in memory.
#[derive(Clone, Debug)]
pub struct Picture {
    width: usize,
    height: usize,
    rgb: Vec<[u8; 3]>,
}

impl Picture {
    fn from_decoded(img: &image::DynamicImage, icc: Option<&[u8]>, side: usize) -> Result<Picture> {
        let rgb = reduced(img, side).to_rgb16();
        let mut out = Image::new(rgb.width() as usize, rgb.height() as usize);
        for (v, &s) in out.data.iter_mut().zip(rgb.as_raw()) {
            *v = s >> 2;
        }
        // A profile that cannot be read is taken as sRGB, as the match does and warns about.
        if let Some(icc) = icc {
            let srgb = icc::output_profile(OutputSpace::Srgb)?;
            let _ = icc::convert_rgb14(icc, &srgb, out.data.as_chunks_mut::<3>().0);
        }
        Ok(Picture {
            width: out.width,
            height: out.height,
            rgb: (out.data.as_chunks::<3>().0.iter())
                .map(|p| p.map(|v| (v.min(16383) >> 6) as u8))
                .collect(),
        })
    }

    /// The picture on a scan of `width` x `height` pixels, where `placement` puts it.
    pub fn lay(&self, placement: &Placement, width: usize, height: usize) -> Laid {
        let (sw, sh) = (self.width, self.height);
        let mut picture = Image::new(width, height);
        let mut covered = Image::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let at = (
                    (x as f32 + 0.5) / width as f32,
                    (y as f32 + 0.5) / height as f32,
                );
                let Some((u, v)) = placement.on_reference(at) else {
                    continue;
                };
                let (u, v) = (
                    (u * sw as f32 - 0.5).max(0.0),
                    (v * sh as f32 - 0.5).max(0.0),
                );
                let (x0, y0) = ((u as usize).min(sw - 1), (v as usize).min(sh - 1));
                let (x1, y1) = ((x0 + 1).min(sw - 1), (y0 + 1).min(sh - 1));
                let (fx, fy) = (u - x0 as f32, v - y0 as f32);
                let i = (y * width + x) * 3;
                for c in 0..3 {
                    let px = |x: usize, y: usize| f32::from(self.rgb[y * sw + x][c]);
                    let top = px(x0, y0) + (px(x1, y0) - px(x0, y0)) * fx;
                    let bottom = px(x0, y1) + (px(x1, y1) - px(x0, y1)) * fx;
                    let v = top + (bottom - top) * fy;
                    picture.data[i + c] = (v * 16383.0 / 255.0).round() as u16;
                    covered.data[i + c] = 16383;
                }
            }
        }
        Laid { picture, covered }
    }
}

/// A reference picture on the scan's own pixel grid ([`Picture::lay`]): both images take the
/// scan's crop and turns as its render does.
#[derive(Clone, Debug)]
pub struct Laid {
    /// sRGB on the 14-bit scale, black where the reference does not reach.
    pub picture: Image,
    /// White where the reference reaches, else black.
    pub covered: Image,
}

/// Where a match put the reference on the scan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    xf: Xform,
    /// Sizes of the working pictures `xf` goes between.
    reference: (usize, usize),
    scan: (usize, usize),
}

impl Placement {
    /// The place on the reference that lies at `p` on the scan, both as fractions of the width
    /// and height; None past the reference's edges.
    pub fn on_reference(&self, p: (f32, f32)) -> Option<(f32, f32)> {
        let q = self
            .xf
            .back((p.0 * self.scan.0 as f32, p.1 * self.scan.1 as f32));
        let q = (q.0 / self.reference.0 as f32, q.1 / self.reference.1 as f32);
        ((0.0..=1.0).contains(&q.0) && (0.0..=1.0).contains(&q.1)).then_some(q)
    }
}

/// How the reference lies on the scan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Registration {
    /// Quarter turns (clockwise) that bring the reference to the scan's orientation, applied
    /// before `mirrored`.
    pub quarter_turns: u8,
    /// The reference is mirrored left to right relative to the scan.
    pub mirrored: bool,
    /// Fine rotation on top, degrees clockwise.
    pub angle_deg: f32,
    /// Where the reference's center falls on the scan, fractions of its width and height.
    pub center: (f32, f32),
    /// Share of the scan's area the reference covers, 0..1 (what of it lies past the scan's
    /// edges does not count).
    pub coverage: f32,
    /// Normalized cross-correlation of lightness at the final placement, -1..1.
    pub score: f32,
}

impl Registration {
    /// A short description for status lines: "turned 90 degrees, mirrored, covers 64 % of the
    /// scan".
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.quarter_turns != 0 {
            parts.push(format!(
                "turned {} degrees",
                u32::from(self.quarter_turns) * 90
            ));
        }
        if self.mirrored {
            parts.push("mirrored".to_string());
        }
        if self.angle_deg.abs() >= 0.1 {
            parts.push(format!("tilted {:+.1} degrees", self.angle_deg));
        }
        parts.push(format!("covers {:.0}% of the scan", self.coverage * 100.0));
        parts.join(", ")
    }
}

/// CIE76 Delta E between a render and the reference over the compared pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quality {
    pub mean: f32,
    pub p90: f32,
}

impl std::fmt::Display for Quality {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "mean {:.2}, p90 {:.2}", self.mean, self.p90)
    }
}

/// A finished match.
#[derive(Clone, Debug)]
pub struct Match {
    /// The fitted parameters: the starting ones with the fitted values in place.
    pub params: NegativeParams,
    pub registration: Registration,
    pub placement: Placement,
    /// Delta E of the starting parameters' render to the reference, and of the fit's.
    pub before: Quality,
    pub after: Quality,
    /// Pixels compared.
    pub samples: usize,
    /// Things the user should know: a loose registration, a profile-less reference, a fit
    /// at a slider's end, a large difference left.
    pub warnings: Vec<String>,
}

/// Fits `start` (the frame's current Print or Flat parameters) so its render of `linear` (the
/// scan's linear data, any size) matches `reference`. `gray` is the B&W gray mix, when the
/// document develops to gray: then only exposure and contrast are fitted, on lightness.
pub fn fit(
    start: &NegativeParams,
    gray: Option<GrayMix>,
    linear: &Image,
    reference: &Reference,
) -> Result<Match> {
    if reference.width < 16 || reference.height < 16 {
        return Err(Error::Format("The reference picture is too small.".into()));
    }
    let scan = linear.downscale(WORK_SIDE);
    let (ref_lab, own_profile) = reference.lab()?;
    let ref_l = Plane {
        w: reference.width,
        h: reference.height,
        v: ref_lab.iter().map(|p| p.map(|v| v as f32)).collect(),
    };
    let scan_l = Plane {
        w: scan.width,
        h: scan.height,
        v: scan
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| srgb_lab(start.develop_pixel(p.map(f32::from), gray)))
            .collect(),
    };
    let (reg, xf, margin) = register(&scan_l, &ref_l)?;
    let mut warnings = Vec::new();
    if reg.score < WARN_SCORE {
        warnings.push(format!(
            "The reference lines up only loosely (score {:.2}); check that it is the same frame.",
            reg.score
        ));
    }
    if margin < 0.03 {
        warnings.push(
            "Another placement of the reference scores almost as well; check the result.".into(),
        );
    }
    if !own_profile {
        warnings.push(if reference.icc.is_some() {
            "The reference's color profile could not be read; it was taken as sRGB.".into()
        } else {
            "The reference has no color profile; it was taken as sRGB.".into()
        });
    }
    let samples = correspondences(&scan, reference, &ref_lab, &ref_l, &xf);
    if samples.len() < 200 {
        return Err(Error::Format(
            "Too little of the reference overlaps usable picture on the scan.".into(),
        ));
    }
    let model = Model::new(start, gray);
    let x0 = model.start();
    let (x, _) = model.solve(&samples, x0.clone())?;
    let before = model.quality(&samples, &x0)?;
    let after = model.quality(&samples, &x)?;
    for (k, v) in model.kinds.iter().zip(&x) {
        let (lo, hi) = k.bounds();
        // No crosstalk correction is a normal result, not a limit.
        let at_lo = (*v - lo).abs() < 1e-4 && *k != Kind::Crosstalk;
        if at_lo || (*v - hi).abs() < 1e-4 {
            warnings.push(format!("{} reached the end of its range.", k.label()));
        }
    }
    if after.mean > 8.0 {
        warnings.push(format!(
            "Large differences remain (mean Delta E {:.1}): the reference has edits or a \
             rendering the engine cannot express. Treat the match as a starting point.",
            after.mean
        ));
    }
    Ok(Match {
        params: model.params(&x),
        registration: reg,
        placement: Placement {
            xf,
            reference: (ref_l.w, ref_l.h),
            scan: (scan_l.w, scan_l.h),
        },
        before,
        after,
        samples: samples.len(),
        warnings,
    })
}

/// CIE Lab (D65 white) of an encoded sRGB pixel (0..1): close enough for registration, which
/// only correlates.
fn srgb_lab(rgb: [f32; 3]) -> [f32; 3] {
    let l = rgb.map(|v| icc::Tone::Srgb.to_linear(f64::from(v)));
    let xyz = [
        (0.4124 * l[0] + 0.3576 * l[1] + 0.1805 * l[2]) / 0.9505,
        0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2],
        (0.0193 * l[0] + 0.1192 * l[1] + 0.9505 * l[2]) / 1.089,
    ];
    let f = xyz.map(|t| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    });
    [
        (116.0 * f[1] - 16.0) as f32,
        (500.0 * (f[0] - f[1])) as f32,
        (200.0 * (f[1] - f[2])) as f32,
    ]
}

/// Channels of a working picture's pixel: L*, a*, b* for registration, linear R, G, B for the fit.
const CH: usize = 3;

type Px = [f32; CH];

/// A working picture.
#[derive(Clone, Debug)]
struct Plane {
    w: usize,
    h: usize,
    v: Vec<Px>,
}

impl Plane {
    fn half(&self) -> Plane {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        let mut v = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let at = |xx: usize, yy: usize| {
                    self.v[(2 * y + yy).min(self.h - 1) * self.w + (2 * x + xx).min(self.w - 1)]
                };
                let q = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                v.push(std::array::from_fn(|c| {
                    q.iter().map(|p| p[c]).sum::<f32>() / 4.0
                }));
            }
        }
        Plane { w, h, v }
    }

    /// Bilinear value at continuous coordinates (pixel centers at i + 0.5); None outside.
    fn sample(&self, x: f32, y: f32) -> Option<Px> {
        if !(x >= 0.0 && y >= 0.0 && x <= self.w as f32 && y <= self.h as f32) {
            return None;
        }
        let (u, v) = ((x - 0.5).max(0.0), (y - 0.5).max(0.0));
        let (x0, y0) = ((u as usize).min(self.w - 1), (v as usize).min(self.h - 1));
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (u - x0 as f32, v - y0 as f32);
        let at = |x: usize, y: usize| self.v[y * self.w + x];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        Some(std::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bottom = c[k] + (d[k] - c[k]) * fx;
            top + (bottom - top) * fy
        }))
    }
}

/// Halvings down to `side` on the long side (level 0 is the plane itself).
fn pyramid(p: &Plane, side: usize) -> Vec<Plane> {
    let mut out = vec![p.clone()];
    while out
        .last()
        .is_some_and(|l| l.w.max(l.h) > side && l.w > 1 && l.h > 1)
    {
        let next = out.last().unwrap().half();
        out.push(next);
    }
    out
}

/// The eight quarter turns and mirrorings as 2x2 matrices (rows), reference to scan, image
/// coordinates (y down): `D = F^m * R^q`, R a quarter turn clockwise, F a left-right flip.
fn dihedral(k: usize) -> [[f32; 2]; 2] {
    let mut m = [[1.0, 0.0], [0.0, 1.0]];
    for _ in 0..k % 4 {
        // R90 * m, R90 = [[0, -1], [1, 0]].
        m = [[-m[1][0], -m[1][1]], [m[0][0], m[0][1]]];
    }
    if k >= 4 {
        m[0] = [-m[0][0], -m[0][1]];
    }
    m
}

/// A similarity transform from reference to scan level-0 coordinates: `p = c + s R(a) D (q -
/// rc)`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Xform {
    d: usize,
    s: f32,
    angle: f32,
    c: (f32, f32),
    rc: (f32, f32),
}

impl Xform {
    fn matrix(&self) -> [[f32; 2]; 2] {
        let d = dihedral(self.d);
        let (sn, cs) = self.angle.to_radians().sin_cos();
        let r = [[cs * self.s, -sn * self.s], [sn * self.s, cs * self.s]];
        [
            [
                r[0][0] * d[0][0] + r[0][1] * d[1][0],
                r[0][0] * d[0][1] + r[0][1] * d[1][1],
            ],
            [
                r[1][0] * d[0][0] + r[1][1] * d[1][0],
                r[1][0] * d[0][1] + r[1][1] * d[1][1],
            ],
        ]
    }

    /// The reference point that lands on scan point `p`: `q = rc + D^T R(-a) (p - c) / s`.
    fn back(&self, p: (f32, f32)) -> (f32, f32) {
        let d = dihedral(self.d);
        let (sn, cs) = (-self.angle).to_radians().sin_cos();
        let (x, y) = (p.0 - self.c.0, p.1 - self.c.1);
        let r = ((cs * x - sn * y) / self.s, (sn * x + cs * y) / self.s);
        (
            self.rc.0 + d[0][0] * r.0 + d[1][0] * r.1,
            self.rc.1 + d[0][1] * r.0 + d[1][1] * r.1,
        )
    }

    fn apply(m: &[[f32; 2]; 2], xf: &Xform, q: (f32, f32)) -> (f32, f32) {
        let (dx, dy) = (q.0 - xf.rc.0, q.1 - xf.rc.1);
        (
            xf.c.0 + m[0][0] * dx + m[0][1] * dy,
            xf.c.1 + m[1][0] * dx + m[1][1] * dy,
        )
    }
}

/// Sums for a normalized cross-correlation of paired pixels, per channel.
#[derive(Clone, Copy, Default)]
struct Sums {
    n: f64,
    a: [f64; CH],
    b: [f64; CH],
    aa: [f64; CH],
    bb: [f64; CH],
    ab: [f64; CH],
}

impl Sums {
    fn add(&mut self, a: Px, b: Px) {
        self.n += 1.0;
        for c in 0..CH {
            let (a, b) = (f64::from(a[c]), f64::from(b[c]));
            self.a[c] += a;
            self.b[c] += b;
            self.aa[c] += a * a;
            self.bb[c] += b * b;
            self.ab[c] += a * b;
        }
    }

    /// The channels' correlations averaged with weights `w` (lightness first). Channels that
    /// are flat on either side (they correlate with anything) are left out; None when lightness
    /// is.
    fn score(&self, w: Px) -> Option<f32> {
        let n = self.n;
        let (mut sum, mut weight) = (0.0f64, 0.0f64);
        for c in 0..CH {
            let va = self.aa[c] - self.a[c] * self.a[c] / n;
            let vb = self.bb[c] - self.b[c] * self.b[c] / n;
            if va <= n || vb <= n || w[c] <= 0.0 {
                if c == 0 {
                    return None;
                }
                continue;
            }
            let r = (self.ab[c] - self.a[c] * self.b[c] / n) / (va * vb).sqrt();
            sum += f64::from(w[c]) * r;
            weight += f64::from(w[c]);
        }
        Some((sum / weight) as f32)
    }
}

/// Scores a placement on pyramid level `k` of the reference (scan level chosen to match):
/// normalized cross-correlation over the reference pixels that land on the scan, None when too
/// little overlaps.
fn score(scan: &[Plane], refp: &[Plane], w: Px, xf: &Xform, k: usize) -> Option<f32> {
    let r = &refp[k.min(refp.len() - 1)];
    let (fx, fy) = (refp[0].w as f32 / r.w as f32, refp[0].h as f32 / r.h as f32);
    // The scan level whose pixels are about the size of a reference pixel on it.
    let ks = ((xf.s * fx).max(1.0).log2().round() as usize).min(scan.len() - 1);
    let sp = &scan[ks];
    let (gx, gy) = (
        scan[0].w as f32 / sp.w as f32,
        scan[0].h as f32 / sp.h as f32,
    );
    let total = r.w * r.h;
    let stride = ((total as f32 / 12_000.0).sqrt().ceil() as usize).max(1);
    let m = xf.matrix();
    let mut sums = Sums::default();
    let mut tried = 0usize;
    for y in (0..r.h).step_by(stride) {
        for x in (0..r.w).step_by(stride) {
            tried += 1;
            let q = ((x as f32 + 0.5) * fx, (y as f32 + 0.5) * fy);
            let p = Xform::apply(&m, xf, q);
            let Some(b) = sp.sample(p.0 / gx, p.1 / gy) else {
                continue;
            };
            sums.add(r.v[y * r.w + x], b);
        }
    }
    let n = sums.n;
    // Enough overlap: most of the reference on the scan, or most of the scan under it.
    let on_ref = n / tried.max(1) as f64;
    let scan_area = (scan[0].w * scan[0].h) as f64;
    let px_area = f64::from(xf.s * xf.s * fx * fy) * (stride * stride) as f64;
    let on_scan = n * px_area / scan_area;
    if on_ref.max(on_scan) < 0.6 || n < 50.0 {
        return None;
    }
    sums.score(w)
}

#[derive(Clone, Copy, Debug)]
struct Cand {
    xf: Xform,
    score: f32,
}

/// The coarse search for one orientation: every scale, every shift of the reference's box over
/// the coarsest scan level. Returns the best few, apart from each other.
fn coarse(scan: &[Plane], refp: &[Plane], w: Px, d: usize) -> Vec<Cand> {
    let ks = scan
        .iter()
        .position(|p| p.w.max(p.h) <= COARSE_SIDE)
        .unwrap_or(scan.len() - 1);
    let sp = &scan[ks];
    let (gx, gy) = (
        scan[0].w as f32 / sp.w as f32,
        scan[0].h as f32 / sp.h as f32,
    );
    let swap = d % 2 == 1;
    let (rw, rh) = if swap {
        (refp[0].h as f32, refp[0].w as f32)
    } else {
        (refp[0].w as f32, refp[0].h as f32)
    };
    let rc = (refp[0].w as f32 / 2.0, refp[0].h as f32 / 2.0);
    let fit = (scan[0].w as f32 / rw).min(scan[0].h as f32 / rh);
    let dm = dihedral(d);
    let mut found: Vec<Cand> = Vec::new();
    let mut s = fit * MIN_FIT;
    while s <= fit * MAX_FIT {
        // The reference's box on the coarse scan level.
        let (tw, th) = (
            (s * rw / gx).round() as usize,
            (s * rh / gy).round() as usize,
        );
        if tw < 8 || th < 8 {
            s *= 1.06;
            continue;
        }
        // Reference level with pixels about the size of the template's.
        let kr = ((gx / s).max(1.0).log2().floor() as usize).min(refp.len() - 1);
        let rp = &refp[kr];
        let (hx, hy) = (
            refp[0].w as f32 / rp.w as f32,
            refp[0].h as f32 / rp.h as f32,
        );
        let mut t = vec![[0.0f32; CH]; tw * th];
        for v in 0..th {
            for u in 0..tw {
                // Scan offset from the box's center, then back through D^T / s.
                let p = (
                    ((u as f32 + 0.5) - tw as f32 / 2.0) * gx / s,
                    ((v as f32 + 0.5) - th as f32 / 2.0) * gy / s,
                );
                let q = (
                    rc.0 + dm[0][0] * p.0 + dm[1][0] * p.1,
                    rc.1 + dm[0][1] * p.0 + dm[1][1] * p.1,
                );
                t[v * tw + u] = rp
                    .sample(q.0 / hx, q.1 / hy)
                    .unwrap_or_else(|| rp.v[rp.v.len() / 2]);
            }
        }
        let (sw, sh) = (sp.w as i64, sp.h as i64);
        let (twi, thi) = (tw as i64, th as i64);
        let need = 0.7 * (twi * thi).min(sw * sh) as f64;
        let mut best: Option<Cand> = None;
        for oy in -thi + 1..sh {
            let (y0, y1) = (oy.max(0), (oy + thi).min(sh));
            for ox in -twi + 1..sw {
                let (x0, x1) = (ox.max(0), (ox + twi).min(sw));
                let area = ((x1 - x0) * (y1 - y0)) as f64;
                if area < need {
                    continue;
                }
                let mut sums = Sums::default();
                for y in y0..y1 {
                    let srow = &sp.v[(y * sw) as usize..];
                    let trow = &t[((y - oy) * twi) as usize..];
                    for x in x0..x1 {
                        sums.add(trow[(x - ox) as usize], srow[x as usize]);
                    }
                }
                let Some(score) = sums.score(w) else {
                    continue;
                };
                if best.is_none_or(|b| score > b.score) {
                    let c = (
                        (ox as f32 + tw as f32 / 2.0) * gx,
                        (oy as f32 + th as f32 / 2.0) * gy,
                    );
                    best = Some(Cand {
                        xf: Xform {
                            d,
                            s,
                            angle: 0.0,
                            c,
                            rc,
                        },
                        score,
                    });
                }
            }
        }
        found.extend(best);
        s *= 1.06;
    }
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    keep_apart(found, 3, scan[0].w.max(scan[0].h) as f32 * 0.1)
}

/// The best `n` candidates, skipping any within `dist` (and 15 % in scale) of a better one.
fn keep_apart(sorted: Vec<Cand>, n: usize, dist: f32) -> Vec<Cand> {
    let mut out: Vec<Cand> = Vec::new();
    for c in sorted {
        let near = out.iter().any(|o| {
            o.xf.d == c.xf.d
                && (o.xf.c.0 - c.xf.c.0).hypot(o.xf.c.1 - c.xf.c.1) < dist
                && (o.xf.s / c.xf.s).ln().abs() < 0.15
        });
        if !near {
            out.push(c);
        }
        if out.len() == n {
            break;
        }
    }
    out
}

/// Pattern search on scale, angle and position from `c`, level by level down to 0.
fn refine(scan: &[Plane], refp: &[Plane], w: Px, c: Cand, from: usize, scales: (f32, f32)) -> Cand {
    let mut best = c;
    for k in (0..=from).rev() {
        best.score = score(scan, refp, w, &best.xf, k).unwrap_or(-1.0);
        let px = (1u32 << k) as f32;
        let mut steps = [0.03f32, 1.0, 1.5 * px, 1.5 * px];
        for _ in 0..40 {
            let mut moved = false;
            for (i, step) in steps.iter().enumerate() {
                for sign in [-1.0f32, 1.0] {
                    let mut xf = best.xf;
                    match i {
                        0 => xf.s = (xf.s * (1.0 + sign * step)).clamp(scales.0, scales.1),
                        1 => xf.angle = (xf.angle + sign * step).clamp(-MAX_ANGLE, MAX_ANGLE),
                        2 => xf.c.0 += sign * step,
                        _ => xf.c.1 += sign * step,
                    }
                    if let Some(s) = score(scan, refp, w, &xf, k)
                        && s > best.score + 1e-5
                    {
                        best = Cand { xf, score: s };
                        moved = true;
                    }
                }
            }
            if !moved {
                for s in &mut steps {
                    *s /= 2.0;
                }
                if steps[2] < 0.2 * px {
                    break;
                }
            }
        }
    }
    best
}

/// Finds the reference on the scan, both in Lab. Lightness always counts; a* and b* count as
/// far as the reference has color (so a reference with its own white balance still lines up,
/// and color tells apart placements lightness alone cannot). Returns the registration, its
/// transform, and the margin of the best score over the best placement elsewhere.
fn register(scan_l: &Plane, ref_l: &Plane) -> Result<(Registration, Xform, f32)> {
    let scan = pyramid(scan_l, 8);
    let refp = pyramid(ref_l, 8);
    let n = ref_l.v.len().max(1) as f32;
    let w: Px = std::array::from_fn(|c| {
        if c == 0 {
            return 1.0;
        }
        let mean = ref_l.v.iter().map(|p| p[c]).sum::<f32>() / n;
        let var = ref_l.v.iter().map(|p| (p[c] - mean).powi(2)).sum::<f32>() / n;
        (var.sqrt() / 10.0).min(1.0)
    });
    let mut cands: Vec<Cand> = flexdrum_pool::map(0..8, |d| coarse(&scan, &refp, w, d))
        .into_iter()
        .flatten()
        .collect();
    cands.sort_by(|a, b| b.score.total_cmp(&a.score));
    let cands: Vec<Cand> = cands.into_iter().take(8).collect();
    // Scales the coarse search covers, for either orientation: refining stays within them.
    let (rw, rh) = (ref_l.w as f32, ref_l.h as f32);
    let fit = (scan_l.w as f32 / rw.max(rh)).min(scan_l.h as f32 / rw.max(rh));
    let fit_max = (scan_l.w as f32 / rw.min(rh)).max(scan_l.h as f32 / rw.min(rh));
    let scales = (fit * MIN_FIT, fit_max * MAX_FIT);
    // The level of the reference pyramid near the coarse scan's level.
    let from = refp
        .iter()
        .position(|p| p.w.max(p.h) <= COARSE_SIDE * 2)
        .unwrap_or(refp.len() - 1)
        .min(2);
    let mut refined: Vec<Cand> =
        flexdrum_pool::map(&cands, |&c| refine(&scan, &refp, w, c, from, scales));
    refined.sort_by(|a, b| b.score.total_cmp(&a.score));
    let Some(best) = refined.first().copied() else {
        return Err(Error::Format(
            "The reference could not be placed on the scan.".into(),
        ));
    };
    // Pinned at the end of the fine rotation: a placement forced onto the wrong picture.
    let pinned = best.xf.angle.abs() >= MAX_ANGLE - 0.01;
    let coverage = covered(&best.xf, (ref_l.w, ref_l.h), (scan_l.w, scan_l.h));
    if best.score < MIN_SCORE || pinned || coverage < MIN_COVERAGE {
        let why = if pinned {
            "it only fits tilted further than a scan or print would be".to_string()
        } else if coverage < MIN_COVERAGE {
            format!(
                "it only fits a patch of {:.0} % of the scan; it should show most of the frame",
                coverage * 100.0
            )
        } else {
            format!("best score {:.2}, {MIN_SCORE} needed", best.score)
        };
        return Err(Error::Format(format!(
            "The reference does not line up with this scan ({why}). Is it the same frame?"
        )));
    }
    let size = scan_l.w.max(scan_l.h) as f32;
    let other = refined
        .iter()
        .skip(1)
        .find(|c| {
            c.xf.d != best.xf.d
                || (c.xf.c.0 - best.xf.c.0).hypot(c.xf.c.1 - best.xf.c.1) > size * 0.05
        })
        .map_or(-1.0, |c| c.score);
    let xf = best.xf;
    let reg = Registration {
        quarter_turns: (xf.d % 4) as u8,
        mirrored: xf.d >= 4,
        angle_deg: xf.angle,
        center: (xf.c.0 / scan_l.w as f32, xf.c.1 / scan_l.h as f32),
        coverage,
        score: best.score,
    };
    Ok((reg, xf, best.score - other))
}

/// Share of a `scan` (w, h) the reference (w, h) placed by `xf` covers: points on a grid over
/// the scan, mapped back onto the reference, that land inside it.
fn covered(xf: &Xform, reference: (usize, usize), scan: (usize, usize)) -> f32 {
    let (rw, rh) = (reference.0 as f32, reference.1 as f32);
    const N: usize = 200;
    let mut inside = 0usize;
    for j in 0..N {
        for i in 0..N {
            let q = xf.back((
                (i as f32 + 0.5) / N as f32 * scan.0 as f32,
                (j as f32 + 0.5) / N as f32 * scan.1 as f32,
            ));
            if (0.0..=rw).contains(&q.0) && (0.0..=rh).contains(&q.1) {
                inside += 1;
            }
        }
    }
    inside as f32 / (N * N) as f32
}

/// A scan pixel (linear, 14-bit scale) and the reference's Lab at the same place.
#[derive(Clone, Copy, Debug)]
struct Sample {
    linear: [f32; 3],
    lab: [f64; 3],
}

/// The pixels the fit compares: on a grid over the reference, away from its border, not
/// clipped, not on strong edges, landing on picture (not open light or the holder) on the scan.
fn correspondences(
    scan: &Image,
    reference: &Reference,
    ref_lab: &[[f64; 3]],
    ref_l: &Plane,
    xf: &Xform,
) -> Vec<Sample> {
    let (w, h) = (reference.width, reference.height);
    // Linear scan planes, and their halvings for references that cover many scan pixels each.
    let planes = pyramid(
        &Plane {
            w: scan.width,
            h: scan.height,
            v: scan
                .data
                .as_chunks::<3>()
                .0
                .iter()
                .map(|px| px.map(f32::from))
                .collect(),
        },
        16,
    );
    let ks = (xf.s.max(1.0).log2().round() as usize).min(planes.len() - 1);
    let (gx, gy) = (
        scan.width as f32 / planes[ks].w as f32,
        scan.height as f32 / planes[ks].h as f32,
    );
    // Edge strength of the reference's lightness: the strongest fifth is left out.
    let grad = |x: usize, y: usize| {
        let at = |x: usize, y: usize| ref_l.v[y.min(h - 1) * w + x.min(w - 1)][0];
        let gx = at(x + 1, y) - at(x.saturating_sub(1), y);
        let gy = at(x, y + 1) - at(x, y.saturating_sub(1));
        gx.hypot(gy)
    };
    let g: Vec<f32> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| grad(x, y))
        .collect();
    let mut sorted = g.clone();
    sorted.sort_by(f32::total_cmp);
    let edge = sorted[(sorted.len() * 4 / 5).min(sorted.len() - 1)].max(1.0);
    let stride = (((w * h) as f32 / FIT_SAMPLES as f32).sqrt().ceil() as usize).max(1);
    let (mx, my) = ((w / 30).max(1), (h / 30).max(1));
    let m = xf.matrix();
    let mut out = Vec::new();
    for y in (my..h - my).step_by(stride) {
        for x in (mx..w - mx).step_by(stride) {
            let i = y * w + x;
            if g[i] > edge {
                continue;
            }
            let rgb = reference.rgb[i];
            if rgb.iter().any(|&v| !(0.01..=0.99).contains(&v)) {
                continue;
            }
            let p = Xform::apply(&m, xf, (x as f32 + 0.5, y as f32 + 0.5));
            let Some(lin) = planes[ks].sample(p.0 / gx, p.1 / gy) else {
                continue;
            };
            // Open light around the film, or the holder's mask.
            if lin.iter().all(|&v| v > 15_500.0) || lin.iter().all(|&v| v < 30.0) {
                continue;
            }
            out.push(Sample {
                linear: lin,
                lab: ref_lab[i],
            });
        }
    }
    out
}

/// A fitted quantity.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Exposure,
    BalanceRed,
    BalanceBlue,
    Contrast,
    /// A channel's density range, relative to the start.
    Range(usize),
    Crosstalk,
}

impl Kind {
    fn bounds(self) -> (f32, f32) {
        match self {
            Kind::Exposure => (-2.0, 2.0),
            Kind::BalanceRed | Kind::BalanceBlue => (-0.3, 0.3),
            Kind::Contrast => (0.4, 2.5),
            Kind::Range(_) => (0.6, 1.6),
            Kind::Crosstalk => (0.0, MAX_CROSSTALK),
        }
    }

    /// Step for the numeric derivative.
    fn step(self) -> f32 {
        match self {
            Kind::Exposure => 0.01,
            Kind::BalanceRed | Kind::BalanceBlue => 0.002,
            Kind::Contrast => 0.01,
            Kind::Range(_) => 0.005,
            Kind::Crosstalk => 0.01,
        }
    }

    /// How far the value usually moves: the scale of the pull toward the start.
    fn spread(self) -> f32 {
        match self {
            Kind::Exposure => 2.0,
            Kind::BalanceRed | Kind::BalanceBlue => 0.3,
            Kind::Contrast => 2.0,
            Kind::Range(_) => 0.5,
            Kind::Crosstalk => 1.0,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Kind::Exposure => "Exposure",
            Kind::BalanceRed => "Cyan / Red",
            Kind::BalanceBlue => "Yellow / Blue",
            Kind::Contrast => "Contrast",
            Kind::Range(0) => "The red density range",
            Kind::Range(1) => "The green density range",
            Kind::Range(_) => "The blue density range",
            Kind::Crosstalk => "Crosstalk",
        }
    }
}

/// The parameters a fit moves, around a starting set.
struct Model {
    start: NegativeParams,
    gray: Option<GrayMix>,
    kinds: Vec<Kind>,
    srgb: std::sync::Arc<[u8]>,
}

impl Model {
    fn new(start: &NegativeParams, gray: Option<GrayMix>) -> Model {
        let print = matches!(start.output, NegOutput::Print { .. });
        let tone = if print {
            Kind::Contrast
        } else {
            Kind::Range(1)
        };
        let kinds = if gray.is_some() {
            vec![Kind::Exposure, tone]
        } else {
            vec![
                Kind::Exposure,
                Kind::BalanceRed,
                Kind::BalanceBlue,
                tone,
                Kind::Range(0),
                Kind::Range(2),
                Kind::Crosstalk,
            ]
        };
        Model {
            start: start.clone(),
            gray,
            kinds,
            srgb: icc::output_profile(OutputSpace::Srgb).expect("the sRGB profile builds"),
        }
    }

    fn start(&self) -> Vec<f32> {
        let p = &self.start;
        self.kinds
            .iter()
            .map(|k| {
                let v = match k {
                    Kind::Exposure => p.exposure,
                    Kind::BalanceRed => p.balance[0],
                    Kind::BalanceBlue => p.balance[2],
                    Kind::Contrast => match p.output {
                        NegOutput::Print { contrast } => contrast,
                        NegOutput::Flat => 1.0,
                    },
                    Kind::Range(_) => 1.0,
                    Kind::Crosstalk => p.crosstalk,
                };
                let (lo, hi) = k.bounds();
                v.clamp(lo, hi)
            })
            .collect()
    }

    fn params(&self, x: &[f32]) -> NegativeParams {
        let mut p = self.start.clone();
        for (k, &v) in self.kinds.iter().zip(x) {
            match k {
                Kind::Exposure => p.exposure = v,
                Kind::BalanceRed => p.balance[0] = v,
                Kind::BalanceBlue => p.balance[2] = v,
                Kind::Contrast => p.output = NegOutput::Print { contrast: v },
                Kind::Range(c) => {
                    p.d_max[*c] = p.d_min[*c] + (self.start.d_max[*c] - self.start.d_min[*c]) * v;
                }
                Kind::Crosstalk => p.crosstalk = v,
            }
        }
        p
    }

    /// Lab of every sample's render with parameters `x`.
    fn render(&self, samples: &[Sample], x: &[f32]) -> Result<Vec<[f64; 3]>> {
        let p = self.params(x);
        let rgb: Vec<[f64; 3]> = samples
            .iter()
            .map(|s| p.develop_pixel(s.linear, self.gray).map(f64::from))
            .collect();
        icc::lab(&self.srgb, &rgb)
    }

    /// Per-sample differences: Lab, or lightness only for gray.
    fn diffs(&self, samples: &[Sample], x: &[f32]) -> Result<Vec<[f64; 3]>> {
        let lab = self.render(samples, x)?;
        let gray = self.gray.is_some();
        Ok(lab
            .iter()
            .zip(samples)
            .map(|(m, s)| {
                let mut d: [f64; 3] = std::array::from_fn(|c| m[c] - s.lab[c]);
                if gray {
                    d[1] = 0.0;
                    d[2] = 0.0;
                }
                d
            })
            .collect())
    }

    fn quality(&self, samples: &[Sample], x: &[f32]) -> Result<Quality> {
        let mut de: Vec<f32> = self
            .diffs(samples, x)?
            .iter()
            .map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() as f32)
            .collect();
        de.sort_by(f32::total_cmp);
        let mean = de.iter().sum::<f32>() / de.len().max(1) as f32;
        let p90 = de.get(de.len() * 9 / 10).copied().unwrap_or(0.0);
        Ok(Quality { mean, p90 })
    }

    /// Weighted residuals: each sample's Lab difference times the square root of its weight,
    /// then a weak pull of every value toward its start, so what the picture does not show (no
    /// saturated colors: crosstalk) stays where the user had it.
    fn residuals(&self, samples: &[Sample], w: &[f64], x: &[f32]) -> Result<Vec<f64>> {
        let mut r: Vec<f64> = self
            .diffs(samples, x)?
            .iter()
            .zip(w)
            .flat_map(|(d, w)| {
                let k = w.sqrt();
                d.map(|v| v * k)
            })
            .collect();
        let pull = PRIOR * (samples.len() as f64).sqrt();
        let x0 = self.start();
        for ((k, v), v0) in self.kinds.iter().zip(x).zip(x0) {
            r.push(pull * f64::from(v - v0) / f64::from(k.spread()));
        }
        Ok(r)
    }

    fn clamp(&self, x: &mut [f32]) {
        for (k, v) in self.kinds.iter().zip(x.iter_mut()) {
            let (lo, hi) = k.bounds();
            *v = v.clamp(lo, hi);
        }
    }

    /// Levenberg-Marquardt within the bounds, reweighted a few times with a Cauchy loss of
    /// shrinking scale so outliers (dust, retouching, clipped or edited areas) weigh less.
    fn solve(&self, samples: &[Sample], mut x: Vec<f32>) -> Result<(Vec<f32>, f64)> {
        let n = self.kinds.len();
        let mut cost = f64::MAX;
        for scale in [20.0f64, 8.0, 4.0] {
            let w: Vec<f64> = self
                .diffs(samples, &x)?
                .iter()
                .map(|d| {
                    let e2 = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) / (scale * scale);
                    1.0 / (1.0 + e2)
                })
                .collect();
            let mut r = self.residuals(samples, &w, &x)?;
            cost = r.iter().map(|v| v * v).sum();
            let mut lambda = 1e-3f64;
            for _ in 0..30 {
                // Forward differences.
                let mut jac: Vec<Vec<f64>> = Vec::with_capacity(n);
                for (j, k) in self.kinds.iter().enumerate() {
                    let mut xp = x.clone();
                    let (_, hi) = k.bounds();
                    let h = if x[j] + k.step() > hi {
                        -k.step()
                    } else {
                        k.step()
                    };
                    xp[j] += h;
                    let rp = self.residuals(samples, &w, &xp)?;
                    jac.push(
                        rp.iter()
                            .zip(&r)
                            .map(|(a, b)| (a - b) / f64::from(h))
                            .collect(),
                    );
                }
                let mut a = vec![vec![0.0f64; n]; n];
                let mut g = vec![0.0f64; n];
                for i in 0..n {
                    for j in i..n {
                        let v: f64 = jac[i].iter().zip(&jac[j]).map(|(p, q)| p * q).sum();
                        a[i][j] = v;
                        a[j][i] = v;
                    }
                    g[i] = jac[i].iter().zip(&r).map(|(p, q)| p * q).sum();
                }
                let mut stepped = false;
                while lambda < 1e8 {
                    let mut m = a.clone();
                    for (i, row) in m.iter_mut().enumerate() {
                        row[i] += lambda * a[i][i].max(1e-9);
                    }
                    let Some(delta) = solve_linear(m, g.iter().map(|v| -v).collect()) else {
                        lambda *= 10.0;
                        continue;
                    };
                    let mut xn: Vec<f32> =
                        x.iter().zip(&delta).map(|(v, d)| v + *d as f32).collect();
                    self.clamp(&mut xn);
                    let rn = self.residuals(samples, &w, &xn)?;
                    let cn: f64 = rn.iter().map(|v| v * v).sum();
                    if cn < cost {
                        let gain = (cost - cn) / cost.max(1e-12);
                        x = xn;
                        r = rn;
                        cost = cn;
                        lambda = (lambda / 3.0).max(1e-7);
                        stepped = gain > 1e-7;
                        break;
                    }
                    lambda *= 4.0;
                }
                if !stepped {
                    break;
                }
            }
        }
        Ok((x, cost))
    }
}

/// Solves `a x = b` by Gaussian elimination with partial pivoting; None when singular.
fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let piv = (col..n).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for row in col + 1..n {
            let f = a[row][col] / a[col][col];
            for k in col..n {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|k| a[i][k] * x[k]).sum();
        x[i] = (b[i] - s) / a[i][i];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dihedral_matrices_are_the_eight_symmetries() {
        let mut seen = Vec::new();
        for k in 0..8 {
            let m = dihedral(k);
            let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
            assert_eq!(det, if k < 4 { 1.0 } else { -1.0 }, "{k} {m:?}");
            assert!(!seen.contains(&m), "{k} repeats");
            seen.push(m);
        }
        // A quarter turn clockwise takes "right" to "down" (y down).
        let m = dihedral(1);
        assert_eq!((m[0][0], m[1][0]), (0.0, 1.0));
    }

    #[test]
    fn coverage_counts_only_the_overlap() {
        let xf = |d: usize, s: f32, angle: f32, c: (f32, f32)| Xform {
            d,
            s,
            angle,
            c,
            rc: (100.0, 50.0),
        };
        // A 200 x 100 reference on a 400 x 300 scan.
        let (r, sc) = ((200, 100), (400, 300));
        // Doubled and centered: 400 x 200 of 400 x 300.
        let a = covered(&xf(0, 2.0, 0.0, (200.0, 150.0)), r, sc);
        assert!((a - 2.0 / 3.0).abs() < 0.01, "{a}");
        // Larger than the scan, also turned and tilted: all of it, never more.
        for d in [0, 1, 5] {
            let a = covered(&xf(d, 5.0, 3.0, (200.0, 150.0)), r, sc);
            assert_eq!(a, 1.0, "{d}");
        }
        // Half of it past the right edge.
        let a = covered(&xf(0, 1.0, 0.0, (400.0, 150.0)), r, sc);
        assert!((a - 100.0 * 100.0 / 120_000.0).abs() < 0.01, "{a}");
        // Turned a quarter: 100 x 200 of the scan.
        let a = covered(&xf(1, 1.0, 0.0, (200.0, 150.0)), r, sc);
        assert!((a - 20_000.0 / 120_000.0).abs() < 0.01, "{a}");
    }

    #[test]
    fn linear_solver_solves() {
        let x = solve_linear(
            vec![
                vec![2.0, 1.0, 0.0],
                vec![1.0, 3.0, 1.0],
                vec![0.0, 1.0, 4.0],
            ],
            vec![3.0, 5.0, 5.0],
        )
        .unwrap();
        for v in x {
            assert!((v - 1.0).abs() < 1e-9);
        }
    }

    /// A textured plane: blobs and gradients, so placements are unambiguous.
    fn texture(w: usize, h: usize) -> Plane {
        let mut v = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (u, t) = (x as f32 / w as f32, y as f32 / h as f32);
                let mut b = 30.0 + 30.0 * u + 10.0 * (t * 9.0).sin();
                for (i, (px, py)) in [(0.2, 0.3), (0.7, 0.2), (0.5, 0.7), (0.85, 0.8)]
                    .iter()
                    .enumerate()
                {
                    let d2 = (u - px).powi(2) + (t - py).powi(2);
                    b += (20.0 + 8.0 * i as f32) * (-d2 / 0.006).exp();
                }
                v.push([b, 0.0, 0.0]);
            }
        }
        Plane { w, h, v }
    }

    /// The reference as a placement of `scan` would show it: each reference pixel looked up on
    /// the scan through `xf`.
    fn view(scan: &Plane, xf: &Xform, w: usize, h: usize) -> Plane {
        let m = xf.matrix();
        let mut v = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let p = Xform::apply(&m, xf, (x as f32 + 0.5, y as f32 + 0.5));
                v.push(scan.sample(p.0, p.1).unwrap_or([0.0; CH]));
            }
        }
        Plane { w, h, v }
    }

    #[test]
    fn registration_finds_turned_cropped_and_scaled_references() {
        let scan = texture(400, 300);
        for (d, s, angle, (w, h)) in [
            (0, 1.0, 0.0, (300, 220)),
            (1, 0.8, 0.0, (300, 250)),
            (6, 1.3, 2.0, (180, 200)),
            (3, 0.5, -1.5, (500, 420)),
        ] {
            let truth = Xform {
                d,
                s,
                angle,
                c: (210.0, 140.0),
                rc: (w as f32 / 2.0, h as f32 / 2.0),
            };
            let r = view(&scan, &truth, w, h);
            let (reg, xf, _) = register(&scan, &r).unwrap();
            assert_eq!(xf.d, d, "{reg:?}");
            assert!((xf.s / s - 1.0).abs() < 0.02, "{xf:?}");
            assert!((xf.angle - angle).abs() < 0.5, "{xf:?}");
            assert!(
                (xf.c.0 - 210.0).abs() < 2.0 && (xf.c.1 - 140.0).abs() < 2.0,
                "{xf:?}"
            );
            assert!(reg.score > 0.95, "{reg:?}");
        }
    }

    #[test]
    fn registration_refuses_another_picture() {
        let scan = texture(400, 300);
        // Stripes and noise with nothing of the scan in it.
        let mut v = Vec::new();
        let mut seed = 7u32;
        for y in 0..200 {
            for x in 0..260 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let n = (seed >> 24) as f32 / 255.0;
                v.push([
                    40.0 + 20.0 * ((x as f32 * 0.3).sin() * (y as f32 * 0.05).cos()) + 10.0 * n,
                    0.0,
                    0.0,
                ]);
            }
        }
        let other = Plane { w: 260, h: 200, v };
        assert!(register(&scan, &other).is_err());
    }
}
