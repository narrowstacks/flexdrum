//! Densitometry on the linear scan: per-channel density `D = -log10(T)` at a point or over an
//! area, with readings the scanner cannot vouch for marked as bounds.
//!
//! Calibration maps open light (no film) to the white target, about 106 % of full scale on
//! FlexColor's default (17406 on the 0..16383 scale), then adds a pedestal of 35
//! (`docs/re/scan-flow.md` section 4.2). So the transmittance relative to open light is
//! `T = (v - 35) / white_target`. Anything at full scale is clipped: the film let through at
//! least that much light, so its density is at most the reading. At the dense end the dark noise
//! swamps the signal; past the noise limit a reading only says the film is at least that dense.
//!
//! These are scanner densities (the CCD's own RGB filters), not Status M or Status A: comparable
//! between frames on one scanner, not directly with a lab densitometer.
//!
//! [`DensityScale`] is the one definition of density every module uses; what differs between
//! callers is the reference (pedestal and open light) they measure against.

use serde::{Deserialize, Serialize};

use crate::image::Image;

/// Top of the 14-bit scale; a sample here is clipped.
pub const FULL_SCALE: u16 = 16383;
/// Added after the white gain (`scan-flow.md` section 4.2).
pub const PEDESTAL: f32 = 35.0;
/// FlexColor's white target for transmissive scans on the 848.
pub const WHITE_TARGET: f32 = 17406.0;
/// Dark noise of the owner's 848 (`3f-format.md` section 14), used when a scan has none.
pub const DARK_STD_DEV: f32 = 16.0;
/// A reading counts as noise-dominated once the signal is below this many dark std devs.
const NOISE_SIGMAS: f32 = 2.0;
/// The densest reading reported at all (a transmittance floor for the logarithm).
const D_CEILING: f32 = 5.0;

/// Density `D = -log10(T)` of a transmittance.
pub fn from_transmittance(t: f32) -> f32 {
    -t.log10()
}

/// First sample outside a dense prefix of the linear scale. Search with the
/// original density comparison to keep rounding at the threshold identical.
pub(crate) fn density_cutoff(dense: impl Fn(u16) -> bool) -> u32 {
    let (mut lo, mut hi) = (0, u32::from(u16::MAX) + 1);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if dense(mid as u16) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// The reference a linear value's transmittance is taken against:
/// `T = (v - pedestal) / white`, floored so the logarithm stays finite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DensityScale {
    pub pedestal: f32,
    /// What open light (no film) maps to.
    pub white: f32,
    /// The smallest transmittance reported.
    floor: f32,
}

impl DensityScale {
    /// The glossary's density: after the pedestal, relative to the 848's white target.
    pub fn scanner() -> DensityScale {
        DensityScale::with_white(WHITE_TARGET)
    }

    /// Scanner density for a scan calibrated to another white target.
    pub fn with_white(white: f32) -> DensityScale {
        DensityScale {
            pedestal: PEDESTAL,
            white,
            floor: 10f32.powf(-D_CEILING),
        }
    }

    /// Relative to full scale with no pedestal, floored at one level: the scale the Print and
    /// Flat engines, rebate sampling and dust detection are tuned on.
    pub const fn full_scale() -> DensityScale {
        let white = FULL_SCALE as f32;
        DensityScale {
            pedestal: 0.0,
            white,
            floor: 1.0 / white,
        }
    }

    /// Transmittance of a linear value (may be fractional, a mean).
    pub fn transmittance(&self, v: f32) -> f32 {
        ((v - self.pedestal) / self.white).max(self.floor)
    }

    /// Density of a linear value.
    pub fn density(&self, v: f32) -> f32 {
        from_transmittance(self.transmittance(v))
    }

    /// Density of a linear value over a film base given as a transmittance on this scale;
    /// never negative.
    pub fn net_density(&self, v: f32, base: f32) -> f32 {
        (base / self.transmittance(v).min(base)).log10()
    }

