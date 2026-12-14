//! Large TIFF exports: small ones stay classic TIFF, and a full-width scan exported in bands keeps
//! peak memory near the scan itself. The memory test needs about 1 GB and only runs on request:
//!
//!   cargo test -p flexdrum-imaging --test large_exports -- --ignored --nocapture
//!
//! `FLEXDRUM_BIG_LINES` sets its scan length (default 20000 lines of 7992 px, about 1 GB of scan
//! data). Run one memory test per process (`--exact`), since each reads the process's peak.
//! BigTIFF itself is tested in the `fff-format` crate.

use std::path::PathBuf;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{ExportOptions, ScanDocument, SourceInfo};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use flexdrum_imaging::tiff::{TiffFile, TiffKind};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-large-exports-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn doc_from(img: Image) -> ScanDocument {
    doc_with(img, ImageSetting::new("Scan", ImageCorrection::positive()))
}

fn doc_with(img: Image, setting: ImageSetting) -> ScanDocument {
    let meta = ScanMetadata {
        dpi: 3200.0,
        ..Default::default()
    };
    ScanDocument::new(
        img,
        3200.0,
        setting,
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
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

/// The peak-memory tests read `getrusage`, which only Unix has.
#[cfg(unix)]
mod memory {
    use super::*;
    use flexdrum_imaging::develop::{Dust, DustDetector, set_dust};

    /// Deletes a file when dropped, so a failing test does not leave gigabytes behind.
    struct Removed(PathBuf);

    impl Drop for Removed {
        fn drop(&mut self) {
            std::fs::remove_file(&self.0).ok();
        }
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

    /// The same with the dust repair and grain filter on. The repair runs on the whole scan first
    /// (#85), holding its mask at a bit per pixel plus the states of the marked pixels (#115).
    #[test]
    #[ignore = "allocates about 1.2 GB and writes 1 GB to the temp dir"]
    fn export_with_dust_repair_stays_near_the_scan_size() {
        export_with_dust(DustDetector::Classic, 25);
    }

    /// The same with Auto finding the dust (#174): it marks the compact mask directly, filters its
    /// bands a row at a time, and keeps its working planes in pages of their own that go back to the
    /// system when dropped (#186). What it still adds over Classic is its fixed working set (frame
    /// detection, the noise levels, a band's filters) and small buffers the allocator keeps, so it
    /// gets 35 % (it adds about 30 % at 80 Mpx, 19 % at 160 Mpx).
    #[test]
    #[ignore = "allocates about 1.2 GB and writes 1 GB to the temp dir"]
    fn export_with_auto_dust_stays_near_the_scan_size() {
        export_with_dust(DustDetector::Auto, 35);
    }

    /// Exports a full-width scan with specks under `detector`, asserting it adds less than `budget`
    /// percent of the scan to peak memory.
    fn export_with_dust(detector: DustDetector, budget: u64) {
        let lines: usize = std::env::var("FLEXDRUM_BIG_LINES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20_000);
        let w = 7992;
        let mut img = Image::new(w, lines);
        let mut seed = 1u32;
        for (i, v) in img.data.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *v = (6000 + (i / 3 % w) / 2 + (seed >> 24) as usize) as u16;
        }
        // A dark speck every 40 px each way, so the repair has dust to find and fill.
        for y in (20..lines - 20).step_by(40) {
            for x in (20..w - 20).step_by(40) {
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let i = ((y + dy) * w + x + dx) * 3;
                    img.data[i..i + 3].iter_mut().for_each(|v| *v /= 6);
                }
            }
        }
        let scan = (img.data.len() * 2) as u64;
        let mut setting = ImageSetting::new("Scan", ImageCorrection::positive());
        set_dust(
            &mut setting,
            &Dust {
                on: true,
                level: 50,
                grain: true,
                detector,
                fill: None,
            },
        );
        let doc = doc_with(img, setting);
        let before = max_rss();
        let p = temp("dust.tif");
        let _cleanup = Removed(p.clone());
        let opts = ExportOptions {
            compress: false,
            ..Default::default()
        };
        let t = std::time::Instant::now();
        doc.export_tiff_with(&p, 16, &opts).unwrap();
        let grew = max_rss().saturating_sub(before);
        println!(
            "scan {:.2} GB, export took {:.1} s and added {:.1} % to peak memory",
            scan as f64 / 1e9,
            t.elapsed().as_secs_f64(),
            grew as f64 * 100.0 / scan as f64
        );
        assert!(
            grew * 100 < scan * budget,
            "export grew peak memory by {grew} bytes"
        );
    }
}
