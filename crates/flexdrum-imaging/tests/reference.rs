//! Match to a reference on synthetic negatives (the simulator's 6x7 strip, and a colorful chart
//! of patches): each is developed with known settings, that render is turned into a reference
//! (cropped, turned, scaled, saved as JPEG, mirrored, given a tone curve), and the match, started
//! from the default fit, has to find the settings again and render within Delta E 2 of the
//! reference. A picture of something else is refused.
//!
//!   cargo test -p flexdrum-imaging --test reference -- --nocapture   (prints the fits)

use flexdrum_imaging::develop::{self, Adjustments, EngineKind, FitHints};
use flexdrum_imaging::icc::{self, OutputSpace};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::negative::{NegOutput, NegativeParams};
use flexdrum_imaging::reference::{Match, Reference};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::{self, Film};
use flextight::sim::SimStrip;
use image::{DynamicImage, ImageBuffer, Rgb};

/// Pixels per cm of the synthetic scan.
const PX_PER_CM: f32 = 60.0;

/// The simulator's strip `spec` scanned whole: linear 14-bit RGB, and its size in cm.
fn scan(spec: &str) -> (Image, (f32, f32)) {
    let (strip, _) = SimStrip::parse(spec).unwrap();
    let a = &strip.aperture;
    let (w, h) = (
        (a.width * PX_PER_CM) as usize,
        (a.height * PX_PER_CM) as usize,
    );
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (
                a.left + (x as f32 + 0.5) / PX_PER_CM,
                a.top + (y as f32 + 0.5) / PX_PER_CM,
            );
            for c in 0..3 {
                let t = strip.transmission(u, v, c);
                img.data[(y * w + x) * 3 + c] = (t * 16383.0).round().clamp(0.0, 16383.0) as u16;
            }
        }
    }
    (img, (a.width, a.height))
}

/// A colorful synthetic negative 6 x 6 cm: 24 patches of different hues and lightness (soft
/// edged, like a color chart in a scene) over a gradient, recorded as the simulator records its
/// scenes (net density 0.15 to 1.9 over an orange base). The simulator's own scenes have few
/// colors; this one shows balance and crosstalk.
fn chart() -> Image {
    let n = (6.0 * PX_PER_CM) as usize;
    let base = [0.70f32, 0.40, 0.22];
    let patches: Vec<[f32; 3]> = (0..24)
        .map(|i| {
            let h = (i as f32 * 137.5).rem_euclid(360.0) / 60.0;
            let (s, v) = (0.45 + 0.1 * (i % 4) as f32, 0.35 + 0.1 * (i % 6) as f32);
            let x = 1.0 - (h.rem_euclid(2.0) - 1.0).abs();
            let (r, g, b) = match h as u32 {
                0 => (1.0, x, 0.0),
                1 => (x, 1.0, 0.0),
                2 => (0.0, 1.0, x),
                3 => (0.0, x, 1.0),
                4 => (x, 0.0, 1.0),
                _ => (1.0, 0.0, x),
            };
            [r, g, b].map(|c| v * (1.0 - s + s * c))
        })
        .collect();
    let mut img = Image::new(n, n);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            let bg = 0.3 + 0.4 * u * (1.0 - 0.5 * v);
            // A 6 x 4 grid of patches in the middle, soft edged.
            let (pu, pv) = ((u - 0.1) / 0.8 * 6.0, (v - 0.2) / 0.6 * 4.0);
            let inside = |t: f32| (t.fract().min(1.0 - t.fract()) * 8.0).clamp(0.0, 1.0);
            let k = if (0.0..6.0).contains(&pu) && (0.0..4.0).contains(&pv) {
                inside(pu) * inside(pv)
            } else {
                0.0
            };
            let patch = patches[(pv.max(0.0) as usize).min(3) * 6 + (pu.max(0.0) as usize).min(5)];
            for c in 0..3 {
                let b = bg + (patch[c] - bg) * k;
                let t = base[c] * 10f32.powf(-(0.15 + 1.75 * b));
                img.data[(y * n + x) * 3 + c] = (t * 16383.0).round() as u16;
            }
        }
    }
    img
}

fn fitted(film: Film, img: &Image, size_cm: (f32, f32)) -> ImageSetting {
    develop::fit_with(
        workflow::default_setting(film),
        EngineKind::Print,
        img,
        true,
        FitHints {
            size_cm: Some(size_cm),
            ..FitHints::default()
        },
    )
    .unwrap()
}

