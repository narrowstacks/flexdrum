//! What a received scan becomes: its setting fitted, the batch's turn, skew and catalog applied,
//! and the 3F document built. The app and `flexctl` both finish scans here, and both fit a new
//! scan or preview through [`fit`], which builds the fit's hints the one way.

use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::catalog::Catalog;
use flexdrum_imaging::detect;
use flexdrum_imaging::develop::{self, EngineKind, Film, FitHints, GrayMix};
use flexdrum_imaging::document::{DateTime, ScanDocument};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::negative::NegativeParams;
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::roll;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::setups::{self, Setup};
use flexdrum_imaging::workflow::{self, ScanDetails};

/// The look a received scan starts from.
#[derive(Clone, Debug)]
pub enum ScanLook {
    /// The batch shares the preview's setting, refitted on each frame: levels for the classic
    /// engine; film base and density ranges for a negative on Print or Flat, which keeps the
    /// look's exposure, balance, print contrast and crosstalk. A roll fit the user made (Fit
    /// roll over the preview's crops) is kept and followed instead; an automatic one is not.
    Shared(ImageSetting),
    /// No shared setting (no preview, or a crop with its own film type or conversion): the
    /// frame is fitted on its own from the film's defaults, with the setup new pictures of the
    /// film start from, as a preview is.
    Own {
        film: Film,
        engine: EngineKind,
        setup: Option<Arc<Setup>>,
    },
    /// Already fitted (`flexctl`'s preset, engine and gray mix, or [`ScanLook::of_preview`]):
    /// kept as it is.
    Fitted(ImageSetting),
}

impl ScanLook {
    /// The look of a scan made from a preview that has the setting `s`. A `single` scan, of
    /// the preview's only crop, keeps the fit that the preview showed on Print or Flat, so its colors do not
    /// move. A strip's preview has one fit for all its pictures (a roll), so a scan from it is
    /// still fitted again, and so are the levels of the classic engine.
    pub fn of_preview(s: ImageSetting, single: bool) -> ScanLook {
        let one_picture = develop::negative_params(&s).is_some_and(|p| p.roll.is_none());
        if single && one_picture {
            ScanLook::Fitted(s)
        } else {
            ScanLook::Shared(s)
        }
    }

