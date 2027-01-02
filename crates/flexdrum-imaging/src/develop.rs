//! Development: turning linear scan data into a corrected, oriented image using a setting.
//!
//! Every rule about what a setting means for the pixels lives here: which film and engine a
//! setting uses (positives always use the classic engine), fitting a setting to a scan, the
//! user-facing adjustments of each engine, orientation, and the render itself. The CLI, the
//! document's exports and the app's viewer all develop through this module, so they agree.

use std::borrow::Cow;
use std::cell::Cell;
use std::io;

use serde::{Deserialize, Serialize};

use crate::Result;
pub use crate::color::GrayMix;
use crate::crop::{ScanSize, clear_crop};
use crate::cube_look::{self, CreativeLut};
use crate::dust_ai;
use crate::dust_edits::DustEdits;
use crate::icc;
use crate::image::Image;
use crate::negative::{
    self, DEFAULT_CROSSTALK, MAX_CROSSTALK, MAX_SATURATION, NegOutput, NegativeParams,
};
use crate::noise::{Denoise, Denoised};
use crate::orient::Orient;
use crate::pipeline::{self, EngineChoice};
use crate::print_levels::PrintLevels;
use crate::print_tone::PrintTone;
use crate::rebate::{self, FilmSample};
use crate::reference;
use crate::repair::{self, Fill, Marks, Mask};
use crate::roll;
use crate::settings::{FilmType, ImageCorrection, ImageSetting};
use crate::sharpen::modern::{ModernSharpen, Sharpened};
pub use crate::slide::Fade;
use crate::slide::{Recovery, SlideParams};
use crate::straighten;
use crate::white_balance::{self, TempTint};

/// Settings key holding the engine choice. FlexColor ignores it; the FlexColor save flavor drops it.
pub(crate) const ENGINE_KEY: &str = "FlexdrumEngine";
/// Settings key holding the gray mix of the modern engines. Dropped like `ENGINE_KEY`.
pub(crate) const GRAY_MIX_KEY: &str = "FlexdrumGrayMix";
/// Settings key holding the scan's fine rotation (deskew), degrees, clockwise as the stored
/// pixels show the picture (`straighten.rs`). FlexColor's keys have quarter turns only, so the
/// FlexColor save flavor drops it and keeps the unturned bounding box.
pub(crate) const SKEW_KEY: &str = "FlexdrumSkew";
/// Settings key for FlexColor's GrainReduction, which FlexColor keeps out of its settings plist.
/// `true` is the filter as part of the dust repair, as in FlexColor: off while `ApplyDust` is.
/// [`GRAIN_ALONE`] is the filter without the repair. Dropped like `ENGINE_KEY`.
pub(crate) const GRAIN_KEY: &str = "FlexdrumGrainFilter";
/// The value of [`GRAIN_KEY`] for the grain filter with dust repair off.
const GRAIN_ALONE: &str = "Alone";
/// Settings key choosing Flexdrum's dust detector over FlexColor's. Dropped like `ENGINE_KEY`.
pub(crate) const DUST_DETECTOR_KEY: &str = "FlexdrumDustDetector";
/// Settings key choosing how the dust repair fills, when not the detector's default ("Classic"
/// or "Texture", see [`Dust::fill`]). Dropped like `ENGINE_KEY`.
pub(crate) const DUST_FILL_KEY: &str = "FlexdrumDustFill";
/// Settings key holding the brush edits of the dust mask (`dust_edits`). Belongs to the frame like
/// the skew; dropped like `ENGINE_KEY`.
pub(crate) const DUST_EDITS_KEY: &str = "FlexdrumDustEdits";
/// The Print and Flat engines' sharpening ([`ModernSharpening`]).
pub(crate) const SHARPEN_KEY: &str = "FlexdrumSharpen";
/// Settings key for the Print and Flat engines' noise reduction ([`NoiseReduction`]). Dropped like
/// `ENGINE_KEY`.
pub(crate) const NOISE_KEY: &str = "FlexdrumNoise";
/// The Print engine's levels ([`PrintLevels`]); none when they are at their defaults.
pub(crate) const LEVELS_KEY: &str = "FlexdrumLevels";
/// Settings key for the `.cube` LUT over a color negative on Print or Flat ([`CreativeLut`]).
/// Dropped like `ENGINE_KEY`.
pub(crate) const LUT_KEY: &str = "FlexdrumLut";

/// The film a setting is for. B&W positive has no FlexColor film type of its own: it is stored as
/// FlexColor would, a positive (FilmType 0) with a gray Mode.
///
/// Serialized by variant name ("ColorNegative"), as the app's settings.json stores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Film {
    Positive,
    ColorNegative,
    BwNegative,
    BwPositive,
}

impl Film {
    /// Slides and other positives: no film base to remove. The Print and Flat engines render them
    /// with the slide engine (`slide`), not the negative one.
    pub fn is_positive(self) -> bool {
        matches!(self, Film::Positive | Film::BwPositive)
    }

    /// B&W films develop to a single gray channel.
    pub fn is_gray(self) -> bool {
        matches!(self, Film::BwNegative | Film::BwPositive)
    }
}

/// What renders a setting. The one description of an engine: its name in the UI, its code in
/// file names, what it does and the output it renders with.
///
/// Serialized by variant name ("Print"), as settings.json and the library store it; the
/// lowercase names of stocks.toml ("print") read too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    /// FlexColor 4.8's pipeline.
    #[serde(alias = "classic")]
    Classic,
    /// Density-based negative conversion, low contrast and unclipped.
    #[serde(alias = "flat")]
    Flat,
    /// Density-based negative conversion with a print-like curve.
    #[serde(alias = "print")]
    Print,
}

impl EngineKind {
    /// Every engine, in the order the UI lists them.
    pub const ALL: [EngineKind; 3] = [EngineKind::Classic, EngineKind::Print, EngineKind::Flat];

    /// The engine's name in the UI. Classic shows as FlexColor.
    pub fn label(self) -> &'static str {
        match self {
            EngineKind::Classic => "FlexColor",
            EngineKind::Print => "Print",
            EngineKind::Flat => "Flat",
        }
    }

    /// The engine in file names (`{engine}`): classic, print, flat.
    pub fn code(self) -> &'static str {
        match self {
            EngineKind::Classic => "classic",
            EngineKind::Print => "print",
            EngineKind::Flat => "flat",
        }
    }

    /// One line on what the engine does with `film`, as the inspector shows it.
    pub fn description(self, film: Film) -> &'static str {
        match self {
            EngineKind::Classic => "FlexColor 4.8's own correction, as in the original app.",
            EngineKind::Print if film.is_positive() => {
                "White balance in linear light, soft highlights that keep their hue, nothing clipped."
            }
            EngineKind::Print => "Film base removed in density space, print-like contrast.",
            EngineKind::Flat => "Flat, unclipped positive to finish in other software.",
        }
    }

    /// The output a fresh fit with this engine renders with; None for Classic.
    pub fn output(self) -> Option<NegOutput> {
        match self {
            EngineKind::Classic => None,
            EngineKind::Print => Some(NegOutput::Print { contrast: 1.0 }),
            EngineKind::Flat => Some(NegOutput::Flat),
        }
    }
}

impl std::str::FromStr for EngineKind {
    type Err = String;

    /// The engine whose [`code`](EngineKind::code) is `s`.
    fn from_str(s: &str) -> std::result::Result<EngineKind, String> {
        EngineKind::ALL
            .into_iter()
            .find(|e| e.code() == s)
            .ok_or_else(|| format!("unknown engine {s:?}"))
    }
}

pub fn film(s: &ImageSetting) -> Film {
    match s.correction.film() {
        FilmType::Positive if s.correction.is_gray() => Film::BwPositive,
        FilmType::Positive => Film::Positive,
        FilmType::ColorNegative => Film::ColorNegative,
        FilmType::BwNegative => Film::BwNegative,
    }
}

pub fn engine(s: &ImageSetting) -> EngineKind {
    match choice(s) {
        EngineChoice::Classic => EngineKind::Classic,
        EngineChoice::Modern(NegativeParams { output, .. })
        | EngineChoice::Slide(SlideParams { output, .. }) => match output {
            NegOutput::Flat => EngineKind::Flat,
            NegOutput::Print { .. } => EngineKind::Print,
        },
    }
}

/// The negative parameters of a setting that uses the Flat or Print engine.
pub fn negative_params(s: &ImageSetting) -> Option<NegativeParams> {
    match choice(s) {
        EngineChoice::Modern(p) => Some(p),
        EngineChoice::Classic | EngineChoice::Slide(_) => None,
    }
}

/// The slide parameters of a positive that uses the Print or Flat engine.
pub fn slide_params(s: &ImageSetting) -> Option<SlideParams> {
    match choice(s) {
        EngineChoice::Slide(p) => Some(p),
        EngineChoice::Classic | EngineChoice::Modern(_) => None,
    }
}

/// The faded-dye restoration of a color positive on the slide engine.
pub fn fade(s: &ImageSetting) -> Option<Fade> {
    slide_params(s).filter(|_| !is_gray(s)).map(|p| p.fade)
}

/// Sets how much of the faded-dye restoration applies (0 to 1) without refitting; false when `s`
/// has no restoration (see [`fade`]). Refit with [`auto_correct`] after, as [`restore_fade`] does.
pub fn set_fade_restore(s: &mut ImageSetting, restore: f32) -> bool {
    let Some(mut p) = slide_params(s).filter(|_| !is_gray(s)) else {
        return false;
    };
    p.fade.restore = restore.clamp(0.0, 1.0);
    set_choice(s, &EngineChoice::Slide(p)).is_ok()
}

/// `s` with `restore` (0 to 1) of the faded-dye restoration, refitted to `image` as
/// [`auto_correct`] does (the restoration moves the fit's white balance); None when `s` does not
/// use the slide engine or is gray.
pub fn restore_fade(
    s: &ImageSetting,
    restore: f32,
    image: &Image,
    region: Option<(f32, f32, f32, f32)>,
    hints: FitHints<'_>,
) -> Option<ImageSetting> {
    let mut out = s.clone();
    set_fade_restore(&mut out, restore).then(|| auto_correct(&out, image, region, hints))
}

/// Which profile describes a setting's developed RGB. In the scanner's RGB (the classic engine,
/// and every positive) that is the installed input profile the setting names (as FlexColor 4.8.9
/// for Windows), else the scanner's; sRGB for negatives' Print and Flat.
pub fn color_source(s: &ImageSetting) -> icc::Source {
    match engine_source(film(s), engine(s)) {
        icc::Source::Scanner => icc::named_input(&s.correction.input_profile())
            .map_or(icc::Source::Scanner, icc::Source::Named),
        other => other,
    }
}

/// The profile of a film's developed RGB with an engine (see [`color_source`]). The slide
/// engine keeps the scanner's RGB and encoding, so the input profile describes it.
pub fn engine_source(film: Film, e: EngineKind) -> icc::Source {
    match e {
        EngineKind::Classic => icc::Source::Scanner,
        _ if film.is_positive() => icc::Source::Scanner,
        EngineKind::Flat | EngineKind::Print => icc::Source::Srgb,
    }
}

/// What a fit knows about the film besides its pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FitHints<'a> {
    /// The image's size on the film (across, along), cm. With it the Print and Flat engines find
    /// the frames, sample the film base from the rebate around them and fit the density ranges
    /// on the pictures only. Two or more pictures make the fit a roll fit.
    pub size_cm: Option<(f32, f32)>,
    /// The holder's nominal picture size (across, along), cm, when known.
    pub nominal_cm: Option<(f32, f32)>,
    /// What [`rebate::sample`] found on this image, when the caller keeps it (saves detecting
    /// the frames again); `size_cm` and `nominal_cm` are then not needed.
    pub sample: Option<&'a FilmSample>,
}

/// Fits `base` to a scan (any size; it is downscaled for analysis) and sets its engine.
/// Positives get the slide engine for Print and Flat (`slide`). `auto_levels` re-derives the
/// classic Highlight/Shadow values; leave it off to keep levels from a preset or the file.
pub fn fit(
    base: ImageSetting,
    engine: EngineKind,
    image: &Image,
    auto_levels: bool,
) -> Result<ImageSetting> {
    fit_with(base, engine, image, auto_levels, FitHints::default())
}

/// [`fit`] with what is known about the film (see [`FitHints`]).
pub fn fit_with(
    mut base: ImageSetting,
    engine: EngineKind,
    image: &Image,
    auto_levels: bool,
    hints: FitHints<'_>,
) -> Result<ImageSetting> {
    let preview = image.downscale(1024);
    let choice = match engine.output() {
        None => {
            if auto_levels {
                let source = levels_source(&preview, film(&base), hints);
                pipeline::auto_levels(&mut base.correction, &source);
            }
            EngineChoice::Classic
        }
        Some(output) if film(&base).is_positive() => {
            let gray = film(&base).is_gray();
            // A refit keeps the faded-dye restoration the setting asks for.
            let restore = slide_params(&base).map_or(0.0, |p| p.fade.restore);
            EngineChoice::Slide(SlideParams::analyze(
                &fit_area(&preview, hints),
                output,
                gray,
                restore,
            ))
        }
        Some(output) => {
            EngineChoice::Modern(fit_negative(&preview, film(&base), output, hints, None))
        }
    };
    set_choice(&mut base, &choice)?;
    Ok(base)
}

/// The pixels classic auto-levels reads on `preview`: the pictures on a negative when the hints
/// find them, so clear sprocket holes, the carrier and the gaps between frames do not set the
/// levels (FlexColor's own Auto on a 35 mm strip ignores them too; Windows bring-up 2026-12-08),
/// else all of it. The histogram does not care how the pixels are laid out.
fn levels_source<'a>(preview: &'a Image, film: Film, hints: FitHints<'_>) -> Cow<'a, Image> {
    let pictures = (!film.is_positive())
        .then(|| picture_pixels(preview, hints))
        .flatten();
    match pictures {
        Some(px) => Cow::Owned(Image::from_interleaved(px.len(), px.concat())),
        None => Cow::Borrowed(preview),
    }
}

/// What frame detection found on `preview`: the hints' sample, else a new one when the film size
/// is known, else nothing.
fn film_sample<'a>(preview: &Image, hints: FitHints<'a>) -> std::borrow::Cow<'a, FilmSample> {
    use std::borrow::Cow;
    match hints.sample {
        Some(s) => Cow::Borrowed(s),
        None => Cow::Owned(
            hints
                .size_cm
                .map(|cm| rebate::sample(preview, cm, hints.nominal_cm))
                .unwrap_or_default(),
        ),
    }
}

/// The pixels of every picture frame detection finds on `preview` (see [`film_sample`]), all
/// together; None when it finds none. Fits that read these leave the carrier, the mount, the
/// gaps between frames and open light out.
fn picture_pixels(preview: &Image, hints: FitHints<'_>) -> Option<Vec<[u16; 3]>> {
    let sample = film_sample(preview, hints);
    (!sample.pictures.is_empty()).then(|| sample.pictures.concat())
}

/// The negative fit of one image: base from the rebate and ranges on the pictures when the film
/// size is known and they show, else from the whole image. Color negatives get their red and blue
/// ranges from the film's grays, a limit on Print's stretch, and the default crosstalk correction.
/// For a frame of a `roll`, the fit is over the roll's base.
fn fit_negative(
    preview: &Image,
    film: Film,
    output: NegOutput,
    hints: FitHints<'_>,
    roll: Option<&negative::Roll>,
) -> NegativeParams {
    let clip = output.fit_clip();
    let sample = film_sample(preview, hints);
    let base = roll.map(|r| r.base);
    // A roll's base can be a wrong estimate, such as open light, and the film's grays are found
    // from the base. So the rebate of this frame is better for the fit when it shows.
    let given = match roll {
        Some(r) if !r.rebate_base => sample.base.or(base),
        _ => base.or(sample.base),
    };
    let whole;
    let (mut p, regions) = if sample.pictures.is_empty() {
        whole = [negative::pixels(preview)];
        let p = NegativeParams::analyze_regions(&whole, given, output, clip);
        (p, &whole[..])
    } else {
        // Without a rebate sample the base is still estimated over all the film: the pictures
        // alone rarely hold clear film.
        let base =
            given.unwrap_or_else(|| NegativeParams::estimate_base(&negative::pixels(preview)));
        let p = NegativeParams::analyze_regions(&sample.pictures, Some(base), output, clip);
        (p, &sample.pictures[..])
    };
    p.rebate_base = sample.base.is_some();
    // A roll's base that is passed in can be an estimate, so its frames stay as the roll is.
    if base.is_none() && sample.base.is_some() {
        p.keep_rebate();
    }
    if film == Film::ColorNegative {
        p.level_grays(regions);
        p.limit_stretch();
        p.crosstalk = DEFAULT_CROSSTALK;
    }
    if let Some(base) = base {
        p.rebase(base);
    }
    // A strip: the fit covers all its frames. Nobody asked for it, so scans refit (#319).
    if base.is_none() && sample.pictures.len() >= 2 {
        let fit = p.clone();
        p.join_roll(&roll::new_id(), sample.pictures.len() as u32, &fit, false);
    }
    p
}

