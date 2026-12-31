//! Roll analysis: one negative fit (film base and density ranges) over every frame of a strip or
//! of several scans, so the frames of one roll develop alike instead of each being stretched to
//! its own range. A dark frame stays darker than a bright one, and color stays consistent.
//!
//! The fit is shared through [`NegativeParams::join_roll`]; each frame keeps its own adjustments
//! and can opt out ([`NegativeParams::follow_roll`]).

use std::time::{SystemTime, UNIX_EPOCH};

use crate::develop::Film;
use crate::helpers::median_high;
use crate::image::Image;
use crate::negative::{NegOutput, NegativeParams, pixels};
use crate::rebate;

/// One frame of a roll: an image, its size on the film when known (lets the rebate be sampled),
/// and, for a frame that is part of a larger image (a crop of a preview), its rectangle as
/// fractions (left, top, width, height).
pub struct RollFrame<'a> {
    pub image: &'a Image,
    pub size_cm: Option<(f32, f32)>,
    pub rect: Option<(f32, f32, f32, f32)>,
}

/// The roll fit over whole scans: the one path Fit roll over marked scans and a finished
/// batch's shared fit both take (#442). Each scan is `(image, size on the film in cm)`.
/// `output` is the output the fit is for, chosen by the caller and never by the order of the
/// scans: the selected scan's for Fit roll, the batch's own look for a batch. A scan whose
/// output differs joins the fit with its own output kept, as a roll it joins later would.
pub fn fit_scans(scans: &[(&Image, (f32, f32))], film: Film, output: NegOutput) -> NegativeParams {
    let frames: Vec<RollFrame> = scans
        .iter()
        .map(|&(image, size_cm)| RollFrame {
            image,
            size_cm: Some(size_cm),
            rect: None,
        })
        .collect();
    fit(&frames, film, output)
}