    /// [`Self::density`] of every 14-bit value, for hot loops.
    pub fn lut(&self) -> Vec<f32> {
        (0..=FULL_SCALE)
            .map(|v| self.density(f32::from(v)))
            .collect()
    }
}

/// How sure a reading is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bound {
    /// Within the measurable range.
    Exact,
    /// Some sampled values were at full scale: the true density is at most this.
    AtMost,
    /// Past the noise limit: the true density is at least about this.
    AtLeast,
}

/// One channel's density.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub d: f32,
    pub bound: Bound,
}

impl Reading {
    /// "0.42", "≤0.03" (clipped) or ">2.74" (noise limit).
    pub fn label(self) -> String {
        match self.bound {
            Bound::Exact => format!("{:.2}", self.d),
            Bound::AtMost => format!("≤{:.2}", self.d),
            Bound::AtLeast => format!(">{:.2}", self.d),
        }
    }

    /// The reading less `base` (net density over film base). A clipped base makes the
    /// difference uncertain in both directions, so only this reading's own bound is kept.
    pub fn minus(self, base: Reading) -> Reading {
        Reading {
            d: self.d - base.d,
            bound: self.bound,
        }
    }
}

/// Reads density with bounds for one scan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Densitometer {
    pub scale: DensityScale,
    /// Densities above this are noise-dominated.
    pub noise_limit: f32,
}

impl Default for Densitometer {
    fn default() -> Self {
        Densitometer::new(WHITE_TARGET, DARK_STD_DEV)
    }
}

impl Densitometer {
    /// `white_target` is what open light maps to; `dark_std_dev` the scanner's dark noise (both
    /// on the 0..16383 scale). Non-positive values fall back to the 848's.
    pub fn new(white_target: f32, dark_std_dev: f32) -> Densitometer {
        let white_target = if white_target > 0.0 {
            white_target
        } else {
            WHITE_TARGET
        };
        let noise = if dark_std_dev > 0.0 {
            dark_std_dev
        } else {
            DARK_STD_DEV
        };
        Densitometer {
            scale: DensityScale::with_white(white_target),
            noise_limit: (white_target / (NOISE_SIGMAS * noise)).log10(),
        }
    }

    /// Density for a linear value, without bounds.
    pub fn density(&self, v: f32) -> f32 {
        self.scale.density(v)
    }

    /// A reading for a mean linear value; `clipped` when any value that went into it was at
    /// full scale.
    pub fn read(&self, mean: f32, clipped: bool) -> Reading {
        let d = self.density(mean);
        if clipped {
            Reading {
                d,
                bound: Bound::AtMost,
            }
        } else if d > self.noise_limit {
            Reading {
                d: self.noise_limit,
                bound: Bound::AtLeast,
            }
        } else {
            Reading {
                d,
                bound: Bound::Exact,
            }
        }
    }

    /// Density of the box `2 * radius + 1` pixels across centered on pixel (x, y), cut to the
    /// image: the density of the mean transmittance, as an aperture densitometer measures.
    pub fn point(&self, image: &Image, x: usize, y: usize, radius: usize) -> [Reading; 3] {
        let rect = PixelRect::around(x, y, radius, image.width, image.height);
        let mut sum = [0u64; 3];
        let mut clipped = [false; 3];
        for yy in rect.y0..rect.y1 {
            let row = &image.row(yy)[rect.x0 * 3..rect.x1 * 3];
            for px in row.as_chunks::<3>().0 {
                for c in 0..3 {
                    sum[c] += u64::from(px[c]);
                    clipped[c] |= px[c] >= FULL_SCALE;
                }
            }
        }
        let n = rect.area().max(1) as f32;
        std::array::from_fn(|c| self.read(sum[c] as f32 / n, clipped[c]))
    }

