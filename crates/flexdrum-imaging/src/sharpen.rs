//! FlexColor's unsharp mask and color noise filter (`CSharpenAndBlur`, docs/re/image-pipeline.md
//! §II.2), for the classic engine.
//!
//! It runs on corrected 14-bit RGB, after the tone LUTs, color map and lightness and before ICC.
//! The USM sharpens luminance only: one delta, from Y against its Gaussian blur, goes to R, G and
//! B. The color noise filter blurs chromaticity and keeps intensity. Arithmetic follows the
//! scalar reference (`CSharpenAndBlur::HorizontalSum`/`VerticalSum`) integer for integer and float
//! for float; FlexColor streams lines through a ring buffer, this processes whole images with the
//! same edge replication.

use crate::color::Lightness;
use crate::image::Image;
use crate::settings::ImageCorrection;

const MAX: i32 = 16383;

/// Where a render's pixels come from. FlexColor adds 120 to USMAmount for a live scan, but not
/// when it reprocesses a 3F or TIFF (`Reset` step 5, ScannerType 1 vs 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Live,
    File,
}

/// The filter parameters `CSharpenAndBlur::Reset` 0x3c0d16 derives from a setting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Amount in percent (`A`); 0 is off, negative softens.
    pub amount: i32,
    /// Dark limit on the 14-bit scale (`D`): the amount ramps up from black to here.
    pub dark_limit: u16,
    /// Noise threshold on the 14-bit scale (`N`).
    pub noise_limit: u16,
    /// Gaussian width of the luminance blur.
    pub sigma1: f32,
    /// Gaussian width of the chromaticity blur; 0 turns the color noise filter off.
    pub sigma2: f32,
    /// Color negatives mirror the amount table.
    pub mirror_tab: bool,
}

impl Params {
    /// `Reset`: `scale` is output size over full size (1 for full-resolution output, and for the
    /// corrected preview FlexColor stores in a 3F). `noise` is the scan's dark noise level.
    /// `luts` and `lightness` are the classic engine's final gradations and lightness, used for
    /// the dark limit floor.
    pub fn new(
        c: &ImageCorrection,
        luts: &[Vec<u16>; 3],
        lightness: Option<&Lightness>,
        noise: f32,
        scale: f32,
        source: Source,
    ) -> Params {
        let mut sigma2 = 0.0;
        if scale > 0.8 && c.apply_color_noise.unwrap_or(true) {
            sigma2 = c.color_noise_radius.unwrap_or(0) as i32 as f32 / 10.0;
        }
        let mut s = scale.min(1.0);
        if s < 0.5 {
            s = (0.5 - s) * -0.5 + 0.5;
        }
        let mut sigma1 = (c.usm_radius.unwrap_or(10) as i16 as f32 * s) / 10.0;
        if s < 1.0 && sigma1 < 0.5 {
            sigma1 = 0.5;
        }
        let (mut amount, dark_limit, noise_limit) = if c.apply_usm() {
            let d = ((c.usm_dark_limit.unwrap_or(10) as i16) << 6) as u16;
            let floor = final_noise_limit(c, luts, lightness, noise);
            let mean =
                ((u32::from(floor[0]) + u32::from(floor[1]) + u32::from(floor[2])) / 3) as u16;
            (
                i32::from(c.usm_amount.unwrap_or(0) as i16),
                d.max(mean),
                (c.usm_noise_limit.unwrap_or(0) as u16 & 0xff) << 6,
            )
        } else {
            (0, 0x280, 0)
        };
        // The auto-USM override (`CalcAutoUSM`, CImageData+0x68) is not ported: its trigger is
        // unresolved.
        if source == Source::Live {
            amount += 120;
        }
        Params {
            amount,
            dark_limit,
            noise_limit,
            sigma1,
            sigma2,
            mirror_tab: c.film_type.unwrap_or(0) == 1,
        }
    }
}

