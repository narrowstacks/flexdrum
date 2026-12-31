//! Which tools changed a picture: the dot on the rail.

use flexdrum_imaging::develop::{self, Adjustments, Sharpening};
use flexdrum_imaging::knobs::{KNOBS, Knob, Section};
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting};
use flexdrum_imaging::tone;
use flexdrum_imaging::workflow::{self, EngineKind};

use super::Tool;

/// Whether a slider of `tool` does not have the value that `at` gives for it. `None` from `at`
/// leaves a slider out.
fn moved(s: &ImageSetting, tool: Tool, at: impl Fn(&Knob) -> Option<f32>) -> bool {
    let engine = develop::engine(s);
    KNOBS
        .iter()
        .filter(|k| Tool::of_knob(k, engine) == tool && k.shows(s))
        .any(|k| {
            (k.get(s).zip(at(k))).is_some_and(|(v, at)| (v - at).abs() > k.step.max(0.001) * 0.01)
        })
}

/// Whether the FlexColor levels that the fit of `start` made are still those of `s`. Another film
/// type or conversion makes a new fit, and nobody knows what its first levels and switches were.
fn same_fit(s: &ImageSetting, start: &ImageSetting) -> bool {
    let kind = |s| (develop::film(s), develop::engine(s));
    develop::engine(s) == EngineKind::Classic && kind(s) == kind(start)
}

/// Where Reset and a double-click put a slider on a picture with setting `s`, whose first setting
/// was `start`.
pub(in crate::workspace) fn reset_value(k: &Knob, s: &ImageSetting, start: &ImageSetting) -> f32 {
    let first = if develop::engine(s) != EngineKind::Classic {
        None
    } else if k.section == Section::Levels {
        same_fit(s, start).then(|| k.get(start)).flatten()
    } else {
        // FlexColor's own settings for a film type are not all at neutral: a color negative starts
        // with some saturation.
        k.get(&workflow::default_setting(develop::film(s)))
    };
    first.unwrap_or(k.neutral)
}

