//! The worker pool's size never changes a result: a develop with each dust detector, an export
//! (developed in bands, written as TIFF), a resized and sharpened export, the downscale, a skew
//! and the focus map give the same output on a pool of one thread as on one of several.
//!
//! One test, because the pool's size is the whole process's.

use std::num::NonZeroUsize;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::{self, Dust, DustDetector, set_dust};
use flexdrum_imaging::document::{ExportOptions, ScanDocument, SourceInfo};
use flexdrum_imaging::export::{ExportSpec, OutputSharpening};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use flexdrum_imaging::sharpness::FocusMap;
use flexdrum_imaging::straighten;

/// A textured scan with dark specks and a scratch, so both dust detectors find something.
fn scan(w: usize, h: usize) -> Image {
    let mut img = Image::new(w, h);
    let mut seed = 7u32;
    for (i, v) in img.data.iter_mut().enumerate() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let (x, y) = (i / 3 % w, i / 3 / w);
        let edge = if (x / 64 + y / 64) % 2 == 0 { 2500 } else { 0 };
        *v = (5000 + x * 3 + edge + (seed >> 23) as usize) as u16;
    }
    for y in (12..h - 12).step_by(37) {
        for x in (12..w - 12).step_by(41) {
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = ((y + dy) * w + x + dx) * 3;
                img.data[i..i + 3].iter_mut().for_each(|v| *v /= 5);
            }
        }
    }
    for y in 100..400 {
        let i = (y * w + 300 + y / 20) * 3;
        img.data[i..i + 3].iter_mut().for_each(|v| *v /= 4);
    }
    img
}

fn setting(detector: DustDetector) -> ImageSetting {
    let mut s = ImageSetting::new("Scan", ImageCorrection::positive());
    set_dust(
        &mut s,
        &Dust {
            on: true,
            level: 50,
            grain: true,
            detector,
            fill: None,
        },
    );
    develop::set_skew(&mut s, 0.7);
    s
}

/// Everything the test compares, as raw samples and bytes.
fn outputs(img: &Image) -> Vec<Vec<u8>> {
    let u16s = |v: &[u16]| v.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>();
    let mut out = Vec::new();
    for detector in [DustDetector::Classic, DustDetector::Auto] {
        let d = develop::develop(img, &setting(detector), 2.0, 3200.0, true);
        out.push(u16s(&d.image.data));
        out.push(d.dust.map(|m| m.data).unwrap_or_default());
    }
    // An export: developed in bands and written as TIFF.
    let doc = ScanDocument::new(
        img.clone(),
        3200.0,
        setting(DustDetector::Auto),
        ScanMetadata {
            dpi: 3200.0,
            ..Default::default()
        },
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    );
    let path = std::env::temp_dir().join(format!("fd-pool-{}.tif", std::process::id()));
    doc.export_tiff_with(&path, 16, &ExportOptions::default())
        .unwrap();
    out.push(std::fs::read(&path).unwrap());
    // A resized, sharpened export: the bands resized and sharpened as they stream.
    let spec = ExportSpec {
        long_edge: Some(700),
        sharpening: OutputSharpening::ALL[3],
        ..ExportSpec::default()
    };
    doc.export(&path, &spec, &ExportOptions::default()).unwrap();
    out.push(std::fs::read(&path).unwrap());
    std::fs::remove_file(&path).ok();
    out.push(u16s(&img.downscale(400).data));
    out.push(u16s(&straighten::straighten(img, 1.3).data));
    let focus = FocusMap::measure(img);
    out.push(
        (0..focus.rows)
            .flat_map(|r| (0..focus.cols).map(move |c| (r, c)))
            .flat_map(|(r, c)| {
                let t = focus.tile(c, r);
                [t.sharpness.to_bits(), t.texture.to_bits()]
            })
            .flat_map(u32::to_le_bytes)
            .collect(),
    );
    out
}

#[test]
fn pool_size_does_not_change_results() {
    let img = scan(1200, 900);
    flexdrum_pool::configure(NonZeroUsize::new(1), false, |_| {});
    let one = outputs(&img);
    for n in [3, 8] {
        flexdrum_pool::configure(NonZeroUsize::new(n), false, |_| {});
        let many = outputs(&img);
        for (k, (a, b)) in one.iter().zip(&many).enumerate() {
            assert!(a == b, "output {k} differs between a pool of 1 and of {n}");
        }
    }
}