/// `CImageCorrection::FinalNoiseLimit` 0x2ebd5a: the output of "shadow point plus scanner
/// noise" per channel, a floor for the dark limit. Positives only; other films give the
/// lightness of black.
pub fn final_noise_limit(
    c: &ImageCorrection,
    luts: &[Vec<u16>; 3],
    lightness: Option<&Lightness>,
    noise: f32,
) -> [u16; 3] {
    let mut y = [0u16; 3];
    if c.film_type.unwrap_or(0) == 0 {
        let p = if noise > 10.0 { 10.0 } else { noise };
        let n = (p.sqrt() * 3.0 + 10.0) * 4.0;
        let sh = c.shadow4();
        for (ch, out) in y.iter_mut().enumerate() {
            let s = u32::from(sh[ch + 1] as u16);
            let x = ((s * s / 16383) as f32 + n) as u32 as u16;
            let x = if x < 0x4000 { x } else { 0x3fff };
            *out = luts[ch][usize::from(x)];
        }
    }
    if let Some(l) = lightness {
        l.apply(&mut y);
    }
    y
}

/// x86 `cvttss2si`: truncation, with the "integer indefinite" value for NaN and overflow.
fn cvtt(f: f32) -> i32 {
    if f.is_nan() || !(-2147483648.0..2147483648.0).contains(&f) {
        i32::MIN
    } else {
        f as i32
    }
}

/// Float to unsigned tap, clamped at 0 as `CalcMatrix` does.
fn tap_u32(f: f32) -> u32 {
    if f <= 0.0 { 0 } else { f as u32 }
}

/// `Distribution` 0x3c06a8: `exp(-(x/sigma)^2)`, with sigma 0 read as 0.1 and a negative sigma
/// giving 1. The ratio is taken in double and rounded to float, as FlexColor does.
fn distribution(x: i32, sigma: f32) -> f32 {
    let mut s = f64::from(sigma);
    if s == 0.0 {
        s = 0.1;
    } else if s <= 0.0 {
        return 1.0;
    }
    let t = (f64::from(x as f32) / s) as f32;
    (-t * t).exp()
}

fn tap(x: i32, sigma: f32) -> u32 {
    tap_u32(distribution(x, sigma) * 10000.0)
}

/// The two blur kernels of `CalcMatrix` 0x3c0714: luminance (`k1`) and chromaticity (`k2`), the
/// same length, odd, 3 to 9 taps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kernels {
    pub k1: Vec<u32>,
    pub k2: Vec<u32>,
    pub sum1: u32,
    pub sum2: u32,
}

impl Kernels {
    pub fn new(sigma1: f32, sigma2: f32) -> Kernels {
        let mut k = Kernels {
            k1: Vec::new(),
            k2: Vec::new(),
            sum1: 0,
            sum2: 0,
        };
        for x in -4..=4 {
            let (a, b) = (tap(x, sigma1), tap(x, sigma2));
            if a > 1000 || b > 1000 {
                k.k1.push(a);
                k.k2.push(b);
            }
        }
        if k.k1.len() < 3 {
            k.k1 = (-1..=1).map(|x| tap(x, sigma1)).collect();
            k.k2 = (-1..=1).map(|x| tap(x, sigma2)).collect();
        }
        k.resum();
        if sigma2 != 0.0 {
            // Equalise the sums so both blurs divide by the same total. FlexColor scales the
            // smaller kernel and takes the larger sum without recomputing it.
            if k.sum1 < k.sum2 {
                let f = k.sum2 as f32 / k.sum1 as f32;
                k.k1.iter_mut().for_each(|v| *v = tap_u32(*v as f32 * f));
                k.sum1 = k.sum2;
            } else if k.sum2 < k.sum1 {
                let f = k.sum1 as f32 / k.sum2 as f32;
                k.k2.iter_mut().for_each(|v| *v = tap_u32(*v as f32 * f));
                k.sum2 = k.sum1;
            }
            let mid = k.k1.len() / 2;
            let center = k.k1[mid].max(k.k2[mid]);
            if center as i32 > 65500 {
                let f = 65000.0 / center as i32 as f32;
                k.k1.iter_mut().for_each(|v| *v = tap_u32(*v as f32 * f));
                k.k2.iter_mut().for_each(|v| *v = tap_u32(*v as f32 * f));
                k.resum();
            }
        }
        k
    }

    fn resum(&mut self) {
        self.sum1 = self.k1.iter().fold(0u32, |a, &v| a.wrapping_add(v));
        self.sum2 = self.k2.iter().fold(0u32, |a, &v| a.wrapping_add(v));
    }

