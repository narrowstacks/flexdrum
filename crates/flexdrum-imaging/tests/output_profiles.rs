//! Custom RGB and gray output profiles: converted to through Little CMS and embedded as the
//! file gives them, in every format that carries a profile.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::Film;
use flexdrum_imaging::document::{ExportOptions, ScanDocument, SourceInfo};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::icc::{self, ColorOptions, GrayOutput, InputProfile, OutputSpace};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use flexdrum_imaging::workflow;
use image::ImageDecoder;
use lcms2::{CIExyY, CIExyYTRIPLE, Profile, ToneCurve};

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-outprof-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn doc(film: Option<Film>) -> ScanDocument {
    let (w, h) = (48, 32);
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let p = [0.05 + 0.6 * u, 0.05 + 0.5 * v, 0.1 + 0.3 * (1.0 - u)];
            for (c, p) in p.iter().enumerate() {
                img.data[(y * w + x) * 3 + c] = (p * 16383.0) as u16;
            }
        }
    }
    let meta = ScanMetadata {
        dpi: 3200.0,
        scanner: Some("Flextight 848".into()),
        ..Default::default()
    };
    let setting = match film {
        Some(f) => workflow::default_setting(f),
        None => ImageSetting::new("Scan", ImageCorrection::positive()),
    };
    ScanDocument::new(
        img,
        3200.0,
        setting,
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    )
}

fn options(rgb: OutputSpace, gray: GrayOutput) -> ExportOptions {
    ExportOptions {
        color: Some(ColorOptions {
            rgb,
            gray,
            input: Some(Arc::new(InputProfile::approximate())),
        }),
        ..ExportOptions::default()
    }
}

/// A wide-gamut matrix profile with a 1.45 gamma that is none of Flexdrum's own.
fn wide_gamma_profile() -> Vec<u8> {
    let d50 = CIExyY {
        x: 0.3457,
        y: 0.3585,
        Y: 1.0,
    };
    let xy = |x, y| CIExyY { x, y, Y: 1.0 };
    let prim = CIExyYTRIPLE {
        Red: xy(0.7347, 0.2653),
        Green: xy(0.1596, 0.8404),
        Blue: xy(0.0366, 0.0001),
    };
    let c = ToneCurve::new(1.45);
    Profile::new_rgb(&d50, &prim, &[&c, &c, &c])
        .unwrap()
        .icc()
        .unwrap()
}

fn gray_profile(gamma: f64) -> Vec<u8> {
    let d50 = CIExyY {
        x: 0.3457,
        y: 0.3585,
        Y: 1.0,
    };
    Profile::new_gray(&d50, &ToneCurve::new(gamma))
        .unwrap()
        .icc()
        .unwrap()
}