/// FlexColor's Auto Corrections on `region` of `image` (fractions of it; None for all of it):
/// the automatic part of a fit done again, every other adjustment kept. The classic engine gets
/// Highlight and Shadow from the region's histogram, with the setting's Auto % and cast choices
/// (§I.3); Print and Flat get the film base (from the rebate when `hints` have it) and the
/// region's density ranges, keeping exposure, balance, contrast, tone and crosstalk (a fit of the
/// region alone leaves any roll). On a color negative the holder and open light in the region do
/// not count ([`rebate::film_in`]).
pub fn auto_correct(
    s: &ImageSetting,
    image: &Image,
    region: Option<(f32, f32, f32, f32)>,
    hints: FitHints<'_>,
) -> ImageSetting {
    auto_fit(s, image, region, hints, None)
}

/// [`auto_correct`] for one frame of a roll: it gets a fit of its own over the roll's film base
/// and stays on the roll, so it can go back to the roll's fit ([`follow_roll`]).
pub fn auto_correct_frame(
    s: &ImageSetting,
    image: &Image,
    region: Option<(f32, f32, f32, f32)>,
    hints: FitHints<'_>,
) -> ImageSetting {
    let roll = negative_params(s).and_then(|p| p.roll);
    auto_fit(s, image, region, hints, roll)
}

/// [`auto_correct`], with the roll that the picture stays on.
fn auto_fit(
    s: &ImageSetting,
    image: &Image,
    region: Option<(f32, f32, f32, f32)>,
    hints: FitHints<'_>,
    roll: Option<negative::Roll>,
) -> ImageSetting {
    let mut out = s.clone();
    let preview = image.downscale(1024);
    // On other film, the holder looks the same as a dense sky or an unexposed edge.
    let film_only = region
        .filter(|_| film(s) == Film::ColorNegative)
        .and_then(|r| rebate::film_in(&preview, r));
    match choice(s) {
        EngineChoice::Classic => match region {
            Some(r) => {
                let area = match film_only {
                    Some(px) => Image::from_interleaved(px.len(), px.concat()),
                    None => crate::tone::crop(image, r).downscale(1024),
                };
                pipeline::auto_levels(&mut out.correction, &area);
            }
            None => {
                let source = levels_source(&preview, film(s), hints);
                pipeline::auto_levels(&mut out.correction, &source);
            }
        },
        EngineChoice::Modern(old) => {
            let owned;
            let hints = match region {
                Some(r) => {
                    owned = FilmSample {
                        base: film_sample(&preview, hints).base,
                        pictures: vec![
                            film_only.unwrap_or_else(|| crate::tone::patch(&preview, r)),
                        ],
                    };
                    FitHints {
                        sample: Some(&owned),
                        ..hints
                    }
                }
                None => hints,
            };
            let mut p = fit_negative(&preview, film(s), old.output, hints, roll.as_ref());
            if let Some(roll) = roll {
                let own = p.clone();
                p.roll = Some(roll);
                p.follow_roll(false, &own);
            }
            p.exposure = old.exposure;
            p.crosstalk = old.crosstalk;
            p.saturation = old.saturation;
            p.tone = old.tone;
            // The same fit over a strip's frames keeps its roll: a new id is not a change.
            if let (Some(new), Some(prev)) = (&mut p.roll, &old.roll) {
                let id = std::mem::replace(&mut new.id, prev.id.clone());
                if new != prev {
                    new.id = id;
                }
            }
            let mut adjusted = old;
            adjusted.take_ranges(p.d_min, p.d_max, p.gray_line);
            p.balance = adjusted.balance;
            let _ = set_choice(&mut out, &EngineChoice::Modern(p));
        }
        EngineChoice::Slide(old) => {
            let area = match region {
                Some(r) => crate::tone::patch(&preview, r),
                None => fit_area(&preview, hints),
            };
            let mut p = SlideParams::analyze(&area, old.output, is_gray(s), old.fade.restore);
            p.exposure = old.exposure;
            p.balance = old.balance;
            p.saturation = old.saturation;
            p.tone = old.tone;
            p.recovery.amount = old.recovery.amount;
            let _ = set_choice(&mut out, &EngineChoice::Slide(p));
        }
    }
    out
}

/// The pixels a slide fit looks at: the pictures frame detection finds (the hints' sample, or a
/// new one when the film size is known), all of them together on a strip, else the whole
/// preview. Leaves the mount, the holder and open light out of the fit.
fn fit_area(preview: &Image, hints: FitHints<'_>) -> Vec<[u16; 3]> {
    picture_pixels(preview, hints).unwrap_or_else(|| negative::pixels(preview))
}

/// A fit of `image` alone for a frame on a roll that opts out of the roll's fit: its density
/// ranges measured over the roll's base (see [`NegativeParams::follow_roll`]).
pub fn fit_own(s: &ImageSetting, image: &Image, hints: FitHints<'_>) -> Option<NegativeParams> {
    let p = negative_params(s)?;
    Some(fit_negative(
        &image.downscale(1024),
        film(s),
        p.output,
        hints,
        p.roll.as_ref(),
    ))
}

/// Puts a setting on a roll: the roll's base and ranges, its id and frame count, and whether the
/// user fitted it (`explicit`, see [`negative::Roll::explicit`]). Classic settings are left
/// alone (false).
pub fn join_roll(
    s: &mut ImageSetting,
    id: &str,
    frames: u32,
    fit: &NegativeParams,
    explicit: bool,
) -> bool {
    let Some(mut p) = negative_params(s) else {
        return false;
    };
    p.join_roll(id, frames, fit, explicit);
    set_choice(s, &EngineChoice::Modern(p)).is_ok()
}

/// Puts a Print or Flat setting just fitted to `image` back on `roll`, the roll it was on before:
/// with the roll's fit, or when it had opted out, with its own fit of `region` over the roll's
/// base. The roll's ranges stay as they are for the other output too, so its frames match in
/// whichever they show; a Flat picture can then clip a little more than with a fit for Flat.
pub fn rejoin_roll(
    s: &mut ImageSetting,
    roll: negative::Roll,
    image: &Image,
    region: Option<(f32, f32, f32, f32)>,
    hints: FitHints<'_>,
) {
    let Some(mut p) = negative_params(s) else {
        return;
    };
    let follow = roll.follow;
    p.roll = Some(roll);
    let _ = set_choice(s, &EngineChoice::Modern(p.clone()));
    if follow {
        follow_roll(s, true, &p);
    } else {
        *s = auto_correct_frame(s, image, region, hints);
    }
}

/// Gives a frame that opted out of its roll's fit the roll's new one, `roll`, to go back to. The
/// picture stays as it is.
pub fn offer_roll(s: &mut ImageSetting, roll: &negative::Roll) -> bool {
    let Some(mut p) = negative_params(s) else {
        return false;
    };
    p.roll = Some(negative::Roll {
        follow: false,
        ..roll.clone()
    });
    set_choice(s, &EngineChoice::Modern(p)).is_ok()
}

/// Switches a roll frame between the roll's fit and `own` (see [`fit_own`]).
pub fn follow_roll(s: &mut ImageSetting, follow: bool, own: &NegativeParams) {
    if let Some(mut p) = negative_params(s) {
        p.follow_roll(follow, own);
        let _ = set_choice(s, &EngineChoice::Modern(p));
    }
}

/// The crosstalk strength of a Print or Flat setting (None for classic).
pub fn crosstalk(s: &ImageSetting) -> Option<f32> {
    negative_params(s).map(|p| p.crosstalk)
}

pub fn set_crosstalk(s: &mut ImageSetting, strength: f32) {
    if let Some(mut p) = negative_params(s) {
        p.crosstalk = strength.clamp(0.0, MAX_CROSSTALK);
        let _ = set_choice(s, &EngineChoice::Modern(p));
    }
}

/// The color saturation of a Print or Flat setting, 1 for the film's own colors (None for
/// classic).
pub fn saturation(s: &ImageSetting) -> Option<f32> {
    match choice(s) {
        EngineChoice::Modern(p) => Some(p.saturation),
        EngineChoice::Slide(p) => Some(p.saturation),
        EngineChoice::Classic => None,
    }
}

/// Stores a Print or Flat setting's saturation, kept within 0 to [`MAX_SATURATION`]. False when
/// nothing changed (classic, or already `v`).
pub fn set_saturation(s: &mut ImageSetting, v: f32) -> bool {
    let v = v.clamp(0.0, MAX_SATURATION);
    let mut new = choice(s);
    let old = match &mut new {
        EngineChoice::Modern(p) => &mut p.saturation,
        EngineChoice::Slide(p) => &mut p.saturation,
        EngineChoice::Classic => return false,
    };
    if (*old - v).abs() < 1e-5 {
        return false;
    }
    *old = v;
    set_choice(s, &new).is_ok()
}

/// Puts `from`'s exposure, balance, Print contrast, tone sliders, shadow recovery, crosstalk and
/// saturation on `onto`, which keeps its own film base and density ranges. False, with nothing changed, unless both have the
/// same film type and use the same Print or Flat engine.
pub fn copy_modern_adjustments(from: &ImageSetting, onto: &mut ImageSetting) -> bool {
    if film(from) != film(onto) || engine(from) != engine(onto) {
        return false;
    }
    let new = match (choice(from), choice(onto)) {
        (EngineChoice::Modern(mut f), EngineChoice::Modern(own)) => {
            // The balance as it is over the picture's own ranges.
            f.take_ranges(own.d_min, own.d_max, own.gray_line);
            EngineChoice::Modern(NegativeParams {
                exposure: f.exposure,
                balance: f.balance,
                output: f.output,
                tone: f.tone,
                crosstalk: f.crosstalk,
                saturation: f.saturation,
                reference_match: None,
                ..own
            })
        }
        (EngineChoice::Slide(f), EngineChoice::Slide(own)) => EngineChoice::Slide(SlideParams {
            exposure: f.exposure,
            balance: f.balance,
            output: f.output,
            tone: f.tone,
            saturation: f.saturation,
            recovery: Recovery {
                amount: f.recovery.amount,
                ..own.recovery
            },
            ..own
        }),
        _ => return false,
    };
    set_choice(onto, &new).is_ok()
}

/// The tone sliders of a Print setting, negative or slide (None for Flat and classic).
pub fn print_tone(s: &ImageSetting) -> Option<PrintTone> {
    let (output, tone) = match choice(s) {
        EngineChoice::Modern(p) => (p.output, p.tone),
        EngineChoice::Slide(p) => (p.output, p.tone),
        EngineChoice::Classic => return None,
    };
    matches!(output, NegOutput::Print { .. }).then_some(tone)
}

/// The levels of a Print setting (at their defaults when it has none stored); None for Flat and
/// classic.
pub fn print_levels(s: &ImageSetting) -> Option<PrintLevels> {
    print_tone(s)?;
    let stored = s.extra.get(LEVELS_KEY);
    Some(
        stored
            .and_then(|v| plist::from_value(v).ok())
            .unwrap_or_default(),
    )
}

/// The correction that holds the levels a setting develops with, for [`crate::tone`] to read:
/// its own for the classic engine, the Print engine's levels for Print. None for Flat.
pub fn levels(s: &ImageSetting) -> Option<Cow<'_, ImageCorrection>> {
    match choice(s) {
        EngineChoice::Classic => Some(Cow::Borrowed(&s.correction)),
        _ => print_levels(s).map(|l| Cow::Owned(l.correction())),
    }
}

/// Edits the levels that [`levels`] reads: `f` changes the correction and says whether it did.
/// False when nothing changed.
pub fn edit_levels(s: &mut ImageSetting, f: impl FnOnce(&mut ImageCorrection) -> bool) -> bool {
    if choice(s) == EngineChoice::Classic {
        return f(&mut s.correction);
    }
    let Some(old) = print_levels(s) else {
        return false;
    };
    let mut c = old.correction();
    if !f(&mut c) {
        return false;
    }
    let new = PrintLevels::from_correction(&c);
    if new == old {
        return false;
    }
    if new == PrintLevels::default() {
        s.extra.remove(LEVELS_KEY);
    } else if let Ok(v) = plist::to_value(&new) {
        s.extra.insert(LEVELS_KEY.into(), v);
    }
    true
}

/// Takes the Print levels away (not FlexColor's), for a fit that did not see them. False without
/// any.
pub fn clear_print_levels(s: &mut ImageSetting) -> bool {
    s.extra.remove(LEVELS_KEY).is_some()
}

/// Makes the Print levels color nothing ([`crate::tone::even_levels`]), for a neutral balance, which
/// is of the picture before them. False when nothing changed.
pub fn even_print_levels(s: &mut ImageSetting) -> bool {
    choice(s) != EngineChoice::Classic && edit_levels(s, crate::tone::even_levels)
}

/// How much of the dense-shadow recovery a slide on Print has, 0 to 1 (None for anything else).
pub fn shadow_recovery(s: &ImageSetting) -> Option<f32> {
    slide_params(s)
        .filter(|p| matches!(p.output, NegOutput::Print { .. }))
        .map(|p| p.recovery.amount)
}

/// Whether a slide on Print has no measured noise for the dense-shadow recovery: its setting is
/// from before the recovery.
pub fn needs_shadow_noise(s: &ImageSetting) -> bool {
    shadow_recovery(s).is_some() && slide_params(s).is_some_and(|p| !p.recovery.is_measured())
}

/// Measures that noise on `image`, as a fit does, and changes nothing else in the setting.
pub fn measure_shadow_noise(s: &mut ImageSetting, image: &Image, hints: FitHints<'_>) {
    let Some(mut p) = slide_params(s) else { return };
    let area = fit_area(&image.downscale(1024), hints);
    p.recovery = Recovery {
        amount: p.recovery.amount,
        ..SlideParams::analyze(&area, p.output, is_gray(s), 0.0).recovery
    };
    let _ = set_choice(s, &EngineChoice::Slide(p));
}

/// Sets how much of the dense-shadow recovery applies (0 to 1). False when nothing changed (`s`
/// has no recovery, see [`shadow_recovery`], or already has this much).
pub fn set_shadow_recovery(s: &mut ImageSetting, amount: f32) -> bool {
    let amount = amount.clamp(0.0, 1.0);
    if shadow_recovery(s).is_none_or(|old| (old - amount).abs() < 1e-4) {
        return false;
    }
    let Some(mut p) = slide_params(s) else {
        return false;
    };
    p.recovery.amount = amount;
    set_choice(s, &EngineChoice::Slide(p)).is_ok()
}

/// Stores a Print setting's tone sliders. False when nothing changed (another engine, or the
/// same values).
pub fn set_print_tone(s: &mut ImageSetting, tone: PrintTone) -> bool {
    if print_tone(s).is_none_or(|old| old == tone) {
        return false;
    }
    let mut new = choice(s);
    match &mut new {
        EngineChoice::Modern(p) => p.tone = tone,
        EngineChoice::Slide(p) => p.tone = tone,
        EngineChoice::Classic => return false,
    }
    set_choice(s, &new).is_ok()
}

/// The balance of a Print or Flat setting as a gain per channel in stops, in the engine's linear
/// light (None for classic): what temperature and tint are read from.
fn balance_log_gains(c: &EngineChoice) -> Option<[f32; 3]> {
    match c {
        EngineChoice::Modern(p) => Some(p.balance_log_gains()),
        // The slide engine's balance is a factor of 10^-balance on linear light.
        EngineChoice::Slide(p) => Some(p.balance.map(|b| -b * std::f32::consts::LOG2_10)),
        EngineChoice::Classic => None,
    }
}

/// The white balance of a Print or Flat setting as temperature and tint (see the
/// `white_balance` module); None for classic.
pub fn temp_tint(s: &ImageSetting) -> Option<TempTint> {
    balance_log_gains(&choice(s)).map(white_balance::from_log_gains)
}

/// Sets a Print or Flat setting's balance to the correction for `wb`. Green keeps its offset,
/// so the picture's brightness stays; red and blue move. False when nothing changed.
pub fn set_temp_tint(s: &mut ImageSetting, wb: TempTint) -> bool {
    let c = choice(s);
    let Some(now) = balance_log_gains(&c) else {
        return false;
    };
    let want = white_balance::log_gains(wb);
    let gains: [f32; 3] = std::array::from_fn(|i| now[1] + want[i]);
    let balance = match &c {
        EngineChoice::Modern(p) => p.balance_for_log_gains(gains),
        EngineChoice::Slide(_) => gains.map(|g| -g / std::f32::consts::LOG2_10),
        EngineChoice::Classic => return false,
    };
    let Adjustments::Negative {
        exposure,
        balance: old,
        print_contrast,
    } = adjustments(s)
    else {
        return false;
    };
    // Green exactly as it was, not a round trip through its gain. Reading back what is stored
    // and setting it again must not move the balance by rounding.
    // Adding zero turns a -0 (no correction) into 0.
    let balance = [balance[0] + 0.0, old[1], balance[2] + 0.0];
    if (0..3).all(|i| (balance[i] - old[i]).abs() < 1e-6) {
        return false;
    }
    set_adjustments(
        s,
        &Adjustments::Negative {
            exposure,
            balance,
            print_contrast,
        },
    );
    true
}

