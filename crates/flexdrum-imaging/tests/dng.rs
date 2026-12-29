//! Linear DNG export: structure and pixels read back with our TIFF reader, then decoded by
//! independent raw readers when they are installed (LibRaw's `dcraw_emu`, and macOS's own RAW
//! engine through `sips`). Each external check skips when its tool is missing.
//!
//! The owner's real scan is exported too when `FLEXDRUM_REAL_3F` names it.

use std::path::{Path, PathBuf};
use std::process::Command;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::{self, EngineKind, Film};
use flexdrum_imaging::dng::{self, DngContent, DngOptions, LINEAR_RAW};
use flexdrum_imaging::document::{ScanDocument, SourceInfo};
use flexdrum_imaging::icc::{D50_XYZ, mul3};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::{ImageCorrection, ImageDescription, ImageSetting, ScanMetadata};
use flexdrum_imaging::tiff::{ByteOrder, Ifd, TiffFile, tag};
use flexdrum_imaging::workflow;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-dng-it-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn meta() -> ScanMetadata {
    ScanMetadata {
        dpi: 3200.0,
        scanner: Some("Imacon Flextight 848".into()),
        white_target: Some(17406.0),
        ..Default::default()
    }
}

/// Gray on the left (x < 40), red in the middle, a vertical gray ramp on the right.
fn positive_image() -> Image {
    let mut img = Image::new(120, 80);
    for y in 0..80 {
        for x in 0..120 {
            let px = match x {
                0..40 => [6000, 6000, 6000],
                40..80 => [9000, 2500, 2000],
                _ => [35 + y as u16 * 200; 3],
            };
            let i = (y * 120 + x) * 3;
            img.data[i..i + 3].copy_from_slice(&px);
        }
    }
    img
}

/// Orange film base (as fractions of the 0..16348 range above the pedestal).
const BASE: [f64; 3] = [0.80, 0.55, 0.30];

/// Density of a gray per unit of green density, as the 848 reads color negative film (fitted to
/// a real scan; see `gray_axis`).
const FILM_GRAY: [f64; 3] = [0.87, 1.0, 1.16];
/// The same density in every channel: neutral over the film base, as a raw converter sees it.
const EVEN_GRAY: [f64; 3] = [1.0; 3];

/// A color negative: clear film base in the top 8 rows, then densities rising to the
/// right, `gray` in proportion.
fn negative_image(gray: [f64; 3]) -> Image {
    let mut img = Image::new(100, 60);
    for y in 0..60 {
        for x in 0..100 {
            let d = if y < 8 {
                0.0
            } else {
                0.15 + 1.2 * x as f64 / 99.0
            };
            let i = (y * 100 + x) * 3;
            for c in 0..3 {
                img.data[i + c] =
                    (35.0 + BASE[c] * 16348.0 * 10f64.powf(-d * gray[c])).round() as u16;
            }
        }
    }
    img
}

fn doc(img: Image, setting: ImageSetting) -> ScanDocument {
    ScanDocument::new(
        img,
        3200.0,
        setting,
        meta(),
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
    )
}

fn turned_positive() -> (ScanDocument, ImageSetting) {
    let mut s = ImageSetting::new("Slide", ImageCorrection::positive());
    s.description = Some(ImageDescription {
        rotation: Some(1),
        mirror: Some(true),
        ..Default::default()
    });
    (doc(positive_image(), s.clone()), s)
}

fn negative_doc(gray: [f64; 3]) -> ScanDocument {
    let img = negative_image(gray);
    let s = develop::fit(
        workflow::default_setting(Film::ColorNegative),
        EngineKind::Print,
        &img,
        false,
    )
    .unwrap();
    doc(img, s)
}

const O: ByteOrder = ByteOrder::Little;

fn rationals(ifd: &Ifd, t: u16) -> Vec<f64> {
    let e = ifd.get(t).unwrap_or_else(|| panic!("tag {t:#06x} missing"));
    e.bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| {
            let (n, d) = (O.read_u32(&b[..4]), O.read_u32(&b[4..]));
            if e.ty == flexdrum_imaging::tiff::ty::SRATIONAL {
                f64::from(n as i32) / f64::from(d as i32)
            } else {
                f64::from(n) / f64::from(d)
            }
        })
        .collect()
}

