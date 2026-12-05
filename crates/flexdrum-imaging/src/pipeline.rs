//! Rendering: linear scanner data in, corrected 14-bit image out.
//!
//! Two engines share one interface. `Classic` reproduces FlexColor 4.8.13 (docs/re/image-pipeline.md);
//! `negative::Modern` is a density-domain negative conversion in the style of current tools.
//! Dust and grain repair runs before either engine (`repair`, `dust`, `develop`).
//! Not yet ported from FlexColor: ICC conversion (output is FlexColor's gamma-2.0 working
//! encoding, untagged).

use serde::{Deserialize, Serialize};

use crate::color::{self, ColorMap, GrayMix, Lightness};
use crate::curves;
use crate::image::{Image, gamma2_lut};
use crate::negative::{self, NegativeParams};
use crate::settings::{FilmType, ImageCorrection};
use crate::sharpen::{self, ClassicSharpen};

/// Which engine renders a setting. Stored in the setting under `FlexdrumEngine`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "Engine")]
pub enum EngineChoice {
    Classic,
    Modern(NegativeParams),
}

pub trait Engine: Send + Sync {
    /// Renders linear 14-bit RGB. Output is 14-bit, gamma-encoded, RGB even for gray modes.
    fn render(&self, linear: &Image) -> Image;
    fn grayscale(&self) -> bool {
        false
    }
    /// Lines of context above and below a row that its result depends on. A band of rows renders
    /// exactly as in the whole image when it is rendered with this many extra rows on each side.
    fn margin(&self) -> usize {
        0
    }
}

/// The engine for a setting. Gray Modes make gray output; `mix` is how the modern engines derive
/// it (the classic engine always uses FlexColor's `RGBToGray`). `scale` is the render's size over
/// the full scan (1 for exports), which sets the classic engine's sharpening radius.
pub fn engine(
    choice: &EngineChoice,
    c: &ImageCorrection,
    dark_std_dev: f32,
    mix: GrayMix,
    scale: f32,
) -> Box<dyn Engine> {
    match choice {
        EngineChoice::Classic => Box::new(Classic::new(c, dark_std_dev, scale)),
        EngineChoice::Modern(p) => {
            Box::new(negative::Modern::new(p.clone(), c.is_gray().then_some(mix)))
        }
    }
}

/// FlexColor's scanner path: gamma 2.0, EnhancedShadow, per-channel LUT, color map, lightness,
/// then USM and color noise filter, then gray conversion for gray Modes.
pub struct Classic {
    gamma2: Vec<u16>,
    luts: [Vec<u16>; 3],
    color_map: Option<ColorMap>,
    lightness: Option<Lightness>,
    dark: Option<DarkColorFilter>,
    sharpen: Option<ClassicSharpen>,
    gray: bool,
}

impl Classic {
    /// `scale` is the render's size over the full scan; see [`sharpen::Params::new`].
    pub fn new(c: &ImageCorrection, dark_std_dev: f32, scale: f32) -> Classic {
        let luts = curves::final_luts(c);
        let lightness = Lightness::new(c);
        // Flexdrum renders from stored scan data, which FlexColor treats as a file (no +120).
        let params = sharpen::Params::new(
            c,
            &luts,
            lightness.as_ref(),
            dark_std_dev,
            scale,
            sharpen::Source::File,
        );
        Classic {
            gamma2: gamma2_lut(),
            luts,
            color_map: ColorMap::new(c),
            lightness,
            dark: DarkColorFilter::new(c, dark_std_dev),
            sharpen: ClassicSharpen::new(params),
            gray: c.is_gray(),
        }
    }

    fn line(&self, src: &[u16], dst: &mut [u16]) {
        for (s, d) in src.chunks_exact(3).zip(dst.chunks_exact_mut(3)) {
            let mut px = [0u16; 3];
            for c in 0..3 {
                px[c] = self.gamma2[usize::from(s[c].min(16383))];
            }
            if let Some(f) = &self.dark {
                f.apply(&mut px);
            }
            for c in 0..3 {
                px[c] = self.luts[c][usize::from(px[c])];
            }
            if let Some(m) = &self.color_map {
                m.apply(&mut px);
            }
            if let Some(l) = &self.lightness {
                l.apply(&mut px);
            }
            d.copy_from_slice(&px);
        }
    }
}

impl Engine for Classic {
    fn render(&self, linear: &Image) -> Image {
        let mut out = Image::new(linear.width, linear.height);
        for y in 0..linear.height {
            self.line(linear.row(y), out.row_mut(y));
        }
        if let Some(s) = &self.sharpen {
            out = s.apply(&out);
        }
        // FlexColor converts to gray in the line handler, after the filters.
        if self.gray {
            for px in out.data.as_chunks_mut::<3>().0 {
                *px = [color::gray(px); 3];
            }
        }
        out
    }

    fn grayscale(&self) -> bool {
        self.gray
    }

    fn margin(&self) -> usize {
        self.sharpen.as_ref().map_or(0, ClassicSharpen::margin)
    }
}

/// `DarkColorFilter` 0x2ec024: neutralises noise near black on positives with EnhancedShadow.
struct DarkColorFilter {
    s: [f64; 3],
    t1: f64,
    t2: f64,
}