    /// The setting for a scan of `size_cm` on the film, fitted on `image`: the scan or any
    /// downscaled copy of it (the fit reads 1024 px), such as its working copy.
    pub fn fit(self, image: &Image, size_cm: (f32, f32)) -> ImageSetting {
        let hints = fit_hints(Some(size_cm), None);
        match self {
            ScanLook::Shared(b) if develop::engine(&b) == EngineKind::Classic => {
                fit_for(EngineKind::Classic, b, image, FitHints::default())
            }
            // The preview's base and ranges fit the preview, not this frame, unless the user
            // fitted them as a roll on purpose (#319).
            ScanLook::Shared(b)
                if develop::negative_params(&b).is_some_and(|p| !p.on_explicit_roll()) =>
            {
                develop::auto_correct(&b, image, None, hints)
            }
            ScanLook::Shared(s) | ScanLook::Fitted(s) => s,
            ScanLook::Own {
                film,
                engine,
                setup,
            } => setups::start(setup.as_deref(), film, engine, |s| {
                fit_for(engine, s, image, hints)
            }),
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

/// One frame of a finished batch, for [`batch_roll`]: its setting, its pixels (the scan or a
/// working copy of it) and its size on the film, cm.
pub struct BatchFrame<'a> {
    pub setting: &'a ImageSetting,
    pub image: &'a Image,
    pub size_cm: (f32, f32),
}

/// Whether a frame of a batch joins its roll fit: on Print or Flat, and of the same film type as
/// the batch's `look`, because the fit depends on the film.
pub fn shares_batch_roll(look: &ImageSetting, frame: &ImageSetting) -> bool {
    develop::negative_params(frame).is_some() && develop::film(frame) == develop::film(look)
}

/// The roll fit a finished batch's frames share (#319): one film base and set of density ranges
/// over the batch's own scans of the look's film ([`shares_batch_roll`]), with [`roll::fit`] as Fit roll over marked scans uses it. Each
/// frame then joins it with [`develop::join_roll`] (not explicit), keeping its adjustments and
/// the "Use roll fit" choice. `look` is the preview's look the frames started from. None when
/// there is nothing to share: fewer than two Print or Flat frames, "Fit each scan on its own"
/// (`alone`), or a look on a roll the user fitted, which the scans already follow.
pub fn batch_roll(
    look: &ImageSetting,
    frames: &[BatchFrame<'_>],
    alone: bool,
) -> Option<NegativeParams> {
    let film = develop::film(look);
    let params = develop::negative_params(look)?;
    let scans: Vec<(&Image, (f32, f32))> = frames
        .iter()
        .filter(|f| shares_batch_roll(look, f.setting))
        .map(|f| (f.image, f.size_cm))
        .collect();
    if alone || params.on_explicit_roll() || scans.len() < 2 {
        return None;
    }
    // The batch's own output, not whichever frame came first (#442).
    Some(roll::fit_scans(&scans, film, params.output))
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

/// What the fit knows about the film, built the same way for the app and `flexctl`: the image's
/// size on the film, and for a preview the holder's nominal picture size from its frame name.
/// A scan gets no nominal size, since it may be a crop smaller than the holder's picture.
pub fn fit_hints(size_cm: Option<(f32, f32)>, preview_frame: Option<&str>) -> FitHints<'static> {
    FitHints {
        size_cm,
        nominal_cm: preview_frame.and_then(detect::nominal_from_name),
        sample: None,
    }
}

/// How to fit a new scan or preview (see [`fit`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitRequest {
    pub engine: EngineKind,
    /// Re-derive the classic levels; off keeps levels from a preset.
    pub auto_levels: bool,
    /// Fade restoration for color slides on Print or Flat (`flexctl --restore-fade`).
    pub restore_fade: Option<f32>,
    /// Dense-shadow recovery for slides on Print (`flexctl --dark-detail`).
    pub dark_detail: Option<f32>,
    /// The gray mix to store; `None` leaves the setting's own.
    pub gray_mix: Option<GrayMix>,
}

impl FitRequest {
    /// The app's fit: auto levels on, nothing else.
    pub fn auto(engine: EngineKind) -> Self {
        FitRequest {
            engine,
            auto_levels: true,
            restore_fade: None,
            dark_detail: None,
            gray_mix: None,
        }
    }
}

/// A fitted setting, with what the caller should tell the user.
#[derive(Clone, Debug)]
pub struct Fitted {
    pub setting: ImageSetting,
    pub notes: Vec<String>,
}

/// `base` fitted on `image` (the scan or any downscaled copy of it) for a new scan or preview.
/// `size_cm` is the full scan's size on the film ([`size_cm`]), when its dpi is known;
/// `preview_frame` is the holder
/// frame's name when the image is a preview. The hints come from [`fit_hints`], so the app and
/// `flexctl` fit the same frame the same way.
pub fn fit(
    base: ImageSetting,
    image: &Image,
    size_cm: Option<(f32, f32)>,
    preview_frame: Option<&str>,
    req: FitRequest,
) -> flexdrum_imaging::Result<Fitted> {
    let hints = fit_hints(size_cm, preview_frame);
    let mut setting = develop::fit_with(base, req.engine, image, req.auto_levels, hints)?;
    let mut notes = Vec::new();
    if let Some(r) = req.restore_fade {
        match develop::restore_fade(&setting, r, image, None, hints) {
            Some(s) => setting = s,
            None => notes.push(
                "fade restoration applies only to color slides on the Print or Flat engine".into(),
            ),
        }
    }
    if let Some(v) = req.dark_detail {
        if develop::shadow_recovery(&setting).is_some() {
            develop::set_shadow_recovery(&mut setting, v);
        } else {
            notes.push("shadow recovery applies only to slides on the Print engine".into());
        }
    }
    if let Some(mix) = req.gray_mix {
        develop::set_gray_mix(&mut setting, mix);
    }
    Ok(Fitted { setting, notes })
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
    use flexdrum_imaging::develop::Adjustments;
    use flexdrum_imaging::document::Flavor;
    use flexdrum_imaging::roll::RollFrame;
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

    /// The app's scan-received steps as they were written inline before `finish_scan`, with a
    /// shared negative look refitted per frame since #319.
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
            Some(b) => develop::auto_correct(
                &b,
                &image,
                None,
                FitHints {
                    size_cm: Some(size_cm(&image, dpi)),
                    ..FitHints::default()
                },
            ),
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
                None => ScanLook::Own {
                    film,
                    engine,
                    setup: None,
                },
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

    /// `s` with its roll made automatic, as a fit that finds several pictures leaves it (and as
    /// files from before the flag read).
    fn automatic_roll(mut s: ImageSetting) -> ImageSetting {
        let engine = s.extra.get_mut("FlexdrumEngine").unwrap();
        let roll = engine.as_dictionary_mut().unwrap().get_mut("Roll").unwrap();
        roll.as_dictionary_mut()
            .unwrap()
            .remove("Explicit")
            .unwrap();
        assert!(!develop::negative_params(&s).unwrap().roll.unwrap().explicit);
        s
    }

    /// A shared Print or Flat look gets the film base and density ranges of each scan, as a
    /// fresh fit of the frame would, and keeps the user's exposure, balance, print contrast and
    /// crosstalk. An automatic roll from the preview does not carry over (#319).
    #[test]
    fn a_shared_negative_look_is_refitted_per_scan_keeping_the_adjustments() {
        for engine in [EngineKind::Print, EngineKind::Flat] {
            // The preview's look: someone else's base and ranges, on a roll, with adjustments.
            let mut base = negative(engine);
            let mut preview = develop::negative_params(&base).unwrap();
            preview.base = [0.9, 0.5, 0.3];
            preview.d_min = [0.4, 0.5, 0.6];
            preview.d_max = [2.0, 2.1, 2.2];
            assert!(develop::join_roll(&mut base, "R1", 3, &preview, true));
            let print_contrast = (engine == EngineKind::Print).then_some(1.6);
            develop::set_adjustments(
                &mut base,
                &Adjustments::Negative {
                    exposure: 0.5,
                    balance: [0.05, -0.02, 0.1],
                    print_contrast,
                },
            );
            develop::set_crosstalk(&mut base, 1.2);
            let base = automatic_roll(base);
            let p = develop::negative_params(&base).unwrap();
            assert_eq!(p.base, preview.base);

            let doc = finish(ScanLook::Shared(base), None);
            let got = develop::negative_params(&doc.current()).unwrap();
            let img = image();
            let own = develop::negative_params(&fit_for(
                engine,
                workflow::default_setting(Film::ColorNegative),
                &img,
                FitHints {
                    size_cm: Some(size_cm(&img, details().dpi as f32)),
                    ..FitHints::default()
                },
            ))
            .unwrap();
            assert_eq!(
                (got.base, got.d_min, got.d_max, got.rebate_base),
                (own.base, own.d_min, own.d_max, own.rebate_base),
                "{engine:?}: the scan's own base and ranges"
            );
            assert_eq!(
                (got.exposure, got.balance, got.crosstalk, got.output),
                (p.exposure, p.balance, p.crosstalk, p.output),
                "{engine:?}: the look's adjustments"
            );
            assert_eq!(
                got.roll, None,
                "{engine:?}: the preview's roll stays behind"
            );
        }
    }

    /// The only scan of a preview keeps the preview's fit, so that its colors do not move, also
    /// when the crop is only a part of the picture. From a strip's preview it is still refitted.
    #[test]
    fn a_single_scan_keeps_the_previews_fit() {
        let image = image();
        let part = image.cut((8, 6, 40, 26));
        let cm = size_cm(&part, details().dpi as f32);
        let fit = |s: &ImageSetting, single| ScanLook::of_preview(s.clone(), single).fit(&part, cm);
        for engine in [EngineKind::Print, EngineKind::Flat] {
            let look = negative(engine);
            assert_eq!(fit(&look, true), look, "{engine:?}");
            assert_ne!(fit(&look, false), look, "{engine:?}: one of a batch");
        }
        let (strip, _) = batch_of_two();
        let classic = negative(EngineKind::Classic);
        for look in [strip, classic] {
            assert_ne!(fit(&look, true), look);
            assert_eq!(fit(&look, true), fit(&look, false));
        }
    }

    /// A preview look on an automatic roll, with adjustments of its own, and two frames scanned
    /// from it (the second a stop thinner), each landed with its per-scan fit.
    fn batch_of_two() -> (ImageSetting, [ScanDocument; 2]) {
        let mut look = negative(EngineKind::Print);
        let fit = develop::negative_params(&look).unwrap();
        assert!(develop::join_roll(&mut look, "R0", 3, &fit, false));
        develop::set_adjustments(
            &mut look,
            &Adjustments::Negative {
                exposure: 0.3,
                balance: [0.02, 0.0, -0.04],
                print_contrast: Some(1.4),
            },
        );
        let mut thin = image();
        thin.data.iter_mut().for_each(|v| *v /= 2);
        let land = |img: Image| {
            finish_scan(
                img,
                &details(),
                ScanLook::Shared(look.clone()),
                None,
                DateTime::from_unix(NOW),
            )
        };
        let docs = [land(image()), land(thin)];
        (look, docs)
    }

    fn frames(docs: &[ScanDocument]) -> Vec<(ImageSetting, Image)> {
        docs.iter()
            .map(|d| (d.current(), (*d.image.load().unwrap()).clone()))
            .collect()
    }

    fn batch(frames: &[(ImageSetting, Image)]) -> Vec<BatchFrame<'_>> {
        frames
            .iter()
            .map(|(s, img)| BatchFrame {
                setting: s,
                image: img,
                size_cm: size_cm(img, details().dpi as f32),
            })
            .collect()
    }

    /// A finished batch of two or more frames shares one roll fit over its own scans: every frame
    /// gets the same base and ranges, keeps the look's adjustments and follows the roll, which it
    /// can opt out of (#319).
    #[test]
    fn a_batch_shares_one_roll_fit_over_its_scans() {
        let (look, docs) = batch_of_two();
        let frames = frames(&docs);
        let a = develop::negative_params(&frames[0].0).unwrap();
        let b = develop::negative_params(&frames[1].0).unwrap();
        assert_ne!(a.d_max, b.d_max, "each frame landed with its own fit");

        let fit = batch_roll(&look, &batch(&frames), false).expect("a batch roll");
        let roll_frames: Vec<RollFrame> = frames
            .iter()
            .map(|(_, img)| RollFrame {
                image: img,
                size_cm: Some(size_cm(img, details().dpi as f32)),
                rect: None,
            })
            .collect();
        assert_eq!(
            fit,
            roll::fit(&roll_frames, develop::film(&look), a.output),
            "the Fit roll fit"
        );
        let wanted = develop::negative_params(&look).unwrap();
        for (mut s, img) in frames {
            assert!(develop::join_roll(&mut s, "R9", 2, &fit, false));
            let p = develop::negative_params(&s).unwrap();
            assert_eq!((p.base, p.d_min, p.d_max), (fit.base, fit.d_min, fit.d_max));
            assert_eq!(
                (p.exposure, p.balance, p.output),
                (wanted.exposure, wanted.balance, wanted.output)
            );
            let r = p.roll.clone().unwrap();
            assert_eq!(
                (r.id.as_str(), r.frames, r.follow, r.explicit),
                ("R9", 2, true, false)
            );
            let own = develop::fit_own(&s, &img, FitHints::default()).unwrap();
            develop::follow_roll(&mut s, false, &own);
            assert_eq!(develop::negative_params(&s).unwrap().d_max, own.d_max);
        }
    }

    /// Frames whose outputs differ (a crop with its own conversion) share a fit for the batch's
    /// own look, whatever frame comes first (#442).
    #[test]
    fn a_mixed_batch_fits_for_the_batch_look() {
        let (look, docs) = batch_of_two();
        let wanted = develop::negative_params(&look).unwrap().output;
        let flat = negative(EngineKind::Flat);
        let other = develop::negative_params(&flat).unwrap().output;
        assert_ne!(other, wanted, "the test needs two outputs");
        let mut frames = frames(&docs);
        frames[0].0 = flat;
        let scans: Vec<(&Image, (f32, f32))> = frames
            .iter()
            .map(|(_, img)| (img, size_cm(img, details().dpi as f32)))
            .collect();
        let fit = batch_roll(&look, &batch(&frames), false).expect("a batch roll");
        assert_eq!(fit, roll::fit_scans(&scans, develop::film(&look), wanted));
    }

    /// A frame of another film type (a crop with its own) stays out of the batch's fit.
    #[test]
    fn a_frame_of_another_film_stays_out_of_the_batch_roll() {
        let (look, docs) = batch_of_two();
        let mut frames = frames(&docs);
        frames.push(frames[0].clone());
        let two = batch_roll(&look, &batch(&frames[..2]), false);
        let gray = workflow::default_setting(Film::BwNegative);
        frames[2].0 = fit_for(EngineKind::Print, gray, &frames[2].1, FitHints::default());
        assert!(develop::negative_params(&frames[2].0).is_some());
        assert!(two.is_some());
        assert_eq!(batch_roll(&look, &batch(&frames), false), two);
        assert_eq!(batch_roll(&look, &batch(&frames[1..]), false), None);
    }

    /// A batch of one frame keeps its per-scan fit.
    #[test]
    fn a_single_frame_batch_keeps_its_own_fit() {
        let (look, docs) = batch_of_two();
        let frames = frames(&docs[..1]);
        assert_eq!(batch_roll(&look, &batch(&frames), false), None);
    }

    /// "Fit each scan on its own" leaves every frame with its per-scan fit.
    #[test]
    fn fit_each_scan_alone_skips_the_batch_roll() {
        let (look, docs) = batch_of_two();
        let frames = frames(&docs);
        assert_eq!(batch_roll(&look, &batch(&frames), true), None);
    }

    /// A batch from a look on a roll the user fitted keeps following that roll: no batch roll.
    #[test]
    fn a_batch_from_an_explicit_roll_keeps_it() {
        let (mut look, _) = batch_of_two();
        let fit = develop::negative_params(&look).unwrap();
        assert!(develop::join_roll(&mut look, "R1", 3, &fit, true));
        let docs = [
            finish(ScanLook::Shared(look.clone()), None),
            finish(ScanLook::Shared(look.clone()), None),
        ];
        assert!(docs.iter().all(|d| stored(d) == look));
        let frames = frames(&docs);
        assert_eq!(batch_roll(&look, &batch(&frames), false), None);
    }

    /// A roll the user fitted on the preview's crops is kept: each scan follows it as it is, and
    /// can still opt out and back in (#319).
    #[test]
    fn a_shared_explicit_roll_is_followed_by_the_scan() {
        let mut base = negative(EngineKind::Print);
        let mut fit = develop::negative_params(&base).unwrap();
        fit.base = [0.9, 0.5, 0.3];
        fit.d_min = [0.4, 0.5, 0.6];
        fit.d_max = [2.0, 2.1, 2.2];
        assert!(develop::join_roll(&mut base, "R1", 3, &fit, true));
        let doc = finish(ScanLook::Shared(base.clone()), None);
        assert_eq!(stored(&doc), base);

        let mut s = doc.current();
        let own = develop::fit_own(&s, &image(), FitHints::default()).unwrap();
        develop::follow_roll(&mut s, false, &own);
        let out = develop::negative_params(&s).unwrap();
        assert_eq!((out.d_min, out.d_max), (own.d_min, own.d_max));
        assert!(out.roll.as_ref().is_some_and(|r| !r.follow && r.explicit));
        develop::follow_roll(&mut s, true, &own);
        let back = develop::negative_params(&s).unwrap();
        assert_eq!((back.d_min, back.d_max), (fit.d_min, fit.d_max));
    }

    /// What the app shows for a scan is what anything reading the file renders (#319): the fit a
    /// shared Print look on a roll gets (base, ranges, crosstalk, adjustments) survives a save
    /// and reopen, and the reopened file develops to the same pixels.
    #[test]
    fn a_shared_roll_look_renders_the_same_from_the_saved_3f() {
        let mut base = negative(EngineKind::Print);
        let fit = develop::negative_params(&base).unwrap();
        assert!(develop::join_roll(&mut base, "R1", 3, &fit, true));
        let doc = finish(ScanLook::Shared(base), None);
        let p = std::env::temp_dir().join(format!("finish-{}-roll.fff", std::process::id()));
        doc.save(&p, Flavor::Flexdrum).unwrap();
        let reopened = ScanDocument::open(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        let params = |d: &ScanDocument| develop::negative_params(&d.current()).unwrap();
        assert_eq!(params(&reopened), params(&doc));
        let (shown, _) = doc.render().unwrap();
        let (again, _) = reopened.render().unwrap();
        assert!(
            shown.data == again.data,
            "the reopened scan renders differently"
        );
    }

    #[test]
    fn an_own_look_starts_from_its_setup() {
        let vivid = setups::builtins()
            .iter()
            .find(|s| s.id == "flexdrum/vivid")
            .unwrap();
        for engine in [EngineKind::Classic, EngineKind::Print] {
            let fit = |setup| {
                ScanLook::Own {
                    film: Film::ColorNegative,
                    engine,
                    setup,
                }
                .fit(&image(), (3.6, 2.4))
            };
            let s = fit(Some(Arc::new(vivid.clone())));
            assert_eq!(develop::engine(&s), engine);
            assert_eq!(s, vivid.apply_as_default(&fit(None)), "{engine:?}");
        }
    }

    #[test]
    fn an_own_look_is_fitted_on_the_frame_with_its_size() {
        let doc = finish(
            ScanLook::Own {
                film: Film::ColorNegative,
                engine: EngineKind::Flat,
                setup: None,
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

    /// The app's preview and flexctl's preview both read the holder's nominal picture size from
    /// the frame name; a scan, which may be a crop, gets none (#474).
    #[test]
    fn only_a_preview_carries_the_holders_nominal_size() {
        let cm = Some((6.0, 6.0));
        let preview = fit_hints(cm, Some("60x60x3"));
        assert_eq!(preview.size_cm, cm);
        assert_eq!(preview.nominal_cm, Some((5.6, 5.6)));
        assert_eq!(fit_hints(cm, None).nominal_cm, None);
        assert_eq!(fit_hints(cm, Some("Transmission")).nominal_cm, None);
    }

    /// A scan fitted through `fit` with the app's request equals the app's own scan fit
    /// (`ScanLook::Own`), so flexctl's plain scan and the app's agree.
    #[test]
    fn fit_with_the_apps_request_matches_the_apps_scan_fit() {
        let image = image();
        let cm = size_cm(&image, details().dpi as f32);
        for (film, engine) in [
            (Film::ColorNegative, EngineKind::Print),
            (Film::Positive, EngineKind::Classic),
        ] {
            let start = workflow::default_setting(film);
            let ours = fit(start, &image, Some(cm), None, FitRequest::auto(engine)).unwrap();
            let apps = ScanLook::Own {
                film,
                engine,
                setup: None,
            }
            .fit(&image, cm);
            assert_eq!(ours.setting, apps, "{film:?} {engine:?}");
            assert!(ours.notes.is_empty());
        }
    }

    /// flexctl's extras (gray mix, fade restoration, shadow recovery) are applied by `fit` too;
    /// one asked for where it does not apply gives a note instead.
    #[test]
    fn fit_applies_the_gray_mix_and_notes_a_fade_that_does_not_apply() {
        let image = image();
        let req = FitRequest {
            restore_fade: Some(0.5),
            dark_detail: Some(0.5),
            gray_mix: Some(GrayMix::Red),
            ..FitRequest::auto(EngineKind::Classic)
        };
        let start = workflow::default_setting(Film::ColorNegative);
        let f = fit(start, &image, None, None, req).unwrap();
        assert_eq!(develop::gray_mix(&f.setting), GrayMix::Red);
        assert_eq!(f.notes.len(), 2, "{:?}", f.notes);
        let req = FitRequest {
            dark_detail: Some(0.5),
            ..FitRequest::auto(EngineKind::Print)
        };
        let start = workflow::default_setting(Film::Positive);
        let f = fit(start, &image, None, None, req).unwrap();
        assert_eq!(develop::shadow_recovery(&f.setting), Some(0.5));
        assert!(f.notes.is_empty(), "{:?}", f.notes);
    }

    #[test]
    fn size_on_film_follows_the_dpi() {
        let (w, h) = size_cm(&image(), 254.0);
        assert!((w - 0.96).abs() < 1e-5 && (h - 0.64).abs() < 1e-5);
    }
}