/// Fits one set of negative parameters over the frames. The film base is the median of the
/// rebate samples found (an image with several crops is sampled once), else the clearest pixels
/// over all frames. Each frame weighs the same in the range fit, clipped as `output` asks
/// ([`NegOutput::fit_clip`]). `film` is what the roll is: a color negative's red and blue ranges
/// follow the film's grays ([`NegativeParams::level_grays`]), and Print does not stretch a flat
/// roll all the way ([`NegativeParams::limit_stretch`]). A Flat roll does not take in the clear film
/// ([`NegativeParams::keep_rebate`]): its frames keep these ranges on Print too, where that would
/// make the shadows gray.
pub fn fit(frames: &[RollFrame<'_>], film: Film, output: NegOutput) -> NegativeParams {
    let mut bases: Vec<[f32; 3]> = Vec::new();
    let mut regions: Vec<Vec<[u16; 3]>> = Vec::new();
    // All the film of every image (once each), for a base estimate when no rebate shows.
    let mut film_px: Vec<[u16; 3]> = Vec::new();
    let mut seen: Vec<*const Image> = Vec::new();
    for f in frames {
        let work = f.image.downscale(1024);
        let key = f.image as *const Image;
        let first = !seen.contains(&key);
        if first {
            seen.push(key);
            film_px.extend(pixels(&work.downscale(400)));
        }
        let film = match f.size_cm {
            Some(cm) if first => rebate::sample(f.image, cm, None),
            _ => rebate::FilmSample::default(),
        };
        bases.extend(film.base);
        match f.rect {
            Some(r) => regions.push(crop_pixels(&work, r)),
            // A scan of one frame: its picture when detection found one, else all of it.
            None => match film.pictures.into_iter().max_by_key(Vec::len) {
                Some(p) => regions.push(p),
                None => regions.push(pixels(&work)),
            },
        }
    }
    regions.retain(|r| !r.is_empty());
    let base = median_base(&bases);
    let estimate = NegativeParams::estimate_base(&film_px);
    let mut p = NegativeParams::analyze_regions(
        &regions,
        Some(base.unwrap_or(estimate)),
        output,
        output.fit_clip(),
    );
    if film == Film::ColorNegative {
        p.level_grays(&regions);
        p.limit_stretch();
    }
    p.rebate_base = base.is_some();
    p
}

/// The pixels of a fractional rectangle, inset by 3 % so crop edges (often rebate) stay out.
fn crop_pixels(img: &Image, (x, y, w, h): (f32, f32, f32, f32)) -> Vec<[u16; 3]> {
    let (x, y, w, h) = (x + w * 0.03, y + h * 0.03, w * 0.94, h * 0.94);
    let px = |v: f32, n: usize| ((v.clamp(0.0, 1.0) * n as f32).round() as usize).min(n);
    let (x0, x1) = (px(x, img.width), px(x + w, img.width));
    let (y0, y1) = (px(y, img.height), px(y + h, img.height));
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for yy in y0..y1 {
        for xx in x0..x1 {
            out.push(img.pixel(xx, yy));
        }
    }
    out
}

fn median_base(bases: &[[f32; 3]]) -> Option<[f32; 3]> {
    if bases.is_empty() {
        return None;
    }
    Some(std::array::from_fn(|c| {
        let mut v: Vec<f32> = bases.iter().map(|b| b[c]).collect();
        median_high(&mut v).unwrap_or_default()
    }))
}

/// A new roll id: short, readable, unique enough within one owner's library.
pub fn new_id() -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("R{:08X}", (t & 0xFFFF_FFFF) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::negative::Modern;
    use crate::pipeline::Engine;

    const BASE: [f32; 3] = [0.80, 0.55, 0.30];
    const GAMMA: [f32; 3] = [0.60, 0.65, 0.70];

    /// A frame of a neutral scene spanning `lo..hi` log10 exposure units.
    fn frame(lo: f32, hi: f32) -> Image {
        let mut img = Image::new(200, 4);
        for y in 0..4 {
            for x in 0..200 {
                let e = lo + (hi - lo) * x as f32 / 199.0;
                for c in 0..3 {
                    let d = 0.1 + GAMMA[c] * e;
                    img.data[(y * 200 + x) * 3 + c] = (BASE[c] * 10f32.powf(-d) * 16383.0) as u16;
                }
            }
        }
        img
    }

    /// The same scene exposure on two frames of a roll renders the same with the roll fit; with
    /// a fit per frame the darker frame is stretched and does not.
    #[test]
    fn roll_fit_renders_the_same_exposure_alike_on_every_frame() {
        let (dark, bright) = (frame(0.0, 1.2), frame(0.6, 2.0));
        let out = NegOutput::Print { contrast: 1.0 };
        let frames: Vec<RollFrame> = [&dark, &bright]
            .into_iter()
            .map(|image| RollFrame {
                image,
                size_cm: None,
                rect: None,
            })
            .collect();
        let roll = fit(&frames, Film::ColorNegative, out);
        // Scene exposure 0.9 sits at x = 149 on `dark` and at x = 42.6 on `bright`.
        let at = |img: &Image, x: usize, p: &NegativeParams| {
            Modern::new(p.clone(), None).render(img).pixel(x, 0)
        };
        let (a, b) = (at(&dark, 149, &roll), at(&bright, 43, &roll));
        for c in 0..3 {
            assert!(
                (i32::from(a[c]) - i32::from(b[c])).abs() < 150,
                "{a:?} {b:?}"
            );
        }
        let own = |img: &Image| NegativeParams::analyze(img, Some(BASE), out, 0.5);
        let (a, b) = (at(&dark, 149, &own(&dark)), at(&bright, 43, &own(&bright)));
        assert!(
            (i32::from(a[1]) - i32::from(b[1])).abs() > 1500,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn frames_join_and_leave_the_roll() {
        let img = frame(0.0, 1.2);
        let out = NegOutput::Flat;
        let roll = NegativeParams::analyze(&frame(0.0, 2.0), Some(BASE), out, 0.1);
        let own = NegativeParams::analyze(&img, Some(BASE), out, 0.1);
        let mut p = own.clone();
        p.exposure = 0.5;
        p.join_roll("R1", 6, &roll, true);
        assert_eq!((p.d_min, p.d_max), (roll.d_min, roll.d_max));
        assert_eq!(p.exposure, 0.5, "adjustments stay the frame's");
        p.follow_roll(false, &own);
        assert_eq!((p.d_min, p.d_max), (own.d_min, own.d_max));
        assert!(p.roll.as_ref().is_some_and(|r| !r.follow && r.id == "R1"));
        p.follow_roll(true, &own);
        assert_eq!((p.d_min, p.d_max), (roll.d_min, roll.d_max));
    }
}
