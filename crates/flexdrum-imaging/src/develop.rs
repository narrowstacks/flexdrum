//! Development: turning linear scan data into a corrected, oriented image using a setting.
//!
//! Every rule about what a setting means for the pixels lives here: which film and engine a
//! setting uses (positives always use the classic engine), fitting a setting to a scan, the
//! user-facing adjustments of each engine, orientation, and the render itself. The CLI, the
//! document's exports and the app's viewer all develop through this module, so they agree.

use crate::Result;
use crate::image::Image;
use crate::negative::{NegOutput, NegativeParams};
use crate::pipeline::{self, EngineChoice};
use crate::settings::{FilmType, ImageSetting};

/// Settings key holding the engine choice. FlexColor ignores it; the FlexColor save flavor drops it.
pub(crate) const ENGINE_KEY: &str = "FlexdrumEngine";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Film {
    Positive,
    ColorNegative,
    BwNegative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    /// FlexColor 4.8's pipeline.
    Classic,
    /// Density-based negative conversion, low contrast and unclipped.
    Flat,
    /// Density-based negative conversion with a print-like curve.
    Print,
}

pub fn film(s: &ImageSetting) -> Film {
    match s.correction.film() {
        FilmType::Positive => Film::Positive,
        FilmType::ColorNegative => Film::ColorNegative,
        FilmType::BwNegative => Film::BwNegative,
    }
}

pub fn engine(s: &ImageSetting) -> EngineKind {
    match choice(s) {
        EngineChoice::Classic => EngineKind::Classic,
        EngineChoice::Modern(p) => match p.output {
            NegOutput::Flat => EngineKind::Flat,
            NegOutput::Print { .. } => EngineKind::Print,
        },
    }
}

/// Fits `base` to a scan (any size; it is downscaled for analysis) and sets its engine.
/// Positives always get the classic engine, whatever `engine` asks for. `auto_levels` re-derives
/// the classic Highlight/Shadow values; leave it off to keep levels from a preset or the file.
pub fn fit(
    mut base: ImageSetting,
    engine: EngineKind,
    image: &Image,
    auto_levels: bool,
) -> Result<ImageSetting> {
    let engine = if film(&base) == Film::Positive {
        EngineKind::Classic
    } else {
        engine
    };
    let preview = image.downscale(1024);
    let choice = match engine {
        EngineKind::Classic => {
            if auto_levels {
                pipeline::auto_levels(&mut base.correction, &preview);
            }
            EngineChoice::Classic
        }
        EngineKind::Flat => EngineChoice::Modern(NegativeParams::analyze(
            &preview,
            None,
            NegOutput::Flat,
            0.1,
        )),
        EngineKind::Print => EngineChoice::Modern(NegativeParams::analyze(
            &preview,
            None,
            NegOutput::Print { contrast: 1.0 },
            0.5,
        )),
    };
    set_choice(&mut base, &choice)?;
    Ok(base)
}

/// The slider values of the engine a setting uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Adjustments {
    Classic {
        saturation: i64,
        contrast: i64,
        brightness: i64,
    },
    /// `print_contrast` is present for the Print engine only.
    Negative {
        exposure: f32,
        balance: [f32; 3],
        print_contrast: Option<f32>,
    },
}

pub fn adjustments(s: &ImageSetting) -> Adjustments {
    match choice(s) {
        EngineChoice::Classic => {
            let c = &s.correction;
            Adjustments::Classic {
                saturation: c.saturation.unwrap_or(0),
                contrast: c.contrast.unwrap_or(0),
                brightness: c.brightness.unwrap_or(0),
            }
        }
        EngineChoice::Modern(p) => Adjustments::Negative {
            exposure: p.exposure,
            balance: p.balance,
            print_contrast: match p.output {
                NegOutput::Print { contrast } => Some(contrast),
                NegOutput::Flat => None,
            },
        },
    }
}