    /// Statistics over `rect`, looking at no more than about `max_samples` pixels (evenly
    /// strided over larger areas). Min and max are the 1st and 99th percentile densities, so a
    /// dust speck or pinhole does not set them.
    pub fn area(&self, image: &Image, rect: PixelRect, max_samples: usize) -> AreaStats {
        let rect = rect.clamped(image.width, image.height);
        let stride = rect.stride(max_samples);
        let mut dens: [Vec<f32>; 3] = Default::default();
        let mut sum = [0f64; 3];
        let mut clipped = [0usize; 3];
        let mut n = 0usize;
        for y in (rect.y0..rect.y1).step_by(stride) {
            let row = image.row(y);
            for x in (rect.x0..rect.x1).step_by(stride) {
                let px = &row[x * 3..x * 3 + 3];
                for c in 0..3 {
                    sum[c] += f64::from(px[c]);
                    if px[c] >= FULL_SCALE {
                        clipped[c] += 1;
                    } else {
                        dens[c].push(self.density(f32::from(px[c])));
                    }
                }
                n += 1;
            }
        }
        let channels = std::array::from_fn(|c| {
            let d = &mut dens[c];
            d.sort_unstable_by(f32::total_cmp);
            let clip_share = clipped[c] as f32 / n.max(1) as f32;
            // Clipped pixels are the thinnest: they sit below every unclipped density.
            let pct = |p: f32| -> Reading {
                let rank = (n.saturating_sub(1)) as f32 * p;
                if n == 0 || rank < clipped[c] as f32 || d.is_empty() {
                    self.read(f32::from(FULL_SCALE), true)
                } else {
                    let i = ((rank - clipped[c] as f32).round() as usize).min(d.len() - 1);
                    self.read_density(d[i])
                }
            };
            let mean = (sum[c] / n.max(1) as f64) as f32;
            let std = if d.len() > 1 {
                let m = d.iter().sum::<f32>() / d.len() as f32;
                (d.iter().map(|v| (v - m).powi(2)).sum::<f32>() / (d.len() - 1) as f32).sqrt()
            } else {
                0.0
            };
            ChannelStats {
                mean: self.read(mean, clipped[c] > 0),
                min: pct(0.01),
                max: pct(0.99),
                clearest: d
                    .get(((d.len() as f32 - 1.0) * 0.001).round().max(0.0) as usize)
                    .map(|&v| self.read_density(v)),
                std,
                clipped: clip_share,
                mean_linear: mean,
            }
        });
        AreaStats {
            channels,
            pixels: n,
        }
    }

    /// A reading for an unclipped density.
    fn read_density(&self, d: f32) -> Reading {
        if d > self.noise_limit {
            Reading {
                d: self.noise_limit,
                bound: Bound::AtLeast,
            }
        } else {
            Reading {
                d,
                bound: Bound::Exact,
            }
        }
    }
}

/// Pixel rectangle, `x0..x1` by `y0..y1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelRect {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

impl PixelRect {
    /// A rectangle given as fractions (0..1) of an image `width` x `height`; at least one pixel.
    pub fn from_fractions(
        (x, y, w, h): (f32, f32, f32, f32),
        width: usize,
        height: usize,
    ) -> PixelRect {
        let px = |f: f32, n: usize| ((f.clamp(0.0, 1.0) * n as f32).round() as usize).min(n);
        let (x0, y0) = (px(x, width), px(y, height));
        let (x1, y1) = (px(x + w, width), px(y + h, height));
        PixelRect {
            x0: x0.min(width.saturating_sub(1)),
            y0: y0.min(height.saturating_sub(1)),
            x1: x1.max(x0 + 1).min(width),
            y1: y1.max(y0 + 1).min(height),
        }
    }

    /// The box `2 * radius + 1` pixels across centered on pixel (x, y), cut to the image.
    pub fn around(x: usize, y: usize, radius: usize, width: usize, height: usize) -> PixelRect {
        let x = x.min(width.saturating_sub(1));
        let y = y.min(height.saturating_sub(1));
        PixelRect {
            x0: x.saturating_sub(radius),
            y0: y.saturating_sub(radius),
            x1: (x + radius + 1).min(width),
            y1: (y + radius + 1).min(height),
        }
    }

    /// The pixels of `image` inside the rectangle, row by row.
    pub fn pixels(&self, image: &Image) -> Vec<[u16; 3]> {
        (self.y0..self.y1)
            .flat_map(|y| (self.x0..self.x1).map(move |x| image.pixel(x, y)))
            .collect()
    }

