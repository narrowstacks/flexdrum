//! FlexColor's color stages after the tone LUT (docs/re/image-pipeline.md §I.5).

use serde::{Deserialize, Serialize};

use crate::curves::{self, MAX, Table};
use crate::settings::ImageCorrection;

/// `ColorMap14bit`: selective color correction plus saturation, as 6 hue regions x 3 channels.
pub struct ColorMap {
    /// coef[region][channel], already including saturation, divided by 100 at use.
    coef: [[f64; 3]; 6],
}

impl ColorMap {
    pub fn new(c: &ImageCorrection) -> Option<ColorMap> {
        if !c.apply_cc() {
            return None;
        }
        let cc = c.color_corr();
        let s = c.saturation.unwrap_or(0) as f64;
        // eColorType 1..6 = R,G,B,C,M,Y; cc(row, col) at (row-1)*6 + (col-1).
        let at = |row: usize, col: usize| cc[(row - 1) * 6 + (col - 1)] as f64;
        // Channel k loses the columns of the other two primaries and its own complement; the
        // same three regions also get the saturation term.
        const COLS: [[usize; 3]; 3] = [[2, 3, 4], [1, 3, 5], [1, 2, 6]];
        let mut coef = [[0.0; 3]; 6];
        for (region, row) in coef.iter_mut().enumerate() {
            for (k, v) in row.iter_mut().enumerate() {
                let cols = COLS[k];
                *v = cols.iter().map(|&col| at(region + 1, col)).sum::<f64>()
                    + if cols.contains(&(region + 1)) { s } else { 0.0 };
            }
        }
        coef.iter()
            .flatten()
            .any(|v| *v != 0.0)
            .then_some(ColorMap { coef })
    }

    pub fn apply(&self, px: &mut [u16]) {
        let (r, g, b) = (f64::from(px[0]), f64::from(px[1]), f64::from(px[2]));
        let w = [
            (r - g.max(b)).max(0.0),
            (g - r.max(b)).max(0.0),
            (b - r.max(g)).max(0.0),
            (g.min(b) - r).max(0.0),
            (r.min(b) - g).max(0.0),
            (r.min(g) - b).max(0.0),
        ];
        let v = [r, g, b];
        for k in 0..3 {
            let d: f64 = (0..6).map(|h| w[h] * self.coef[h][k]).sum::<f64>() / 100.0;
            px[k] = ((v[k] - d) as i16 as i32).clamp(0, MAX) as u16;
        }
    }
}

/// Lightness (`SetLightness` 0x2ea2d8 / `ApplyYGrad` 0x2e8b1c): a shadow-lifting curve on
/// Y = mean(R,G,B), added to each channel. Only positive values do anything.
pub struct Lightness(Table);

impl Lightness {
    pub fn new(c: &ImageCorrection) -> Option<Lightness> {
        let l = c.lightness.unwrap_or(0);
        (l > 0 && c.apply_sliders()).then(|| {
            Lightness(curves::point_curve(&[
                (0, 0),
                (2, 2 + l * 250 / 100),
                (50, 50),
                (255, 255),
            ]))
        })
    }

    pub fn apply(&self, px: &mut [u16]) {
        let y = (333 * (px[0] as i32 + px[1] as i32 + px[2] as i32) / 1000).min(MAX);
        let delta = self.0[y as usize] - y;
        for v in px.iter_mut() {
            *v = (*v as i32 + delta).clamp(0, MAX) as u16;
        }
    }
}

/// `RGBToGray` 0x2a2a34: `trunc(0.2125 R + 0.7154 G + 0.0721 B)`, clamped to 16383.
pub fn gray(px: &[u16]) -> u16 {
    (0.2125 * f64::from(px[0]) + 0.7154 * f64::from(px[1]) + 0.0721 * f64::from(px[2])).min(16383.0)
        as u16
}

/// How the modern engines derive gray from their three developed channels. Flexdrum's own
/// choice; the classic engine always uses FlexColor's `RGBToGray`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrayMix {
    /// FlexColor's luminance weights (`gray`).
    #[default]
    Luminance,
    Red,
    Green,
    Blue,
}

impl GrayMix {
    pub const ALL: [GrayMix; 4] = [
        GrayMix::Luminance,
        GrayMix::Red,
        GrayMix::Green,
        GrayMix::Blue,
    ];

    pub fn apply(self, px: &[u16]) -> u16 {
        match self {
            GrayMix::Luminance => gray(px),
            GrayMix::Red => px[0],
            GrayMix::Green => px[1],
            GrayMix::Blue => px[2],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturation_pushes_away_from_gray() {
        let c = ImageCorrection {
            saturation: Some(20),
            ..Default::default()
        };
        let m = ColorMap::new(&c).unwrap();
        let mut px = [10000, 6000, 6000];
        m.apply(&mut px);
        assert_eq!(px[0], 10000);
        assert!(px[1] < 6000 && px[2] < 6000);
        let mut gray = [5000, 5000, 5000];
        m.apply(&mut gray);
        assert_eq!(gray, [5000, 5000, 5000]);
    }

    #[test]
    fn gray_is_flexcolor_rgb_to_gray() {
        // 2125 + 3577 + 144.2, truncated.
        assert_eq!(gray(&[10000, 5000, 2000]), 5846);
        assert_eq!(gray(&[0, 1, 0]), 0);
        assert_eq!(gray(&[3, 3, 3]), 3);
        assert_eq!(gray(&[16383; 3]), 16383);
        assert_eq!(gray(&[20000, 20000, 20000]), 16383);
    }

    #[test]
    fn gray_mix_picks_a_channel_or_luminance() {
        let px = [10000, 5000, 2000];
        let got = GrayMix::ALL.map(|m| m.apply(&px));
        assert_eq!(got, [5846, 10000, 5000, 2000]);
    }

    #[test]
    fn neutral_settings_have_no_color_stage() {
        assert!(ColorMap::new(&ImageCorrection::default()).is_none());
        assert!(Lightness::new(&ImageCorrection::default()).is_none());
    }
}
