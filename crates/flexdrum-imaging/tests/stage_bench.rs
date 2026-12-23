//! Time of each develop stage on a view-sized (2400 x 1600) synthetic scan, one line per case.
//! Only numbers are printed; docs/perf/develop-stages.md records them.
//!
//!   cargo test --release -p flexdrum-imaging --test stage_bench -- --ignored --nocapture

use std::time::Instant;

use flexdrum_imaging::develop::{self, ModernSharpening};
use flexdrum_imaging::icc::{ColorOptions, DisplayProfile, ViewAccuracy, ViewTransform};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tone;
use flexdrum_imaging::workflow::{EngineKind, Film, default_setting};

/// Gradients with film-like grain, so no table lookup or branch is unusually predictable.
fn scan(w: usize, h: usize) -> Image {
    let mut img = Image::new(w, h);
    let mut state = 0x2545_f491u32;
    for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
        for (c, v) in px.iter_mut().enumerate() {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let grain = 0.94 + 0.12 * (state >> 16) as f32 / 65535.0;
            let t = [0.80, 0.55, 0.30][c] * (1.0 - 0.8 * [x, y, (x + y) / 2.0][c]);
            *v = (t * grain * 16383.0) as u16;
        }
    }
    img
}

fn time(label: &str, mut f: impl FnMut()) {
    f();
    let mut ms: Vec<f64> = (0..15)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    println!("{label:36} median {:7.2} ms  min {:7.2} ms", ms[7], ms[0]);
}

fn fitted(film: Film, engine: EngineKind, img: &Image) -> ImageSetting {
    develop::fit(default_setting(film), engine, &img.downscale(300), false).unwrap()
}

#[test]
#[ignore = "timing only"]
fn develop_stages() {
    let img = scan(2400, 1600);
    let render = |label: &str, s: &ImageSetting| {
        time(label, || {
            std::hint::black_box(develop::develop(&img, s, 2.0, 3200.0, true));
        });
    };
    let classic = fitted(Film::ColorNegative, EngineKind::Classic, &img);
    let mut s = classic.clone();
    s.correction.apply_usm = Some(false);
    s.correction.apply_color_noise = Some(false);
    render("classic, no filters", &s);
    s.correction.saturation = Some(20);
    s.correction.contrast = Some(10);
    render("classic, saturation and contrast", &s);
    let mut s = classic.clone();
    s.correction.apply_usm = Some(true);
    s.correction.usm_amount = Some(100);
    s.correction.apply_color_noise = Some(false);
    render("classic, unsharp mask", &s);
    s.correction.apply_color_noise = Some(true);
    s.correction.color_noise_radius = Some(20);
    render("classic, mask and color noise", &s);

    let print = fitted(Film::ColorNegative, EngineKind::Print, &img);
    let mut s = print.clone();
    develop::set_crosstalk(&mut s, 0.0);
    render("Print, no crosstalk", &s);
    render("Print", &print);
    let mut s = print.clone();
    tone::set_curve(
        &mut s.correction,
        0,
        &[(0, 0), (64, 90), (190, 210), (255, 255)],
    );
    render("Print, curve", &s);
    let mut s = print.clone();
    let on = ModernSharpening {
        amount: 100.0,
        ..ModernSharpening::DEFAULT
    };
    assert!(develop::set_modern_sharpening(&mut s, &on));
    render("Print, sharpening", &s);
    let mut s = print.clone();
    develop::set_skew(&mut s, 2.0);
    render("Print, straightened", &s);
    render(
        "Print, turned",
        &develop::keep_orientation(
            &flexdrum_imaging::orient::Orient {
                turns: 1,
                mirror: false,
            }
            .apply_to(print.clone()),
            print.clone(),
        ),
    );
    render(
        "B&W Print",
        &fitted(Film::BwNegative, EngineKind::Print, &img),
    );
    render(
        "slide Print",
        &fitted(Film::Positive, EngineKind::Print, &img),
    );

    let developed = develop::develop(&img, &print, 2.0, 3200.0, true).image;
    let conv = ColorOptions::default()
        .conversion(develop::color_source(&print), false)
        .unwrap();
    let mut out = vec![0u8; img.width * img.height * 4];
    for (label, a) in [
        ("to the screen, Standard", ViewAccuracy::Standard),
        ("to the screen, High", ViewAccuracy::High),
    ] {
        let t = ViewTransform::new(&conv, &DisplayProfile::srgb(), a).unwrap();
        time(label, || t.to_bgra(&developed, &mut out));
    }
    time("export conversion", || conv.apply(&mut developed.clone()));
    time("  copy alone", || {
        std::hint::black_box(developed.clone());
    });
    time("draft downscale (1200)", || {
        std::hint::black_box(img.downscale(1200));
    });
}
