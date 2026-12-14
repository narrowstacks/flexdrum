//! Writes a synthetic 3F (a colourful gradient, no real film) for trying Finder and Quick Look:
//! `cargo run -p flexdrum-quicklook --example synthetic_3f -- out.fff [width height]`

use fff_format::document::{SourceInfo, flexdrum_metadata};
use fff_format::settings::{ImageCorrection, ImageSetting};
use fff_format::{Flavor, Image, SaveOptions, ScanDocument};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .expect("usage: synthetic_3f out.fff [width height]");
    let w: usize = args.next().map_or(1600, |v| v.parse().unwrap());
    let h: usize = args.next().map_or(1200, |v| v.parse().unwrap());
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let ring = ((fx - 0.5).hypot((fy - 0.5) * 0.75) * 9.0).sin() * 0.5 + 0.5;
            let px =
                [fx, fy, 1.0 - fx * 0.7 - ring * 0.3].map(|v| (v.clamp(0.0, 1.0) * 16383.0) as u16);
            img.row_mut(y)[x * 3..x * 3 + 3].copy_from_slice(&px);
        }
    }
    let doc = ScanDocument::new(
        img,
        3200.0,
        ImageSetting::new("Scan", ImageCorrection::positive()),
        flexdrum_metadata(3200.0, "Flexdrum"),
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SYNTHETIC", "Flexdrum"),
    );
    let identity = |p: &Image, _: &ImageSetting, _: f32, _: f64| p.clone();
    doc.write_3f(
        path.as_ref(),
        Flavor::Flexdrum,
        SaveOptions::default(),
        &identity,
    )
    .unwrap();
}
