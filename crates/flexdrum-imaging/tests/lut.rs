//! Look LUTs against Flexdrum's own render: a scan of the simulator's synthetic film is developed
//! by Flexdrum and, separately, encoded as its log TIFF and sent through the exported `.cube`
//! (read back from the file, trilinear and tetrahedral). The two must agree within the roadmap's
//! tolerance: mean CIE76 Delta E under 1, max under 3 (docs/roadmap/lut-export.md).
//!
//!   cargo test -p flexdrum-imaging --test lut -- --nocapture   (prints the table)
//!
//! With `FLEXDRUM_REAL_3F` naming one of the owner's scans, `real_scan_matches` checks it too.

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::{self, EngineKind, FitHints};
use flexdrum_imaging::icc::{ColorOptions, GrayOutput, InputProfile, OutputSpace};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::lut::{self, Accuracy, Interp, Lut, LutOptions};
use flexdrum_imaging::negative::NegOutput;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::{self, Film};
use flextight::sim::SimStrip;

/// Pixels per cm of the synthetic scans.
const PX_PER_CM: f32 = 40.0;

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

fn fitted(film: Film, engine: EngineKind, img: &Image, size_cm: (f32, f32)) -> ImageSetting {
    develop::fit_with(
        workflow::default_setting(film),
        engine,
        img,
        true,
        FitHints {
            size_cm: Some(size_cm),
            ..FitHints::default()
        },
    )
    .unwrap()
}

fn color(rgb: OutputSpace) -> ColorOptions {
    ColorOptions {
        rgb,
        gray: GrayOutput::Gamma22,
        input: Some(std::sync::Arc::new(InputProfile::approximate())),
    }
}

