//! Render-path cost of the tone tools on a 24 MP synthetic negative: developing with and without
//! gradation curves (classic, Print), and Auto on a crop. Only numbers are printed.
//!
//!   cargo test --release -p flexdrum-imaging --test tone_bench -- --ignored --nocapture

use std::time::Instant;

use flexdrum_imaging::develop::{self, FitHints};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::tone;
use flexdrum_imaging::workflow::{EngineKind, Film, default_setting};

fn scan(w: usize, h: usize) -> Image {
    let mut img = Image::new(w, h);
    for (i, px) in img.data.chunks_mut(3).enumerate() {
        let t = 1.0 - 0.8 * (i % w + i / w) as f32 / (w + h) as f32;
        px.copy_from_slice(&[0.80 * t, 0.55 * t, 0.30 * t].map(|v| (v * 16383.0) as u16));
    }
    img
}

fn best<T>(runs: usize, mut f: impl FnMut() -> T) -> f64 {
    (0..runs)
        .map(|_| {
            let t = Instant::now();
            std::hint::black_box(f());
            t.elapsed().as_secs_f64() * 1e3
        })
        .fold(f64::MAX, f64::min)
}

#[test]
#[ignore = "timing only"]
fn tone_render_path() {
    let img = scan(6000, 4000);
    let small = scan(64, 48);
    let curve = [(0, 0), (64, 90), (190, 210), (255, 255)];
    for engine in [EngineKind::Classic, EngineKind::Print] {
        let s = develop::fit(default_setting(Film::ColorNegative), engine, &small, false).unwrap();
        let mut c = s.clone();
        tone::set_curve(&mut c.correction, 0, &curve);
        tone::set_curve(&mut c.correction, 1, &[(0, 0), (128, 150), (255, 255)]);
        let plain = best(3, || develop::develop(&img, &s, 2.0, 0.0, false));
        let curved = best(3, || develop::develop(&img, &c, 2.0, 0.0, false));
        let auto = best(3, || {
            develop::auto_correct(&s, &img, Some((0.2, 0.2, 0.5, 0.5)), FitHints::default())
        });
        println!(
            "{engine:?} 24 MP: develop {plain:.0} ms, with curves {curved:.0} ms, auto on crop {auto:.0} ms"
        );
    }
}