    /// The pixels of `image` inside the rectangle, evenly strided to no more than about `max`.
    pub fn pixels_at_most(&self, image: &Image, max: usize) -> Vec<[u16; 3]> {
        let stride = self.stride(max);
        (self.y0..self.y1)
            .step_by(stride)
            .flat_map(|y| {
                (self.x0..self.x1)
                    .step_by(stride)
                    .map(move |x| image.pixel(x, y))
            })
            .collect()
    }

    /// The step in both directions that looks at no more than about `max` pixels.
    fn stride(&self, max: usize) -> usize {
        ((self.area() as f64 / max.max(1) as f64).sqrt().ceil() as usize).max(1)
    }

    pub fn area(&self) -> usize {
        self.x1.saturating_sub(self.x0) * self.y1.saturating_sub(self.y0)
    }

    fn clamped(self, width: usize, height: usize) -> PixelRect {
        PixelRect {
            x0: self.x0.min(width),
            y0: self.y0.min(height),
            x1: self.x1.min(width),
            y1: self.y1.min(height),
        }
    }
}

/// One channel's statistics over an area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChannelStats {
    /// Density of the mean transmittance (what an aperture over the area reads).
    pub mean: Reading,
    /// 1st percentile density: the thin end, ignoring pinholes.
    pub min: Reading,
    /// 99th percentile density: the dense end, ignoring dust.
    pub max: Reading,
    /// The 0.1th percentile of unclipped densities: the clearest film that still measures,
    /// an estimate of film base plus fog when the area holds some rebate.
    pub clearest: Option<Reading>,
    /// Standard deviation of the unclipped densities.
    pub std: f32,
    /// Share of the sampled pixels at full scale.
    pub clipped: f32,
    /// Mean linear value, for engines that work from the raw data.
    pub mean_linear: f32,
}