/// The classic engine's unsharp mask and color noise filter, in FlexColor's own units (the
/// setting's `ApplyUSM`, `USMAmount`, `USMRadius`, `USMNoiseLimit`, `ApplyCNFilter` and
/// `ColorNoiseRadius`). The dark limit stays as the setting has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sharpening {
    pub usm: bool,
    /// Percent; negative softens.
    pub amount: i64,
    /// Tenths of a pixel at full size.
    pub radius: i64,
    /// Noise threshold, 0 to 255.
    pub threshold: i64,
    pub color_noise: bool,
    /// Tenths of a pixel; 0 leaves the color noise filter with nothing to do.
    pub color_noise_radius: i64,
}

impl Sharpening {
    /// FlexColor's defaults for a setting that has none of the keys.
    pub const NEUTRAL: Sharpening = Sharpening {
        usm: true,
        amount: 0,
        radius: 10,
        threshold: 0,
        color_noise: true,
        color_noise_radius: 0,
    };
}

pub use crate::sharpen::modern::ModernSharpening;

/// The modern sharpening of a Print or Flat setting, negative or slide (off when it has none
/// stored); None for the classic engine, which sharpens with FlexColor's unsharp mask
/// ([`Sharpening`]) only.
pub fn modern_sharpening(s: &ImageSetting) -> Option<ModernSharpening> {
    matches!(choice(s), EngineChoice::Modern(_) | EngineChoice::Slide(_)).then(|| {
        s.extra
            .get(SHARPEN_KEY)
            .and_then(|v| plist::from_value(v).ok())
            .unwrap_or(ModernSharpening::DEFAULT)
    })
}

/// Stores the modern sharpening of a Print or Flat setting; false when nothing changed (a
/// classic setting, or the same values). The defaults are stored as no key.
pub fn set_modern_sharpening(s: &mut ImageSetting, m: &ModernSharpening) -> bool {
    if modern_sharpening(s).is_none_or(|old| old == *m) {
        return false;
    }
    if *m == ModernSharpening::DEFAULT {
        s.extra.remove(SHARPEN_KEY);
    } else if let Ok(v) = plist::to_value(m) {
        s.extra.insert(SHARPEN_KEY.into(), v);
    }
    true
}

pub use crate::noise::NoiseReduction;

/// The noise reduction of a Print or Flat setting (off when it has none stored); None for the
/// classic engine, which has FlexColor's color noise filter ([`Sharpening`]) only.
pub fn noise_reduction(s: &ImageSetting) -> Option<NoiseReduction> {
    matches!(choice(s), EngineChoice::Modern(_) | EngineChoice::Slide(_)).then(|| {
        s.extra
            .get(NOISE_KEY)
            .and_then(|v| plist::from_value(v).ok())
            .unwrap_or_default()
    })
}

/// Stores the noise reduction of a Print or Flat setting; false when nothing changed (a classic
/// setting, or the same values). The defaults are stored as no key.
pub fn set_noise_reduction(s: &mut ImageSetting, n: &NoiseReduction) -> bool {
    if noise_reduction(s).is_none_or(|old| old == *n) {
        return false;
    }
    if *n == NoiseReduction::DEFAULT {
        s.extra.remove(NOISE_KEY);
    } else if let Ok(v) = plist::to_value(n) {
        s.extra.insert(NOISE_KEY.into(), v);
    }
    true
}

/// Whether a setting can have a `.cube` LUT: color negatives on Print and Flat, whose sRGB is what
/// such LUTs read. Slides and the classic engine develop to the scanner's RGB, and gray exports
/// hold one channel.
pub fn takes_lut(s: &ImageSetting) -> bool {
    !is_gray(s) && negative_params(s).is_some()
}

/// The `.cube` LUT over the picture; None when there is none or the setting cannot have one.
pub fn creative_lut(s: &ImageSetting) -> Option<CreativeLut> {
    let v = s.extra.get(LUT_KEY)?;
    takes_lut(s).then(|| plist::from_value(v).ok()).flatten()
}

/// Stores the `.cube` LUT, or takes it off; false when nothing changed.
pub fn set_creative_lut(s: &mut ImageSetting, lut: Option<&CreativeLut>) -> bool {
    if !takes_lut(s) || creative_lut(s).as_ref() == lut {
        return false;
    }
    match lut.map(plist::to_value) {
        Some(Ok(v)) => s.extra.insert(LUT_KEY.into(), v),
        _ => s.extra.remove(LUT_KEY),
    };
    true
}

/// The slider values of the engine a setting uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Adjustments {
    Classic {
        saturation: i64,
        contrast: i64,
        brightness: i64,
        sharpen: Sharpening,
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
                sharpen: Sharpening {
                    usm: c.apply_usm(),
                    amount: c.usm_amount.unwrap_or(0),
                    radius: c.usm_radius.unwrap_or(10),
                    threshold: c.usm_noise_limit.unwrap_or(0),
                    color_noise: c.apply_color_noise.unwrap_or(true),
                    color_noise_radius: c.color_noise_radius.unwrap_or(0),
                },
            }
        }
        EngineChoice::Modern(NegativeParams {
            exposure,
            balance,
            output,
            ..
        })
        | EngineChoice::Slide(SlideParams {
            exposure,
            balance,
            output,
            ..
        }) => Adjustments::Negative {
            exposure,
            balance,
            print_contrast: match output {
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
            sharpen,
        } => {
            // Only values that change are written, so an absent key whose default is kept stays
            // absent and writing a setting's own adjustments back changes nothing.
            fn put<T: Copy + PartialEq>(key: &mut Option<T>, default: T, v: T) {
                if key.unwrap_or(default) != v {
                    *key = Some(v);
                }
            }
            let n = Sharpening::NEUTRAL;
            let c = &mut s.correction;
            // An edit of a tool that is off turns it on, so that the edit shows.
            if c.saturation.unwrap_or(0) != saturation {
                crate::tone::enable(&mut c.apply_cc);
            }
            if (c.contrast.unwrap_or(0), c.brightness.unwrap_or(0)) != (contrast, brightness) {
                crate::tone::enable(&mut c.apply_sliders);
            }
            put(&mut c.saturation, 0, saturation);
            put(&mut c.contrast, 0, contrast);
            put(&mut c.brightness, 0, brightness);
            put(&mut c.apply_usm, n.usm, sharpen.usm);
            put(&mut c.usm_amount, n.amount, sharpen.amount);
            put(&mut c.usm_radius, n.radius, sharpen.radius);
            if c.usm_noise_limit.unwrap_or(n.threshold) != sharpen.threshold {
                c.usm_noise_limit = Some(sharpen.threshold.clamp(0, 255));
            }
            put(&mut c.apply_color_noise, n.color_noise, sharpen.color_noise);
            put(
                &mut c.color_noise_radius,
                n.color_noise_radius,
                sharpen.color_noise_radius,
            );
        }
        Adjustments::Negative {
            exposure,
            balance,
            print_contrast,
        } => {
            let old = choice(s);
            let mut new = old.clone();
            let (e, b, output) = match &mut new {
                EngineChoice::Classic => return,
                EngineChoice::Modern(p) => (&mut p.exposure, &mut p.balance, &mut p.output),
                EngineChoice::Slide(p) => (&mut p.exposure, &mut p.balance, &mut p.output),
            };
            *e = exposure;
            *b = balance;
            if let (NegOutput::Print { .. }, Some(contrast)) = (*output, print_contrast) {
                *output = NegOutput::Print { contrast };
            }
            // Left as stored when nothing changes: serializing again could reformat the key.
            if new == old {
                return;
            }
            // Serializing the parameters to a plist cannot fail.
            let _ = set_choice(s, &new);
        }
    }
}

/// Balance offsets that make a patch (mean linear values per channel) neutral in the Print or
/// Flat engine, for a gray card pick; None for the classic engine.
pub fn neutral_balance(s: &ImageSetting, patch: [f32; 3]) -> Option<[f32; 3]> {
    match choice(s) {
        EngineChoice::Modern(p) => Some(p.neutral_balance(patch)),
        EngineChoice::Slide(p) => Some(p.neutral_balance(patch)),
        EngineChoice::Classic => None,
    }
}

/// Fits a Print or Flat setting's adjustments so its render of `linear` (the scan's linear data)
/// matches `reference`, a picture of the same frame (see the `reference` module). Fails for the
/// classic engine and when the reference does not line up with the scan.
pub fn match_reference(
    s: &ImageSetting,
    linear: &Image,
    reference: &reference::Reference,
) -> Result<reference::Match> {
    let p = negative_params(s).ok_or_else(|| {
        crate::Error::Format("Match to a reference needs the Print or Flat engine.".into())
    })?;
    reference::fit(&p, is_gray(s).then(|| gray_mix(s)), linear, reference)
}

/// Gives a Print or Flat setting the look of a match (`before`: the parameters the match
/// started from), `amount` 0..1 of the way (see [`NegativeParams::take_look`]). False for a
/// classic setting.
pub fn take_look(
    s: &mut ImageSetting,
    before: &NegativeParams,
    matched: &NegativeParams,
    amount: f32,
) -> bool {
    let Some(mut p) = negative_params(s) else {
        return false;
    };
    p.take_look(before, matched, amount);
    set_choice(s, &EngineChoice::Modern(p)).is_ok()
}

/// How much of a match to a reference is in a Print or Flat setting, 0..1; None without one.
pub fn match_amount(s: &ImageSetting) -> Option<f32> {
    Some(negative_params(s)?.reference_match?.amount)
}

/// Changes how much of the match to a reference applies (see
/// [`NegativeParams::set_match_amount`]). False when nothing changed.
pub fn set_match_amount(s: &mut ImageSetting, amount: f32) -> bool {
    let Some(mut p) = negative_params(s) else {
        return false;
    };
    p.set_match_amount(amount) && set_choice(s, &EngineChoice::Modern(p)).is_ok()
}

/// `onto` with the orientation (the image description and the skew) of `from`, when `from` has
/// one, and `from`'s crop and dust mask edits, which belong to its frame too.
pub fn keep_orientation(from: &ImageSetting, mut onto: ImageSetting) -> ImageSetting {
    clear_crop(&mut onto);
    let mut s = ImageSetting {
        description: from.description.clone().or(onto.description),
        ..onto
    };
    set_skew(&mut s, skew(from));
    set_dust_edits(&mut s, dust_edits(from).as_ref());
    s
}

/// `old` with its look taken back to `fresh`, the setting a new picture of the same scan starts
/// with. What is not the look stays: name, dates, input profile, orientation and dust brush marks.
/// So does a roll fit that `fresh` cannot make again, so that the frame still matches its roll:
/// one the user made, or one over the scans of a batch. An automatic fit over a strip that comes
/// out the same keeps its id, so that a reset of a picture nobody edited changes nothing.
pub fn reset_to(old: &ImageSetting, fresh: &ImageSetting) -> ImageSetting {
    let mut s = crate::paste::paste_groups(fresh, old, crate::paste::PasteGroups::look());
    // A roll fit holds for its film type and kind of output only (#442), whatever the contrast.
    let kind = |p: &NegativeParams| std::mem::discriminant(&p.output);
    let output = negative_params(fresh).as_ref().map(kind);
    let old_roll = negative_params(old)
        .filter(|p| Some(kind(p)) == output && film(old) == film(fresh))
        .and_then(|p| p.roll);
    if let (Some(mut p), Some(mut roll)) = (negative_params(fresh), old_roll) {
        // Following the roll is how each of its frames starts.
        roll.follow = true;
        match &mut p.roll {
            Some(new) if !roll.explicit => {
                let id = std::mem::replace(&mut new.id, roll.id.clone());
                if *new != roll {
                    new.id = id;
                }
            }
            _ => {
                let own = p.clone();
                p.roll = Some(roll);
                p.follow_roll(true, &own);
            }
        }
        let _ = set_choice(&mut s, &EngineChoice::Modern(p));
    }
    s
}

/// The setting as FlexColor understands it: Flexdrum's keys removed, so it develops classic.
pub fn flexcolor_setting(s: &ImageSetting) -> ImageSetting {
    crate::settings::flexcolor_setting(s)
}

/// The scan's fine rotation in degrees (0 when none), see `SKEW_KEY`.
pub fn skew(s: &ImageSetting) -> f32 {
    s.extra
        .get(SKEW_KEY)
        .and_then(|v| v.as_real())
        .map_or(0.0, |v| v as f32)
}

/// Sets the scan's fine rotation; one too small to resample for is removed.
pub fn set_skew(s: &mut ImageSetting, deg: f32) {
    if straighten::is_skewed(deg) {
        let deg = deg.clamp(-straighten::MAX_SKEW_DEG, straighten::MAX_SKEW_DEG);
        s.extra
            .insert(SKEW_KEY.into(), plist::Value::Real(f64::from(deg)));
    } else {
        s.extra.remove(SKEW_KEY);
    }
}

/// Which detector marks dust for the repair.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DustDetector {
    /// FlexColor's local-statistics test (`repair::find_dust`).
    #[default]
    Classic,
    /// Flexdrum's multi-scale detector in density space (`dust::detect`).
    Auto,
    /// The optional downloaded network with Auto's scratches (`dust_ai`), on negatives. Auto
    /// stands in where it cannot run ([`ai_dust`]).
    Ai,
}

/// Dust and grain repair of a setting: FlexColor's `ApplyDust` and `DustLevel` keys, plus the
/// grain filter and detector choice in Flexdrum keys. Runs on the linear scan before any engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dust {
    /// Whether dust and scratches are found and repaired.
    pub on: bool,
    /// 0 to 100; 50 marks pixels two standard deviations darker than their surroundings.
    pub level: i64,
    /// FlexColor's grain filter. Runs with or without the dust repair.
    pub grain: bool,
    pub detector: DustDetector,
    /// How marked pixels are filled; None follows the detector (see [`Dust::fill`]).
    pub fill: Option<Fill>,
}

impl Dust {
    /// The fill the repair uses: the one chosen, else FlexColor's with FlexColor's detector (as
    /// FlexColor repairs) and the texture fill with Auto.
    pub fn fill(&self) -> Fill {
        self.fill.unwrap_or(match self.detector {
            DustDetector::Classic => Fill::FlexColor,
            DustDetector::Auto | DustDetector::Ai => Fill::Texture,
        })
    }
}

pub fn dust(s: &ImageSetting) -> Dust {
    let c = &s.correction;
    let on = c.apply_dust.unwrap_or(false);
    Dust {
        on,
        level: c.dust_level.unwrap_or(50).clamp(0, 100),
        grain: match s.extra.get(GRAIN_KEY) {
            Some(plist::Value::Boolean(v)) => *v && on,
            Some(v) => v.as_string() == Some(GRAIN_ALONE),
            None => false,
        },
        detector: match s
            .extra
            .get(DUST_DETECTOR_KEY)
            .and_then(plist::Value::as_string)
        {
            Some("Auto") => DustDetector::Auto,
            Some("AI") => DustDetector::Ai,
            _ => DustDetector::Classic,
        },
        fill: match s.extra.get(DUST_FILL_KEY).and_then(plist::Value::as_string) {
            Some("Classic") => Some(Fill::FlexColor),
            Some("Texture") => Some(Fill::Texture),
            _ => None,
        },
    }
}

/// Stores `d`. A setting from Flexdrum up to 0.1.2 can hold a grain filter that waits for the
/// repair: it stays while the repair is off and comes back when the repair goes on, as it did
/// there.
pub fn set_dust(s: &mut ImageSetting, d: &Dust) {
    let waiting = !s.correction.apply_dust.unwrap_or(false)
        && s.extra.get(GRAIN_KEY) == Some(&plist::Value::Boolean(true));
    s.correction.apply_dust = Some(d.on);
    s.correction.dust_level = Some(d.level.clamp(0, 100));
    if d.grain {
        let v = match d.on {
            true => plist::Value::Boolean(true),
            false => plist::Value::String(GRAIN_ALONE.into()),
        };
        s.extra.insert(GRAIN_KEY.into(), v);
    } else if !waiting {
        s.extra.remove(GRAIN_KEY);
    }
    match d.detector {
        DustDetector::Classic => s.extra.remove(DUST_DETECTOR_KEY),
        DustDetector::Auto => s.extra.insert(
            DUST_DETECTOR_KEY.into(),
            plist::Value::String("Auto".into()),
        ),
        DustDetector::Ai => s
            .extra
            .insert(DUST_DETECTOR_KEY.into(), plist::Value::String("AI".into())),
    };
    match d.fill {
        None => s.extra.remove(DUST_FILL_KEY),
        Some(f) => s.extra.insert(
            DUST_FILL_KEY.into(),
            plist::Value::String(
                match f {
                    Fill::FlexColor => "Classic",
                    Fill::Texture => "Texture",
                }
                .into(),
            ),
        ),
    };
}

