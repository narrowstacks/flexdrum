//! Deflate + predictor TIFF exports decode with an independent reader (the `tiff` crate) and our
//! own, and are smaller than the plain ones. 3F files stay uncompressed.

use std::path::PathBuf;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::document::{ExportOptions, Flavor, ScanDocument, SourceInfo, flexcolor16};
use flexdrum_imaging::icc::ColorOptions;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use flexdrum_imaging::tiff::{self, tag};
use flexdrum_imaging::workflow;

/// Flexdrum's export options without the output conversion, so pixels equal the render.
fn unconverted() -> ExportOptions {
    ExportOptions {
        color: Some(ColorOptions::unconverted()),
        ..ExportOptions::default()
    }
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-deflate-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

/// A smooth gradient with a little deterministic grain, like a film scan.
fn doc(w: usize, h: usize) -> ScanDocument {
    let mut img = Image::new(w, h);
    let mut seed = 12345u32;
    for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        for (c, v) in px.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let grain = (seed >> 28) as usize;
            *v = ((x * 12 + y * 5 + c * 700 + grain) % 16384) as u16;
        }
    }
    doc_from(img)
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
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    )
}

fn decode_with_tiff_crate(path: &PathBuf) -> (u32, u32, Vec<u16>, Vec<u8>) {
    use ::tiff::decoder::{Decoder, DecodingResult};
    let mut d = Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap())).unwrap();
    let (w, h) = d.dimensions().unwrap();
    match d.read_image().unwrap() {
        DecodingResult::U16(v) => (w, h, v, Vec::new()),
        DecodingResult::U8(v) => (w, h, Vec::new(), v),
        _ => panic!("unexpected sample type"),
    }
}

#[test]
fn rgb16_deflate_round_trips_and_shrinks() {
    let d = doc(213, 157); // odd sizes: partial last strip
    let (img, _) = d.render().unwrap();
    let plain = temp("p16.tif");
    let packed = temp("c16.tif");
    d.export_tiff_with(
        &plain,
        16,
        &ExportOptions {
            compress: false,
            ..unconverted()
        },
    )
    .unwrap();
    d.export_tiff_with(&packed, 16, &unconverted()).unwrap();
    let (sp, sc) = (
        std::fs::metadata(&plain).unwrap().len(),
        std::fs::metadata(&packed).unwrap().len(),
    );
    assert!(sc < sp, "compressed {sc} not smaller than plain {sp}");

    let want: Vec<u16> = img.data.iter().map(|&v| flexcolor16(v)).collect();
    let (w, h, got, _) = decode_with_tiff_crate(&packed);
    assert_eq!((w as usize, h as usize), (img.width, img.height));
    assert_eq!(got, want, "tiff crate decode");

    let mut t = tiff::TiffFile::open(&packed).unwrap();
    assert_eq!(t.ifds[0].uint(t.order, tag::COMPRESSION), Some(8));
    assert_eq!(t.ifds[0].uint(t.order, tag::PREDICTOR), Some(2));
    assert_eq!(t.read_pixels(0).unwrap().data, want, "own reader decode");
    let mut p = tiff::TiffFile::open(&plain).unwrap();
    assert_eq!(p.ifds[0].uint(p.order, tag::COMPRESSION), Some(1));
    assert_eq!(p.read_pixels(0).unwrap().data, want);
}

#[test]
fn predictor_wraps_correctly_for_16_bit_steps_across_byte_boundaries() {
    // Alternating extremes force 16-bit differences that borrow across the low byte, which a
    // byte-wise predictor would get wrong.
    let mut img = Image::new(64, 4);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = if (i / 3) % 2 == 0 { 0 } else { 16383 };
    }
    let d = doc_from(img);
    let c = temp("wrap-c.tif");
    d.export_tiff_with(&c, 16, &unconverted()).unwrap();
    let (_, _, got, _) = decode_with_tiff_crate(&c);
    let (rendered, _) = d.render().unwrap();
    let want: Vec<u16> = rendered.data.iter().map(|&v| flexcolor16(v)).collect();
    assert_eq!(got, want);
}

#[test]
fn gray_and_eight_bit_deflate_decode() {
    let mut d = doc(97, 61);
    *d.settings.current_mut().unwrap() =
        workflow::default_setting(flexdrum_imaging::develop::Film::BwPositive);
    let (img, gray) = d.render().unwrap();
    assert!(gray);
    for bits in [8u16, 16] {
        let p = temp(&format!("g{bits}.tif"));
        d.export_tiff_with(&p, bits, &unconverted()).unwrap();
        let (_, _, v16, v8) = decode_with_tiff_crate(&p);
        let want: Vec<u16> = img
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| {
                if bits == 8 {
                    ((c[0].min(16383) + 32) >> 6).min(255)
                } else {
                    flexcolor16(c[0])
                }
            })
            .collect();
        let got: Vec<u16> = if bits == 8 {
            v8.iter().map(|&b| u16::from(b)).collect()
        } else {
            v16
        };
        assert_eq!(got, want, "{bits}-bit gray");
        let mut own = tiff::TiffFile::open(&p).unwrap();
        assert_eq!(own.read_pixels(0).unwrap().data, want);
    }
}

#[test]
fn strict_flexcolor_files_and_exports_stay_uncompressed() {
    let d = doc(40, 30);
    let f = temp("strict.fff");
    d.save(&f, Flavor::FlexColor).unwrap();
    let t = tiff::TiffFile::open(&f).unwrap();
    for ifd in &t.ifds {
        assert_ne!(ifd.uint(t.order, tag::COMPRESSION), Some(8));
        assert!(ifd.get(tag::PREDICTOR).is_none());
    }
    let x = temp("strict.tif");
    d.export_tiff_with(&x, 16, &ExportOptions::flexcolor())
        .unwrap();
    let t = tiff::TiffFile::open(&x).unwrap();
    assert_eq!(t.ifds[0].uint(t.order, tag::COMPRESSION), Some(1));
    // The Flexdrum flavor 3F is uncompressed too: FlexColor must be able to open it.
    let g = temp("flexdrum.fff");
    d.save(&g, Flavor::Flexdrum).unwrap();
    let t = tiff::TiffFile::open(&g).unwrap();
    assert_eq!(t.ifds[0].uint(t.order, tag::COMPRESSION), Some(1));
}