/// Writes the look of `s` as a `.cube`, reads it back and compares it with Flexdrum's render of
/// `img` both ways; prints a table row and returns the worse of the two interpolations.
fn compare(name: &str, img: &Image, s: &ImageSetting, size: usize, rgb: OutputSpace) -> Accuracy {
    let opts = LutOptions {
        size,
        color: color(rgb),
    };
    let dir = std::env::temp_dir().join(format!("flexdrum-lut-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}-{size}.cube"));
    Lut::look(s, 2.0, name, &opts)
        .unwrap()
        .write_cube(&path)
        .unwrap();
    let lut = Lut::parse_cube(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    let mut worst: Option<Accuracy> = None;
    for interp in [Interp::Trilinear, Interp::Tetrahedral] {
        let a = lut::check(img, s, 2.0, &opts.color, &lut, interp).unwrap();
        eprintln!(
            "| {name} | {size} | {} | {interp:?} | {:.3} | {:.3} | {:.3} |",
            rgb.label(),
            a.mean,
            a.p99,
            a.max
        );
        if worst.is_none_or(|w| a.max > w.max) {
            worst = Some(a);
        }
    }
    worst.unwrap()
}

fn assert_within(a: Accuracy, what: &str) {
    assert!(a.mean < 1.0 && a.max < 3.0, "{what}: {a}");
}

#[test]
fn luts_match_flexdrums_render() {
    eprintln!("| scan | grid | output | interpolation | mean dE | p99 dE | max dE |");
    eprintln!("|---|---|---|---|---|---|---|");
    let (neg, neg_cm) = scan("120");
    let print = fitted(Film::ColorNegative, EngineKind::Print, &neg, neg_cm);
    let p = develop::negative_params(&print).unwrap();
    assert!(
        p.crosstalk > 0.0 && p.roll.is_some(),
        "a roll fit with crosstalk"
    );
    let mut adjusted = print.clone();
    develop::set_adjustments(
        &mut adjusted,
        &develop::Adjustments::Negative {
            exposure: 0.7,
            balance: [0.05, 0.0, -0.04],
            print_contrast: Some(1.6),
        },
    );
    let flat = fitted(Film::ColorNegative, EngineKind::Flat, &neg, neg_cm);
    assert!(matches!(
        develop::negative_params(&flat).unwrap().output,
        NegOutput::Flat
    ));
    let (pos, pos_cm) = scan("120,positive");
    let slide = fitted(Film::Positive, EngineKind::Classic, &pos, pos_cm);
    let slide_print = fitted(Film::Positive, EngineKind::Print, &pos, pos_cm);
    let (bw, bw_cm) = scan("120,bw");
    let bw_print = fitted(Film::BwNegative, EngineKind::Print, &bw, bw_cm);
    assert!(develop::is_gray(&bw_print));

    let cases: [(&str, &Image, &ImageSetting); 6] = [
        ("color negative, Print, roll fit", &neg, &print),
        ("color negative, Print, adjusted", &neg, &adjusted),
        ("color negative, Flat", &neg, &flat),
        ("slide, Classic", &pos, &slide),
        ("slide, Print", &pos, &slide_print),
        ("B&W negative, Print", &bw, &bw_print),
    ];
    let mut results = Vec::new();
    for (name, img, s) in cases {
        for size in lut::SIZES {
            for rgb in [OutputSpace::AdobeRgb, OutputSpace::Srgb] {
                let a = compare(name, img, s, size, rgb);
                results.push((format!("{name}, {size} points, {}", rgb.label()), size, a));
            }
        }
    }
    for (what, size, a) in results {
        if size == lut::DEFAULT_SIZE {
            assert_within(a, &what);
        } else {
            assert!(a.mean < 1.0, "{what}: {a}");
        }
    }
}

/// The reference the LUT is held to is the develop itself: without sharpening or dust repair in
/// the setting, the per-pixel render equals [`develop::develop`].
#[test]
fn reference_is_the_develop() {
    let (neg, cm) = scan("120");
    let s = fitted(Film::ColorNegative, EngineKind::Print, &neg, cm);
    let developed = develop::develop(&neg, &s, 2.0, 3200.0, false).image;
    assert!(develop::look_engine(&s, 2.0).render(&neg) == developed);
}

/// The log TIFF a document writes holds exactly what the LUT check feeds the LUT.
#[test]
fn log_tiff_holds_the_log_encoding() {
    use flexdrum_imaging::document::{ScanDocument, SourceInfo};
    use flexdrum_imaging::settings::ScanMetadata;
    let (neg, cm) = scan("single");
    let s = fitted(Film::ColorNegative, EngineKind::Print, &neg, cm);
    let doc = ScanDocument::new(
        neg.clone(),
        1016.0,
        s,
        ScanMetadata::default(),
        SourceInfo::scanner_848(1016.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    );
    let dir = std::env::temp_dir().join(format!("flexdrum-lut-tif-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cube = dir.join("look.cube");
    let report = lut::export_with_input(&doc, &cube, "look", &LutOptions::default()).unwrap();
    assert_within(report.accuracy, "export report");
    let text = std::fs::read_to_string(&cube).unwrap();
    assert!(text.contains("Input: Flexdrum scanner log"));
    assert!(text.contains("Not in the LUT"));
    assert!(text.contains("LUT_3D_SIZE 65\nDOMAIN_MIN 0.0 0.0 0.0\nDOMAIN_MAX 1.0 1.0 1.0\n"));
    let tif = lut::input_path(&cube);
    assert_eq!(tif.file_name().unwrap(), "look log.tif");
    let mut dec = tiff::decoder::Decoder::new(std::fs::File::open(&tif).unwrap()).unwrap();
    assert_eq!(
        dec.dimensions().unwrap(),
        (neg.width as u32, neg.height as u32)
    );
    let tiff::decoder::DecodingResult::U16(data) = dec.read_image().unwrap() else {
        panic!("16-bit samples");
    };
    assert!(
        data.iter()
            .zip(&neg.data)
            .all(|(&t, &v)| t == lut::log16(v))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn real_scan_matches() {
    let Some(path) = std::env::var_os("FLEXDRUM_REAL_3F").map(std::path::PathBuf::from) else {
        return;
    };
    let doc = workflow::open_scan_file(&path).unwrap();
    let view = doc.image.load().unwrap().downscale(1024);
    let cm = |px: usize| (px as f64 * 2.54 / doc.dpi.max(1.0)) as f32;
    let size_cm = (cm(doc.image.width()), cm(doc.image.height()));
    let film = develop::film(&doc.current());
    let s = fitted(film, EngineKind::Print, &view, size_cm);
    for size in lut::SIZES {
        let a = compare("real scan", &view, &s, size, OutputSpace::AdobeRgb);
        if size == lut::DEFAULT_SIZE {
            assert_within(a, "real scan");
        }
    }
    let _ = doc.render();
}
