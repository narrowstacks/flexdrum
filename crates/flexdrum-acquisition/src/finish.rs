//! What a received scan becomes: its setting fitted, the batch's turn, skew and catalog applied,
//! and the 3F document built. The app and `flexctl` both finish scans here.

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::catalog::Catalog;
use flexdrum_imaging::develop::{self, EngineKind, Film, FitHints};
use flexdrum_imaging::document::{DateTime, ScanDocument};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::{self, ScanDetails};

/// The look a received scan starts from.
#[derive(Clone, Debug)]
pub enum ScanLook {
    /// The batch shares the preview's setting: levels for the classic engine are re-fitted per
    /// frame, negative parameters stay shared for consistency.
    Shared(ImageSetting),
    /// No shared setting (no preview, or a crop with its own film type or conversion): the
    /// frame is fitted on its own from the film's defaults.
    Own { film: Film, engine: EngineKind },
    /// Fitted by the caller (`flexctl`'s preset, engine and gray mix): kept as it is.
    Fitted(ImageSetting),
}

impl ScanLook {
    /// The setting for a scan of `size_cm` on the film, fitted on `image`: the scan or any
    /// downscaled copy of it (the fit reads 1024 px), such as its working copy.
    pub fn fit(self, image: &Image, size_cm: (f32, f32)) -> ImageSetting {
        match self {
            ScanLook::Shared(b) if develop::engine(&b) == EngineKind::Classic => {
                fit_for(EngineKind::Classic, b, image, FitHints::default())
            }
            ScanLook::Shared(s) | ScanLook::Fitted(s) => s,
            ScanLook::Own { film, engine } => fit_for(
                engine,
                workflow::default_setting(film),
                image,
                FitHints {
                    size_cm: Some(size_cm),
                    ..FitHints::default()
                },
            ),
        }
    }
}

/// What the batch planned for one frame when it started.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FramePlan {
    /// The crop's rotation, stored in FlexColor's keys so the file opens upright.
    pub orient: Orient,
    /// The crop's skew, degrees: Flexdrum's own key, the 3F keeps the unturned box.
    pub skew: f32,
    /// The roll and frame number the job got.
    pub catalog: Option<Catalog>,
}

/// The document a received scan becomes. `plan` is the batch's plan for the frame; without one
/// (a scan outside a batch) the setting is stored as fitted. `now` is the event's time, for the
/// 3F header.
pub fn finish_scan(
    image: Image,
    details: &ScanDetails,
    look: ScanLook,
    plan: Option<&FramePlan>,
    now: DateTime,
) -> ScanDocument {
    let mut setting = look.fit(&image, size_cm(&image, details.dpi as f32));
    if let Some(p) = plan {
        setting = p.orient.apply_to(setting);
        develop::set_skew(&mut setting, p.skew);
    }
    let mut doc = workflow::document_from_scan(image, details, setting, now);
    if let Some(p) = plan {
        doc.set_catalog(p.catalog.as_ref());
    }
    doc
}

/// `s` fitted to `image` with auto levels (positives get the classic engine), or `s` unchanged
/// when the fit fails.
pub fn fit_for(
    engine: EngineKind,
    s: ImageSetting,
    image: &Image,
    hints: FitHints,
) -> ImageSetting {
    develop::fit_with(s.clone(), engine, image, true, hints).unwrap_or(s)
}