/// `s` with the Print engine's sliders set.
fn adjusted(s: &ImageSetting, exposure: f32, balance: [f32; 3], contrast: f32) -> ImageSetting {
    let mut s = s.clone();
    develop::set_adjustments(
        &mut s,
        &Adjustments::Negative {
            exposure,
            balance,
            print_contrast: Some(contrast),
        },
    );
    s
}

/// Flexdrum's render of `img` with `s`, encoded sRGB 0..1.
fn render(img: &Image, s: &ImageSetting) -> DynamicImage {
    let out = develop::look_engine(s, 2.0).render(img);
    let px: Vec<f32> = out.data.iter().map(|&v| f32::from(v) / 16383.0).collect();
    DynamicImage::ImageRgb32F(
        ImageBuffer::<Rgb<f32>, _>::from_raw(out.width as u32, out.height as u32, px).unwrap(),
    )
}

/// Mean CIE76 Delta E between two renders of the same size (the picture area only: `rect` as
/// fractions).
fn delta_e(a: &DynamicImage, b: &DynamicImage, rect: (f32, f32, f32, f32)) -> f64 {
    let srgb = icc::output_profile(OutputSpace::Srgb).unwrap();
    let (w, h) = (a.width(), a.height());
    let pick = |img: &DynamicImage| -> Vec<[f64; 3]> {
        let rgb = img.to_rgb32f();
        let mut out = Vec::new();
        for y in (rect.1 * h as f32) as u32..((rect.1 + rect.3) * h as f32) as u32 {
            for x in (rect.0 * w as f32) as u32..((rect.0 + rect.2) * w as f32) as u32 {
                out.push(rgb.get_pixel(x, y).0.map(f64::from));
            }
        }
        out
    };
    let (la, lb) = (
        icc::lab(&srgb, &pick(a)).unwrap(),
        icc::lab(&srgb, &pick(b)).unwrap(),
    );
    let sum: f64 = la
        .iter()
        .zip(&lb)
        .map(|(p, q)| {
            ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
        })
        .sum();
    sum / la.len() as f64
}

/// The picture of the "single" strip as fractions of the scan (inside the frame, clear of the
/// rebate and holder).
fn picture() -> (f32, f32, f32, f32) {
    let (strip, _) = SimStrip::parse("single").unwrap();
    let (a, f) = (&strip.aperture, &strip.frames[0]);
    (
        (f.left - a.left) / a.width + 0.02,
        (f.top - a.top) / a.height + 0.02,
        f.width / a.width - 0.04,
        f.height / a.height - 0.04,
    )
}

fn save(img: &DynamicImage, name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("flexdrum-ref-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    if name.ends_with(".jpg") {
        DynamicImage::ImageRgb8(img.to_rgb8())
            .save_with_format(&path, image::ImageFormat::Jpeg)
            .unwrap();
    } else {
        DynamicImage::ImageRgb16(img.to_rgb16())
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
    }
    path
}

fn crop(img: &DynamicImage, r: (f32, f32, f32, f32)) -> DynamicImage {
    let (w, h) = (img.width() as f32, img.height() as f32);
    img.crop_imm(
        (r.0 * w) as u32,
        (r.1 * h) as u32,
        (r.2 * w) as u32,
        (r.3 * h) as u32,
    )
}

fn print_contrast(p: &NegativeParams) -> f32 {
    match p.output {
        NegOutput::Print { contrast } => contrast,
        NegOutput::Flat => 1.0,
    }
}

fn report(name: &str, m: &Match) {
    let p = &m.params;
    eprintln!(
        "{name}: {} (score {:.3}); Delta E {} -> {} over {} px; exposure {:+.3}, balance \
         {:+.4?}, contrast {:.3}, crosstalk {:.3}; warnings {:?}",
        m.registration.describe(),
        m.registration.score,
        m.before,
        m.after,
        m.samples,
        p.exposure,
        p.balance,
        print_contrast(p),
        p.crosstalk,
        m.warnings
    );
}

/// The known settings a reference is made with, and the tolerance the fit must recover them in
/// (about one slider step; crosstalk, which the simulator's few colors barely show, looser).
const EXPOSURE: f32 = 0.45;
const BALANCE: [f32; 3] = [0.04, 0.0, -0.05];
const CONTRAST: f32 = 1.4;
const CROSSTALK: f32 = 1.1;

