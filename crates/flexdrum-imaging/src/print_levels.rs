//! The Print engine's levels: FlexColor's histogram adjustments (shadow, midtone, highlight and
//! the neutral point of each channel) on the developed picture, before the gradation curves.
//!
//! They are not FlexColor's own keys. Those are levels of the scan before the FlexColor
//! conversion, which its fit sets, so a picture that changes to Print would keep levels that mean
//! nothing there. The tools that edit and apply them are the same ([`crate::tone`],
//! [`crate::curves::final_luts`]): they get the levels as a correction.

use serde::{Deserialize, Serialize};

use crate::curves::MAX;
use crate::settings::{FilmType, ImageCorrection};
use crate::tone::{self, End, LEVEL_MAX};

/// The levels, in FlexColor's 8-bit units; the arrays are R, G, B.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct PrintLevels {
    /// Off, the levels keep their values and do nothing.
    pub apply: bool,
    pub shadow: [i64; 3],
    pub highlight: [i64; 3],
    /// FlexColor's Gamma: 2 changes nothing (see [`tone::midtone`]).
    pub gamma: f64,
    /// The neutral point (see [`tone::neutral`]).
    pub gray: [i64; 3],
}

impl Default for PrintLevels {
    fn default() -> PrintLevels {
        PrintLevels {
            apply: true,
            shadow: [0; 3],
            highlight: [LEVEL_MAX; 3],
            gamma: 2.0,
            gray: [128; 3],
        }
    }
}

impl PrintLevels {
    /// Whether the picture is the same without them.
    pub fn changes_nothing(&self) -> bool {
        !self.apply
            || *self
                == PrintLevels {
                    apply: self.apply,
                    ..PrintLevels::default()
                }
    }

    /// The levels as a correction that holds nothing else, for the tools that edit and apply
    /// FlexColor's.
    pub fn correction(&self) -> ImageCorrection {
        // The top level is the end of the scale, so that a neutral highlight clips nothing.
        let to14 = |v: i64| {
            if v >= LEVEL_MAX {
                i64::from(MAX)
            } else {
                v.max(0) << 6
            }
        };
        let four = |all: i64, v: [i64; 3]| Some(vec![all, v[0], v[1], v[2]]);
        let (lo, hi) = (self.shadow.map(to14), self.highlight.map(to14));
        ImageCorrection {
            film_type: Some(FilmType::Positive as i64),
            apply_histogram: Some(self.apply),
            shadow: four(lo[0].min(lo[1]).min(lo[2]), lo),
            highlight: four(hi[0].max(hi[1]).max(hi[2]), hi),
            gamma: Some(self.gamma),
            gray: four(128, self.gray),
            ..ImageCorrection::default()
        }
    }

    /// The levels that `c` holds (see [`PrintLevels::correction`]).
    pub fn from_correction(c: &ImageCorrection) -> PrintLevels {
        let end = |end| [1, 2, 3].map(|ch| tone::level(c, ch, end));
        PrintLevels {
            apply: c.apply_histogram(),
            shadow: end(End::Shadow),
            highlight: end(End::Highlight),
            gamma: c.gamma(),
            gray: tone::neutral(c),
        }
    }