/// Stores adjustments in a setting without changing its engine. Negative adjustments on a
/// classic setting are ignored, and so is a print contrast on the Flat engine.
pub fn set_adjustments(s: &mut ImageSetting, a: &Adjustments) {
    match *a {
        Adjustments::Classic {
            saturation,
            contrast,
            brightness,
        } => {
            s.correction.saturation = Some(saturation);
            s.correction.contrast = Some(contrast);
            s.correction.brightness = Some(brightness);
        }
        Adjustments::Negative {
            exposure,
            balance,
            print_contrast,
        } => {
            let EngineChoice::Modern(mut p) = choice(s) else {
                return;
            };
            p.exposure = exposure;
            p.balance = balance;
            if let (NegOutput::Print { .. }, Some(contrast)) = (p.output, print_contrast) {
                p.output = NegOutput::Print { contrast };
            }
            // Serializing NegativeParams to a plist cannot fail.
            let _ = set_choice(s, &EngineChoice::Modern(p));
        }
    }
}

/// `onto` with the orientation (the image description) of `from`, when `from` has one.
pub fn keep_orientation(from: &ImageSetting, onto: ImageSetting) -> ImageSetting {
    ImageSetting {
        description: from.description.clone().or(onto.description),
        ..onto
    }
}

/// The setting as FlexColor understands it: Flexdrum's engine removed, so it develops classic.
pub fn flexcolor_setting(s: &ImageSetting) -> ImageSetting {
    let mut s = s.clone();
    s.extra.remove(ENGINE_KEY);
    s
}

/// A developed image: 14-bit gamma-encoded RGB, and whether the setting is a gray mode.
pub struct Developed {
    pub image: Image,
    pub gray: bool,
}

/// Develops linear 14-bit RGB (any size) with a setting. `dark_std_dev` is the scan's dark noise
/// level (`ScanDocument::dark_std_dev`). `orient` mirrors and rotates as the setting asks.
pub fn develop(linear: &Image, s: &ImageSetting, dark_std_dev: f32, orient: bool) -> Developed {
    let engine = pipeline::engine(&choice(s), &s.correction, dark_std_dev);
    let image = engine.render(linear);
    Developed {
        image: if orient {
            orient_image(image, s)
        } else {
            image
        },
        gray: engine.grayscale(),
    }
}

/// Mirror then rotate as the setting's ImageDescription asks.
pub fn orient_image(img: Image, s: &ImageSetting) -> Image {
    let d = s.description.clone().unwrap_or_default();
    let img = if d.mirror.unwrap_or(false) {
        img.mirror()
    } else {
        img
    };
    img.rotate(d.rotation.unwrap_or(0).clamp(0, 3) as u32)
}

fn choice(s: &ImageSetting) -> EngineChoice {
    s.extra
        .get(ENGINE_KEY)
        .and_then(|v| plist::from_value(v).ok())
        .unwrap_or(EngineChoice::Classic)
}