/// Exposure and contrast (what any picture shows) within about a slider step; with `colors`,
/// balance and crosstalk too.
fn assert_recovered(m: &Match, colors: bool) {
    let p = &m.params;
    assert!(
        (p.exposure - EXPOSURE).abs() < 0.05,
        "exposure {}",
        p.exposure
    );
    assert!(
        (print_contrast(p) - CONTRAST).abs() < 0.06,
        "contrast {}",
        print_contrast(p)
    );
    if colors {
        for c in [0, 2] {
            assert!(
                (p.balance[c] - BALANCE[c]).abs() < 0.01,
                "balance {:?}",
                p.balance
            );
        }
        assert!(
            (p.crosstalk - CROSSTALK).abs() < 0.1,
            "crosstalk {}",
            p.crosstalk
        );
    }
}

/// Fits `start` to `r` and checks the fit's render of `img` against `target` over `pic`.
fn check(
    name: &str,
    img: &Image,
    start: &ImageSetting,
    target: &DynamicImage,
    pic: (f32, f32, f32, f32),
    r: &Reference,
) -> Match {
    let m = develop::match_reference(start, img, r).unwrap();
    report(name, &m);
    let mut s = start.clone();
    let before = develop::negative_params(start).unwrap();
    assert!(develop::take_look(&mut s, &before, &m.params, 1.0));
    let de = delta_e(&render(img, &s), target, pic);
    eprintln!("{name}: recovered render to target: mean Delta E {de:.2}");
    assert!(de < 2.0, "{name}: mean Delta E {de:.2}");
    m
}

/// The three perturbed references of `target` (picture area `pic`), each fitted from `start`.
fn perturbed(
    name: &str,
    img: &Image,
    start: &ImageSetting,
    pic: (f32, f32, f32, f32),
    colors: bool,
) {
    let mut target_s = adjusted(start, EXPOSURE, BALANCE, CONTRAST);
    develop::set_crosstalk(&mut target_s, CROSSTALK);
    let target = render(img, &target_s);

    // The picture as is, losslessly.
    let r = Reference::open(&save(&crop(&target, pic), &format!("{name}-plain.png"))).unwrap();
    let m = check(&format!("{name}, plain"), img, start, &target, pic, &r);
    assert_recovered(&m, colors);
    assert!(m.after.mean < 1.0, "{}", m.after);
    assert!(
        m.before.mean > m.after.mean + 3.0,
        "{} {}",
        m.before,
        m.after
    );

    // Cropped tighter, turned a quarter, scaled down and saved as JPEG.
    let tight = (pic.0 + 0.08, pic.1 + 0.05, pic.2 - 0.2, pic.3 - 0.12);
    let small = crop(&target, tight).rotate90();
    let small = small.resize_exact(
        small.width() * 3 / 5,
        small.height() * 3 / 5,
        image::imageops::FilterType::Triangle,
    );
    let path = save(&small, &format!("{name}-turned.jpg"));
    let (r, picture) = Reference::open_to_show(&path, img.width.max(img.height)).unwrap();
    let m = check(
        &format!("{name}, cropped, turned, scaled, JPEG"),
        img,
        start,
        &target,
        pic,
        &r,
    );
    assert_eq!(m.registration.quarter_turns, 3, "{:?}", m.registration);
    assert!(!m.registration.mirrored);
    // Laid on the scan, it covers its own part and shows there what the target does.
    let laid = picture.lay(&m.placement, img.width, img.height);
    let covered = laid.covered.data.iter().filter(|&&v| v > 0).count() as f32;
    let share = covered / laid.covered.data.len() as f32;
    assert!((share - tight.2 * tight.3).abs() < 0.02, "covers {share}");
    let px = laid.picture.data.iter().map(|&v| f32::from(v) / 16383.0);
    let (w, h) = (img.width as u32, img.height as u32);
    let laid = ImageBuffer::<Rgb<f32>, _>::from_raw(w, h, px.collect()).unwrap();
    let inside = (
        tight.0 + 0.02,
        tight.1 + 0.02,
        tight.2 - 0.04,
        tight.3 - 0.04,
    );
    let de = delta_e(&DynamicImage::ImageRgb32F(laid), &target, inside);
    assert!(
        de < 4.0,
        "{name}: laid reference to target: mean Delta E {de:.2}"
    );
    assert_recovered(&m, colors);
    assert!(m.after.mean < 2.0, "{}", m.after);

    // Mirrored, enlarged, and a mild tone curve on top (a lab's own rendering): it still lines
    // up, and the fit gets close without the exact settings.
    let curved = crop(&target, pic).fliph();
    let curved = curved.resize_exact(
        curved.width() * 3 / 2,
        curved.height() * 3 / 2,
        image::imageops::FilterType::Triangle,
    );
    let mut buf = curved.to_rgb32f();
    for p in buf.pixels_mut() {
        p.0 = p.0.map(|v| v.powf(0.9));
    }
    let r = Reference::open(&save(
        &DynamicImage::ImageRgb32F(buf),
        &format!("{name}-curved.png"),
    ))
    .unwrap();
    let m = develop::match_reference(start, img, &r).unwrap();
    report(&format!("{name}, mirrored, curve"), &m);
    assert!(m.registration.mirrored, "{:?}", m.registration);
    assert!(
        m.after.mean < 3.0 && m.after.mean < m.before.mean / 2.0,
        "{}",
        m.after
    );
}

