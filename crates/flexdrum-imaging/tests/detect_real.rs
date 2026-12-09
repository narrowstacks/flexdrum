//! Frame detection on the owner's real scan, when `FLEXDRUM_REAL_3F` names one (a 3F, or a TIFF
//! of FlexColor data). The file never enters the repository:
//!
//!   FLEXDRUM_REAL_3F=/path/to/scan.fff cargo test -p flexdrum-imaging --test detect_real -- --nocapture

use flexdrum_imaging::detect::{self, DetectOptions};
use flexdrum_imaging::{develop, workflow};

#[test]
fn real_scan_has_a_frame() {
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
    let opts = DetectOptions {
        size_cm,
        positive: Some(develop::film(&doc.current()).is_positive()),
        nominal_cm: None,
    };
    let d = detect::detect(&doc.image.load().unwrap(), &opts);
    for f in &d.frames {
        eprintln!("{f:?} bounds {:?}", f.bounds(0.0));
    }
    // A single scanned frame: one picture covering most of the scan.
    let f = d.pictures().next().expect("a picture");
    assert!(f.size.0 * f.size.1 > size_cm.0 * size_cm.1 * 0.5, "{f:?}");
    assert!(f.skew_deg.abs() < 5.0);
}