/// Size on the film of an image scanned at `dpi`, cm.
pub fn size_cm(image: &Image, dpi: f32) -> (f32, f32) {
    let k = 2.54 / dpi.max(1.0);
    (image.width as f32 * k, image.height as f32 * k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::catalog::Roll;
    use flexdrum_imaging::document::Flavor;
    use flexdrum_imaging::settings::ImageDescription;

    const NOW: i64 = 1_765_100_000;

    /// A small scan with a gradient, a brighter frame and a dark rebate, so fits have work to do.
    fn image() -> Image {
        let (w, h) = (96usize, 64usize);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let inside = (8..88).contains(&x) && (6..58).contains(&y);
                let v = if inside {
                    9000 + (x * 300 + y * 200) as u16
                } else {
                    2500
                };
                data.extend_from_slice(&[v, v.saturating_sub(1500), v.saturating_sub(3000)]);
            }
        }
        Image::from_interleaved(w, data)
    }

    fn details() -> ScanDetails {
        crate::scan_details(&crate::tests::info(), true)
    }

    fn plan() -> FramePlan {
        FramePlan {
            orient: Orient {
                turns: 1,
                mirror: true,
            },
            skew: 1.5,
            catalog: Some(Catalog::new(Roll::new("2026-041"), Some("12".into()))),
        }
    }

    /// The bytes of `doc` saved as Flexdrum's 3F.
    fn saved(doc: &ScanDocument, name: &str) -> Vec<u8> {
        let p = std::env::temp_dir().join(format!("finish-{}-{name}.fff", std::process::id()));
        doc.save(&p, Flavor::Flexdrum).unwrap();
        let b = std::fs::read(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        b
    }

    fn finish(look: ScanLook, plan: Option<&FramePlan>) -> ScanDocument {
        finish_scan(image(), &details(), look, plan, DateTime::from_unix(NOW))
    }

    /// The app's scan-received steps as they were written inline before `finish_scan`.
    fn inline(
        base: Option<ImageSetting>,
        film: Film,
        engine: EngineKind,
        p: &FramePlan,
    ) -> ScanDocument {
        let image = image();
        let dpi = details().dpi as f32;
        let setting = match base {
            Some(b) if develop::engine(&b) == EngineKind::Classic => {
                fit_for(EngineKind::Classic, b, &image, FitHints::default())
            }
            Some(b) => b,
            None => fit_for(
                engine,
                workflow::default_setting(film),
                &image,
                FitHints {
                    size_cm: Some(size_cm(&image, dpi)),
                    ..FitHints::default()
                },
            ),
        };
        let mut setting = p.orient.apply_to(setting);
        develop::set_skew(&mut setting, p.skew);
        let mut doc =
            workflow::document_from_scan(image, &details(), setting, DateTime::from_unix(NOW));
        doc.set_catalog(p.catalog.as_ref());
        doc
    }

    /// The document's setting without what storing it adds (dates, info, flags, whether
    /// autofocus ran).
    fn stored(doc: &ScanDocument) -> ImageSetting {
        let mut s = doc.current();
        s.info = None;
        s.flags = None;
        if let Some(d) = s.description.as_mut() {
            d.auto_focus = None;
        }
        s.description = s.description.filter(|d| *d != ImageDescription::default());
        s.extra.remove("Created");
        s.extra.remove("Modified");
        s
    }

    fn negative(engine: EngineKind) -> ImageSetting {
        fit_for(
            engine,
            workflow::default_setting(Film::ColorNegative),
            &image(),
            FitHints::default(),
        )
    }

    #[test]
    fn saves_the_same_3f_as_the_inline_steps() {
        let p = plan();
        let positive = workflow::default_setting(Film::Positive);
        let cases = [
            (Some(positive.clone()), Film::Positive, EngineKind::Classic),
            (
                Some(negative(EngineKind::Flat)),
                Film::ColorNegative,
                EngineKind::Flat,
            ),
            (None, Film::ColorNegative, EngineKind::Print),
            (None, Film::BwNegative, EngineKind::Classic),
            (None, Film::Positive, EngineKind::Classic),
        ];
        for (i, (base, film, engine)) in cases.into_iter().enumerate() {
            let look = match &base {
                Some(b) => ScanLook::Shared(b.clone()),
                None => ScanLook::Own { film, engine },
            };
            let ours = saved(&finish(look, Some(&p)), &format!("ours{i}"));
            let theirs = saved(&inline(base, film, engine, &p), &format!("inline{i}"));
            assert!(ours == theirs, "case {i}: the saved 3F differs");
        }
    }

    #[test]
    fn a_shared_classic_look_refits_levels_per_frame() {
        let base = workflow::default_setting(Film::Positive);
        let doc = finish(ScanLook::Shared(base.clone()), None);
        let refit = fit_for(
            EngineKind::Classic,
            base.clone(),
            &image(),
            FitHints::default(),
        );
        assert_ne!(
            refit.correction, base.correction,
            "the fit should move the levels"
        );
        assert_eq!(doc.current().correction, refit.correction);
    }

    #[test]
    fn a_shared_negative_look_keeps_its_parameters() {
        let base = negative(EngineKind::Print);
        assert_eq!(develop::engine(&base), EngineKind::Print);
        let doc = finish(ScanLook::Shared(base.clone()), None);
        assert_eq!(stored(&doc), base);
    }

    /// What the app shows for a scan is what anything reading the file renders (#319): a shared
    /// Print look on a roll (base, ranges, crosstalk, roll) survives a save and reopen, and the
    /// reopened file develops to the same pixels.
    #[test]
    fn a_shared_roll_look_renders_the_same_from_the_saved_3f() {
        let mut base = negative(EngineKind::Print);
        let fit = develop::negative_params(&base).unwrap();
        assert!(develop::join_roll(&mut base, "R1", 3, &fit));
        let doc = finish(ScanLook::Shared(base), None);
        let p = std::env::temp_dir().join(format!("finish-{}-roll.fff", std::process::id()));
        doc.save(&p, Flavor::Flexdrum).unwrap();
        let reopened = ScanDocument::open(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        let params = |d: &ScanDocument| develop::negative_params(&d.current()).unwrap();
        assert_eq!(params(&reopened), params(&doc));
        assert!(params(&reopened).roll.is_some_and(|r| r.follow));
        let (shown, _) = doc.render().unwrap();
        let (again, _) = reopened.render().unwrap();
        assert!(
            shown.data == again.data,
            "the reopened scan renders differently"
        );
    }

    #[test]
    fn an_own_look_is_fitted_on_the_frame_with_its_size() {
        let doc = finish(
            ScanLook::Own {
                film: Film::ColorNegative,
                engine: EngineKind::Flat,
            },
            None,
        );
        let img = image();
        let want = fit_for(
            EngineKind::Flat,
            workflow::default_setting(Film::ColorNegative),
            &img,
            FitHints {
                size_cm: Some(size_cm(&img, 1600.0)),
                ..FitHints::default()
            },
        );
        assert_eq!(stored(&doc), want);
        assert_eq!(develop::engine(&doc.current()), EngineKind::Flat);
    }

    #[test]
    fn the_plan_turns_skews_and_catalogs_the_frame() {
        let p = plan();
        let doc = finish(
            ScanLook::Fitted(workflow::default_setting(Film::Positive)),
            Some(&p),
        );
        let s = doc.current();
        assert_eq!(Orient::of_setting(&s), p.orient);
        assert_eq!(develop::skew(&s), 1.5);
        assert_eq!(doc.catalog(), p.catalog);
        // The image stays as scanned: turn and skew are stored, not applied.
        assert_eq!((doc.image.width(), doc.image.height()), (96, 64));
    }

    #[test]
    fn the_3f_says_whether_autofocus_ran() {
        let doc = finish(
            ScanLook::Fitted(workflow::default_setting(Film::Positive)),
            None,
        );
        let flag = |d: &ScanDocument| d.current().description.and_then(|d| d.auto_focus);
        assert_eq!(flag(&doc), Some(false));
        let mut info = crate::tests::info();
        info.focus = flextight::focus::FocusUse::Corrected(120);
        let doc = workflow::document_from_scan(
            image(),
            &crate::scan_details(&info, false),
            workflow::default_setting(Film::Positive),
            DateTime::from_unix(NOW),
        );
        assert_eq!(flag(&doc), Some(true));
    }

    #[test]
    fn without_a_plan_a_fitted_setting_is_stored_as_it_is() {
        let mut s = workflow::default_setting(Film::Positive);
        s.description = Some(ImageDescription {
            rotation: Some(2),
            ..Default::default()
        });
        let doc = finish(ScanLook::Fitted(s.clone()), None);
        assert_eq!(stored(&doc), s);
        assert_eq!(doc.catalog(), None);
        // A plan stores its own orientation over the setting's.
        let doc = finish(ScanLook::Fitted(s), Some(&FramePlan::default()));
        assert_eq!(Orient::of_setting(&doc.current()), Orient::IDENTITY);
    }

    #[test]
    fn size_on_film_follows_the_dpi() {
        let (w, h) = size_cm(&image(), 254.0);
        assert!((w - 0.96).abs() < 1e-5 && (h - 0.64).abs() < 1e-5);
    }
}