impl ChannelStats {
    /// Density range, max less min. Either end being a bound makes the range a lower bound.
    pub fn range(&self) -> Reading {
        let exact = self.min.bound == Bound::Exact && self.max.bound == Bound::Exact;
        Reading {
            d: self.max.d - self.min.d,
            bound: if exact { Bound::Exact } else { Bound::AtLeast },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AreaStats {
    pub channels: [ChannelStats; 3],
    /// Pixels sampled.
    pub pixels: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_rect_is_sampled_evenly() {
        let img = Image::from_interleaved(100, vec![7; 100 * 80 * 3]);
        let r = PixelRect {
            x0: 0,
            y0: 0,
            x1: 100,
            y1: 80,
        };
        assert_eq!(r.pixels_at_most(&img, 8000), r.pixels(&img));
        // A stride of 5 on both sides.
        assert_eq!(r.pixels_at_most(&img, 400).len(), 20 * 16);
    }

    /// A scanner value for transmittance `t`, as calibration writes it.
    fn value(t: f32) -> u16 {
        (WHITE_TARGET * t + PEDESTAL).round().min(16383.0) as u16
    }

    fn flat(w: usize, h: usize, v: [u16; 3]) -> Image {
        let mut img = Image::new(w, h);
        for px in img.data.as_chunks_mut::<3>().0 {
            *px = v;
        }
        img
    }

    #[test]
    fn densities_of_known_transmittances_within_a_hundredth() {
        let m = Densitometer::default();
        assert!(
            m.noise_limit > 2.5 && m.noise_limit < 3.0,
            "{}",
            m.noise_limit
        );
        let mut d = 0.0f32;
        while d < m.noise_limit {
            let v = value(10f32.powf(-d));
            if v < FULL_SCALE {
                let r = m.read(f32::from(v), false);
                assert_eq!(r.bound, Bound::Exact);
                assert!((r.d - d).abs() < 0.01, "D {d}: read {}", r.d);
            }
            d += 0.05;
        }
    }

    #[test]
    fn pedestal_comes_off_before_the_logarithm() {
        let m = Densitometer::default();
        // D 2.0: 174 above the pedestal. Forgetting the pedestal would read about 1.92.
        let v = WHITE_TARGET * 0.01 + PEDESTAL;
        assert!((m.density(v) - 2.0).abs() < 1e-3);
        assert!(m.density(PEDESTAL) >= D_CEILING - 1e-3);
    }

    #[test]
    fn scales_match_the_formulas_they_replaced_bit_for_bit() {
        let full = DensityScale::full_scale();
        let lut = full.lut();
        let scanner = DensityScale::scanner();
        for v in 0..=FULL_SCALE {
            let old = -(f32::from(v.max(1)) / 16383.0).log10();
            assert_eq!(full.density(f32::from(v)).to_bits(), old.to_bits(), "{v}");
            assert_eq!(lut[usize::from(v)].to_bits(), old.to_bits(), "{v}");
            for base in [0.22f32, 0.45, 0.7] {
                let t = (f32::from(v).max(1.0) / 16383.0).min(base);
                let old = (base / t).log10();
                assert_eq!(
                    full.net_density(f32::from(v), base).to_bits(),
                    old.to_bits()
                );
            }
            let x = f32::from(v) + 0.37;
            let old = -((x - PEDESTAL) / WHITE_TARGET)
                .max(10f32.powf(-D_CEILING))
                .log10();
            assert_eq!(scanner.density(x).to_bits(), old.to_bits(), "{v}");
        }
    }

    #[test]
    fn white_target_from_the_scan_changes_the_scale() {
        let m = Densitometer::new(16000.0, 16.0);
        assert!((m.density(16000.0 * 0.1 + PEDESTAL) - 1.0).abs() < 1e-3);
        assert_eq!(Densitometer::new(0.0, 0.0), Densitometer::default());
    }

    #[test]
    fn clipped_and_noisy_readings_are_bounds() {
        let m = Densitometer::default();
        let clipped = m.read(16383.0, true);
        assert_eq!(clipped.bound, Bound::AtMost);
        assert!(clipped.label().starts_with('≤'));
        // Open light maps above full scale: the base under it reads about D 0.03 at most.
        assert!((clipped.d - 0.026).abs() < 0.005, "{}", clipped.d);
        let dense = m.read(PEDESTAL + 2.0, false);
        assert_eq!(dense.bound, Bound::AtLeast);
        assert_eq!(dense.d, m.noise_limit);
        assert_eq!(dense.label(), format!(">{:.2}", m.noise_limit));
        assert_eq!(m.read(f32::from(value(0.1)), false).label(), "1.00");
    }

    #[test]
    fn point_averages_transmittance_and_flags_any_clipped_sample() {
        let m = Densitometer::default();
        let mut img = flat(9, 9, [value(0.1), value(0.01), value(0.5)]);
        let r = m.point(&img, 4, 4, 2);
        assert!((r[0].d - 1.0).abs() < 0.01 && (r[1].d - 2.0).abs() < 0.01);
        assert!(r.iter().all(|r| r.bound == Bound::Exact));
        // One clipped red sample in the box.
        img.data[(3 * 9 + 3) * 3] = FULL_SCALE;
        let r = m.point(&img, 4, 4, 2);
        assert_eq!(r[0].bound, Bound::AtMost);
        assert_eq!(r[1].bound, Bound::Exact);
        // A 1 px point at the corner stays inside the image.
        let r = m.point(&img, 100, 100, 0);
        assert!((r[2].d - 0.301).abs() < 0.01);
    }

    #[test]
    fn area_percentiles_ignore_dust_and_pinholes() {
        let m = Densitometer::default();
        // A ramp from D 0.5 to D 1.5 across 200 columns.
        let mut img = Image::new(200, 50);
        for y in 0..50 {
            for x in 0..200 {
                let d = 0.5 + x as f32 / 199.0;
                let v = value(10f32.powf(-d));
                img.data[(y * 200 + x) * 3..][..3].copy_from_slice(&[v, v, v]);
            }
        }
        let clean = m.area(
            &img,
            PixelRect::from_fractions((0.0, 0.0, 1.0, 1.0), 200, 50),
            1 << 20,
        );
        // Specks: 20 opaque dust pixels and 20 pinholes (0.4 % of the area).
        for i in 0..20 {
            let o = (i * 2 * 200 + 50 + i) * 3;
            img.data[o..o + 3].fill(36);
            let o = ((i * 2 + 1) * 200 + 150 + i) * 3;
            img.data[o..o + 3].fill(16000);
        }
        let s = m.area(
            &img,
            PixelRect::from_fractions((0.0, 0.0, 1.0, 1.0), 200, 50),
            1 << 20,
        );
        let (c, k) = (&s.channels[1], &clean.channels[1]);
        assert_eq!(s.pixels, 10_000);
        assert!(
            (c.min.d - k.min.d).abs() < 0.02,
            "{:?} vs {:?}",
            c.min,
            k.min
        );
        assert!(
            (c.max.d - k.max.d).abs() < 0.02,
            "{:?} vs {:?}",
            c.max,
            k.max
        );
        assert!((k.min.d - 0.51).abs() < 0.01 && (k.max.d - 1.49).abs() < 0.01);
        assert!((k.range().d - 0.98).abs() < 0.02);
        assert_eq!(k.range().bound, Bound::Exact);
        assert!(k.std > 0.25 && k.std < 0.32, "{}", k.std);
        assert_eq!(k.clipped, 0.0);
    }

    #[test]
    fn mostly_clipped_area_reads_as_a_bound_and_large_areas_are_strided() {
        let m = Densitometer::default();
        let mut img = flat(1000, 1000, [FULL_SCALE, value(0.5), value(0.5)]);
        // A small dense patch in red so it has some unclipped values.
        for y in 0..10 {
            for x in 0..10 {
                img.data[(y * 1000 + x) * 3] = value(0.01);
            }
        }
        let s = m.area(
            &img,
            PixelRect::from_fractions((0.0, 0.0, 1.0, 1.0), 1000, 1000),
            10_000,
        );
        assert!(s.pixels <= 10_000 && s.pixels >= 2_500, "{}", s.pixels);
        let r = &s.channels[0];
        assert_eq!(r.min.bound, Bound::AtMost);
        assert_eq!(r.mean.bound, Bound::AtMost);
        assert_eq!(r.range().bound, Bound::AtLeast);
        assert!(r.clipped > 0.99);
        assert_eq!(s.channels[1].mean.bound, Bound::Exact);
    }

    #[test]
    fn clearest_estimates_film_base_next_to_open_light() {
        let m = Densitometer::default();
        // Open light (clipped) on the left, base at D 0.25 in the middle, image at D 1.0.
        let base = value(10f32.powf(-0.25));
        let image = value(0.1);
        let mut img = Image::new(300, 10);
        for y in 0..10 {
            for x in 0..300 {
                let v = match x {
                    0..50 => FULL_SCALE,
                    50..100 => base,
                    _ => image,
                };
                img.data[(y * 300 + x) * 3..][..3].fill(v);
            }
        }
        let s = m.area(
            &img,
            PixelRect::from_fractions((0.0, 0.0, 1.0, 1.0), 300, 10),
            1 << 20,
        );
        let b = s.channels[0].clearest.unwrap();
        assert!((b.d - 0.25).abs() < 0.01, "{b:?}");
        let net = m.read(f32::from(image), false).minus(b);
        assert!((net.d - 0.75).abs() < 0.01);
    }

    #[test]
    fn fraction_rects_cover_at_least_a_pixel() {
        let r = PixelRect::from_fractions((0.5, 0.5, 0.0, 0.0), 10, 10);
        assert_eq!(r.area(), 1);
        let r = PixelRect::from_fractions((0.9, 0.9, 0.5, 0.5), 10, 10);
        assert_eq!((r.x0, r.x1, r.y0, r.y1), (9, 10, 9, 10));
        assert_eq!(
            PixelRect::from_fractions((1.0, 1.0, 0.0, 0.0), 10, 10).area(),
            1
        );
    }
}