    /// Half width: the lines of delay (`ExtraLines`).
    pub fn half(&self) -> usize {
        (self.k1.len() - 1) / 2
    }
}

/// `CalcAmountTab` 0x3c037c: amount in percent by luminance, 16384 entries. Below the dark limit
/// it rises from -100 along a quadratic; above, it reaches `amount` at white.
pub fn amount_table(amount: i32, dark_limit: u16, mirror: bool) -> Vec<i32> {
    if amount < 1 {
        return vec![amount; 16384];
    }
    let mut tab = vec![0i32; 16384];
    let g = (amount as f32 + 100.0) * 6.1035156e-05;
    let dc = (f32::from(dark_limit) + 0.0).min(16383.0);
    let k = (1.6384e6 / (amount + 100) as f32).clamp(1000.0, 10000.0);
    let e = 16383.0 - dc;
    let mut v: i16 = 0;
    while (v as f32) < dc {
        let x = v as f32;
        let f = ((dc * 3.0 - k) / (dc * dc)) * x * x + x * (3.0 - (dc * 6.0 + k * -2.0) / dc);
        tab[v as usize] = if f <= 0.0 || f >= 16384.0 {
            -100
        } else {
            cvtt(f * g - 100.0)
        };
        v += 1;
    }
    for i in (dc as i32)..16384 {
        let x = i as f32 - dc;
        let f = (((16383.0 - k) - e * 3.0) / (e * e)) * x * x + x * 3.0 + k;
        tab[i as usize] = if f <= 0.0 || f >= 16384.0 {
            amount
        } else {
            cvtt(f * g - 100.0)
        };
    }
    if mirror {
        for i in 0..8192 {
            tab.swap(i, 16383 - i);
        }
    }
    tab
}

/// `CalcNoiseTab` 0x3c05ce: 0..255 weight by |Y - blur|, a ramp up to the noise limit.
pub fn noise_table(noise_limit: u16) -> Vec<u8> {
    let n = i32::from(noise_limit);
    let wdt = i32::from((noise_limit >> 2).max(0x80));
    let start = n - wdt;
    (0..16384)
        .map(|d| {
            if d < start {
                0
            } else if d < n {
                ((d - start) * 255 / wdt) as u8
            } else {
                255
            }
        })
        .collect()
}

/// `CColorManager::RGBToY` with CCIR 601 weights.
fn luma(px: &[u16]) -> u16 {
    ((u32::from(px[0]) * 299 + u32::from(px[1]) * 587 + u32::from(px[2]) * 114) / 1000) as u16
}

/// The square and square-root tables of `CColorManager`'s constructor, for the gamma-2
/// linearisation of the color noise filter.
struct GammaTables {
    sq: Vec<i32>,
    rt: Vec<u16>,
}

impl GammaTables {
    fn new() -> GammaTables {
        let sq = (0..16384)
            .map(|v| {
                let f = v as f32 / 16383.0;
                cvtt(f * f * 16383.0)
            })
            .collect();
        let rt = (0..16384)
            .map(|v| {
                let r = (f64::from(v) / 16383.0).powf(0.5) * 16383.0;
                r.min(16383.0) as u16
            })
            .collect();
        GammaTables { sq, rt }
    }
}

/// One line in the luminance/chromaticity space of `RGBToYrbY` 0x2a3822: per pixel Y, r, b and
/// the intensity I.
fn to_yrb(t: &GammaTables, row: &[u16], yrb: &mut [[i32; 3]], intensity: &mut [u16]) {
    for ((px, o), i) in row
        .as_chunks::<3>()
        .0
        .iter()
        .zip(yrb.iter_mut())
        .zip(intensity.iter_mut())
    {
        let (r2, g2, b2) = (
            t.sq[usize::from(px[0])],
            t.sq[usize::from(px[1])],
            t.sq[usize::from(px[2])],
        );
        let s = r2 + g2 + b2;
        *i = (s / 3).clamp(0, MAX) as u16;
        o[0] = i32::from(luma(px) as i16);
        if s == 0 {
            o[1] = 0x1555;
            o[2] = 0x1555;
        } else {
            o[1] = i32::from(((r2 * MAX) / s).clamp(0, MAX) as i16);
            o[2] = i32::from(((b2 * MAX) / s).clamp(0, MAX) as i16);
        }
    }
}