/// Whether a setting's dust repair asks for the AI detector and its film can have it: the network
/// knows negatives only, so slides get Auto.
pub fn ai_dust(s: &ImageSetting) -> bool {
    let d = dust(s);
    d.on && d.level > 0 && d.detector == DustDetector::Ai && !film(s).is_positive()
}

/// `s` with Auto in place of the AI detector, for a render that cannot wait for the network.
pub fn auto_for_ai(mut s: ImageSetting) -> ImageSetting {
    if dust(&s).detector == DustDetector::Ai {
        let d = Dust {
            detector: DustDetector::Auto,
            ..dust(&s)
        };
        set_dust(&mut s, &d);
    }
    s
}

/// The brush edits of the setting's dust mask; None when there are none.
pub fn dust_edits(s: &ImageSetting) -> Option<DustEdits> {
    s.extra
        .get(DUST_EDITS_KEY)
        .and_then(DustEdits::from_plist)
        .filter(|e| !e.is_empty())
}

/// Stores the brush edits of the setting's dust mask; None or no strokes removes them.
pub fn set_dust_edits(s: &mut ImageSetting, e: Option<&DustEdits>) {
    match e.filter(|e| !e.is_empty()) {
        Some(e) => s.extra.insert(DUST_EDITS_KEY.into(), e.to_plist()),
        None => s.extra.remove(DUST_EDITS_KEY),
    };
}

/// What a setting's dust repair does to an image: the stage's parameters, the detector, and
/// the brush edits laid over what it finds.
pub(crate) struct RepairPlan {
    pub(crate) p: repair::Params,
    /// Whether dust is looked for; off when only the grain filter runs.
    detect: bool,
    pub(crate) detector: DustDetector,
    pub(crate) edits: Option<DustEdits>,
}

/// The repair a setting asks for on an image of `dpi`, None when it changes nothing. Brush edits
/// run the repair even when the level finds nothing; the grain filter runs without the repair.
pub(crate) fn repair_params(s: &ImageSetting, dpi: f64) -> Option<RepairPlan> {
    let d = dust(s);
    let p = repair::Params {
        level: if d.on { d.level as f64 / 100.0 } else { 0.0 },
        dpi,
        grain: d.grain,
        fill: d.fill(),
    };
    let edits = dust_edits(s).filter(|_| d.on);
    (p.active() || (edits.is_some() && dpi > 0.0)).then_some(RepairPlan {
        p,
        detect: d.on,
        detector: match d.detector {
            DustDetector::Ai if !ai_dust(s) => DustDetector::Auto,
            d => d,
        },
        edits,
    })
}

thread_local! {
    static AUTO_STOOD_IN: Cell<bool> = const { Cell::new(false) };
}

/// Whether Auto stood in for the AI detector in an export rendered on this thread since the last
/// call, because the network could not run.
pub fn take_auto_stood_in() -> bool {
    AUTO_STOOD_IN.take()
}

/// What the plan's detector finds, before the brush edits: no detector makes a full-size mask.
/// With the AI detector, what it found on these pixels before, else Auto's: `run_ai` lets the
/// network run now, which takes a minute or more.
fn plan_detection(linear: &Image, plan: &RepairPlan, run_ai: bool) -> Marks {
    if !plan.detect {
        return Marks::new(linear.width, linear.height);
    }
    match plan.detector {
        DustDetector::Classic => repair::detect_marks(linear, &plan.p),
        DustDetector::Auto => crate::dust::detect_marks(linear, plan.p.dpi, plan.p.level),
        DustDetector::Ai => {
            let (dpi, level) = (plan.p.dpi, plan.p.level);
            let found = if run_ai {
                dust_ai::find_first(linear, dpi, flexdrum_pool::threads())
                    .inspect_err(|e| {
                        log::warn!("AI dust: {e}. The Auto detector is used.");
                        AUTO_STOOD_IN.set(true);
                    })
                    .ok()
            } else {
                dust_ai::kept(linear, dpi)
            };
            match found {
                Some(f) => dust_ai::detect_marks(linear, dpi, level, &f),
                None => crate::dust::detect_marks(linear, dpi, level),
            }
        }
    }
}

/// `detected` with the plan's brush edits applied: the marks the repair fills.
pub(crate) fn plan_marks(detected: &Marks, plan: &RepairPlan) -> Marks {
    let mut m = detected.clone();
    if let Some(e) = &plan.edits {
        e.apply_marks(&mut m);
    }
    m
}

/// The key of what a setting's detector finds on an image of `dpi`: the detector, the level and
/// the resolution, not the brush edits, the fill or the grain filter, which do not change it.
/// A brush stroke keeps the detection; None when the setting repairs nothing.
pub fn detect_key(s: &ImageSetting, dpi: f64) -> Option<RepairKey> {
    let plan = repair_params(s, dpi)?;
    let d = dust(s);
    Some(RepairKey {
        dust: Dust {
            on: d.on,
            level: d.level,
            grain: false,
            detector: d.detector,
            fill: None,
        },
        edits: None,
        dpi: plan.p.dpi,
    })
}

/// What a setting's detector finds on linear data at `dpi`, before the brush edits (see
/// [`detect_key`]); None when the setting repairs nothing. Never runs the AI detector's network:
/// Auto stands in on pixels that it has not seen.
pub fn detection(linear: &Image, s: &ImageSetting, dpi: f64) -> Option<Marks> {
    repair_params(s, dpi).map(|plan| plan_detection(linear, &plan, false))
}

/// [`repair`] from `detected`, what [`detection`] found on `linear` under `s` at `dpi`: the brush
/// edits applied to it, then the fill. Equal to [`repair`]; the detection is kept apart so a
/// brush stroke does not detect again, and the fills in `fills` (kept from earlier repairs of
/// `linear`) so it refills only what the stroke changed.
pub fn repair_detected(
    linear: &Image,
    s: &ImageSetting,
    dpi: f64,
    detected: &Marks,
    fills: Option<&repair::FillCache>,
) -> Option<Repaired> {
    let plan = repair_params(s, dpi)?;
    let marks = plan_marks(detected, &plan);
    let spots = marks.spots();
    let (image, mask) = match fills {
        // Kept fills: refill only what changed since the last repair of `linear`.
        Some(f) => {
            let (patch, marks) = repair::Patch::find_kept(linear, &plan.p, Some(marks), Some(f));
            (patch.apply(linear, 0, &plan.p), marks.to_mask())
        }
        None => repair::apply(linear, &plan.p, Some(marks.to_mask())),
    };
    Some(Repaired {
        key: RepairKey::of(s, &plan),
        image,
        mask,
        spots,
    })
}

/// `s` with dust left in: no detection and no brush edits. The grain filter, the other part of
/// the repair, stays as it was.
pub fn leave_dust(mut s: ImageSetting) -> ImageSetting {
    let d = Dust {
        level: 0,
        detector: DustDetector::Classic,
        ..dust(&s)
    };
    set_dust(&mut s, &d);
    set_dust_edits(&mut s, None);
    s
}

/// What a dust mask on screen was made for: the repair and the orientation. A mask of an equal
/// key still fits the picture.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskKey {
    repair: Option<RepairKey>,
    description: Option<crate::settings::ImageDescription>,
    skew: f32,
}

/// The [`MaskKey`] of `s` for a scan of `dpi`.
pub fn mask_key(s: &ImageSetting, dpi: f64) -> MaskKey {
    MaskKey {
        repair: repair_key(s, dpi),
        description: s.description.clone(),
        skew: skew(s),
    }
}

/// Everything a dust repair reads besides the pixels: the setting's dust settings, its brush
/// edits and the resolution it runs at. A repair of the same pixels under an equal key is the
/// same.
#[derive(Clone, Debug, PartialEq)]
pub struct RepairKey {
    pub dust: Dust,
    pub edits: Option<DustEdits>,
    pub dpi: f64,
}

impl RepairKey {
    fn of(s: &ImageSetting, plan: &RepairPlan) -> RepairKey {
        RepairKey {
            dust: dust(s),
            edits: plan.edits.clone(),
            dpi: plan.p.dpi,
        }
    }
}

/// The key of the repair a setting asks for on an image of `dpi`, None when it changes nothing.
pub fn repair_key(s: &ImageSetting, dpi: f64) -> Option<RepairKey> {
    repair_params(s, dpi).map(|plan| RepairKey::of(s, &plan))
}

/// Linear data repaired of dust, and the mask the repair used (not oriented).
pub struct Repaired {
    pub key: RepairKey,
    pub image: Image,
    pub mask: Mask,
    /// The detected spots of the marks and the rejected ones, counted where the marks were
    /// found: for a working copy made from the whole scan's repair, the scan's, not `mask`'s.
    pub spots: (usize, usize),
}

/// The dust repair a setting asks for on linear data at `dpi`; None when it changes nothing.
/// The first stage of [`develop_scaled`]: nothing runs before it.
pub fn repair(linear: &Image, s: &ImageSetting, dpi: f64) -> Option<Repaired> {
    repair_detected(linear, s, dpi, &detection(linear, s, dpi)?, None)
}

/// The dust mask a setting finds on linear data at `dpi`, brush edits applied (unrepaired, not
/// oriented); None when the setting repairs nothing.
pub fn dust_mask(linear: &Image, s: &ImageSetting, dpi: f64) -> Option<Mask> {
    let plan = repair_params(s, dpi)?;
    Some(plan_marks(&plan_detection(linear, &plan, false), &plan).to_mask())
}

/// Whether a setting develops to gray (its Mode is a gray one).
pub fn is_gray(s: &ImageSetting) -> bool {
    s.correction.is_gray()
}

/// How the modern engines derive gray for this setting (luminance unless chosen otherwise).
pub fn gray_mix(s: &ImageSetting) -> GrayMix {
    s.extra
        .get(GRAY_MIX_KEY)
        .and_then(|v| plist::from_value(v).ok())
        .unwrap_or_default()
}

pub fn set_gray_mix(s: &mut ImageSetting, mix: GrayMix) {
    if mix == GrayMix::default() {
        s.extra.remove(GRAY_MIX_KEY);
    } else if let Ok(v) = plist::to_value(&mix) {
        s.extra.insert(GRAY_MIX_KEY.into(), v);
    }
}

/// A developed image: 14-bit gamma-encoded RGB, and whether the setting is a gray mode. Gray
/// images have three equal channels; exports write one of them. `dust` is the mask the dust
/// repair used, oriented like the image, when the setting removes dust; an empty one when only the
/// grain filter ran.
pub struct Developed {
    pub image: Image,
    pub gray: bool,
    pub dust: Option<Mask>,
}

/// Develops linear 14-bit RGB (any size) with a setting. `dark_std_dev` is the scan's dark noise
/// level (`ScanDocument::dark_std_dev`) and `dpi` its resolution, which sizes the dust repair (0
/// skips it). `orient` crops, straightens, mirrors and rotates as the setting asks
/// ([`orient_image`]). Sharpening uses the
/// full-resolution radius, as FlexColor does for exports and for the corrected preview it stores
/// in a 3F.
pub fn develop(
    linear: &Image,
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    orient: bool,
) -> Developed {
    develop_scaled(linear, s, dark_std_dev, dpi, orient, 1.0)
}

/// [`develop`] for a downscaled view of a scan: `scale` is the view's size over the full scan,
/// and shrinks the classic sharpening radius the way FlexColor's on-screen preview does. `dpi`
/// is the full scan's; the dust repair runs at `dpi * scale`, as FlexColor's repair runs at the
/// resolution of the data it gets.
pub fn develop_scaled(
    linear: &Image,
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    orient: bool,
    scale: f32,
) -> Developed {
    let repaired = repair(linear, s, dpi * f64::from(scale));
    develop_repaired(
        linear,
        repaired.as_ref(),
        s,
        dark_std_dev,
        dpi,
        orient,
        scale,
    )
}

/// [`develop_scaled`] after its dust repair: `repaired` is [`repair`] of `linear` with the
/// setting at the view's dpi (None when the setting repairs nothing), so a caller can keep it
/// while only later stages change. `dpi` is the full scan's.
pub fn develop_repaired(
    linear: &Image,
    repaired: Option<&Repaired>,
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    orient: bool,
    scale: f32,
) -> Developed {
    let engine = render_engine(s, dark_std_dev, dpi, scale);
    let (image, dust) = match repaired {
        Some(r) => (engine.render(&r.image), Some(r.mask.clone())),
        None => (engine.render(linear), None),
    };
    if orient {
        let full = |v: usize| (v as f64 / f64::from(scale)).round() as usize;
        let scan = ScanSize::new(full(linear.width), full(linear.height), dpi);
        Developed {
            image: orient_image(image, s, scan),
            gray: engine.grayscale(),
            dust: dust.map(|m| orient_mask(m, s, scan)),
        }
    } else {
        Developed {
            image,
            gray: engine.grayscale(),
            dust,
        }
    }
}

/// The setting of a flat positive (docs/roadmap/flat-positive-output.md): the Flat engine with
/// the setting's fit, exposure, balance, saturation, crosstalk and faded-dye restoration (a
/// classic setting is fitted afresh), its black and white moved apart until next to nothing of the
/// picture clips in `linear` (the scan), and no levels, curves, sharpening or LUT, which belong to the
/// editor it is graded in. Dust repair and orientation stay. A fresh fit reads the pictures that
/// `hints` find.
pub fn flat_positive(
    s: &ImageSetting,
    linear: &Image,
    hints: FitHints<'_>,
) -> Result<(ImageSetting, negative::FlatFit)> {
    let flat = |c: EngineChoice| match c {
        EngineChoice::Modern(p) => {
            let (p, f) = p.flat_unclipped(linear, film(s));
            Some((EngineChoice::Modern(p), f))
        }
        EngineChoice::Slide(p) => {
            let (p, f) = p.flat_unclipped(linear);
            Some((EngineChoice::Slide(p), f))
        }
        EngineChoice::Classic => None,
    };
    let (choice, flat) = match flat(choice(s)) {
        Some(f) => f,
        None => {
            let fitted = fit_with(s.clone(), EngineKind::Flat, linear, false, hints)?;
            flat(self::choice(&fitted)).expect("a setting fitted for Flat has parameters")
        }
    };
    let mut out = s.clone();
    set_choice(&mut out, &choice)?;
    out.correction.apply_curves = Some(false);
    out.extra.remove(SHARPEN_KEY);
    out.extra.remove(NOISE_KEY);
    out.extra.remove(LEVELS_KEY);
    out.extra.remove(LUT_KEY);
    Ok((out, flat))
}

/// The engine that renders a setting: [`pipeline::engine`], followed by the noise reduction, the
/// modern sharpener and the `.cube` LUT when a Print or Flat setting has them. `dpi` is the full scan's and
/// `scale` the render's size over it: the classic filters' radii scale as FlexColor's preview
/// does, the modern ones are sized in microns on the film. Every develop, banded export and tile builds its engine here.
pub fn render_engine(
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    scale: f32,
) -> Box<dyn pipeline::Engine> {
    let engine = pipeline::engine(
        &choice(s),
        &s.correction,
        print_levels(s),
        dark_std_dev,
        gray_mix(s),
        scale,
    );
    let dpi = dpi * f64::from(scale);
    let engine = match noise_reduction(s).and_then(|n| Denoise::new(&n, dpi)) {
        Some(n) => Box::new(Denoised::new(engine, n)),
        None => engine,
    };
    let modern = modern_sharpening(s).and_then(|m| ModernSharpen::new(&m, dpi));
    let engine = match modern {
        Some(m) => Box::new(Sharpened::new(engine, m)),
        None => engine,
    };
    // Last, so that noise reduction and sharpening do the same with and without it.
    cube_look::over(engine, s)
}

/// The per-pixel part of a setting's render: its engine at full size with the classic unsharp
/// mask and color noise filter off, and no modern noise reduction or sharpener (they look at
/// neighbors). Dust and grain repair and orientation are not in it either. Where the setting has none of those, `render` equals [`develop`]
/// without orientation. What a look LUT samples (`lut` module).
pub fn look_engine(s: &ImageSetting, dark_std_dev: f32) -> Box<dyn pipeline::Engine> {
    let mut c = s.correction.clone();
    c.apply_usm = Some(false);
    c.apply_color_noise = Some(false);
    let engine = pipeline::engine(
        &choice(s),
        &c,
        print_levels(s),
        dark_std_dev,
        gray_mix(s),
        1.0,
    );
    cube_look::over(engine, s)
}

/// A mask oriented like [`orient_image`].
fn orient_mask(m: Mask, s: &ImageSetting, scan: ScanSize) -> Mask {
    image_mask(orient_image(mask_image(&m), s, scan))
}

/// A mask as an image to orient, its states in the first channel.
pub(crate) fn mask_image(m: &Mask) -> Image {
    Image::from_interleaved(
        m.width.max(1),
        m.data.iter().flat_map(|&v| [u16::from(v), 0, 0]).collect(),
    )
}

/// The mask [`mask_image`] holds.
pub(crate) fn image_mask(img: Image) -> Mask {
    Mask {
        width: img.width,
        height: img.height,
        data: img
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[0] as u8)
            .collect(),
    }
}