/// Whether `tool` has changes on a picture with setting `s`: a value that is not where the
/// tool's Reset puts it. The film type, the conversion, FlexColor's levels and its switches have no
/// such value, because Flexdrum or the scan's file sets them: they count when they differ from
/// `start`, the picture's first setting.
pub(super) fn changed(tool: Tool, s: &ImageSetting, start: &ImageSetting) -> bool {
    let classic = develop::engine(s) == EngineKind::Classic;
    let reset = |k: &Knob| reset_value(k, s, start);
    let sliders = || moved(s, tool, |k| Some(reset(k)));
    let kind = |s| (develop::film(s), develop::engine(s));
    let same_fit = same_fit(s, start);
    let switched =
        |f: fn(&ImageCorrection) -> bool| same_fit && f(&s.correction) != f(&start.correction);
    let sharpen = match develop::adjustments(s) {
        Adjustments::Classic { sharpen, .. } => sharpen,
        Adjustments::Negative { .. } => Sharpening::NEUTRAL,
    };
    match tool {
        Tool::Film => kind(s) != kind(start) || sliders(),
        Tool::Light => {
            let mix = !classic && develop::is_gray(s) && develop::gray_mix(s) != Default::default();
            mix || sliders() || switched(ImageCorrection::apply_sliders)
        }
        Tool::Balance => sliders(),
        Tool::Levels => {
            let off = develop::levels(s).is_some_and(|c| !c.apply_histogram());
            let levels = moved(s, tool, |k| match k.section {
                Section::Levels if classic => same_fit.then(|| reset(k)),
                _ => Some(reset(k)),
            });
            off || levels
                || (classic && s.correction.end_points() != [1, 1])
                || switched(|c| c.enhanced_shadow.unwrap_or(false))
                || switched(|c| c.remove_cast_shadow.unwrap_or(false))
                || switched(|c| c.remove_cast_highlight.unwrap_or(false))
        }
        Tool::Curves => {
            (0..tone::CURVES).any(|i| !tone::is_identity(&tone::curve(&s.correction, i)))
        }
        Tool::Color => sliders() || switched(ImageCorrection::apply_cc),
        Tool::Negative => {
            sliders() || develop::negative_params(s).is_some_and(|p| p.reference_match.is_some())
        }
        Tool::Lut => develop::creative_lut(s).is_some(),
        Tool::Noise => {
            sharpen.color_noise != Sharpening::NEUTRAL.color_noise
                || develop::dust(s).grain
                || sliders()
        }
        Tool::Sharpening => sharpen.usm != Sharpening::NEUTRAL.usm || sliders(),
        Tool::Dust => develop::dust(s).on || develop::dust_edits(s).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{TOOLS, Tool};
    use super::{
        EngineKind, ImageCorrection, ImageSetting, KNOBS, Section, changed, develop, reset_value,
    };
    use flexdrum_imaging::image::Image;
    use flexdrum_imaging::knobs::{KnobId, knob};
    use flexdrum_imaging::workflow::{self, Film};

    fn fitted(film: Film, engine: EngineKind) -> ImageSetting {
        let pixels = (0..64 * 64 * 3).map(|i| 3000 + (i * 37 % 20000) as u16);
        let image = Image::from_interleaved(64, pixels.collect());
        develop::fit(workflow::default_setting(film), engine, &image, false).unwrap()
    }

    fn dots(s: &ImageSetting, start: &ImageSetting) -> Vec<Tool> {
        let all = TOOLS.iter().map(|d| d.tool);
        all.filter(|&t| changed(t, s, start)).collect()
    }

    #[test]
    fn a_new_picture_has_no_changes() {
        for film in [
            Film::Positive,
            Film::ColorNegative,
            Film::BwNegative,
            Film::BwPositive,
        ] {
            for engine in [EngineKind::Classic, EngineKind::Print, EngineKind::Flat] {
                let s = fitted(film, engine);
                assert_eq!(dots(&s, &s), [], "{film:?} {engine:?}");
            }
        }
    }

    /// Every slider marks one tool, the one that shows it.
    #[test]
    fn a_moved_slider_marks_its_tool() {
        for engine in [EngineKind::Classic, EngineKind::Print] {
            let start = fitted(Film::ColorNegative, engine);
            for k in KNOBS.iter().filter(|k| k.shows(&start)) {
                // The dust level does nothing while the repair is off.
                if k.section == Section::Dust {
                    continue;
                }
                let mut s = start.clone();
                let to = if k.get(&s) == Some(k.max) {
                    k.min
                } else {
                    k.max
                };
                if !k.set(&mut s, to) || k.get(&s) == k.get(&start) {
                    continue;
                }
                let tool = Tool::of_knob(k, engine);
                assert_eq!(dots(&s, &start), [tool], "{:?} on {engine:?}", k.id);
            }
        }
    }

    /// The dot, the reset button of each slider and the double-click agree: after a reset of
    /// every slider the picture has no changes.
    #[test]
    fn a_reset_of_every_slider_leaves_no_mark() {
        for engine in [EngineKind::Classic, EngineKind::Print] {
            let start = fitted(Film::ColorNegative, engine);
            let mut s = start.clone();
            let shown = || KNOBS.iter().filter(|k| k.shows(&start));
            for k in shown() {
                k.set(&mut s, k.max);
            }
            for k in shown() {
                let to = reset_value(k, &s, &start);
                k.set(&mut s, to);
            }
            for k in shown() {
                let (now, first) = (k.get(&s).unwrap(), k.get(&start).unwrap());
                assert!(
                    (now - first).abs() <= k.step.max(0.001),
                    "{:?} on {engine:?}: {now} is not {first}",
                    k.id
                );
            }
        }
    }

    /// The controls that are not sliders.
    #[test]
    fn a_switch_marks_its_tool() {
        let start = fitted(Film::ColorNegative, EngineKind::Classic);
        let after = |set: fn(&mut ImageSetting)| {
            let mut s = start.clone();
            set(&mut s);
            dots(&s, &start)
        };
        assert_eq!(
            after(|s| s.correction.apply_sliders = Some(false)),
            [Tool::Light]
        );
        assert_eq!(
            after(|s| s.correction.apply_cc = Some(false)),
            [Tool::Color]
        );
        let switches: [fn(&mut ImageCorrection) -> &mut Option<bool>; 3] = [
            |c| &mut c.remove_cast_shadow,
            |c| &mut c.remove_cast_highlight,
            |c| &mut c.enhanced_shadow,
        ];
        for flip in switches {
            let mut s = start.clone();
            let on = flip(&mut s.correction);
            *on = Some(!on.unwrap_or(false));
            assert_eq!(dots(&s, &start), [Tool::Levels]);
        }
    }

    #[test]
    fn the_gray_mix_marks_light_and_only_on_a_gray_picture() {
        let start = fitted(Film::BwNegative, EngineKind::Print);
        let mut s = start.clone();
        develop::set_gray_mix(&mut s, develop::GrayMix::Red);
        assert_eq!(dots(&s, &start), [Tool::Light]);
        let start = fitted(Film::ColorNegative, EngineKind::Print);
        let mut s = start.clone();
        develop::set_gray_mix(&mut s, develop::GrayMix::Red);
        assert_eq!(dots(&s, &start), []);
    }

    #[test]
    fn a_new_film_type_marks_film_and_not_the_levels_of_its_new_fit() {
        let start = fitted(Film::Positive, EngineKind::Classic);
        let s = fitted(Film::ColorNegative, EngineKind::Classic);
        assert_eq!(dots(&s, &start), [Tool::Film]);
    }

    #[test]
    fn a_new_conversion_marks_the_film_tool() {
        let start = fitted(Film::ColorNegative, EngineKind::Classic);
        let s = fitted(Film::ColorNegative, EngineKind::Print);
        assert_eq!(dots(&s, &start), [Tool::Film]);
        assert_eq!(dots(&start, &s), [Tool::Film]);
    }

    #[test]
    fn a_value_back_at_its_reset_has_no_mark() {
        let start = fitted(Film::ColorNegative, EngineKind::Print);
        let k = knob(KnobId::Temperature);
        let mut s = start.clone();
        k.set(&mut s, 4000.);
        assert_eq!(dots(&s, &start), [Tool::Balance]);
        k.set(&mut s, k.neutral);
        assert_eq!(dots(&s, &start), []);
    }
}