fn set_choice(s: &mut ImageSetting, choice: &EngineChoice) -> Result<()> {
    if *choice == EngineChoice::Classic {
        s.extra.remove(ENGINE_KEY);
    } else {
        s.extra.insert(ENGINE_KEY.into(), plist::to_value(choice)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{ENCODING_SQRT16, SOFTWARE, ScanDocument, SourceInfo};
    use crate::settings::{FromPlist, ImageCorrection, ImageDescription, ScanMetadata, ToPlist};
    use crate::workflow::default_setting;

    /// A color negative-ish scan: orange base, a density ramp across the frame.
    fn negative_scan() -> Image {
        let mut img = Image::new(64, 48);
        for y in 0..48 {
            for x in 0..64 {
                let t = 1.0 - 0.8 * (x + y * 64) as f32 / (64.0 * 48.0);
                let px = [0.80 * t, 0.55 * t, 0.30 * t].map(|v| (v * 16383.0) as u16);
                let i = (y * 64 + x) * 3;
                img.data[i..i + 3].copy_from_slice(&px);
            }
        }
        img
    }

    fn doc_with_dark(dark: f64, setting: ImageSetting) -> ScanDocument {
        let mut img = Image::new(40, 30);
        for (i, v) in img.data.iter_mut().enumerate() {
            // Right at black, where the dark color filter acts.
            *v = if i % 3 == 0 { (i / 3 % 3) as u16 } else { 0 };
        }
        let meta = ScanMetadata {
            format_version: 1,
            encoding: ENCODING_SQRT16.into(),
            dpi: 3200.0,
            software: SOFTWARE.into(),
            scanner: None,
            serial: None,
            frame_name: None,
            take: None,
            field_width_cm: None,
            integration_time: None,
            dark_std_dev: Some(dark),
            white_target: None,
            extra: Default::default(),
        };
        ScanDocument::new(
            img,
            3200.0,
            setting,
            meta,
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM"),
        )
    }

    #[test]
    fn engine_choice_is_stored_in_the_setting() {
        let s = fit(
            default_setting(Film::ColorNegative),
            EngineKind::Print,
            &negative_scan(),
            false,
        )
        .unwrap();
        let back = ImageSetting::from_plist(&s.to_plist()).unwrap();
        assert_eq!(engine(&back), EngineKind::Print);
        assert_eq!(adjustments(&back), adjustments(&s));
        assert_eq!(engine(&flexcolor_setting(&back)), EngineKind::Classic);
    }

    #[test]
    fn positives_always_fit_to_classic() {
        for e in [EngineKind::Flat, EngineKind::Print] {
            let s = fit(default_setting(Film::Positive), e, &negative_scan(), true).unwrap();
            assert_eq!(engine(&s), EngineKind::Classic);
            assert_eq!(film(&s), Film::Positive);
        }
        let s = fit(
            default_setting(Film::BwNegative),
            EngineKind::Flat,
            &negative_scan(),
            true,
        )
        .unwrap();
        assert_eq!(engine(&s), EngineKind::Flat);
    }

    #[test]
    fn adjustments_round_trip_per_engine() {
        let scan = negative_scan();
        let cases = [
            (
                Film::Positive,
                EngineKind::Classic,
                Adjustments::Classic {
                    saturation: 12,
                    contrast: -7,
                    brightness: 3,
                },
            ),
            (
                Film::ColorNegative,
                EngineKind::Flat,
                Adjustments::Negative {
                    exposure: 0.5,
                    balance: [0.1, -0.05, 0.02],
                    print_contrast: None,
                },
            ),
            (
                Film::ColorNegative,
                EngineKind::Print,
                Adjustments::Negative {
                    exposure: -0.25,
                    balance: [0.0, 0.03, -0.1],
                    print_contrast: Some(1.8),
                },
            ),
        ];
        for (f, e, a) in cases {
            let mut s = fit(default_setting(f), e, &scan, false).unwrap();
            set_adjustments(&mut s, &a);
            assert_eq!(engine(&s), e);
            let back = ImageSetting::from_plist(&s.to_plist()).unwrap();
            assert_eq!(adjustments(&back), a, "{e:?}");
        }
    }

    #[test]
    fn keep_orientation_carries_rotation_and_mirror() {
        let mut from = default_setting(Film::Positive);
        from.description = Some(ImageDescription {
            rotation: Some(3),
            mirror: Some(true),
            ..Default::default()
        });
        let kept = keep_orientation(&from, default_setting(Film::ColorNegative));
        assert_eq!(kept.description, from.description);
        assert_eq!(film(&kept), Film::ColorNegative);
    }

    #[test]
    fn oriented_develop_equals_the_document_render() {
        let mut s = ImageSetting::new("x", ImageCorrection::positive());
        s.description = Some(ImageDescription {
            rotation: Some(1),
            mirror: Some(true),
            ..Default::default()
        });
        let doc = doc_with_dark(2.0, s.clone());
        let (rendered, gray) = doc.render();
        let d = develop(&doc.image, &s, doc.dark_std_dev(), true);
        assert_eq!((d.image.width, d.image.height), (30, 40));
        assert_eq!(d.image.data, rendered.data);
        assert_eq!(d.gray, gray);
    }

    #[test]
    fn develop_uses_the_scan_dark_noise_level() {
        // A positive with EnhancedShadow runs the dark color filter, which depends on the scan's
        // dark noise level. The viewer must develop with the same level as the export.
        let mut c = ImageCorrection::positive();
        c.enhanced_shadow = Some(true);
        c.shadow = Some(vec![0; 4]);
        let s = ImageSetting::new("x", c);
        let doc = doc_with_dark(6.0, s.clone());
        assert_eq!(doc.dark_std_dev(), 6.0);
        let (export, _) = doc.render();
        let on_screen = develop(&doc.image, &s, doc.dark_std_dev(), true).image;
        assert_eq!(on_screen.data, export.data);
        let old_viewer = develop(&doc.image, &s, 2.0, true).image;
        assert_ne!(old_viewer.data, export.data);
    }
}