/// Cut out the setting's crop, straighten that by the skew (when there is one), then mirror and
/// rotate as the setting's ImageDescription asks. `scan` is the whole scan that `img` shows, at
/// full size or smaller.
pub fn orient_image(img: Image, s: &ImageSetting, scan: ScanSize) -> Image {
    let img = match scan.crop_resized(s, img.width, img.height) {
        Some(r) => img.cut(r),
        None => img,
    };
    let img = match skew(s) {
        d if straighten::is_skewed(d) => straighten::straighten(&img, d),
        _ => img,
    };
    Orient::of_setting(s).image(img)
}

/// The point of a scan (pixels, film orientation) shown at `view` (0..1 across the developed
/// image, cropped, oriented and straightened as the setting asks). Inverts [`orient_image`].
pub fn scan_point(scan: ScanSize, s: &ImageSetting, view: (f32, f32)) -> (f32, f32) {
    let (x, y) = Orient::of_setting(s).inverse().point(view);
    let (x0, y0, width, height) = scan.crop(s).unwrap_or((0, 0, scan.width, scan.height));
    let (x0, y0) = (x0 as f32, y0 as f32);
    let deg = skew(s);
    if !straighten::is_skewed(deg) {
        return (x0 + x * width as f32, y0 + y * height as f32);
    }
    let deg = deg.clamp(-straighten::MAX_SKEW_DEG, straighten::MAX_SKEW_DEG);
    let (sw, sh) = straighten::straightened_size(width, height, deg);
    let (u, v) = ((x - 0.5) * sw as f32, (y - 0.5) * sh as f32);
    let (sn, cs) = deg.to_radians().sin_cos();
    (
        x0 + width as f32 / 2.0 + u * cs - v * sn,
        y0 + height as f32 / 2.0 + u * sn + v * cs,
    )
}

/// Size in pixels of a scan once the setting's crop and orientation (skew included) are applied.
pub fn oriented_size(scan: ScanSize, s: &ImageSetting) -> (usize, usize) {
    let (width, height) = scan.cropped(s);
    Orient::of_setting(s).size(straighten::straightened_size(width, height, skew(s)))
}

/// Receives the rows of a banded render, top to bottom, a band at a time.
pub type BandSink<'a> = dyn FnMut(&Image) -> io::Result<()> + 'a;

/// About this much linear input per band of a banded render.
const BAND_BYTES: usize = 16 << 20;

fn band_rows(width: usize) -> usize {
    (BAND_BYTES / (width.max(1) * 6)).max(16)
}

/// [`develop`] at full resolution, oriented, handed to `sink` in bands of rows from the top, so
/// an export never holds a second full-size copy of the scan. The result is identical to
/// [`develop`]: the dust repair runs on the whole scan first, keeping only the pixels it writes
/// (its marks reach arbitrarily far down a scratch), then each band is patched and rendered with
/// the engine's [`margin`](pipeline::Engine::margin) of context rows. Quarter turns need the
/// whole output before its first row is known, so those build one full-size output (still fewer
/// copies than [`develop`]).
fn develop_bands(
    linear: &Image,
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    sink: &mut BandSink<'_>,
) -> io::Result<()> {
    develop_bands_of(linear, s, dark_std_dev, dpi, band_rows(linear.width), sink)
}

/// [`develop`] at full resolution, oriented and converted by `conv` (skipped when it is the
/// identity), handed to `sink` in bands of rows from the top: the export's pixels, streamed to a
/// TIFF or collected into an image. An error when the setting's LUT is not on this computer. The bands are identical to [`develop`] (see `develop_bands`).
pub fn converted_bands(
    linear: &Image,
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    conv: Option<&icc::Conversion>,
    sink: &mut BandSink<'_>,
) -> io::Result<()> {
    cube_look::require(s).map_err(io::Error::other)?;
    match conv {
        Some(c) if !c.is_identity() => develop_bands(linear, s, dark_std_dev, dpi, &mut |b| {
            let mut b = b.clone();
            c.apply(&mut b);
            sink(&b)
        }),
        _ => develop_bands(linear, s, dark_std_dev, dpi, sink),
    }
}

/// [`develop_bands`] in bands of `rows` input rows.
fn develop_bands_of(
    linear: &Image,
    s: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    rows: usize,
    sink: &mut BandSink<'_>,
) -> io::Result<()> {
    let engine = render_engine(s, dark_std_dev, dpi, 1.0);
    match repair_params(s, dpi) {
        Some(plan) => {
            let p = plan.p;
            let (patch, _) = repair::Patch::find(
                linear,
                &p,
                Some(plan_marks(&plan_detection(linear, &plan, true), &plan)),
            );
            bands(
                linear,
                s,
                dpi,
                engine.margin() + p.margin(),
                rows,
                &|b, at| engine.render(&patch.apply_part(b, at, &p)),
                sink,
            )
        }
        None => bands(
            linear,
            s,
            dpi,
            engine.margin(),
            rows,
            &|b, _| engine.render(b),
            sink,
        ),
    }
}

/// The linear scan, `dpi` its resolution, cropped and oriented as the setting asks, in bands like
/// `develop_bands`.
pub fn orient_bands(
    linear: &Image,
    s: &ImageSetting,
    dpi: f64,
    sink: &mut BandSink<'_>,
) -> io::Result<()> {
    bands(
        linear,
        s,
        dpi,
        0,
        band_rows(linear.width),
        &|b, _| b.clone(),
        sink,
    )
}

/// Renders the crop of `linear` in bands of `rows` rows (each with `margin` pixels of context),
/// orients them like [`orient_image`] and hands the output to `sink` from the top. `render` gets
/// each band with its context and the column and row of the scan the context starts at.
fn bands(
    linear: &Image,
    s: &ImageSetting,
    dpi: f64,
    margin: usize,
    rows: usize,
    render: &dyn Fn(&Image, (usize, usize)) -> Image,
    sink: &mut BandSink<'_>,
) -> io::Result<()> {
    let full = (linear.width, linear.height);
    let crop = ScanSize::new(full.0, full.1, dpi).crop(s);
    let (left, top, w, h) = crop.unwrap_or((0, 0, full.0, full.1));
    let Orient {
        turns: quarter,
        mirror,
    } = Orient::of_setting(s);
    let rows = rows.max(1);
    // Rows y0..y1 of the crop (at most `rows`), rendered.
    let (x0, x1) = (left.saturating_sub(margin), (left + w + margin).min(full.0));
    let rendered = |y0: usize, y1: usize| {
        // Every band but the last gets the same size, the first one its spare context below,
        // so the allocator reuses one band's buffers for the next.
        let c0 = (top + y0).saturating_sub(margin);
        let c1 = (c0 + rows + 2 * margin).max(top + y1 + margin).min(full.1);
        let out = render(&linear.cut((x0, c0, x1 - x0, c1 - c0)), (x0, c0));
        out.cut((left - x0, top + y0 - c0, w, y1 - y0))
    };
    let deg = skew(s);
    // `straighten` leaves a crop one pixel wide or high as it is.
    let skewed = straighten::is_skewed(deg) && w > 1 && h > 1;
    let mut window = RowWindow::new(w, h, rows);
    // The picture as the output shows it before quarter turns: `rows` rows of it from y0,
    // straightened and mirrored. Fine rotation reads some more rows of the crop than it makes, so
    // the ones that the next band needs too stay in `window`.
    let (w, h) = if skewed {
        straighten::straightened_size(w, h, deg)
    } else {
        (w, h)
    };
    let mut band = |y0: usize| {
        let y1 = (y0 + rows).min(h);
        let out = if skewed {
            let rect = (0, y0, w, y1 - y0);
            let (_, from, _, n) = straighten::source_rect(window.size, deg, rect);
            window.cover(from, from + n, &rendered);
            straighten::straighten_part(&window.img, (0, window.top), window.size, deg, rect)
        } else {
            rendered(y0, y1)
        };
        if mirror { out.mirror() } else { out }
    };
    let starts = (0..h).step_by(rows);
    match quarter {
        0 => {
            for y0 in starts {
                sink(&band(y0))?;
            }
        }
        2 => {
            for y0 in starts.rev() {
                sink(&band(y0).rotate(2))?;
            }
        }
        q => {
            // Output rows are input columns: assemble the turned image, then hand it out.
            let mut out = Image::new(h, w);
            for y0 in starts {
                let b = band(y0).rotate(u32::from(q));
                // Clockwise, input row y lands in output column h - 1 - y; otherwise column y.
                let x0 = if q == 1 { h - y0 - b.width } else { y0 };
                for y in 0..b.height {
                    out.row_mut(y)[x0 * 3..(x0 + b.width) * 3].copy_from_slice(b.row(y));
                }
            }
            let out_line = h * 3;
            for y0 in (0..w).step_by(rows) {
                let y1 = (y0 + rows).min(w);
                sink(&Image {
                    width: h,
                    height: y1 - y0,
                    data: out.data[y0 * out_line..y1 * out_line].to_vec(),
                })?;
            }
        }
    }
    Ok(())
}

/// The rendered rows of a crop that fine rotation reads for one output band. It moves down or up
/// the crop in whole bands, so each row renders once.
struct RowWindow {
    /// Rows `top..top + img.height` of the crop.
    img: Image,
    top: usize,
    /// The whole crop's width and height.
    size: (usize, usize),
    rows: usize,
}

impl RowWindow {
    fn new(width: usize, height: usize, rows: usize) -> RowWindow {
        RowWindow {
            img: Image::new(width, 0),
            top: 0,
            size: (width, height),
            rows,
        }
    }

    /// Moves to the bands that hold rows `from..to`: drops the others and gets the missing ones
    /// from `rendered` (first and end row).
    fn cover(&mut self, from: usize, to: usize, rendered: &dyn Fn(usize, usize) -> Image) {
        let line = self.size.0 * 3;
        let from = from - from % self.rows;
        let to = to.next_multiple_of(self.rows).min(self.size.1);
        let end = self.top + self.img.height;
        // The rows to keep; none when the two ranges do not meet.
        let (a, b) = (self.top.max(from), end.min(to));
        let (a, b) = if a < b { (a, b) } else { (from, from) };
        if a < b {
            self.img.data.truncate((b - self.top) * line);
            self.img.data.drain(..(a - self.top) * line);
        } else {
            self.img.data.clear();
        }
        let mut above = Vec::new();
        for y in (from..a).step_by(self.rows) {
            above.extend(rendered(y, (y + self.rows).min(a)).data);
        }
        self.img.data.splice(0..0, above);
        for y in (b..to).step_by(self.rows) {
            self.img
                .data
                .extend(rendered(y, (y + self.rows).min(to)).data);
        }
        self.top = from;
        self.img.height = to - from;
    }
}