fn matrix(ifd: &Ifd, t: u16) -> [[f64; 3]; 3] {
    let v = rationals(ifd, t);
    std::array::from_fn(|r| std::array::from_fn(|c| v[r * 3 + c]))
}

/// The DNG's main IFD, its raw sub IFD and the raw pixels.
fn read(path: &Path) -> (Ifd, Ifd, Vec<u16>, (usize, usize)) {
    let mut t = TiffFile::open(path).unwrap();
    assert_eq!(t.ifds.len(), 1, "one chained IFD (the preview)");
    let subs = t.sub_ifds(0).unwrap();
    assert_eq!(subs.len(), 1, "one raw sub IFD");
    let px = t.read_ifd_pixels(&subs[0]).unwrap();
    assert_eq!((px.samples, px.bits), (3, 16));
    (
        t.ifds[0].clone(),
        subs[0].clone(),
        px.data,
        (px.width, px.height),
    )
}

#[test]
fn scan_dng_structure_and_pixels() {
    let (d, s) = turned_positive();
    let path = temp("slide.dng");
    let r = d.export_dng(&path, &DngOptions::default()).unwrap();
    assert_eq!(r.content, DngContent::Scan);
    assert_eq!((r.black_level, r.white_level), (35, 16383));
    assert_eq!(
        r.baseline_exposure, 0.0,
        "FlexColor's target has no headroom"
    );

    let (ifd0, raw, data, size) = read(&path);
    // IFD0: preview plus camera tags.
    assert_eq!(ifd0.uint(O, tag::NEW_SUBFILE_TYPE), Some(1));
    assert_eq!(ifd0.uint(O, tag::PHOTOMETRIC), Some(2));
    assert_eq!(ifd0.uint(O, tag::BITS_PER_SAMPLE), Some(8));
    assert_eq!(ifd0.get(dng::tag::DNG_VERSION).unwrap().bytes, [1, 4, 0, 0]);
    assert_eq!(
        ifd0.get(dng::tag::UNIQUE_CAMERA_MODEL).unwrap().bytes,
        b"Hasselblad Flextight 848\0"
    );
    assert_eq!(ifd0.get(tag::MODEL).unwrap().bytes, b"Flextight 848\0");
    assert_eq!(ifd0.uint(O, dng::tag::CALIBRATION_ILLUMINANT_1), Some(23));
    assert_eq!(rationals(&ifd0, dng::tag::AS_SHOT_NEUTRAL), [1.0; 3]);
    // ColorMatrix1 takes D50 white to the camera neutral; ForwardMatrix1 takes it back.
    let cm = matrix(&ifd0, dng::tag::COLOR_MATRIX_1);
    let fm = matrix(&ifd0, dng::tag::FORWARD_MATRIX_1);
    for v in mul3(&cm, D50_XYZ) {
        assert!((v - 1.0).abs() < 2e-3, "{cm:?}");
    }
    for (v, w) in mul3(&fm, [1.0; 3]).iter().zip(D50_XYZ) {
        assert!((v - w).abs() < 2e-3, "{fm:?}");
    }
    // Raw IFD: LinearRaw, levels, resolution, oriented pixels unchanged.
    assert_eq!(raw.uint(O, tag::NEW_SUBFILE_TYPE), Some(0));
    assert_eq!(raw.uint(O, tag::PHOTOMETRIC), Some(u32::from(LINEAR_RAW)));
    assert_eq!(raw.uints(O, dng::tag::BLACK_LEVEL), Some(vec![35; 3]));
    assert_eq!(raw.uints(O, dng::tag::WHITE_LEVEL), Some(vec![16383; 3]));
    assert_eq!(raw.rational(O, tag::X_RESOLUTION), Some(3200.0));
    let oriented = develop::orient_image((*d.image.load().unwrap()).clone(), &s, d.scan_size());
    assert_eq!(size, (80, 120), "turned a quarter");
    assert_eq!(data, oriented.data);
    std::fs::remove_file(&path).ok();
}

#[test]
fn raw_negative_neutral_is_the_film_base() {
    let d = negative_doc(EVEN_GRAY);
    let path = temp("negative.dng");
    let r = d.export_dng(&path, &DngOptions::default()).unwrap();
    let (ifd0, _, data, _) = read(&path);
    let n = rationals(&ifd0, dng::tag::AS_SHOT_NEUTRAL);
    for c in 0..3 {
        assert!((n[c] - BASE[c] / BASE[0]).abs() < 0.01, "{n:?}");
        assert!((r.as_shot_neutral[c] - n[c]).abs() < 1e-5);
    }
    // The negative itself, unchanged.
    assert_eq!(data, d.image.load().unwrap().data);
    std::fs::remove_file(&path).ok();
}