fn write(name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir().join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn decode(path: &Path) -> (image::DynamicImage, Option<Vec<u8>>) {
    let mut dec = image::ImageReader::open(path)
        .unwrap()
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .unwrap();
    let icc = dec.icc_profile().unwrap();
    (image::DynamicImage::from_decoder(dec).unwrap(), icc)
}

fn tiff_icc(path: &Path) -> Vec<u8> {
    let t = flexdrum_imaging::tiff::TiffFile::open(path).unwrap();
    t.ifds[0]
        .get(flexdrum_imaging::tiff::tag::ICC_PROFILE)
        .unwrap()
        .bytes
        .to_vec()
}

fn spec(format: Format, bits: u16) -> ExportSpec {
    ExportSpec {
        format,
        bits,
        quality: 95,
        ..ExportSpec::default()
    }
}

#[test]
fn a_custom_rgb_profile_is_embedded_as_given_in_every_format() {
    let bytes = wide_gamma_profile();
    let file = write("wide.icc", &bytes);
    let space = OutputSpace::custom(&file).unwrap();
    assert_eq!(space.label(), "Custom profile");
    let o = options(space, GrayOutput::Gamma22);
    let d = doc(None);
    for (format, bits) in [
        (Format::Jpeg, 8),
        (Format::Png, 16),
        (Format::WebP, 8),
        (Format::Tiff, 16),
    ] {
        let p = dir().join(format!("wide.{}", format.extension()));
        d.export(&p, &spec(format, bits), &o).unwrap();
        let got = if format == Format::Tiff {
            Some(tiff_icc(&p))
        } else {
            decode(&p).1
        };
        assert_eq!(got.as_deref(), Some(&bytes[..]), "{format:?}");
    }
    // A resize in linear light goes through the profile's fitted curve and keeps it embedded.
    let p = dir().join("wide-small.tif");
    let small = ExportSpec {
        long_edge: Some(24),
        ..spec(Format::Tiff, 16)
    };
    d.export(&p, &small, &o).unwrap();
    assert_eq!(tiff_icc(&p), bytes);
}

#[test]
fn custom_rgb_pixels_are_the_same_colors_in_the_chosen_space() {
    let bytes = wide_gamma_profile();
    let file = write("wide2.icc", &bytes);
    let d = doc(None);
    let (a, b) = (dir().join("cmp-srgb.png"), dir().join("cmp-wide.png"));
    d.export(
        &a,
        &spec(Format::Png, 16),
        &options(OutputSpace::Srgb, GrayOutput::Gamma22),
    )
    .unwrap();
    d.export(
        &b,
        &spec(Format::Png, 16),
        &options(OutputSpace::custom(&file).unwrap(), GrayOutput::Gamma22),
    )
    .unwrap();
    let (ia, ib) = (decode(&a).0.into_rgb16(), decode(&b).0.into_rgb16());
    assert_ne!(ia.as_raw(), ib.as_raw(), "the pixels were converted");
    let norm = |im: &image::ImageBuffer<image::Rgb<u16>, Vec<u16>>| {
        im.pixels()
            .step_by(7)
            .map(|p| p.0.map(|v| f64::from(v) / 65535.0))
            .collect::<Vec<_>>()
    };
    let srgb = icc::output_profile(OutputSpace::Srgb).unwrap();
    let (la, lb) = (
        icc::lab(&srgb, &norm(&ia)).unwrap(),
        icc::lab(&bytes, &norm(&ib)).unwrap(),
    );
    let worst = la
        .iter()
        .zip(&lb)
        .map(|(x, y)| (0..3).map(|i| (x[i] - y[i]).powi(2)).sum::<f64>().sqrt())
        .fold(0.0, f64::max);
    assert!(worst < 0.5, "worst delta E {worst}");
}

#[test]
fn a_custom_gray_profile_is_embedded_and_converts_like_the_same_gamma() {
    let bytes = gray_profile(1.8);
    let file = write("gray18.icc", &bytes);
    let gray = GrayOutput::custom(&file).unwrap();
    let d = doc(Some(Film::BwPositive));
    let o = options(OutputSpace::AdobeRgb, gray);
    let builtin = options(OutputSpace::AdobeRgb, GrayOutput::Gamma18);
    for (format, bits) in [(Format::Png, 16), (Format::Jpeg, 8), (Format::Tiff, 16)] {
        let (p, q) = (
            dir().join(format!("g.{}", format.extension())),
            dir().join(format!("g18.{}", format.extension())),
        );
        d.export(&p, &spec(format, bits), &o).unwrap();
        d.export(&q, &spec(format, bits), &builtin).unwrap();
        if format == Format::Tiff {
            assert_eq!(tiff_icc(&p), bytes);
            continue;
        }
        let ((ia, icc_a), (ib, _)) = (decode(&p), decode(&q));
        assert_eq!(icc_a.as_deref(), Some(&bytes[..]), "{format:?}");
        assert!(matches!(
            ia.color(),
            image::ColorType::L8 | image::ColorType::L16
        ));
        // The same curve to within the 16-bit rounding of two profile builds.
        let (a, b) = (ia.into_luma16(), ib.into_luma16());
        let worst = a
            .as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap();
        assert!(
            worst <= 257,
            "{format:?}: worst difference {worst} of 65535"
        );
    }
}

#[test]
fn profiles_of_the_wrong_kind_are_refused() {
    let rgb = write("rgb-only.icc", &wide_gamma_profile());
    let gray = write("gray-only.icc", &gray_profile(2.2));
    let e = GrayOutput::custom(&rgb).unwrap_err().to_string();
    assert!(e.contains("not a gray profile"), "{e}");
    let e = OutputSpace::custom(&gray).unwrap_err().to_string();
    assert!(e.contains("not a RGB profile"), "{e}");
    let junk = write("junk.icc", b"not a profile at all");
    assert!(OutputSpace::custom(&junk).is_err());
}

#[test]
fn an_unloaded_custom_profile_fails_the_export_cleanly() {
    let d = doc(None);
    let p = dir().join("none.png");
    let o = options(OutputSpace::Custom(1), GrayOutput::Gamma22);
    let e = d.export(&p, &spec(Format::Png, 8), &o).unwrap_err();
    assert!(e.to_string().contains("not loaded"), "{e}");
}