pub(crate) fn choice(s: &ImageSetting) -> EngineChoice {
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
    use crate::ScanDocumentExt;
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
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", crate::document::SOFTWARE),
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
    fn positives_fit_to_the_slide_engine() {
        for e in [EngineKind::Flat, EngineKind::Print] {
            let s = fit(default_setting(Film::Positive), e, &negative_scan(), true).unwrap();
            assert_eq!(engine(&s), e);
            assert!(slide_params(&s).is_some() && negative_params(&s).is_none());
            assert_eq!(film(&s), Film::Positive);
            // The slide engine keeps the scanner's RGB, which the input profile describes.
            assert_eq!(color_source(&s), icc::Source::Scanner);
            // FlexColor gets a classic positive.
            assert_eq!(engine(&flexcolor_setting(&s)), EngineKind::Classic);
            let back = ImageSetting::from_plist(&s.to_plist()).unwrap();
            assert_eq!(slide_params(&back), slide_params(&s));
            // Exposure, balance and contrast go through the shared adjustments.
            let mut t = s.clone();
            set_adjustments(
                &mut t,
                &Adjustments::Negative {
                    exposure: 0.5,
                    balance: [0.1, 0.0, -0.1],
                    print_contrast: Some(1.3),
                },
            );
            let p = slide_params(&t).unwrap();
            assert_eq!((p.exposure, p.balance), (0.5, [0.1, 0.0, -0.1]));
            let want = match e {
                EngineKind::Print => NegOutput::Print { contrast: 1.3 },
                _ => NegOutput::Flat,
            };
            assert_eq!(p.output, want);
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
    fn fade_restoration_is_kept_through_refits_and_saves() {
        let scan = negative_scan();
        let s = fit(
            default_setting(Film::Positive),
            EngineKind::Print,
            &scan,
            true,
        )
        .unwrap();
        assert_eq!(fade(&s).unwrap().restore, 0.0);
        let mut t = s.clone();
        set_adjustments(
            &mut t,
            &Adjustments::Negative {
                exposure: 0.3,
                balance: [0.05, 0.0, 0.0],
                print_contrast: Some(1.2),
            },
        );
        let r = restore_fade(&t, 1.0, &scan, None, FitHints::default()).unwrap();
        assert_eq!(fade(&r).unwrap().restore, 1.0);
        // The user's adjustments stay; Auto and a refit keep the restoration.
        let p = slide_params(&r).unwrap();
        assert_eq!((p.exposure, p.balance[0]), (0.3, 0.05));
        let a = auto_correct(&r, &scan, None, FitHints::default());
        assert_eq!(fade(&a).unwrap().restore, 1.0);
        let f = fit(r.clone(), EngineKind::Flat, &scan, true).unwrap();
        assert_eq!(fade(&f).unwrap().restore, 1.0);
        let back = ImageSetting::from_plist(&r.to_plist()).unwrap();
        assert_eq!(fade(&back), fade(&r));
        // Not for the classic engine, B&W slides or negatives.
        let classic = fit(
            default_setting(Film::Positive),
            EngineKind::Classic,
            &scan,
            true,
        );
        assert!(restore_fade(&classic.unwrap(), 1.0, &scan, None, FitHints::default()).is_none());
        let bw = fit(
            default_setting(Film::BwPositive),
            EngineKind::Print,
            &scan,
            true,
        )
        .unwrap();
        assert!(restore_fade(&bw, 1.0, &scan, None, FitHints::default()).is_none());
        let neg = fit(
            default_setting(Film::ColorNegative),
            EngineKind::Print,
            &scan,
            true,
        );
        assert!(fade(&neg.unwrap()).is_none());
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
                    sharpen: Sharpening {
                        usm: true,
                        amount: 180,
                        radius: 25,
                        threshold: 12,
                        color_noise: true,
                        color_noise_radius: 15,
                    },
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

    /// Every film type and engine, fitted and unfitted: writing a setting's own adjustments back
    /// leaves it unchanged.
    #[test]
    fn writing_unchanged_adjustments_is_a_no_op() {
        let scan = negative_scan();
        let films = [
            Film::Positive,
            Film::ColorNegative,
            Film::BwNegative,
            Film::BwPositive,
        ];
        let engines = [EngineKind::Classic, EngineKind::Flat, EngineKind::Print];
        for f in films {
            let mut settings = vec![default_setting(f)];
            for e in engines {
                for auto_levels in [false, true] {
                    settings.push(fit(default_setting(f), e, &scan, auto_levels).unwrap());
                }
            }
            for s in settings {
                let mut t = s.clone();
                set_adjustments(&mut t, &adjustments(&s));
                assert_eq!(t.to_plist(), s.to_plist(), "{f:?} {:?}", engine(&s));
                assert_eq!(t, s, "{f:?} {:?}", engine(&s));
            }
        }
    }

    #[test]
    fn sharpening_is_stored_in_flexcolors_keys_and_changes_the_render() {
        // A hard vertical edge, which the unsharp mask overshoots.
        let mut scan = negative_scan();
        for (i, px) in scan.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            if i % 64 >= 32 {
                *px = [12000; 3];
            }
        }
        let mut s = fit(
            default_setting(Film::Positive),
            EngineKind::Classic,
            &scan,
            true,
        )
        .unwrap();
        let sharp = Sharpening {
            usm: true,
            amount: 250,
            radius: 20,
            threshold: 7,
            color_noise: false,
            color_noise_radius: 12,
        };
        let Adjustments::Classic {
            sharpen: before, ..
        } = adjustments(&s)
        else {
            panic!("classic");
        };
        assert_ne!(before, sharp);
        let plain = develop(&scan, &s, 2.0, 0.0, false).image;
        let Adjustments::Classic {
            saturation,
            contrast,
            brightness,
            ..
        } = adjustments(&s)
        else {
            panic!("classic");
        };
        set_adjustments(
            &mut s,
            &Adjustments::Classic {
                saturation,
                contrast,
                brightness,
                sharpen: sharp,
            },
        );
        let c = &s.correction;
        assert_eq!(
            (c.usm_amount, c.usm_radius, c.usm_noise_limit),
            (Some(250), Some(20), Some(7))
        );
        // ApplyUSM is on by default, so it stays absent.
        assert_eq!(
            (c.apply_usm, c.apply_color_noise, c.color_noise_radius),
            (None, Some(false), Some(12))
        );
        // FlexColor reads the same keys, and they survive a save.
        for t in [s.clone(), flexcolor_setting(&s)] {
            let back = ImageSetting::from_plist(&t.to_plist()).unwrap();
            let Adjustments::Classic { sharpen, .. } = adjustments(&back) else {
                panic!("classic");
            };
            assert_eq!(sharpen, sharp);
        }
        let sharpened = develop(&scan, &s, 2.0, 0.0, false).image;
        assert_ne!(sharpened.data, plain.data);
        s.correction.apply_usm = Some(false);
        s.correction.color_noise_radius = Some(0);
        assert_eq!(develop(&scan, &s, 2.0, 0.0, false).image.data, {
            s.correction.usm_amount = Some(0);
            develop(&scan, &s, 2.0, 0.0, false).image.data
        });
    }

    #[test]
    fn bw_positive_is_a_gray_positive_and_round_trips() {
        let s = default_setting(Film::BwPositive);
        assert_eq!(s.correction.film_type, Some(0));
        assert_eq!(s.correction.mode, Some(2));
        assert!(is_gray(&s));
        let back = ImageSetting::from_plist(&s.to_plist()).unwrap();
        assert_eq!(film(&back), Film::BwPositive);
        assert_eq!(film(&flexcolor_setting(&back)), Film::BwPositive);
        // B&W positives develop gray with the slide engine too.
        let fitted = fit(s, EngineKind::Print, &negative_scan(), true).unwrap();
        assert_eq!(engine(&fitted), EngineKind::Print);
        assert_eq!(film(&fitted), Film::BwPositive);
        assert!(develop(&negative_scan(), &fitted, 2.0, 0.0, false).gray);
        assert_eq!(film(&default_setting(Film::Positive)), Film::Positive);
        assert_eq!(film(&default_setting(Film::BwNegative)), Film::BwNegative);
        assert!(!is_gray(&default_setting(Film::ColorNegative)));
    }

    #[test]
    fn gray_mix_picks_the_channel_the_modern_engines_use() {
        let scan = negative_scan();
        let s = fit(
            default_setting(Film::BwNegative),
            EngineKind::Flat,
            &scan,
            false,
        )
        .unwrap();
        assert_eq!(gray_mix(&s), GrayMix::Luminance);
        // The same fit with a color Mode shows each channel before the mix.
        let mut color = s.clone();
        color.correction.mode = Some(0);
        let rgb = develop(&scan, &color, 2.0, 0.0, false);
        assert!(!rgb.gray);
        for mix in GrayMix::ALL {
            let mut g = s.clone();
            set_gray_mix(&mut g, mix);
            let back = ImageSetting::from_plist(&g.to_plist()).unwrap();
            assert_eq!(gray_mix(&back), mix);
            assert!(!flexcolor_setting(&back).extra.contains_key(GRAY_MIX_KEY));
            let d = develop(&scan, &back, 2.0, 0.0, false);
            assert!(d.gray);
            let (out, before) = (
                d.image.data.as_chunks::<3>().0,
                rgb.image.data.as_chunks::<3>().0,
            );
            for (o, c) in out.iter().zip(before) {
                assert_eq!(*o, [mix.apply(c); 3], "{mix:?}");
            }
        }
        let mut red = s.clone();
        set_gray_mix(&mut red, GrayMix::Red);
        let mut green = s;
        set_gray_mix(&mut green, GrayMix::Green);
        assert_ne!(
            develop(&scan, &red, 2.0, 0.0, false).image.data,
            develop(&scan, &green, 2.0, 0.0, false).image.data
        );
    }

    #[test]
    fn classic_gray_ignores_the_gray_mix() {
        let scan = negative_scan();
        let s = fit(
            default_setting(Film::BwPositive),
            EngineKind::Classic,
            &scan,
            true,
        )
        .unwrap();
        let mut red = s.clone();
        set_gray_mix(&mut red, GrayMix::Red);
        let a = develop(&scan, &s, 2.0, 0.0, false);
        assert!(a.gray);
        assert_eq!(
            a.image.data,
            develop(&scan, &red, 2.0, 0.0, false).image.data
        );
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

    /// A reset drops the edits and keeps the turn; an unedited strip stays equal, roll id
    /// included, and a roll fit the user made stays.
    #[test]
    fn reset_drops_edits_and_keeps_the_frame() {
        let scan = negative_scan();
        let sample = FilmSample {
            base: None,
            pictures: vec![negative::pixels(&scan), negative::pixels(&scan)],
        };
        let hints = FitHints {
            sample: Some(&sample),
            ..FitHints::default()
        };
        let base = default_setting(Film::ColorNegative);
        let fresh = || fit_with(base.clone(), EngineKind::Print, &scan, false, hints).unwrap();

        let mut start = fresh();
        start.description = Some(ImageDescription {
            rotation: Some(1),
            ..Default::default()
        });
        // Not the look: a reset leaves these.
        start.extra.insert("Created".into(), "then".into());
        start.info = Some(String::new());
        start
            .correction
            .extra
            .insert("InputProfile".into(), "Flextight Input".into());
        assert_eq!(reset_to(&start, &fresh()), start);

        let mut edited = start.clone();
        assert!(set_saturation(&mut edited, 0.4));
        set_crosstalk(&mut edited, 0.1);
        let tone = PrintTone {
            whites: -0.5,
            ..PrintTone::default()
        };
        assert!(set_print_tone(&mut edited, tone));
        assert_eq!(reset_to(&edited, &fresh()), start);

        // The user's roll over a strip's fresh fit, and a batch's roll over a fit of one frame.
        let one = fit(base.clone(), EngineKind::Print, &scan, false).unwrap();
        assert_eq!(negative_params(&one).unwrap().roll, None);
        let mut roll = negative_params(&start).unwrap();
        roll.d_max[0] += 0.2;
        for (explicit, fresh) in [(true, fresh()), (false, one)] {
            let mut start = start.clone();
            assert!(join_roll(&mut start, "mine", 5, &roll, explicit));
            let mut edited = start.clone();
            assert!(set_saturation(&mut edited, 0.4));
            let mut p = negative_params(&edited).unwrap();
            p.output = NegOutput::Print { contrast: 1.7 };
            set_choice(&mut edited, &EngineChoice::Modern(p)).unwrap();
            let p = negative_params(&reset_to(&edited, &fresh)).unwrap();
            assert_eq!(p.saturation, 1.0);
            assert_eq!(p.roll, negative_params(&start).unwrap().roll);
            assert_eq!(p.d_max, roll.d_max);
        }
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
        let (rendered, gray) = doc.render().unwrap();
        let d = develop(
            &doc.image.load().unwrap(),
            &s,
            doc.dark_std_dev(),
            doc.dpi,
            true,
        );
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
        let (export, _) = doc.render().unwrap();
        let on_screen = develop(
            &doc.image.load().unwrap(),
            &s,
            doc.dark_std_dev(),
            doc.dpi,
            true,
        )
        .image;
        assert_eq!(on_screen.data, export.data);
        let old_viewer = develop(&doc.image.load().unwrap(), &s, 2.0, doc.dpi, true).image;
        assert_ne!(old_viewer.data, export.data);
    }

    /// A grainy 53 x 37 scan, so sharpening changes pixels near band edges.
    fn size(img: &Image, dpi: f64) -> ScanSize {
        ScanSize::new(img.width, img.height, dpi)
    }

    fn grainy() -> Image {
        let mut img = Image::new(53, 37);
        let mut seed = 7u32;
        for (i, v) in img.data.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *v = ((i * 97) % 9000 + (seed >> 20) as usize) as u16;
        }
        img
    }

    fn collect(f: impl FnOnce(&mut BandSink<'_>) -> io::Result<()>) -> Image {
        let mut out: Option<Image> = None;
        f(&mut |b: &Image| {
            match &mut out {
                None => out = Some(b.clone()),
                Some(o) => {
                    assert_eq!(o.width, b.width);
                    o.data.extend_from_slice(&b.data);
                    o.height += b.height;
                }
            }
            Ok(())
        })
        .unwrap();
        out.unwrap()
    }

    /// The dust repair needs context rows too: bands of a dusty scan match the whole render,
    /// with either detector, with grain filter and sharpening.
    #[test]
    fn banded_dust_repair_equals_the_whole_render() {
        use crate::repair::tests::{add_specks, grainy as film};
        let mut scan = film(70, 260, 5);
        let specks: Vec<_> = (0..12)
            .map(|i| (10 + (i * 17) % 50, 12 + i * 20, 1 + i % 3))
            .collect();
        add_specks(&mut scan, &specks);
        // A big blot, so the run interpolation and its grain take part.
        for y in 120..135 {
            for x in 20..40 {
                let i = (y * 70 + x) * 3;
                scan.data[i..i + 3].iter_mut().for_each(|v| *v /= 5);
            }
        }
        let dpi = 2400.0;
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            let mut s = default_setting(Film::Positive);
            s.correction.apply_usm = Some(true);
            s.correction.usm_amount = Some(150);
            set_dust(
                &mut s,
                &Dust {
                    on: true,
                    level: 60,
                    grain: true,
                    detector,
                    fill: None,
                },
            );
            assert_eq!(dust(&s).detector, detector);
            let marked = develop(&scan, &s, 2.0, dpi, false).dust.unwrap().marked();
            assert!(marked > 50, "{detector:?}: {marked} marked");
            for (rotation, mirror) in [(0, false), (1, true), (2, false)] {
                s.description = Some(ImageDescription {
                    rotation: Some(rotation),
                    mirror: Some(mirror),
                    ..Default::default()
                });
                let whole = develop(&scan, &s, 2.0, dpi, true).image;
                for rows in [1, 7, 40, 100] {
                    let banded = collect(|k| develop_bands_of(&scan, &s, 2.0, dpi, rows, k));
                    assert_eq!(
                        banded, whole,
                        "{detector:?} rotation {rotation} rows {rows}"
                    );
                }
                assert_eq!(collect(|k| develop_bands(&scan, &s, 2.0, dpi, k)), whole);
            }
        }
    }

    /// A point picked on the developed image finds the scan pixel it shows, through turns,
    /// mirroring and skew.
    #[test]
    fn scan_point_inverts_the_orientation() {
        // A scan with one bright pixel, developed and found again from where it shows.
        let (w, h) = (64, 48);
        let mut scan = Image::new(w, h);
        let at = (40, 13);
        let i = (at.1 * w + at.0) * 3;
        scan.data[i..i + 3].fill(16383);
        for (rotation, mirror, deg) in [
            (0, false, 0.0),
            (1, false, 0.0),
            (3, true, 0.0),
            (2, false, 4.0),
        ] {
            let mut s = default_setting(Film::Positive);
            s.description = Some(ImageDescription {
                rotation: Some(rotation),
                mirror: Some(mirror),
                ..Default::default()
            });
            set_skew(&mut s, deg);
            let out = orient_image(scan.clone(), &s, size(&scan, 0.0));
            let (bx, by) = (0..out.height)
                .flat_map(|y| (0..out.width).map(move |x| (x, y)))
                .max_by_key(|&(x, y)| out.data[(y * out.width + x) * 3])
                .unwrap();
            let view = (
                (bx as f32 + 0.5) / out.width as f32,
                (by as f32 + 0.5) / out.height as f32,
            );
            let (x, y) = scan_point(size(&scan, 0.0), &s, view);
            assert!(
                (x - 40.5).abs() < 1.0 && (y - 13.5).abs() < 1.0,
                "r{rotation} m{mirror} {deg}: {x} {y}"
            );
        }
    }

    /// Brush edits: an added stroke is repaired, a removed one keeps the detected speck under it,
    /// banded exports and the stored preview size agree with the whole render, and a setting
    /// with no edits renders as before.
    #[test]
    fn brush_edits_reach_every_render() {
        use crate::dust_edits::{DustEdits, Mode, Stroke};
        use crate::repair::tests::{add_specks, grainy as film};
        let mut scan = film(90, 200, 7);
        add_specks(&mut scan, &[(30, 40, 2), (60, 150, 2)]);
        // A dim smudge no detector calls dust, for the brush to add.
        for y in 95..105 {
            for x in 40..50 {
                let i = (y * 90 + x) * 3;
                scan.data[i..i + 3].iter_mut().for_each(|v| *v -= *v / 10);
            }
        }
        let dpi = 2400.0;
        let stroke = |add, points: &[(f32, f32)]| Stroke {
            mode: Mode::brush(add),
            radius: 6.0,
            points: points.to_vec(),
        };
        let edits = DustEdits {
            width: 90,
            height: 200,
            strokes: vec![
                stroke(true, &[(42.0, 100.0), (48.0, 100.0)]),
                stroke(false, &[(30.5, 40.5)]),
            ],
        };
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            let mut s = default_setting(Film::Positive);
            set_dust(
                &mut s,
                &Dust {
                    on: true,
                    level: 60,
                    grain: false,
                    detector,
                    fill: None,
                },
            );
            let plain = develop(&scan, &s, 2.0, dpi, false);
            let before = plain.dust.unwrap();
            assert_ne!(before.get(30, 40), repair::state::CLEAN, "{detector:?}");
            assert_eq!(before.get(45, 100), repair::state::CLEAN, "{detector:?}");
            assert_eq!(repair_key(&s, dpi).unwrap().edits, None);

            set_dust_edits(&mut s, Some(&edits));
            assert_eq!(dust_edits(&s).as_ref(), Some(&edits));
            assert_ne!(
                repair_key(&s, dpi),
                repair_key(&default_setting(Film::Positive), dpi)
            );
            let d = develop(&scan, &s, 2.0, dpi, false);
            let m = d.dust.unwrap();
            assert_eq!(m.get(45, 100), repair::state::BRUSH, "{detector:?}");
            assert_eq!(m.get(30, 40), repair::state::CLEAN, "{detector:?}");
            assert_eq!(m.get(60, 150), before.get(60, 150), "{detector:?}");
            assert_eq!(dust_mask(&scan, &s, dpi).as_ref(), Some(&m));
            let px = |img: &Image, x: usize, y: usize| img.data[(y * 90 + x) * 3];
            assert_ne!(px(&d.image, 45, 100), px(&plain.image, 45, 100));
            assert_ne!(px(&d.image, 30, 40), px(&plain.image, 30, 40));
            let banded = collect(|k| develop_bands_of(&scan, &s, 2.0, dpi, 13, k));
            assert_eq!(banded, d.image, "{detector:?}");
            // A half-size render (the stored preview, the view) marks the same place.
            let half = scan.downscale_to(45, 100);
            let hm = develop(&half, &s, 2.0, dpi / 2.0, false).dust.unwrap();
            assert_eq!(hm.get(22, 50), repair::state::BRUSH, "{detector:?}");
        }
        // Edits alone run the repair, even at a level that finds nothing.
        let mut s = default_setting(Film::Positive);
        set_dust(
            &mut s,
            &Dust {
                on: true,
                level: 0,
                grain: false,
                detector: DustDetector::Classic,
                fill: None,
            },
        );
        assert!(develop(&scan, &s, 2.0, dpi, false).dust.is_none());
        set_dust_edits(&mut s, Some(&edits));
        let m = develop(&scan, &s, 2.0, dpi, false).dust.unwrap();
        assert_eq!(
            m.marked(),
            m.data
                .iter()
                .filter(|&&v| v == repair::state::BRUSH)
                .count()
        );
        // The edits belong to the frame: pasting adjustments keeps the target's, the FlexColor
        // setting has none, and clearing removes the key.
        let other = default_setting(Film::Positive);
        assert_eq!(dust_edits(&keep_orientation(&other, s.clone())), None);
        assert_eq!(dust_edits(&keep_orientation(&s, other)), Some(edits));
        assert!(!flexcolor_setting(&s).extra.contains_key(DUST_EDITS_KEY));
        set_dust_edits(&mut s, Some(&DustEdits::new(90, 200)));
        assert!(!s.extra.contains_key(DUST_EDITS_KEY));
    }

    /// A rejected spot shows but is not repaired at any level, in whole and banded renders and
    /// at the preview's size, and restoring it renders as if it were never rejected.
    #[test]
    fn rejections_reach_every_render() {
        use crate::dust_edits::{DustEdits, Mode, Stroke};
        use crate::repair::tests::{add_specks, grainy as film};
        let mut scan = film(90, 200, 7);
        add_specks(&mut scan, &[(30, 40, 2), (60, 150, 2)]);
        let dpi = 2400.0;
        let at = |mode| Stroke {
            mode,
            radius: 1.0,
            points: vec![(30.5, 40.5)],
        };
        let reject = DustEdits {
            width: 90,
            height: 200,
            strokes: vec![at(Mode::Reject)],
        };
        let restore = DustEdits {
            strokes: vec![at(Mode::Reject), at(Mode::Restore)],
            ..reject.clone()
        };
        let px = |img: &Image, x: usize, y: usize| img.data[(y * 90 + x) * 3];
        let off = develop(&scan, &default_setting(Film::Positive), 2.0, dpi, false);
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            for level in [60, 90] {
                let mut s = default_setting(Film::Positive);
                set_dust(
                    &mut s,
                    &Dust {
                        on: true,
                        level,
                        grain: false,
                        detector,
                        fill: None,
                    },
                );
                let plain = develop(&scan, &s, 2.0, dpi, false);
                set_dust_edits(&mut s, Some(&reject));
                let d = develop(&scan, &s, 2.0, dpi, false);
                let m = d.dust.clone().unwrap();
                let why = format!("{detector:?} level {level}");
                assert!(repair::state::rejected(m.get(30, 40)), "{why}");
                assert!(repair::state::detected(m.get(60, 150)), "{why}");
                // The whole spot, not just the pixel clicked.
                for (x, y) in (26..35).flat_map(|x| (36..45).map(move |y| (x, y))) {
                    assert!(!repair::state::detected(m.get(x, y)), "{why} {x},{y}");
                }
                assert_eq!(px(&d.image, 30, 40), px(&off.image, 30, 40), "{why}");
                assert_eq!(px(&d.image, 60, 150), px(&plain.image, 60, 150), "{why}");
                assert_eq!(dust_mask(&scan, &s, dpi).as_ref(), Some(&m), "{why}");
                let banded = collect(|k| develop_bands_of(&scan, &s, 2.0, dpi, 13, k));
                assert_eq!(banded, d.image, "{why}");
                let half = scan.downscale_to(45, 100);
                let hm = develop(&half, &s, 2.0, dpi / 2.0, false).dust.unwrap();
                assert!(repair::state::rejected(hm.get(15, 20)), "{why}");

                set_dust_edits(&mut s, Some(&restore));
                let back = develop(&scan, &s, 2.0, dpi, false);
                assert_eq!(back.image, plain.image, "{why}");
                assert_eq!(back.dust, plain.dust, "{why}");
            }
        }
    }

    /// Marks that reach far along the scan, painted over rows `y0..y1` from column `x0` (about
    /// 240 columns): a ladder of wide blots one clean row apart (each blot's run takes its grain
    /// from the one above), twin scratches one clean column apart joined at the top (the fill-in
    /// pass closes the gap row by row from there), a chain of touching specks, a scratch 12 px
    /// wide and a tall blot.
    fn reaching_marks(img: &mut Image, x0: usize, y0: usize, y1: usize) {
        let w = img.width;
        let mut scale = |x: usize, y: usize, num: u32, den: u32| {
            let i = (y * w + x) * 3;
            for v in &mut img.data[i..i + 3] {
                *v = (u32::from(*v) * num / den).min(16383) as u16;
            }
        };
        for y in y0..y1 {
            if (y - y0) % 4 != 3 {
                for x in x0..x0 + 40 {
                    scale(x, y, 1, 5);
                }
            }
            scale(x0 + 60, y, 1, 6);
            scale(x0 + 62, y, 1, 6);
            // The gap is a little brighter, so the growth pass never marks it on its own.
            scale(
                x0 + 61,
                y,
                if y == y0 { 1 } else { 5 },
                if y == y0 { 6 } else { 4 },
            );
            for x in x0 + 120..x0 + 132 {
                scale(x, y, 1, 3);
            }
            if (y - y0).is_multiple_of(4) && y + 2 < y1 && y >= y0 + 2 {
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2), (1, 2)] {
                    scale(x0 + 90 + dx, y + dy - 1, 1, 6);
                }
            }
        }
        let mid = (y0 + y1) / 2;
        for y in mid.saturating_sub(30).max(y0)..(mid + 30).min(y1) {
            for x in x0 + 160..x0 + 230 {
                scale(x, y, 1, 5);
            }
        }
    }

    /// Bands of a scan whose marks run far across band edges render like the whole scan, with
    /// either detector, grain filter on and off, at small band heights.
    #[test]
    fn marks_across_band_edges_repair_as_in_the_whole_render() {
        use crate::repair::tests::grainy as film;
        let mut scan = film(260, 420, 9);
        reaching_marks(&mut scan, 10, 4, 416);
        check_banded_dust(&scan, &[1, 37, 64, 100, 150, 419]);
    }

    /// The same at the band height [`develop_bands`] uses, with the marks across its first edge.
    #[test]
    fn marks_across_export_band_edges_repair_as_in_the_whole_render() {
        use crate::repair::tests::grainy as film;
        let w = 4000;
        let rows = band_rows(w);
        let mut scan = film(w, rows + 300, 13);
        reaching_marks(&mut scan, 10, rows - 250, rows + 250);
        reaching_marks(&mut scan, 2000, rows - 60, rows + 40);
        check_banded_dust(&scan, &[rows]);
    }

    fn check_banded_dust(scan: &Image, band_heights: &[usize]) {
        let dpi = 2400.0;
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            for grain in [false, true] {
                let mut s = default_setting(Film::Positive);
                set_dust(
                    &mut s,
                    &Dust {
                        on: true,
                        level: 60,
                        grain,
                        detector,
                        fill: None,
                    },
                );
                let whole = develop(scan, &s, 2.0, dpi, true);
                let marked = whole.dust.as_ref().unwrap().marked();
                assert!(marked > 500, "{detector:?}: {marked} marked");
                for &rows in band_heights {
                    let banded = collect(|k| develop_bands_of(scan, &s, 2.0, dpi, rows, k));
                    let differ = (0..scan.width * scan.height)
                        .filter(|&i| {
                            banded.data[i * 3..i * 3 + 3] != whole.image.data[i * 3..i * 3 + 3]
                        })
                        .collect::<Vec<_>>();
                    assert!(
                        differ.is_empty(),
                        "{detector:?} grain {grain} rows {rows}: {} pixels differ, first at {:?}",
                        differ.len(),
                        differ.first().map(|&i| (i % scan.width, i / scan.width))
                    );
                }
            }
        }
    }

    #[test]
    fn the_ai_detector_is_for_negatives_and_auto_stands_in() {
        let mut s = crate::workflow::default_setting(Film::ColorNegative);
        let ai = Dust {
            on: true,
            level: 50,
            grain: false,
            detector: DustDetector::Ai,
            fill: None,
        };
        set_dust(&mut s, &ai);
        assert_eq!(dust(&s), ai);
        assert_eq!(ai.fill(), Fill::Texture);
        assert!(ai_dust(&s));
        assert_eq!(
            repair_params(&s, 3200.0).unwrap().detector,
            DustDetector::Ai
        );
        let auto = auto_for_ai(s.clone());
        assert_eq!(dust(&auto).detector, DustDetector::Auto);
        assert!(!ai_dust(&auto));
        let mut slide = crate::workflow::default_setting(Film::Positive);
        set_dust(&mut slide, &ai);
        assert!(!ai_dust(&slide));
        assert_eq!(
            repair_params(&slide, 3200.0).unwrap().detector,
            DustDetector::Auto
        );
        // Pixels that the network has not seen get what Auto finds.
        let scan = Image {
            width: 64,
            height: 64,
            data: vec![4000; 64 * 64 * 3],
        };
        assert_eq!(
            dust_mask(&scan, &s, 3200.0).unwrap(),
            dust_mask(&scan, &auto, 3200.0).unwrap()
        );
    }

    #[test]
    fn dust_settings_round_trip_and_stay_out_of_flexcolor_settings() {
        let mut s = default_setting(Film::ColorNegative);
        assert_eq!(
            dust(&s),
            Dust {
                on: false,
                level: 50,
                grain: false,
                detector: DustDetector::Classic,
                fill: None,
            }
        );
        let d = Dust {
            on: true,
            level: 70,
            grain: true,
            detector: DustDetector::Auto,
            fill: None,
        };
        set_dust(&mut s, &d);
        assert_eq!(dust(&s), d);
        // The grain filter works without the repair, but a file from when it did not keeps its
        // look: `true` with the repair off is off.
        let mut old = s.clone();
        old.correction.apply_dust = Some(false);
        assert!(!dust(&old).grain);
        assert!(repair_params(&old, 3200.0).is_none());
        // It waits for the repair through other changes, and comes back with it.
        let level = Dust {
            level: 30,
            ..dust(&old)
        };
        set_dust(&mut old, &level);
        assert_eq!(dust(&old), level);
        set_dust(&mut old, &Dust { on: true, ..level });
        assert!(dust(&old).grain);
        old.correction.apply_dust = Some(false);
        let alone = Dust { on: false, ..d };
        set_dust(&mut old, &alone);
        assert_eq!(dust(&old), alone);
        assert!(!flexcolor_setting(&old).extra.contains_key(GRAIN_KEY));
        let scan = grainy();
        let (plain, grain) = (
            develop(
                &scan,
                &default_setting(Film::ColorNegative),
                2.0,
                3200.0,
                false,
            ),
            develop(&scan, &old, 2.0, 3200.0, false),
        );
        assert!(plain.image != grain.image);
        assert_eq!(grain.dust.unwrap().marked(), 0);
        let fc = flexcolor_setting(&s);
        assert_eq!(
            (fc.correction.apply_dust, fc.correction.dust_level),
            (Some(true), Some(70))
        );
        assert!(!fc.extra.contains_key(GRAIN_KEY) && !fc.extra.contains_key(DUST_DETECTOR_KEY));
        set_dust(
            &mut s,
            &Dust {
                grain: false,
                detector: DustDetector::Classic,
                fill: None,
                ..d
            },
        );
        assert!(!s.extra.contains_key(GRAIN_KEY) && !s.extra.contains_key(DUST_DETECTOR_KEY));
        // The fill follows the detector unless chosen; a choice is kept apart from FlexColor's.
        assert_eq!(dust(&s).fill(), Fill::FlexColor);
        assert_eq!(
            Dust {
                detector: DustDetector::Auto,
                ..d
            }
            .fill(),
            Fill::Texture
        );
        let chosen = Dust {
            fill: Some(Fill::Texture),
            ..dust(&s)
        };
        set_dust(&mut s, &chosen);
        assert_eq!(dust(&s), chosen);
        assert_eq!(dust(&s).fill(), Fill::Texture);
        assert!(!flexcolor_setting(&s).extra.contains_key(DUST_FILL_KEY));
        set_dust(
            &mut s,
            &Dust {
                fill: None,
                ..chosen
            },
        );
        assert!(!s.extra.contains_key(DUST_FILL_KEY));
        // Off, or no resolution: the stage is skipped and no mask is reported.
        let scan = crate::repair::tests::grainy(40, 40, 1);
        assert!(develop(&scan, &s, 2.0, 0.0, false).dust.is_none());
        let off = Dust {
            on: false,
            grain: false,
            ..d
        };
        set_dust(&mut s, &off);
        assert!(develop(&scan, &s, 2.0, 3200.0, false).dust.is_none());
    }

    /// The modern sharpener changes Print and Flat renders only; a classic setting renders as
    /// FlexColor's with or without its key, and has no modern knobs.
    #[test]
    fn modern_sharpening_is_for_the_modern_engines_only() {
        let scan = grainy();
        let m = ModernSharpening {
            amount: 200.0,
            radius_um: 10.0,
            grain_limit: 0.0,
        };
        let mut classic = default_setting(Film::Positive);
        assert_eq!(modern_sharpening(&classic), None);
        assert!(!set_modern_sharpening(&mut classic, &m));
        let plain = develop(&scan, &classic, 2.0, 3200.0, false).image;
        classic
            .extra
            .insert(SHARPEN_KEY.into(), plist::to_value(&m).unwrap());
        assert_eq!(develop(&scan, &classic, 2.0, 3200.0, false).image, plain);
        assert!(!flexcolor_setting(&classic).extra.contains_key(SHARPEN_KEY));

        let mut print = fit(
            default_setting(Film::ColorNegative),
            EngineKind::Print,
            &scan,
            false,
        )
        .unwrap();
        assert_eq!(modern_sharpening(&print), Some(ModernSharpening::DEFAULT));
        let before = develop(&scan, &print, 2.0, 3200.0, false).image;
        assert!(set_modern_sharpening(&mut print, &m));
        assert!(!set_modern_sharpening(&mut print, &m), "already set");
        let back = ImageSetting::from_plist(&print.to_plist()).unwrap();
        assert_eq!(modern_sharpening(&back), Some(m));
        assert_ne!(develop(&scan, &print, 2.0, 3200.0, false).image, before);
        // The look (per-pixel) leaves it out; the defaults are stored as no key.
        assert_eq!(look_engine(&print, 2.0).render(&scan), before);
        assert!(set_modern_sharpening(
            &mut print,
            &ModernSharpening::DEFAULT
        ));
        assert!(!print.extra.contains_key(SHARPEN_KEY));
        assert_eq!(develop(&scan, &print, 2.0, 3200.0, false).image, before);
    }

    #[test]
    fn banded_develop_equals_the_whole_render() {
        let scan = grainy();
        let mut sharp = default_setting(Film::Positive);
        set_adjustments(
            &mut sharp,
            &Adjustments::Classic {
                saturation: 10,
                contrast: 5,
                brightness: 0,
                sharpen: Sharpening {
                    usm: true,
                    amount: 180,
                    radius: 25,
                    threshold: 4,
                    color_noise: true,
                    color_noise_radius: 15,
                },
            },
        );
        let bw = fit(
            default_setting(Film::BwNegative),
            EngineKind::Print,
            &scan,
            false,
        )
        .unwrap();
        let mut color = fit(
            default_setting(Film::ColorNegative),
            EngineKind::Flat,
            &scan,
            false,
        )
        .unwrap();
        set_modern_sharpening(
            &mut color,
            &ModernSharpening {
                amount: 150.0,
                radius_um: 12.0,
                grain_limit: 1.0,
            },
        );
        let engine_margin = |s: &ImageSetting| render_engine(s, 2.0, 0.0, 1.0).margin();
        assert!(
            engine_margin(&sharp) > 0 && engine_margin(&color) > 0,
            "sharpening must need context rows"
        );
        for base in [sharp, bw, color] {
            for rotation in 0..4 {
                for mirror in [false, true] {
                    let mut s = base.clone();
                    s.description = Some(ImageDescription {
                        rotation: Some(rotation),
                        mirror: Some(mirror),
                        ..Default::default()
                    });
                    let whole = develop(&scan, &s, 2.0, 0.0, true).image;
                    let engine = render_engine(&s, 2.0, 0.0, 1.0);
                    for rows in [1, 5, 16, 100] {
                        let banded = collect(|sink| {
                            bands(
                                &scan,
                                &s,
                                0.0,
                                engine.margin(),
                                rows,
                                &|b, _| engine.render(b),
                                sink,
                            )
                        });
                        assert_eq!(
                            (banded.width, banded.height),
                            oriented_size(size(&scan, 0.0), &s)
                        );
                        assert_eq!(
                            banded, whole,
                            "rotation {rotation} mirror {mirror} rows {rows}"
                        );
                    }
                    assert_eq!(collect(|k| develop_bands(&scan, &s, 2.0, 0.0, k)), whole);
                    assert_eq!(
                        collect(|k| orient_bands(&scan, &s, 0.0, k)),
                        orient_image(scan.clone(), &s, size(&scan, 0.0))
                    );
                }
            }
        }
    }

    /// A crop cuts the render of the whole scan, before the straightening and the turns: the whole
    /// render, the banded export, the raw export and the sizes agree, with every kind of repair.
    #[test]
    fn a_crop_cuts_every_render() {
        use crate::repair::tests::{add_specks, grainy as film};
        let dpi = 2400.0;
        let mut scan = film(90, 120, 5);
        add_specks(
            &mut scan,
            &[(12, 20, 2), (40, 41, 2), (60, 90, 3), (31, 70, 1)],
        );
        let full = size(&scan, dpi);
        let mut base = default_setting(Film::Positive);
        set_adjustments(
            &mut base,
            &Adjustments::Classic {
                saturation: 0,
                contrast: 0,
                brightness: 0,
                sharpen: Sharpening {
                    usm: true,
                    amount: 180,
                    radius: 25,
                    threshold: 4,
                    color_noise: true,
                    color_noise_radius: 15,
                },
            },
        );
        for (rect, rotation, mirror, deg, dust) in [
            ((10, 15, 51, 80), 0, false, 0.0, false),
            ((10, 15, 51, 80), 1, true, 0.0, true),
            ((0, 40, 90, 60), 2, false, 0.0, true),
            ((39, 0, 51, 120), 3, false, 0.0, false),
            ((10, 15, 51, 80), 0, false, 2.5, true),
            ((10, 15, 51, 80), 1, true, -4.0, false),
            ((10, 15, 51, 80), 2, true, 0.2, true),
            ((1, 0, 89, 120), 2, false, -18.0, false),
            ((0, 1, 90, 119), 3, false, 7.0, true),
        ] {
            let what = format!("{rect:?} r{rotation} m{mirror} {deg} dust {dust}");
            let mut s = base.clone();
            set_dust(
                &mut s,
                &Dust {
                    on: dust,
                    level: 60,
                    grain: dust,
                    detector: DustDetector::Classic,
                    fill: None,
                },
            );
            let flat = develop(&scan, &s, 2.0, dpi, false).image;
            s.description = Some(ImageDescription {
                rotation: Some(rotation),
                mirror: Some(mirror),
                ..Default::default()
            });
            set_skew(&mut s, deg);
            let turn = |img: Image| {
                let img = straighten::straighten(&img.cut(rect), deg);
                Orient::of_setting(&s).image(img)
            };
            let (want, raw) = (turn(flat), turn(scan.clone()));
            assert!(full.set_crop(&mut s, rect));
            assert_eq!(full.crop(&s), Some(rect), "{what}");
            let whole = develop(&scan, &s, 2.0, dpi, true);
            assert!(whole.image == want, "{what}");
            assert_eq!(oriented_size(full, &s), (want.width, want.height), "{what}");
            assert_eq!(whole.dust.is_some(), dust);
            for rows in [1, 7, 33, 500] {
                let b = collect(|k| develop_bands_of(&scan, &s, 2.0, dpi, rows, k));
                assert!(b == want, "{what} rows {rows}");
            }
            assert!(
                collect(|k| orient_bands(&scan, &s, dpi, k)) == raw,
                "{what}"
            );
            // Not oriented is the whole scan, as the previews a 3F stores are.
            let stored = develop(&scan, &s, 2.0, dpi, false).image;
            assert_eq!((stored.width, stored.height), (90, 120));
            // A copy at a third of the size is cut at the same place.
            let small = develop_scaled(&scan.downscale_to(30, 40), &s, 2.0, dpi, true, 1.0 / 3.0);
            assert!(small.image.width.abs_diff(want.width / 3) <= 1, "{what}");
            assert!(small.image.height.abs_diff(want.height / 3) <= 1, "{what}");
            // Clicks land on the scan pixel that shows there.
            let (x, y) = scan_point(full, &s, (0.5, 0.5));
            let mid = |a: usize, n: usize| a as f32 + n as f32 / 2.0;
            assert!((x - mid(rect.0, rect.2)).abs() < 0.01, "{what}");
            assert!((y - mid(rect.1, rect.3)).abs() < 0.01, "{what}");
        }
    }

    /// The crop belongs to its scan: it stays under a pasted look, and a preset's never comes.
    #[test]
    fn a_crop_stays_with_its_scan() {
        use crate::crop::crop_key;
        let scan = ScanSize::new(400, 300, 2400.0);
        let (mut mine, mut preset) = (
            default_setting(Film::Positive),
            default_setting(Film::Positive),
        );
        assert!(scan.set_crop(&mut preset, (10, 10, 50, 50)));
        assert_eq!(crop_key(&keep_orientation(&mine, preset.clone())), None);
        assert!(scan.set_crop(&mut mine, (20, 30, 100, 90)));
        let kept = crop_key(&mine);
        assert_eq!(crop_key(&keep_orientation(&mine, preset.clone())), kept);
        assert_eq!(crop_key(&reset_to(&mine, &preset)), kept);
        assert_eq!(crop_key(&flexcolor_setting(&mine)), kept);
    }

    /// A skew straightens every oriented output (whole, banded, size), is Flexdrum's own key,
    /// and stays with the document when adjustments are pasted onto it.
    #[test]
    fn skew_straightens_and_stays_flexdrum_state() {
        let scan = grainy();
        let mut s = default_setting(Film::Positive);
        s.description = Some(ImageDescription {
            rotation: Some(1),
            ..Default::default()
        });
        set_skew(&mut s, 1.5);
        assert_eq!(skew(&s), 1.5);
        let whole = develop(&scan, &s, 2.0, 0.0, true).image;
        assert_eq!(
            (whole.width, whole.height),
            oriented_size(size(&scan, 0.0), &s)
        );
        assert!(whole.width < scan.height && whole.height < scan.width);
        assert_eq!(collect(|k| develop_bands(&scan, &s, 2.0, 0.0, k)), whole);
        assert_eq!(
            collect(|k| orient_bands(&scan, &s, 0.0, k)),
            orient_image(scan.clone(), &s, size(&scan, 0.0))
        );
        assert_eq!(skew(&flexcolor_setting(&s)), 0.0);
        let pasted = keep_orientation(&s, default_setting(Film::Positive));
        assert_eq!(skew(&pasted), 1.5);
        let mut other = default_setting(Film::Positive);
        set_skew(&mut other, -0.3);
        assert_eq!(skew(&keep_orientation(&other, s.clone())), -0.3);
        set_skew(&mut s, 0.01);
        assert!(!s.extra.contains_key(SKEW_KEY));
    }

    #[test]
    fn curves_shape_the_print_engine_too() {
        let scan = negative_scan();
        let mut s = fit(
            default_setting(Film::ColorNegative),
            EngineKind::Print,
            &scan,
            false,
        )
        .unwrap();
        let plain = develop(&scan, &s, 2.0, 0.0, false).image;
        crate::tone::set_curve(&mut s.correction, 0, &[(0, 0), (255, 255)]);
        assert!(develop(&scan, &s, 2.0, 0.0, false).image == plain);
        // A lighter master curve lightens every channel.
        crate::tone::set_curve(&mut s.correction, 0, &[(0, 0), (64, 128), (255, 255)]);
        let light = develop(&scan, &s, 2.0, 0.0, false).image;
        let mean = |i: &Image| i.data.iter().map(|&v| u64::from(v)).sum::<u64>();
        assert!(mean(&light) > mean(&plain));
        // Gray takes the master curve after the mix: the channels stay equal.
        let mut g = fit(
            default_setting(Film::BwNegative),
            EngineKind::Print,
            &scan,
            false,
        )
        .unwrap();
        crate::tone::set_curve(&mut g.correction, 0, &[(0, 0), (64, 128), (255, 255)]);
        crate::tone::set_curve(&mut g.correction, 1, &[(0, 0), (128, 200), (255, 255)]);
        let out = develop(&scan, &g, 2.0, 0.0, false).image;
        assert!(out.data.chunks(3).all(|p| p[0] == p[1] && p[1] == p[2]));
    }

    #[test]
    fn auto_on_a_region_fits_it_and_keeps_the_adjustments() {
        // Dark left half, bright right half.
        let mut scan = Image::new(64, 32);
        for y in 0..32 {
            for x in 0..64 {
                let v = if x < 32 {
                    300 + x as u16 * 20
                } else {
                    6000 + x as u16 * 100
                };
                let i = (y * 64 + x) * 3;
                scan.data[i..i + 3].copy_from_slice(&[v, v, v]);
            }
        }
        let mut s = default_setting(Film::Positive);
        s.correction.contrast = Some(12);
        let whole = auto_correct(&s, &scan, None, FitHints::default());
        let left = auto_correct(&s, &scan, Some((0.0, 0.0, 0.5, 1.0)), FitHints::default());
        assert_eq!(left.correction.contrast, Some(12));
        assert!(left.correction.highlight4()[1] < whole.correction.highlight4()[1]);

        let neg = fit(
            default_setting(Film::ColorNegative),
            EngineKind::Print,
            &negative_scan(),
            false,
        )
        .unwrap();
        let mut a = adjustments(&neg);
        if let Adjustments::Negative { exposure, .. } = &mut a {
            *exposure = 0.4;
        }
        let mut neg = neg;
        set_adjustments(&mut neg, &a);
        let crop = auto_correct(
            &neg,
            &negative_scan(),
            Some((0.5, 0.0, 0.5, 1.0)),
            FitHints::default(),
        );
        assert_eq!(adjustments(&crop), a);
        assert_ne!(negative_params(&crop), negative_params(&neg));
    }

    /// A crop that takes in some of the holder gets the fit of the film in it, with every
    /// conversion.
    #[test]
    fn auto_on_a_crop_leaves_the_holder_out() {
        let film = negative_scan();
        let mut scan = Image::from_interleaved(80, vec![40; 80 * 48 * 3]);
        for y in 0..48 {
            scan.data[y * 240..][..192].copy_from_slice(&film.data[y * 192..][..192]);
        }
        // Past the film, and up to where the light from it no longer spills.
        let (with_holder, film_only) = ((0.0, 0.0, 0.9, 1.0), (0.0, 0.0, 0.76, 1.0));
        for engine in [EngineKind::Classic, EngineKind::Print, EngineKind::Flat] {
            let s = fit(default_setting(Film::ColorNegative), engine, &film, true).unwrap();
            let auto = |r| auto_correct(&s, &scan, Some(r), FitHints::default());
            let (a, b) = (auto(with_holder), auto(film_only));
            match (negative_params(&a), negative_params(&b)) {
                (Some(a), Some(b)) => {
                    for c in 0..3 {
                        assert!(
                            (a.d_max[c] - b.d_max[c]).abs() < 0.05,
                            "{engine:?} {a:?} {b:?}"
                        );
                        assert!(
                            (a.d_min[c] - b.d_min[c]).abs() < 0.05,
                            "{engine:?} {a:?} {b:?}"
                        );
                    }
                }
                _ => {
                    for (a, b) in a
                        .correction
                        .highlight4()
                        .iter()
                        .zip(b.correction.highlight4())
                    {
                        assert!((a - b).abs() <= 128, "{a} {b}");
                    }
                }
            }
        }
    }

    /// Auto again on a strip gives the same fit, so the setting stays equal, roll id included.
    #[test]
    fn auto_on_a_fitted_strip_changes_nothing() {
        let scan = negative_scan();
        let sample = FilmSample {
            base: None,
            pictures: vec![negative::pixels(&scan), negative::pixels(&scan)],
        };
        let hints = FitHints {
            sample: Some(&sample),
            ..FitHints::default()
        };
        let base = default_setting(Film::ColorNegative);
        let mut s = fit_with(base, EngineKind::Print, &scan, false, hints).unwrap();
        let mut p = negative_params(&s).unwrap();
        p.roll.as_mut().expect("a roll over the strip").id = "R1".into();
        set_choice(&mut s, &EngineChoice::Modern(p.clone())).unwrap();
        assert_eq!(auto_correct(&s, &scan, None, hints), s);
        // Another fit is another roll.
        p.roll.as_mut().unwrap().d_max[0] += 0.1;
        set_choice(&mut s, &EngineChoice::Modern(p)).unwrap();
        let refit = negative_params(&auto_correct(&s, &scan, None, hints)).unwrap();
        assert_ne!(refit.roll.unwrap().id, "R1");
    }

    /// Auto on a roll frame gives it its own fit and keeps the way back; a conversion switch keeps
    /// the roll's fit, or the frame's choice not to use it.
    #[test]
    fn auto_and_a_conversion_switch_keep_the_roll() {
        let scan = negative_scan();
        let hints = FitHints::default();
        let fresh = |e| fit(default_setting(Film::ColorNegative), e, &scan, false).unwrap();
        let mut s = fresh(EngineKind::Print);
        let mut shared = negative_params(&s).unwrap();
        shared.d_max = shared.d_max.map(|d| d + 0.2);
        shared.base = shared.base.map(|b| b * 1.1);
        assert!(join_roll(&mut s, "R1", 3, &shared, true));
        set_crosstalk(&mut s, 0.4);
        let on_roll = negative_params(&s).unwrap();

        let auto = auto_correct_frame(&s, &scan, None, hints);
        let p = negative_params(&auto).unwrap();
        let own = fit_own(&s, &scan, hints).unwrap();
        assert_eq!((p.base, p.d_max), (shared.base, own.d_max));
        assert_ne!(p.d_max, shared.d_max);
        assert_eq!(p.crosstalk, 0.4);
        let roll = p.roll.clone().unwrap();
        assert!(roll.id == "R1" && roll.explicit && !roll.follow);
        assert_eq!(auto_correct_frame(&auto, &scan, None, hints), auto);
        let mut back = auto.clone();
        follow_roll(&mut back, true, &own);
        assert_eq!(negative_params(&back).unwrap(), on_roll);
        // Off a roll it is plain Auto, which leaves any roll.
        let alone = auto_correct(&s, &scan, None, hints);
        assert_eq!(negative_params(&alone).unwrap().roll, None);
        assert_eq!(auto_correct_frame(&alone, &scan, None, hints), alone);

        let mut flat = fresh(EngineKind::Flat);
        rejoin_roll(&mut flat, on_roll.roll.clone().unwrap(), &scan, None, hints);
        let f = negative_params(&flat).unwrap();
        assert_eq!(
            (f.output, f.roll.as_ref()),
            (NegOutput::Flat, on_roll.roll.as_ref())
        );
        assert_eq!((f.base, f.d_max), (shared.base, shared.d_max));
        let mut flat = fresh(EngineKind::Flat);
        rejoin_roll(&mut flat, roll.clone(), &scan, None, hints);
        let f = negative_params(&flat).unwrap();
        assert_eq!((f.base, f.roll.as_ref()), (shared.base, Some(&roll)));
        assert_ne!(f.d_max, shared.d_max);
        // A new fit of the roll waits for a frame that opted out.
        let mut newer = on_roll.roll.clone().unwrap();
        newer.d_max[0] += 0.1;
        let mut offered = auto.clone();
        assert!(offer_roll(&mut offered, &newer));
        let o = negative_params(&offered).unwrap();
        assert_eq!((o.base, o.d_max), (p.base, p.d_max));
        follow_roll(&mut offered, true, &own);
        assert_eq!(negative_params(&offered).unwrap().d_max, newer.d_max);
    }

    /// Auto on a frame whose roll has open light as its film base finds the same colors as a fit
    /// without the roll, when the frame shows its rebate.
    #[test]
    fn auto_does_not_trust_an_estimated_roll_base() {
        let scan = negative_scan();
        let sample = FilmSample {
            base: Some(NegativeParams::estimate_base(&negative::pixels(&scan))),
            pictures: vec![negative::pixels(&scan)],
        };
        let hints = FitHints {
            sample: Some(&sample),
            ..FitHints::default()
        };
        let base = default_setting(Film::ColorNegative);
        let mut s = fit_with(base, EngineKind::Print, &scan, false, hints).unwrap();
        let fresh = negative_params(&s).unwrap();
        let mut shared = fresh.clone();
        shared.base = [1.0; 3];
        shared.rebate_base = false;
        assert!(join_roll(&mut s, "R1", 3, &shared, false));
        let auto = negative_params(&auto_correct_frame(&s, &scan, None, hints)).unwrap();
        assert_eq!(auto.base, [1.0; 3]);
        for px in [[9000.0, 4000.0, 2000.0], [3000.0, 1200.0, 500.0]] {
            let (a, b) = (auto.develop_pixel(px, None), fresh.develop_pixel(px, None));
            assert!(
                (0..3).all(|c| (a[c] - b[c]).abs() < 1e-3),
                "{a:?} {b:?} {auto:?}"
            );
        }
    }

    /// `ALL` lists every engine once; the match has no wildcard, so a new engine fails to
    /// compile here until it is added.
    #[test]
    fn all_engines_are_listed_and_described() {
        let index = |e: EngineKind| match e {
            EngineKind::Classic => 0,
            EngineKind::Print => 1,
            EngineKind::Flat => 2,
        };
        let mut seen = [false; 3];
        for e in EngineKind::ALL {
            assert!(!std::mem::replace(&mut seen[index(e)], true), "{e:?} twice");
        }
        assert!(seen.iter().all(|&s| s));
        let films = [
            Film::Positive,
            Film::ColorNegative,
            Film::BwNegative,
            Film::BwPositive,
        ];
        for e in EngineKind::ALL {
            assert!(!e.label().is_empty() && !e.code().is_empty(), "{e:?}");
            for f in films {
                assert!(!e.description(f).is_empty(), "{e:?} {f:?}");
            }
        }
        let names = EngineKind::ALL.map(|e| (e.label(), e.code()));
        assert_eq!(
            names,
            [
                ("FlexColor", "classic"),
                ("Print", "print"),
                ("Flat", "flat")
            ]
        );
        for e in EngineKind::ALL {
            assert_eq!(e.code().parse::<EngineKind>(), Ok(e));
        }
        assert!("FlexColor".parse::<EngineKind>().is_err());
        assert_eq!(EngineKind::Classic.output(), None);
        assert_eq!(
            EngineKind::Print.output(),
            Some(NegOutput::Print { contrast: 1.0 })
        );
        assert_eq!(EngineKind::Flat.output(), Some(NegOutput::Flat));
    }

    /// On-disk names: settings.json and the library store the Debug names ("Print",
    /// "ColorNegative"); stocks.toml's lowercase engines read too. Nothing on disk migrates.
    #[test]
    fn engine_and_film_serialize_as_their_debug_names() {
        for e in EngineKind::ALL {
            let debug = format!("{e:?}");
            assert_eq!(serde_json::to_value(e).unwrap(), serde_json::json!(debug));
            let back: EngineKind = serde_json::from_value(serde_json::json!(debug)).unwrap();
            assert_eq!(back, e);
            let lower: EngineKind = serde_json::from_value(serde_json::json!(e.code())).unwrap();
            assert_eq!(lower, e);
        }
        for f in [
            Film::Positive,
            Film::ColorNegative,
            Film::BwNegative,
            Film::BwPositive,
        ] {
            let debug = format!("{f:?}");
            assert_eq!(serde_json::to_value(f).unwrap(), serde_json::json!(debug));
            let back: Film = serde_json::from_value(serde_json::json!(debug)).unwrap();
            assert_eq!(back, f);
        }
    }
}