/// `YrbYToRGB` 0x2a4096: blurred r, b with unblurred intensity back to RGB.
fn from_yrb(t: &GammaTables, r: i32, b: i32, intensity: u16) -> [u16; 3] {
    let s = i32::from(intensity) * 3;
    let rr = ((r * s) / MAX).min(MAX);
    let bb = ((b * s) / MAX).min(MAX);
    let gg = (s - i32::from(rr as i16) - i32::from(bb as i16)).min(MAX);
    // FlexColor indexes without a lower bound; r + b never exceeds 16383, so G' stays >= 0.
    let at = |v: i32| t.rt[(v as i16).max(0) as usize];
    [at(rr), at(gg), at(bb)]
}

/// The classic engine's USM and color noise filter, built once per setting and scale.
pub struct ClassicSharpen {
    params: Params,
    kernels: Kernels,
    amount: Vec<i32>,
    noise: Vec<u8>,
    gamma: Option<GammaTables>,
}

impl ClassicSharpen {
    /// None when the setting neither sharpens nor filters color noise (FlexColor then copies
    /// lines through untouched).
    pub fn new(params: Params) -> Option<ClassicSharpen> {
        if params.amount == 0 && params.sigma2 == 0.0 {
            return None;
        }
        Some(ClassicSharpen {
            kernels: Kernels::new(params.sigma1, params.sigma2),
            amount: amount_table(params.amount, params.dark_limit, params.mirror_tab),
            noise: noise_table(params.noise_limit),
            gamma: (params.sigma2 > 0.0).then(GammaTables::new),
            params,
        })
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    /// Lines of context the filter reads above and below each line.
    pub fn margin(&self) -> usize {
        self.kernels.half()
    }

    /// `Factor` 0x3c19d6 and the delta of `Sharpen` 0x3c1a2c for one pixel.
    fn delta(&self, y: u16, blur: u16) -> i32 {
        let yc = y.min(0x3fff);
        let d = (i32::from(yc) - i32::from(blur)).unsigned_abs().min(0x3fff);
        let factor = (u32::from(self.noise[d as usize]))
            .wrapping_mul(self.amount[usize::from(yc)] as u32) as i32;
        factor.wrapping_mul(i32::from(y as i16) - i32::from(blur as i16)) / 25500
    }

    /// Sharpens (and color-filters) a corrected image. Edges replicate the first and last
    /// pixel of each line and the first and last line, as FlexColor's line buffers do.
    pub fn apply(&self, img: &Image) -> Image {
        let mut out = Image::new(img.width, img.height);
        self.apply_rows(img, 0, &mut out.data);
        out
    }

    /// The lines of [`ClassicSharpen::apply`]'s result from line `y0` on, as many as `dst`
    /// holds. Context comes from the whole of `img`, so any split into bands gives the same
    /// lines as one pass.
    pub fn apply_rows(&self, img: &Image, y0: usize, dst: &mut [u16]) {
        let (w, h) = (img.width, img.height);
        if w == 0 || h == 0 {
            return;
        }
        let color = self.gamma.as_ref();
        let k = &self.kernels;
        let taps = k.k1.len();
        let half = k.half();
        let planes = if color.is_some() { 3 } else { 1 };

        // Horizontally blurred lines, a ring of `taps` source lines.
        let mut ring = vec![vec![[0i32; 3]; w]; taps];
        let mut line = vec![[0i32; 3]; w + 2 * half];
        let mut intensity = vec![0u16; w];
        let mut next = y0.saturating_sub(half);
        let mut hsum = |y: usize, slot: &mut Vec<[i32; 3]>, line: &mut Vec<[i32; 3]>| {
            let row = img.row(y);
            let body = &mut line[half..half + w];
            match color {
                Some(t) => to_yrb(t, row, body, &mut intensity),
                None => {
                    for (px, o) in row.as_chunks::<3>().0.iter().zip(body.iter_mut()) {
                        o[0] = i32::from(luma(px));
                    }
                }
            }
            let (first, last) = (line[half], line[half + w - 1]);
            line[..half].fill(first);
            line[half + w..].fill(last);
            for (x, o) in slot.iter_mut().enumerate() {
                let win = &line[x..x + taps];
                o[0] = blur_unsigned(win.iter().map(|p| p[0]), &k.k1, k.sum1);
                if planes == 3 {
                    o[1] = blur_signed(win.iter().map(|p| p[1]), &k.k2, k.sum2);
                    o[2] = blur_signed(win.iter().map(|p| p[2]), &k.k2, k.sum2);
                }
            }
        };

        let mut center = vec![[0i32; 3]; w];
        let mut center_i = vec![0u16; w];
        let mut rows: Vec<usize> = vec![0; taps];
        for (y, dst) in (y0..h).zip(dst.chunks_exact_mut(w * 3)) {
            // Make sure every source line of the window is in the ring.
            let want = (y + half).min(h - 1);
            while next <= want {
                hsum(next, &mut ring[next % taps], &mut line);
                next += 1;
            }
            for (t, r) in rows.iter_mut().enumerate() {
                *r = (y + t).saturating_sub(half).min(h - 1) % taps;
            }
            let src = img.row(y);
            if let Some(t) = color {
                to_yrb(t, src, &mut center, &mut center_i);
            }
            for x in 0..w {
                let yb = blur_unsigned(rows.iter().map(|&r| ring[r][x][0]), &k.k1, k.sum1) as u16;
                let px = &src[x * 3..x * 3 + 3];
                match color {
                    None => {
                        let d = if self.params.amount == 0 {
                            0
                        } else {
                            self.delta(luma(px), yb)
                        };
                        for c in 0..3 {
                            dst[x * 3 + c] = (d + i32::from(px[c])).clamp(0, MAX) as u16;
                        }
                    }
                    Some(t) => {
                        let rb = blur_signed(rows.iter().map(|&r| ring[r][x][1]), &k.k2, k.sum2);
                        let bb = blur_signed(rows.iter().map(|&r| ring[r][x][2]), &k.k2, k.sum2);
                        let mut rgb = from_yrb(t, rb, bb, center_i[x]);
                        if self.params.amount > 0 {
                            let d = self.delta(center[x][0] as u16, yb);
                            for v in rgb.iter_mut() {
                                *v = (d + i32::from(*v as i16)).clamp(0, MAX) as u16;
                            }
                        }
                        dst[x * 3..x * 3 + 3].copy_from_slice(&rgb);
                    }
                }
            }
        }
    }
}

/// Luminance blur step: unsigned sums and division, stored as a short.
fn blur_unsigned(v: impl Iterator<Item = i32>, k: &[u32], sum: u32) -> i32 {
    let s = v.zip(k).fold(0u32, |a, (v, &k)| {
        a.wrapping_add((v as u32).wrapping_mul(k))
    });
    i32::from((s / sum) as i16)
}

/// Chromaticity blur step: signed sums and division, stored as a short.
fn blur_signed(v: impl Iterator<Item = i32>, k: &[u32], sum: u32) -> i32 {
    let s = v
        .zip(k)
        .fold(0i32, |a, (v, &k)| a.wrapping_add(v.wrapping_mul(k as i32)));
    i32::from((s / sum as i32) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(amount: i32) -> Params {
        Params {
            amount,
            dark_limit: 640,
            noise_limit: 0,
            sigma1: 1.0,
            sigma2: 0.0,
            mirror_tab: false,
        }
    }

    #[test]
    fn kernel_taps_match_the_documented_values() {
        // §II.2.3: radius 10 at full size is sigma 1.0, three taps.
        let k = Kernels::new(1.0, 0.0);
        assert_eq!(k.k1, [3678, 10000, 3678]);
        assert_eq!(k.sum1, 17356);
        assert_eq!(k.half(), 1);
        // Without the color filter k2 is sigma 0.1 (sigma 0): only the center survives.
        assert_eq!(k.k2, [0, 10000, 0]);
        // Radius 25: sigma 2.5, seven taps.
        let k = Kernels::new(2.5, 0.0);
        assert_eq!(k.k1, [2369, 5272, 8521, 10000, 8521, 5272, 2369]);
        assert_eq!(k.half(), 3);
        // Small sigmas fall back to three taps.
        assert_eq!(Kernels::new(0.2, 0.0).k1.len(), 3);
    }

    #[test]
    fn kernel_sums_are_equalised_with_the_color_filter() {
        let k = Kernels::new(1.0, 2.0);
        assert_eq!(k.k1.len(), k.k2.len());
        assert_eq!(k.sum1, k.sum2);
        assert!(k.k1[k.half()] > 10000, "{:?}", k.k1);
        // Sigma 0 luma against a wide chroma blur scales the center past 65500, so both
        // kernels are rescaled to a 65000 center.
        let k = Kernels::new(0.0, 6.0);
        assert_eq!(k.k1.len(), 9);
        assert!(k.k1[4] <= 65000 && k.k1[4] > 64000, "{:?}", k.k1);
    }

    #[test]
    fn amount_table_at_sample_points() {
        // A < 1 is a constant.
        assert!(amount_table(-60, 640, false).iter().all(|&v| v == -60));
        assert!(amount_table(0, 640, true).iter().all(|&v| v == 0));
        // A = 100: -100 at black, K*g - 100 at the dark limit (K = 8192, g = 200/16384), and
        // 16383*g - 100 = 99.99 at white, truncated.
        let t = amount_table(100, 640, false);
        assert_eq!(t[0], -100);
        assert_eq!(t[640], 0);
        assert_eq!(t[16383], 99);
        // Above the dark limit the quadratic overshoots 16384 in the midtones, where the table
        // holds A itself; it never exceeds A.
        assert_eq!(t[9523], 100);
        assert!(t.iter().all(|&v| (-100..=100).contains(&v)));
        // Color negatives read it mirrored.
        let m = amount_table(100, 640, true);
        assert_eq!(m[16383], -100);
        assert_eq!(m[0], t[16383]);
        assert_eq!(m[16383 - 640], t[640]);
    }

    #[test]
    fn noise_table_ramps_to_the_limit() {
        assert!(noise_table(0).iter().all(|&v| v == 255));
        // Limit 20: N = 1280, ramp width max(320, 128) = 320.
        let t = noise_table(20 << 6);
        assert_eq!(t[959], 0);
        assert_eq!(t[960], 0);
        assert_eq!(t[1120], 127);
        assert_eq!(t[1279], 254);
        assert_eq!(t[1280], 255);
    }

    #[test]
    fn reset_derives_parameters_from_the_setting() {
        let luts = [(), (), ()].map(|_| (0..16384u16).collect::<Vec<_>>());
        let c = ImageCorrection {
            film_type: Some(1),
            usm_amount: Some(-60),
            usm_radius: Some(10),
            usm_dark_limit: Some(10),
            ..Default::default()
        };
        let p = Params::new(&c, &luts, None, 15.96, 1.0, Source::File);
        assert_eq!(p.amount, -60);
        assert_eq!(p.dark_limit, 640);
        assert_eq!(p.sigma1, 1.0);
        assert_eq!(p.sigma2, 0.0);
        assert!(p.mirror_tab);
        // A live scan adds 120.
        assert_eq!(
            Params::new(&c, &luts, None, 15.96, 1.0, Source::Live).amount,
            60
        );
        // Previews shrink the radius: s = 0.25 + 0.3/2 = 0.4, sigma 0.4 floored at 0.5.
        assert_eq!(
            Params::new(&c, &luts, None, 2.0, 0.3, Source::File).sigma1,
            0.5
        );
        // ApplyUSM off.
        let off = ImageCorrection {
            apply_usm: Some(false),
            ..c.clone()
        };
        let p = Params::new(&off, &luts, None, 2.0, 1.0, Source::File);
        assert_eq!((p.amount, p.dark_limit, p.noise_limit), (0, 640, 0));
        // Positives floor the dark limit at the output of shadow plus noise.
        let pos = ImageCorrection {
            film_type: Some(0),
            shadow: Some(vec![0, 4000, 4000, 4000]),
            ..c
        };
        let p = Params::new(&pos, &luts, None, 2.0, 1.0, Source::File);
        // 4000^2/16383 = 976, plus 4 * (3 sqrt 2 + 10) = 56.97.
        assert_eq!(p.dark_limit, 1032);
    }

    fn uniform(w: usize, h: usize, v: [u16; 3]) -> Image {
        Image::from_interleaved(w, v.repeat(w * h))
    }

    #[test]
    fn flat_images_are_unchanged_and_edges_replicate() {
        let s = ClassicSharpen::new(params(250)).unwrap();
        let img = uniform(7, 5, [5000, 6000, 7000]);
        assert_eq!(s.apply(&img), img);
        // A single bright line along the top edge: replication treats the missing line above
        // as a copy, so the edge line sharpens like a line with one bright neighbour.
        let mut img = uniform(4, 4, [4000; 3]);
        img.row_mut(0).fill(8000);
        let out = s.apply(&img);
        let top = out.pixel(0, 0)[0];
        let next = out.pixel(0, 1)[0];
        assert!(top > 8000, "{top}");
        assert!(next < 4000, "{next}");
        // Same along columns, and the first and last columns agree.
        assert_eq!(out.pixel(0, 0), out.pixel(3, 0));
    }

    #[test]
    fn step_edge_overshoots_by_the_known_amount() {
        // A vertical step 4000 | 8000 in gray. Y = v. Blur across the edge with [3678, 10000,
        // 3678]/17356: left of the edge 4000 + 4000*3678/17356 = 4847 (integer division).
        let (w, h) = (6, 3);
        let mut img = uniform(w, h, [4000; 3]);
        for y in 0..h {
            for x in 3..w {
                img.row_mut(y)[x * 3..x * 3 + 3].fill(8000);
            }
        }
        let s = ClassicSharpen::new(params(100)).unwrap();
        let out = s.apply(&img);
        let blur_l = (4000 * (10000 + 3678) + 8000 * 3678) / 17356;
        let blur_r = (8000 * (10000 + 3678) + 4000 * 3678) / 17356;
        let tab = amount_table(100, 640, false);
        let dl = 255 * tab[4000] * (4000 - blur_l) / 25500;
        let dr = 255 * tab[8000] * (8000 - blur_r) / 25500;
        assert_eq!(out.pixel(2, 1), [(4000 + dl) as u16; 3]);
        assert_eq!(out.pixel(3, 1), [(8000 + dr) as u16; 3]);
        assert!(dl < 0 && dr > 0);
        // Pixels away from the edge are untouched.
        assert_eq!(out.pixel(0, 1), [4000; 3]);
        assert_eq!(out.pixel(5, 1), [8000; 3]);
        // A negative amount softens: the edge moves toward the blur.
        let soft = ClassicSharpen::new(params(-60)).unwrap().apply(&img);
        let d = -60 * (4000 - blur_l) / 100;
        assert_eq!(soft.pixel(2, 0), [(4000 + d) as u16; 3]);
    }

    #[test]
    fn same_delta_on_all_channels() {
        let mut img = uniform(5, 5, [2000, 3000, 4000]);
        img.row_mut(2)[6..9].copy_from_slice(&[4000, 5000, 6000]);
        let out = ClassicSharpen::new(params(200)).unwrap().apply(&img);
        let p = out.pixel(2, 2);
        let d = i32::from(p[0]) - 4000;
        assert!(d > 0);
        assert_eq!([p[1], p[2]], [(5000 + d) as u16, (6000 + d) as u16]);
    }

    #[test]
    fn off_when_nothing_to_do() {
        assert!(ClassicSharpen::new(params(0)).is_none());
    }

    #[test]
    fn color_noise_filter_keeps_flat_color_and_intensity() {
        let p = Params {
            sigma2: 2.0,
            amount: 0,
            ..params(0)
        };
        let s = ClassicSharpen::new(p).unwrap();
        // A flat color survives the round trip through Y/r/b within the tables' rounding (worst
        // for dark channels, where the square root table is steep).
        let img = uniform(6, 6, [9000, 6000, 3000]);
        let out = s.apply(&img);
        for (a, b) in out.data.iter().zip(&img.data) {
            assert!((i32::from(*a) - i32::from(*b)).abs() <= 5, "{a} vs {b}");
        }
        // A colored speck spreads into its neighbours.
        let mut img = uniform(9, 9, [6000; 3]);
        img.row_mut(4)[12..15].copy_from_slice(&[9000, 4000, 6000]);
        let out = s.apply(&img);
        let n = out.pixel(3, 4);
        assert!(n[0] > n[1] + 50, "{n:?}");
    }
}