#[test]
fn match_recovers_known_settings_on_the_synthetic_strip() {
    let (img, cm) = scan("single");
    let start = fitted(Film::ColorNegative, &img, cm);
    perturbed("strip", &img, &start, picture(), false);
}

#[test]
fn match_recovers_known_settings_on_a_colorful_negative() {
    let img = chart();
    let start = develop::fit(
        workflow::default_setting(Film::ColorNegative),
        EngineKind::Print,
        &img,
        true,
    )
    .unwrap();
    perturbed("chart", &img, &start, (0.02, 0.02, 0.96, 0.96), true);
}

#[test]
fn match_refuses_a_reference_of_something_else() {
    let (img, cm) = scan("single");
    let start = fitted(Film::ColorNegative, &img, cm);
    // Stripes and blocks with nothing of the frame in them.
    let (w, h) = (300usize, 240usize);
    let px: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let v = 0.5 + 0.3 * (x * 0.21).sin() * (y * 0.04).cos();
            let b = if (x as usize / 40 + y as usize / 30).is_multiple_of(2) {
                0.2
            } else {
                0.0
            };
            [v, (v + b).min(1.0), 0.4]
        })
        .collect();
    let r = Reference::from_rgb(w, h, px, None);
    let err = develop::match_reference(&start, &img, &r).unwrap_err();
    eprintln!("{err}");
    assert!(err.to_string().contains("does not line up"), "{err}");
}

#[test]
fn the_classic_engine_is_refused() {
    let (img, _) = scan("single");
    let s = workflow::default_setting(Film::ColorNegative);
    let r = Reference::from_rgb(64, 64, vec![[0.5; 3]; 64 * 64], None);
    assert!(develop::match_reference(&s, &img, &r).is_err());
}

#[test]
fn match_fits_the_flat_engine() {
    let img = chart();
    let start = develop::fit(
        workflow::default_setting(Film::ColorNegative),
        EngineKind::Flat,
        &img,
        true,
    )
    .unwrap();
    let mut target_s = adjusted(&start, EXPOSURE, BALANCE, CONTRAST);
    develop::set_crosstalk(&mut target_s, CROSSTALK);
    let target = render(&img, &target_s);
    let pic = (0.02, 0.02, 0.96, 0.96);
    let r = Reference::open(&save(&crop(&target, pic), "flat.jpg")).unwrap();
    let m = check("flat", &img, &start, &target, pic, &r);
    assert!(
        (m.params.exposure - EXPOSURE).abs() < 0.05,
        "{:?}",
        m.params
    );
}

#[test]
fn match_takes_a_whole_scan_as_reference() {
    let (img, cm) = scan("single");
    let start = fitted(Film::ColorNegative, &img, cm);
    let target_s = adjusted(&start, 0.6, [0.05, 0.0, 0.0], 1.0);
    let target = render(&img, &target_s);
    let r = Reference::open(&save(&target, "whole.png")).unwrap();
    let m = check("whole scan", &img, &start, &target, picture(), &r);
    assert!((m.params.exposure - 0.6).abs() < 0.05, "{:?}", m.params);
}