impl DarkColorFilter {
    fn new(c: &ImageCorrection, dark_std_dev: f32) -> Option<DarkColorFilter> {
        if !c.enhanced_shadow.unwrap_or(false) || c.film() != FilmType::Positive {
            return None;
        }
        let p = f64::from(dark_std_dev).min(10.0);
        let n = p.sqrt() * 3.0 + 10.0;
        let sh = c.shadow4();
        let s = [1, 2, 3].map(|i| (sh[i] * sh[i]) as f64 / 16383.0);
        let ms = s.iter().sum::<f64>() / 3.0;
        Some(DarkColorFilter {
            s,
            t1: ms + n,
            t2: ms + 4.0 * n,
        })
    }

    fn apply(&self, px: &mut [u16; 3]) {
        let v = px.map(f64::from);
        let avg = v.iter().sum::<f64>() / 3.0;
        if avg >= self.t2 {
            return;
        }
        let w = if avg < self.t1 {
            0.0
        } else {
            (avg - self.t1) / (self.t2 - self.t1)
        };
        let dev: f64 = (0..3).map(|c| v[c] - self.s[c]).sum();
        for c in 0..3 {
            px[c] = (self.s[c] + (1.0 - w) * (dev / 3.0) + (v[c] - self.s[c]) * w)
                .clamp(0.0, 16383.0) as u16;
        }
    }
}

/// Histogram auto levels (`CalculateAutoDensity` in histogram mode, §I.3) from a linear preview.
/// Sets Highlight/Shadow for R, G, B.
pub fn auto_levels(c: &mut ImageCorrection, preview_linear: &Image) {
    let g2 = gamma2_lut();
    let gneg = curves::gamma_neg(c.film(), c.enhanced_shadow.unwrap_or(false));
    let mut hist = [[0u64; 256]; 3];
    for px in preview_linear.data.chunks_exact(3) {
        for ch in 0..3 {
            let v = gneg[usize::from(g2[usize::from(px[ch].min(16383))])].clamp(0, 16383);
            hist[ch][(v >> 6) as usize] += 1;
        }
    }
    let area = |h: &[u64; 256], from_shadow: bool, pct: i64| -> i64 {
        let total: u64 = h.iter().sum();
        let f = if pct == 0 {
            0.008
        } else {
            (pct as f64 / 100.0).max(0.0)
        };
        let limit = f * total as f64;
        let mut cum = 0u64;
        let order: Box<dyn Iterator<Item = usize>> = if from_shadow {
            Box::new(0..256)
        } else {
            Box::new((0..256).rev())
        };
        let mut last = if from_shadow { 0 } else { 255 };
        for i in order {
            cum += h[i];
            last = i;
            if cum as f64 > limit {
                break;
            }
        }
        last as i64
    };
    let (auto_s, auto_h) = (c.auto_shadow.unwrap_or(0), c.auto_highlight.unwrap_or(0));
    let mut lo = [0i64; 3];
    let mut hi = [0i64; 3];
    for ch in 0..3 {
        lo[ch] = area(&hist[ch], true, auto_s.max(0)) << 6;
        hi[ch] = area(&hist[ch], false, auto_h.max(0)) << 6;
    }
    if !c.remove_cast_shadow.unwrap_or(false) {
        lo = [*lo.iter().min().unwrap(); 3];
    }
    if !c.remove_cast_highlight.unwrap_or(false) {
        hi = [*hi.iter().max().unwrap(); 3];
    }
    for ch in 0..3 {
        let range = hi[ch] - lo[ch];
        if auto_s <= -2 {
            lo[ch] = (lo[ch] + auto_s * range / 100).max(0);
        }
        if auto_h <= -2 {
            hi[ch] = (hi[ch] - auto_h * range / 100).min(16383);
        }
    }
    let mut highlight = c.highlight4().to_vec();
    let mut shadow = c.shadow4().to_vec();
    for ch in 0..3 {
        shadow[ch + 1] = lo[ch];
        highlight[ch + 1] = hi[ch].max(lo[ch] + 64);
    }
    c.highlight = Some(highlight);
    c.shadow = Some(shadow);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> Image {
        let mut img = Image::new(256, 1);
        for x in 0..256 {
            let v = (x * 64) as u16;
            img.data[x * 3..x * 3 + 3].copy_from_slice(&[v, v / 2, v / 4]);
        }
        img
    }

    #[test]
    fn classic_positive_is_monotone() {
        let out = Classic::new(&ImageCorrection::positive(), 2.0, 1.0).render(&ramp());
        let g: Vec<u16> = out.data.chunks(3).map(|p| p[1]).collect();
        assert!(g.windows(2).all(|w| w[1] >= w[0]));
    }

    #[test]
    fn auto_levels_removes_cast_when_asked() {
        let mut c = ImageCorrection {
            remove_cast_highlight: Some(true),
            remove_cast_shadow: Some(true),
            ..ImageCorrection::positive()
        };
        auto_levels(&mut c, &ramp());
        let h = c.highlight4();
        assert!(h[1] > h[2] && h[2] > h[3], "{h:?}");
    }

    #[test]
    fn gray_mode_outputs_equal_channels() {
        let c = ImageCorrection {
            mode: Some(2),
            ..ImageCorrection::positive()
        };
        let out = Classic::new(&c, 2.0, 1.0).render(&ramp());
        assert!(out.data.chunks(3).all(|p| p[0] == p[1] && p[1] == p[2]));
    }
}
