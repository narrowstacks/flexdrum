//! Dust detection on the owner's real scan, when `FLEXDRUM_REAL_3F` names it:
//!
//!   FLEXDRUM_REAL_3F=/path/to/scan.fff cargo test --release -p flexdrum-imaging --test dust -- --nocapture
//!
//! Prints how much each detector marks at full resolution (a central crop) and at the app's view
//! size, with timings. With `FLEXDRUM_DUST_OUT` naming a folder it also writes 100 % crops of the
//! render before and after each repair, and the masks, as PNGs.

use std::path::PathBuf;
use std::time::Instant;

use flexdrum_imaging::develop::{self, Dust, DustDetector};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::repair::Mask;

fn real_file() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("FLEXDRUM_REAL_3F")?);
    if p.is_file() {
        Some(p)
    } else {
        eprintln!("FLEXDRUM_REAL_3F does not name a file; skipping");
        None
    }
}

fn crop(img: &Image, x0: usize, y0: usize, w: usize, h: usize) -> Image {
    let mut out = Image::new(w, h);
    for y in 0..h {
        let src = &img.row(y0 + y)[x0 * 3..(x0 + w) * 3];
        out.row_mut(y).copy_from_slice(src);
    }
    out
}

fn png(path: &std::path::Path, img: &Image, mask: Option<&Mask>) {
    let mut buf = image::RgbImage::new(img.width as u32, img.height as u32);
    for (i, px) in buf.pixels_mut().enumerate() {
        let p = &img.data[i * 3..i * 3 + 3];
        px.0 = [0, 1, 2].map(|c| (p[c].min(16383) >> 6) as u8);
        if let Some(m) = mask
            && m.data[i] != 0
        {
            px.0 = if m.data[i] == 2 {
                [255, 255, 0]
            } else {
                [0, 255, 0]
            };
        }
    }
    buf.save(path).unwrap();
}

#[test]
fn real_scan_dust_detection() {
    let Some(path) = real_file() else { return };
    let out = std::env::var_os("FLEXDRUM_DUST_OUT").map(PathBuf::from);
    let doc = ScanDocument::open(&path).unwrap();
    let base = doc.current();
    println!(
        "{}: {}x{} at {:.0} dpi, ApplyDust {:?} DustLevel {:?}",
        path.display(),
        doc.image.width(),
        doc.image.height(),
        doc.dpi,
        base.correction.apply_dust,
        base.correction.dust_level
    );
    let side = 2048.min(doc.image.width()).min(doc.image.height());
    let (x0, y0) = (
        (doc.image.width() - side) / 2,
        (doc.image.height() - side) / 2,
    );
    let full = crop(&doc.image.load().unwrap(), x0, y0, side, side);
    let view = doc.image.load().unwrap().downscale(2400);
    let scale = view.width as f64 / doc.image.width() as f64;
    for detector in [DustDetector::Classic, DustDetector::Auto] {
        for level in [30, 50, 70] {
            let mut s = base.clone();
            develop::set_dust(
                &mut s,
                &Dust {
                    on: true,
                    level,
                    grain: false,
                    detector,
                    fill: None,
                },
            );
            for (name, img, dpi) in [
                ("full-res crop", &full, doc.dpi),
                ("view", &view, doc.dpi * scale),
            ] {
                let t = Instant::now();
                let m = develop::dust_mask(img, &s, dpi).unwrap();
                let n = m.marked();
                println!(
                    "{detector:?} level {level} {name} ({}x{} at {dpi:.0} dpi): {n} px marked ({:.3} %), {:.0} ms",
                    img.width,
                    img.height,
                    100.0 * n as f64 / (img.width * img.height) as f64,
                    t.elapsed().as_secs_f64() * 1000.0
                );
            }
            if let (Some(dir), 50) = (&out, level) {
                std::fs::create_dir_all(dir).unwrap();
                let tile = crop(&full, side / 2 - 300, side / 2 - 300, 600, 600);
                let plain = develop::develop(&tile, &base, doc.dark_std_dev(), doc.dpi, false);
                let fixed = develop::develop(&tile, &s, doc.dark_std_dev(), doc.dpi, false);
                png(&dir.join("before.png"), &plain.image, None);
                png(
                    &dir.join(format!("{detector:?}-after.png")),
                    &fixed.image,
                    None,
                );
                png(
                    &dir.join(format!("{detector:?}-mask.png")),
                    &plain.image,
                    fixed.dust.as_ref(),
                );
                let whole = develop::develop(&view, &s, doc.dark_std_dev(), doc.dpi * scale, false);
                png(
                    &dir.join(format!("{detector:?}-view-mask.png")),
                    &develop::develop(&view, &base, doc.dark_std_dev(), 0.0, false).image,
                    whole.dust.as_ref(),
                );
            }
        }
    }
}