#[test]
fn linear_positive_of_a_negative() {
    let d = negative_doc(FILM_GRAY);
    let path = temp("positive.dng");
    let r = d
        .export_dng(
            &path,
            &DngOptions {
                content: DngContent::LinearPositive,
                ..DngOptions::default()
            },
        )
        .unwrap();
    assert_eq!(r.content, DngContent::LinearPositive);
    assert!(r.notes.is_empty(), "{:?}", r.notes);
    let (ifd0, raw, data, (w, _)) = read(&path);
    assert_eq!(raw.uints(O, dng::tag::BLACK_LEVEL), Some(vec![0; 3]));
    assert_eq!(raw.uints(O, dng::tag::WHITE_LEVEL), Some(vec![65535; 3]));
    assert_eq!(rationals(&ifd0, dng::tag::BASELINE_EXPOSURE), [1.0]);
    let row = 30;
    let px = |x: usize| -> [u16; 3] {
        let i = (row * w + x) * 3;
        [data[i], data[i + 1], data[i + 2]]
    };
    // Neutral densities stay neutral, denser negative is brighter, nothing clips.
    let mut last = 0;
    for x in (5..95).step_by(10) {
        let p = px(x);
        let (lo, hi) = (*p.iter().min().unwrap(), *p.iter().max().unwrap());
        // Within 0.1 stop: the fit's per-channel percentiles differ by a few levels.
        assert!(f64::from(hi - lo) <= 0.07 * f64::from(hi), "x {x}: {p:?}");
        assert!(p[1] > last, "x {x}: {p:?}");
        assert!(hi < 65535);
        last = p[1];
    }
    // Scene-linear: equal density steps are equal ratios.
    let (a, b, c) = (px(20)[1] as f64, px(50)[1] as f64, px(80)[1] as f64);
    assert!(((b / a).ln() - (c / b).ln()).abs() < 0.05, "{a} {b} {c}");
    std::fs::remove_file(&path).ok();
}

#[test]
fn linear_positive_of_a_slide_is_the_scan() {
    let (d, _) = turned_positive();
    let path = temp("slide-positive.dng");
    let r = d
        .export_dng(
            &path,
            &DngOptions {
                content: DngContent::LinearPositive,
                ..DngOptions::default()
            },
        )
        .unwrap();
    assert_eq!(r.content, DngContent::Scan);
    assert!(
        r.notes.iter().any(|n| n.contains("positive film")),
        "{:?}",
        r.notes
    );
    std::fs::remove_file(&path).ok();
}

/// RGB samples (8-bit widened to 16) of a TIFF written by another program.
fn decode_tiff(path: &Path) -> (usize, usize, Vec<u16>) {
    let mut dec = tiff::decoder::Decoder::new(std::fs::File::open(path).unwrap()).unwrap();
    let (w, h) = dec.dimensions().unwrap();
    let samples = match dec.colortype().unwrap() {
        tiff::ColorType::RGB(_) => 3,
        tiff::ColorType::RGBA(_) => 4,
        other => panic!("unexpected {other:?}"),
    };
    let v: Vec<u16> = match dec.read_image().unwrap() {
        tiff::decoder::DecodingResult::U16(v) => v,
        tiff::decoder::DecodingResult::U8(v) => v.iter().map(|b| u16::from(*b) * 257).collect(),
        _ => panic!("not 8 or 16-bit"),
    };
    let rgb = v
        .chunks_exact(samples)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    (w as usize, h as usize, rgb)
}

