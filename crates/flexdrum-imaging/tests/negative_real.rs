//! The negative engine's rebate base and fit on the owner's real color negative, when
//! `FLEXDRUM_REAL_3F` names one (a 3F, or a TIFF of FlexColor data). The file never enters the
//! repository:
//!
//!   FLEXDRUM_REAL_3F=/path/to/scan.fff cargo test -p flexdrum-imaging --test negative_real -- --nocapture

use flexdrum_imaging::develop::{self, EngineKind, FitHints};
use flexdrum_imaging::negative::NegOutput;
use flexdrum_imaging::workflow::{self, Film};
use flexdrum_imaging::{negative, rebate};

#[test]
fn real_negative_base_comes_from_the_rebate() {
    let Some(path) = std::env::var_os("FLEXDRUM_REAL_3F").map(std::path::PathBuf::from) else {
        return;
    };
    if !path.is_file() {
        eprintln!("FLEXDRUM_REAL_3F does not name a file; skipping");
        return;
    }
    let doc = workflow::open_scan_file(&path).unwrap();
    let cm = |px: usize| (px as f64 * 2.54 / doc.dpi.max(1.0)) as f32;
    let size_cm = (cm(doc.image.width()), cm(doc.image.height()));
    let view = doc.image.load().unwrap().downscale(2000);
    let sample = rebate::sample(&view, size_cm, None);
    let base = sample.base.expect("a rebate");
    let estimate = negative::NegativeParams::estimate_base(&negative::pixels(&view));
    eprintln!("rebate {base:.3?} estimate {estimate:.3?}");
    // The rebate is film base: no clearer than the clearest pixels, and close to them here.
    for c in 0..3 {
        assert!(base[c] <= estimate[c] * 1.02, "{base:?} {estimate:?}");
        assert!(base[c] > estimate[c] * 0.8, "{base:?} {estimate:?}");
    }
    let s = develop::fit_with(
        workflow::default_setting(Film::ColorNegative),
        EngineKind::Print,
        &view,
        false,
        FitHints {
            sample: Some(&sample),
            ..FitHints::default()
        },
    )
    .unwrap();
    let p = develop::negative_params(&s).unwrap();
    assert!(p.rebate_base && p.crosstalk > 0.0);
    assert!(matches!(p.output, NegOutput::Print { .. }));
}
