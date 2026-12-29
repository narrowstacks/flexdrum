//! The Print engines' tone sliders: Highlights, Shadows, Whites and Blacks, one curve that both
//! the negative and the slide engine apply before their print curve.
//!
//! It works on a brightness scale where 0 is the fit's black and 1 its white, and what lies past
//! either end is still there. So Whites down and Blacks up bring back detail that the print curve
//! would clip.

use serde::{Deserialize, Serialize};

/// How far Whites and Blacks at full strength move their end of the scale.
const END: f32 = 0.2;
/// How far Highlights and Shadows at full strength move the scale where they act most.
const REGION: f32 = 0.14;
/// Where Shadows acts most; Highlights acts most at 1 less this.
const REGION_PEAK: f32 = 0.4;

/// The sliders, each -1 to 1: 0 changes nothing, and more is brighter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintTone {
    #[serde(rename = "Highlights")]
    pub highlights: f32,
    #[serde(rename = "Shadows")]
    pub shadows: f32,
    #[serde(rename = "Whites")]
    pub whites: f32,
    #[serde(rename = "Blacks")]
    pub blacks: f32,
}

impl PrintTone {
    pub fn is_neutral(&self) -> bool {
        *self == PrintTone::default()
    }

    /// `x` on the brightness scale after the sliders. Rises with `x` at every setting, so no two
    /// tones ever swap: each of the two steps keeps a slope above 0 on its own.
    pub fn apply(&self, x: f32) -> f32 {
        if self.is_neutral() {
            return x;
        }
        let limit = |v: f32| v.clamp(-1.0, 1.0);
        // Whites and Blacks move their end and fade out toward the other one.
        let x = x + END * (limit(self.whites) * end(x) + limit(self.blacks) * end(1.0 - x));
        // Highlights and Shadows bend the scale between ends that stay in place.
        x + REGION * (limit(self.highlights) * region(1.0 - x) + limit(self.shadows) * region(x))
    }
}

/// Weight of the white end at `x`: 0 up to black, 1 at white, then on in a straight line.
fn end(x: f32) -> f32 {
    if x > 1.0 {
        1.0 + 3.0 * (x - 1.0)
    } else {
        x.max(0.0).powi(3)
    }
}

/// Weight of the shadows at `x`: 0 at and past both ends, 1 at [`REGION_PEAK`].
fn region(x: f32) -> f32 {
    let bump = |x: f32| x * x * (1.0 - x).powi(3);
    bump(x.clamp(0.0, 1.0)) / bump(REGION_PEAK)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: [f32; 3] = [-1.0, 0.0, 1.0];

    #[test]
    fn every_setting_rises() {
        for highlights in ONE {
            for shadows in ONE {
                for whites in ONE {
                    for blacks in ONE {
                        let t = PrintTone {
                            highlights,
                            shadows,
                            whites,
                            blacks,
                        };
                        let y: Vec<f32> =
                            (-1000..=2000).map(|i| t.apply(i as f32 / 1000.0)).collect();
                        assert!(y.windows(2).all(|w| w[1] > w[0]), "{t:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn each_slider_moves_its_own_tones() {
        let at = |t: PrintTone| [0.0, 0.3, 0.7, 1.0].map(|x| t.apply(x) - x);
        let d = PrintTone::default();
        assert_eq!(at(d), [0.0; 4]);
        let h = at(PrintTone {
            highlights: 1.0,
            ..d
        });
        assert!(h[0] == 0.0 && h[3] == 0.0 && h[2] > 2.0 * h[1], "{h:?}");
        let s = at(PrintTone { shadows: 1.0, ..d });
        assert!(s[0] == 0.0 && s[3] == 0.0 && s[1] > 2.0 * s[2], "{s:?}");
        let w = at(PrintTone { whites: 1.0, ..d });
        assert!(w[0] == 0.0 && w[1] < 0.01 && w[3] > 0.19, "{w:?}");
        let b = at(PrintTone { blacks: 1.0, ..d });
        assert!(b[3] == 0.0 && b[2] < 0.01 && b[0] > 0.19, "{b:?}");
        // Down is as strong as up.
        let down = at(PrintTone { shadows: -1.0, ..d });
        assert!((down[1] + s[1]).abs() < 1e-6);
    }
}