    /// The same levels for a gray picture, which has one channel and no color to balance.
    pub fn for_gray(&self) -> PrintLevels {
        let c = self.correction();
        PrintLevels {
            shadow: [tone::level(&c, 0, End::Shadow); 3],
            highlight: [tone::level(&c, 0, End::Highlight); 3],
            gray: [128; 3],
            ..*self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::{self, EngineKind};
    use crate::image::Image;
    use crate::paste::{PasteGroup, PasteGroups, paste_groups};
    use crate::settings::ImageSetting;
    use crate::tone::Pick;
    use crate::workflow::{Film, default_setting};

    /// A ramp with a cast, thin to dense, and its fit.
    fn fitted(film: Film, engine: EngineKind) -> (ImageSetting, Image) {
        let data = (0..64 * 64)
            .flat_map(|n| [300 + n * 2, 250 + n * 2, 200 + n * 2].map(|v| v as u16))
            .collect();
        let img = Image::from_interleaved(64, data);
        let s = develop::fit(default_setting(film), engine, &img, false).unwrap();
        (s, img)
    }

    fn render(s: &ImageSetting, img: &Image) -> Image {
        develop::render_engine(s, 0.0, 3200.0, 1.0).render(img)
    }

    #[test]
    fn a_neutral_sample_takes_the_color_out_of_the_levels() {
        let mut c = PrintLevels {
            apply: false,
            shadow: [0, 30, 60],
            highlight: [60, 200, 250],
            gray: [150, 128, 120],
            ..PrintLevels::default()
        }
        .correction();
        assert!(tone::even_levels(&mut c));
        let l = PrintLevels::from_correction(&c);
        assert_eq!((l.shadow, l.highlight), ([30; 3], [170; 3]));
        assert_eq!((l.gray, l.apply), ([128; 3], false));
        assert!(!tone::even_levels(&mut c));
    }

    #[test]
    fn levels_come_before_the_curves_on_negatives_slides_and_gray() {
        for film in [Film::ColorNegative, Film::Positive, Film::BwNegative] {
            let (s, img) = fitted(film, EngineKind::Print);
            let plain = render(&s, &img);
            let mut l = s.clone();
            assert!(develop::edit_levels(&mut l, |c| {
                tone::set_level(c, 0, End::Shadow, 40)
                    && tone::set_level(c, 0, End::Highlight, 200)
                    && tone::set_midtone(c, 130)
            }));
            let leveled = render(&l, &img);
            let mid = crate::curves::gamma(2.3);
            for (p, q) in plain.data.iter().zip(&leveled.data) {
                let u = (i32::from(*p) - (40 << 6)).clamp(0, 160 << 6) * MAX / (160 << 6);
                let want = mid[u as usize];
                // The table climbs at most 64 a step, as FlexColor's.
                assert!(
                    (i32::from(*q) - want).abs() <= 64 * 8,
                    "{film:?} {p}: {q} {want}"
                );
            }
            // A curve then reads the picture with the levels.
            let invert = [(0, 255), (255, 0)];
            let mut both = l.clone();
            tone::set_curve(&mut both.correction, 0, &invert);
            for (p, q) in leveled.data.iter().zip(&render(&both, &img).data) {
                assert!((i32::from(*p) + i32::from(*q) - MAX).abs() <= 2, "{film:?}");
            }
            // The histogram over the levels counts the picture without them.
            assert_eq!(tone::levels_input(&both, 0.0, &img).data, plain.data);
            // Off, they change nothing and stay stored.
            develop::edit_levels(&mut l, |c| {
                c.apply_histogram = Some(false);
                true
            });
            assert_eq!(render(&l, &img).data, plain.data);
            assert_eq!(develop::print_levels(&l).unwrap().shadow, [40; 3]);
        }
    }

    #[test]
    fn levels_are_kept_apart_from_flexcolors() {
        let (s, img) = fitted(Film::ColorNegative, EngineKind::Print);
        // FlexColor's levels in the same setting do nothing on Print.
        let mut c = s.clone();
        c.correction.shadow = Some(vec![4000; 4]);
        assert_eq!(render(&c, &img).data, render(&s, &img).data);
        let mut l = s.clone();
        develop::edit_levels(&mut l, |c| tone::set_level(c, 1, End::Shadow, 30));
        assert_eq!(l.correction, s.correction);
        // Auto keeps them; Flat has none; FlexColor never sees them.
        let auto = develop::auto_correct(&l, &img, None, Default::default());
        assert_eq!(develop::print_levels(&auto), develop::print_levels(&l));
        let (mut flat, _) = fitted(Film::ColorNegative, EngineKind::Flat);
        assert!(develop::levels(&flat).is_none());
        assert!(!develop::edit_levels(&mut flat, |_| true));
        assert!(develop::flexcolor_setting(&l).extra.is_empty());
        // They move with Tone, and a reset leaves nothing behind.
        let tone_only = PasteGroups::NONE.with(PasteGroup::Tone, true);
        let pasted = paste_groups(&l, &s, tone_only);
        assert_eq!(develop::print_levels(&pasted), develop::print_levels(&l));
        assert!(develop::edit_levels(&mut l, tone::reset_levels));
        assert_eq!(l, s);
        assert!(!develop::edit_levels(&mut l, tone::reset_levels));
    }

    #[test]
    fn the_pickers_make_a_tone_black_or_white() {
        let (mut s, img) = fitted(Film::ColorNegative, EngineKind::Print);
        let patch = [
            img.data[600 * 3],
            img.data[600 * 3 + 1],
            img.data[600 * 3 + 2],
        ];
        let one = Image::from_interleaved(1, patch.to_vec());
        assert!(tone::pick_level(
            &mut s,
            0.0,
            Pick::Highlight,
            &[patch],
            true
        ));
        let out = render(&s, &one);
        assert!(out.data.iter().all(|&v| v > 16_100), "{:?}", out.data);
    }

    #[test]
    fn a_correction_keeps_the_levels() {
        let l = PrintLevels {
            apply: false,
            shadow: [3, 20, 41],
            highlight: [255, 200, 131],
            gamma: 2.25,
            gray: [102, 142, 103],
        };
        assert_eq!(PrintLevels::from_correction(&l.correction()), l);
        let d = PrintLevels::default();
        assert_eq!(PrintLevels::from_correction(&d.correction()), d);
        assert!(d.changes_nothing() && l.changes_nothing());
        assert!(!PrintLevels { apply: true, ..l }.changes_nothing());
    }
}