/// Runs a tool; `None` when it is not installed.
fn run(tool: &str, args: &[&str]) -> Option<()> {
    let out = Command::new(tool).args(args).output().ok()?;
    assert!(
        out.status.success(),
        "{tool} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(())
}

fn mean(data: &[u16], w: usize, x0: usize, y0: usize, n: usize) -> [f64; 3] {
    let mut acc = [0.0; 3];
    for y in y0..y0 + n {
        for x in x0..x0 + n {
            for c in 0..3 {
                acc[c] += f64::from(data[(y * w + x) * 3 + c]);
            }
        }
    }
    acc.map(|v| v / (n * n) as f64)
}

fn assert_neutral(p: [f64; 3], tol: f64, what: &str) {
    let g = p[1].max(1.0);
    assert!(
        (p[0] - g).abs() <= tol * g && (p[2] - g).abs() <= tol * g,
        "{what} not neutral: {p:?}"
    );
}

/// LibRaw reads the levels, size and white balance: linear output in the camera's own colors
/// equals `(v - 35) / (16383 - 35)` of full scale, and gray stays gray in sRGB.
#[test]
fn libraw_decodes_the_dng() {
    let (d, _) = turned_positive();
    let path = temp("libraw.dng");
    d.export_dng(&path, &DngOptions::default()).unwrap();
    let raw_out = temp("libraw-raw.tiff");
    // `-c 0`: LibRaw otherwise rescales to the brightest sample when it is near WhiteLevel.
    let args = ["-4", "-c", "0", "-w", "-o", "0", "-T", "-Z"];
    let mut a: Vec<&str> = args.to_vec();
    a.extend([raw_out.to_str().unwrap(), path.to_str().unwrap()]);
    if run("dcraw_emu", &a).is_none() {
        eprintln!("skipped: dcraw_emu (LibRaw) not installed");
        return;
    }
    let (w, h, px) = decode_tiff(&raw_out);
    assert_eq!((w, h), (80, 120));
    let (_, _, ours, _) = read(&path);
    // Linear in `v - 35`, and WhiteLevel is full scale. LibRaw scales by 65535 / WhiteLevel
    // rather than 65535 / (WhiteLevel - BlackLevel), 0.2 % apart.
    let (sum_got, sum_v) = px.iter().zip(&ours).fold((0.0, 0.0), |(a, b), (g, v)| {
        (a + f64::from(*g), b + (f64::from(*v) - 35.0))
    });
    let k = sum_got / sum_v;
    assert!((k / (65535.0 / 16348.0) - 1.0).abs() < 0.005, "scale {k}");
    let worst = px
        .iter()
        .zip(&ours)
        .map(|(g, v)| (f64::from(*g) - k * (f64::from(*v) - 35.0)).abs())
        .fold(0.0, f64::max);
    assert!(worst <= 3.0, "LibRaw linear values off by {worst}");

    // sRGB: the gray patch (film x < 40, a mirrored quarter turn puts it at the bottom) is gray.
    let srgb_out = temp("libraw-srgb.tiff");
    run(
        "dcraw_emu",
        &[
            "-4",
            "-w",
            "-o",
            "1",
            "-T",
            "-Z",
            srgb_out.to_str().unwrap(),
            path.to_str().unwrap(),
        ],
    );
    let (w, _, px) = decode_tiff(&srgb_out);
    assert_neutral(mean(&px, w, 20, 100, 10), 0.02, "LibRaw sRGB gray");
    let red = mean(&px, w, 20, 60, 10);
    assert!(red[0] > 2.0 * red[1] && red[0] > 2.0 * red[2], "{red:?}");
    for p in [path, raw_out, srgb_out] {
        std::fs::remove_file(p).ok();
    }
}

/// macOS's RAW engine (Core Image, through `sips`) renders the DNG at full size, gray as gray,
/// and the raw negative's film base as gray.
#[test]
fn macos_raw_engine_renders_the_dng() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let (d, _) = turned_positive();
    let path = temp("apple.dng");
    d.export_dng(&path, &DngOptions::default()).unwrap();
    let out = temp("apple.tiff");
    let sips = |src: &Path, dst: &Path| {
        run(
            "sips",
            &[
                "-s",
                "format",
                "tiff",
                src.to_str().unwrap(),
                "--out",
                dst.to_str().unwrap(),
            ],
        )
    };
    if sips(&path, &out).is_none() {
        eprintln!("skipped: sips not available");
        return;
    }
    let (w, h, px) = decode_tiff(&out);
    assert_eq!((w, h), (80, 120), "full size, oriented");
    assert_neutral(mean(&px, w, 20, 100, 10), 0.03, "Apple gray");
    let red = mean(&px, w, 20, 60, 10);
    assert!(red[0] > 1.5 * red[1] && red[0] > 1.5 * red[2], "{red:?}");

    let neg = negative_doc(EVEN_GRAY);
    neg.export_dng(&path, &DngOptions::default()).unwrap();
    sips(&path, &out);
    let (w, _, px) = decode_tiff(&out);
    assert_neutral(mean(&px, w, 40, 1, 5), 0.03, "Apple film base");
    assert_neutral(mean(&px, w, 40, 30, 5), 0.03, "Apple neutral density");
    for p in [path, out] {
        std::fs::remove_file(p).ok();
    }
}

