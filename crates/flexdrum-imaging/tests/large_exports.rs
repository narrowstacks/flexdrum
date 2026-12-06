//! Large TIFF exports: small ones stay classic TIFF, and a full-width scan exported in bands keeps
//! peak memory near the scan itself. The memory test needs about 1 GB and only runs on request:
//!
//!   cargo test -p flexdrum-imaging --test large_exports -- --ignored --nocapture
//!
//! `FLEXDRUM_BIG_LINES` sets its scan length (default 20000 lines of 7992 px, about 1 GB of scan
//! data). BigTIFF itself is tested in the `flexcolor-3f` crate.

use std::path::PathBuf;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{ExportOptions, ScanDocument, SourceInfo};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use flexdrum_imaging::tiff::{TiffFile, TiffKind};

/// Deletes a file when dropped, so a failing test does not leave gigabytes behind.
struct Removed(PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-large-exports-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn doc_from(img: Image) -> ScanDocument {
    let meta = ScanMetadata {
        dpi: 3200.0,
        ..Default::default()
    };
    ScanDocument::new(
        img,
        3200.0,
        ImageSetting::new("Scan", ImageCorrection::positive()),
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM"),
    )
}

#[test]
fn small_exports_stay_classic_tiff() {
    let doc = doc_from(Image::new(40, 30));
    let p = temp("classic.tif");
    doc.export_tiff_with(&p, 16, &ExportOptions::default())
        .unwrap();
    assert_eq!(TiffFile::open(&p).unwrap().kind, TiffKind::Classic);
    std::fs::remove_file(&p).ok();
}

/// Peak resident memory of this process so far, in bytes.
fn max_rss() -> u64 {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `u` is a valid, writable rusage.
    assert_eq!(unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) }, 0);
    let v = u.ru_maxrss as u64;
    // macOS reports bytes, Linux kilobytes.
    if cfg!(target_os = "macos") {
        v
    } else {
        v * 1024
    }
}

/// A full-width 848 scan exported in bands: peak memory stays within the scan plus 25 %.
#[test]
#[ignore = "allocates about 1 GB and writes as much to the temp dir"]
fn export_memory_stays_near_the_scan_size() {
    let lines: usize = std::env::var("FLEXDRUM_BIG_LINES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000);
    let w = 7992;
    let mut img = Image::new(w, lines);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = ((i * 7) % 16384) as u16;
    }
    let scan = (img.data.len() * 2) as u64;
    let doc = doc_from(img);
    let before = max_rss();
    let p = temp("mem.tif");
    let _cleanup = Removed(p.clone());
    let opts = ExportOptions {
        compress: false,
        ..Default::default()
    };
    doc.export_tiff_with(&p, 16, &opts).unwrap();
    let after = max_rss();
    let grew = after.saturating_sub(before);
    println!(
        "scan {:.2} GB, peak before {:.2} GB, after {:.2} GB, export added {:.1} %",
        scan as f64 / 1e9,
        before as f64 / 1e9,
        after as f64 / 1e9,
        grew as f64 * 100.0 / scan as f64
    );
    assert!(grew * 4 < scan, "export grew peak memory by {grew} bytes");
}
