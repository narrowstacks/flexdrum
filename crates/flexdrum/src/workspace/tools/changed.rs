//! Which tools changed a picture: the dot on the rail.

use flexdrum_imaging::develop::{self, Adjustments, Sharpening};
use flexdrum_imaging::knobs::{KNOBS, Knob, Section};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tone;
use flexdrum_imaging::workflow::{self, EngineKind};

use super::Tool;

/// The knobs of `section` that do not have the value `at` gives for them.
fn moved(s: &ImageSetting, section: Section, at: impl Fn(&Knob, f32) -> f32) -> bool {
    KNOBS
        .iter()
        .filter(|k| k.section == section && k.shows(s))
        .any(|k| {
            k.get(s)
                .is_some_and(|v| (v - at(k, v)).abs() > k.step.max(0.001) * 0.01)
        })
}

/// Whether `tool` has changes on a picture with setting `s`: a value that is not where the
/// tool's Reset puts it. The film type, the conversion and FlexColor's levels have no such value,
/// because Flexdrum sets them itself: they count when they differ from `start`, the picture's
/// first setting.
pub(super) fn changed(tool: Tool, s: &ImageSetting, start: &ImageSetting) -> bool {
    let classic = develop::engine(s) == EngineKind::Classic;
    // FlexColor's own settings for a film type are not all at neutral: a color negative starts
    // with some saturation.
    let first = classic.then(|| workflow::default_setting(develop::film(s)));
    let from_neutral = |section| {
        moved(s, section, |k, _| {
            first.as_ref().and_then(|f| k.get(f)).unwrap_or(k.neutral)
        })
    };
    let sharpen = match develop::adjustments(s) {
        Adjustments::Classic { sharpen, .. } => sharpen,
        Adjustments::Negative { .. } => Sharpening::NEUTRAL,
    };
    match tool {
        Tool::Film => {
            (develop::film(s), develop::engine(s)) != (develop::film(start), develop::engine(start))
                || develop::gray_mix(s) != Default::default()
                || from_neutral(Section::Conversion)
        }
        Tool::Light => from_neutral(Section::Light),
        Tool::Balance => from_neutral(Section::Balance),
        Tool::Levels => {
            let off = develop::levels(s).is_some_and(|c| !c.apply_histogram());
            let levels = if classic {
                // With another first conversion, nobody knows what the first levels were.
                develop::engine(start) == EngineKind::Classic
                    && moved(s, Section::Levels, |k, now| k.get(start).unwrap_or(now))
            } else {
                from_neutral(Section::Levels)
            };
            off || levels || from_neutral(Section::OutputLevels)
        }
        Tool::Curves => {
            (0..tone::CURVES).any(|i| !tone::is_identity(&tone::curve(&s.correction, i)))
        }
        Tool::Color => from_neutral(Section::Color),
        Tool::Negative => {
            from_neutral(Section::Negative)
                || develop::negative_params(s).is_some_and(|p| p.reference_match.is_some())
        }
        Tool::Lut => develop::creative_lut(s).is_some(),
        Tool::Noise => {
            sharpen.color_noise != Sharpening::NEUTRAL.color_noise
                || develop::dust(s).grain
                || from_neutral(Section::Noise)
        }
        Tool::Sharpening => {
            sharpen.usm != Sharpening::NEUTRAL.usm || from_neutral(Section::Sharpening)
        }
        Tool::Dust => develop::dust(s).on || develop::dust_edits(s).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{TOOLS, Tool};
    use super::{EngineKind, ImageSetting, KNOBS, Section, changed, develop};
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
                let tool = match k.section {
                    Section::Conversion => Tool::Film,
                    Section::Light => Tool::Light,
                    Section::Balance => Tool::Balance,
                    Section::Levels | Section::OutputLevels => Tool::Levels,
                    Section::Noise => Tool::Noise,
                    Section::Sharpening => Tool::Sharpening,
                    Section::Negative => Tool::Negative,
                    Section::Lut => Tool::Lut,
                    Section::Dust => Tool::Dust,
                    Section::Color => Tool::Color,
                };
                assert_eq!(dots(&s, &start), [tool], "{:?} on {engine:?}", k.id);
            }
        }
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