/// The owner's real scan, when `FLEXDRUM_REAL_3F` names it: the DNG holds the oriented scan
/// unchanged and LibRaw decodes it at full size.
#[test]
fn real_scan_exports() {
    let Some(p) = std::env::var_os("FLEXDRUM_REAL_3F").map(PathBuf::from) else {
        return;
    };
    if !p.is_file() {
        eprintln!("FLEXDRUM_REAL_3F does not name a file; skipping");
        return;
    }
    let d = workflow::open_scan_file(&p).unwrap();
    let path = temp("real.dng");
    let r = d.export_dng(&path, &DngOptions::default()).unwrap();
    eprintln!("{r:?}");
    let (_, _, data, size) = read(&path);
    assert_eq!(size, (r.width, r.height));
    let oriented = develop::orient_image(
        (*d.image.load().unwrap()).clone(),
        &d.current(),
        d.scan_size(),
    );
    assert!(data == oriented.data, "raw pixels differ from the scan");
    drop(data);
    let half = temp("real-half.tiff");
    if run(
        "dcraw_emu",
        &[
            "-h",
            "-w",
            "-T",
            "-Z",
            half.to_str().unwrap(),
            path.to_str().unwrap(),
        ],
    )
    .is_some()
    {
        assert!(half.is_file());
    }
    std::fs::remove_file(&path).ok();
    std::fs::remove_file(&half).ok();
}

/// A linear TIFF holds the DNG's raw content: the linear positive with the same samples (tagged
/// with a linear sRGB profile), or the negative as scanned (untagged), and an export spec with
/// `linear` writes it whatever its size choices.
#[test]
fn linear_tiff_holds_the_dngs_raw_content() {
    use flexdrum_imaging::document::ExportOptions;
    use flexdrum_imaging::export::{ExportSpec, Format};
    let d = negative_doc(EVEN_GRAY);
    let opts = DngOptions {
        content: DngContent::LinearPositive,
        ..DngOptions::default()
    };
    let dng_path = temp("lin.dng");
    d.export_dng(&dng_path, &opts).unwrap();
    let (_, _, dng_px, (w, h)) = read(&dng_path);
    let tif = temp("lin-positive.tif");
    let notes = dng::export_linear_tiff(&d, &tif, &opts).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let mut t = TiffFile::open(&tif).unwrap();
    let px = t.read_ifd_pixels(&t.ifds[0].clone()).unwrap();
    assert_eq!((px.width, px.height, px.samples, px.bits), (w, h, 3, 16));
    assert_eq!(px.data, dng_px, "the TIFF holds the DNG's raw samples");
    assert!(
        t.ifds[0].get(tag::ICC_PROFILE).is_some(),
        "tagged linear sRGB"
    );

    // The negative as scanned: what `export_linear_tiff` of the document writes, untagged.
    let neg = temp("lin-negative.tif");
    let spec = ExportSpec {
        format: Format::Tiff,
        linear: true,
        dng_content: DngContent::Scan,
        long_edge: Some(10),
        ..ExportSpec::default()
    };
    let written = d.export(&neg, &spec, &ExportOptions::default()).unwrap();
    assert_eq!(written.bits, 16);
    let plain = temp("plain-linear.tif");
    d.export_linear_tiff(&plain).unwrap();
    let mut a = TiffFile::open(&neg).unwrap();
    let mut b = TiffFile::open(&plain).unwrap();
    let (pa, pb) = (
        a.read_ifd_pixels(&a.ifds[0].clone()).unwrap(),
        b.read_ifd_pixels(&b.ifds[0].clone()).unwrap(),
    );
    assert_eq!((pa.width, pa.height), (w, h), "never resized");
    assert_eq!(pa.data, pb.data);
    assert!(a.ifds[0].get(tag::ICC_PROFILE).is_none());
    for p in [dng_path, tif, neg, plain] {
        std::fs::remove_file(p).ok();
    }
}
