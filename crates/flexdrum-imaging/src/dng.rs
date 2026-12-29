//! Linear DNG export (docs/roadmap/dng-output.md): the scan as raw data for raw editors
//! (Lightroom, Capture One, darktable, RawTherapee), which then apply their own tone and color.
//!
//! Layout (DNG 1.4, readable by DNG 1.1 readers): IFD0 is an 8-bit sRGB preview of at most
//! 1024 px (NewSubFileType 1) carrying the camera tags; one SubIFD holds the full-resolution
//! image as LinearRaw (PhotometricInterpretation 34892), three 16-bit samples per pixel,
//! uncompressed strips of about 1 MB, oriented like the TIFF exports.
//!
//! Two contents:
//! * [`DngContent::Scan`]: the calibrated linear scan as it is. For slides that is a positive;
//!   for negatives a raw negative that the editor (or a plugin such as Negative Lab Pro) inverts.
//!   BlackLevel is the calibration pedestal (35) and WhiteLevel the 14-bit clip (16383), so the
//!   samples are written unscaled. Color matrices come from the scanner profile.
//! * [`DngContent::LinearPositive`]: negatives only. The Flat/Print engine's density
//!   normalization turned back into scene-linear light ([`NegativeParams::linear_positive`]),
//!   before any print curve, in the engines' sRGB working space.
//!
//! White level and highlight headroom: FlexColor's calibration puts open light at 17406 on the
//! 0..16383 scale, so clear film clips and the data has no headroom above it. WhiteLevel is the
//! clip (16383) either way. Once highlight-headroom calibration puts open light below the clip
//! (the scan's `WhiteTarget`), BaselineExposure lifts the render by `log2((16383 - 35) / target)`
//! so clear film still renders white by default while the headroom stays recoverable. Today the
//! target is above the clip and BaselineExposure is 0.
//!
//! DNG has no BigTIFF form that raw readers accept, so scans whose DNG would pass 4 GiB are
//! refused (the 848's largest scans are about 2.6 GB).

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use crate::ScanDocumentExt;
use crate::density::{PEDESTAL, WHITE_TARGET};
use crate::develop::{self, Film, GrayMix};
use crate::document::{SOFTWARE, ScanDocument};
use crate::helpers::GRAY_FLEXCOLOR_WEIGHTS;
use crate::icc::{self, InputProfile, LinearMatrix, SRGB_TO_XYZ_D50};
use crate::image::Image;
use crate::metadata::{self, ExportMeta};
use crate::negative::{NegOutput, NegativeParams};
use crate::provenance::ProfileUsed;
use crate::tiff::{self, ByteOrder, Entry, IfdSpec, TiffKind, ty};
use crate::{Error, Result};

/// DNG tags (DNG specification 1.4).
pub mod tag {
    pub const DNG_VERSION: u16 = 0xC612;
    pub const DNG_BACKWARD_VERSION: u16 = 0xC613;
    pub const UNIQUE_CAMERA_MODEL: u16 = 0xC614;
    pub const BLACK_LEVEL_REPEAT_DIM: u16 = 0xC619;
    pub const BLACK_LEVEL: u16 = 0xC61A;
    pub const WHITE_LEVEL: u16 = 0xC61D;
    pub const COLOR_MATRIX_1: u16 = 0xC621;
    pub const AS_SHOT_NEUTRAL: u16 = 0xC628;
    pub const BASELINE_EXPOSURE: u16 = 0xC62A;
    pub const CALIBRATION_ILLUMINANT_1: u16 = 0xC65A;
    pub const PROFILE_NAME: u16 = 0xC6F8;
    pub const FORWARD_MATRIX_1: u16 = 0xC714;
    pub const PREVIEW_COLOR_SPACE: u16 = 0xC71A;
}

/// PhotometricInterpretation LinearRaw.
pub const LINEAR_RAW: u16 = 34892;
/// CalibrationIlluminant D50 (EXIF LightSource 23).
const D50_ILLUMINANT: u16 = 23;
/// Long side of the embedded preview.
const PREVIEW_SIDE: usize = 1024;
/// 14-bit clip of the calibrated scan.
const CLIP: u16 = 16383;
/// Linear positive: scene white (the densest negative areas) lands one stop below full scale,
/// and BaselineExposure +1 renders it at white. The stop above keeps highlights unclipped.
const POSITIVE_WHITE: f32 = 32767.5;

/// What the DNG holds.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum DngContent {
    /// The linear scan as calibrated: a positive for slides, a raw negative for negatives.
    #[default]
    Scan,
    /// Negatives: the Flat/Print engine's scene-linear positive, before its output curve.
    LinearPositive,
}

/// Choices for [`export`].
#[derive(Clone, Debug, Default)]
pub struct DngOptions {
    pub content: DngContent,
    /// Scanner profile for the color matrices of [`DngContent::Scan`]; `None` uses
    /// [`InputProfile::default_848`].
    pub input: Option<Arc<InputProfile>>,
    /// Write the roll's GPS coordinates (opt-in).
    pub gps: bool,
    /// Default byline, copyright and keywords.
    pub credit: metadata::Credit,
}

/// What an export wrote, for the CLI and logs.
#[derive(Clone, Debug, PartialEq)]
pub struct DngReport {
    pub content: DngContent,
    pub width: usize,
    pub height: usize,
    pub black_level: u32,
    pub white_level: u32,
    pub baseline_exposure: f64,
    pub as_shot_neutral: [f64; 3],
    /// Camera RGB (white balanced) to XYZ D50: the ForwardMatrix1.
    pub forward_matrix: [[f64; 3]; 3],
    /// The DNG's ProfileName: where the matrices came from.
    pub profile_name: String,
    /// Something the user should know (content changed, approximate profile).
    pub notes: Vec<String>,
}

/// How the full-resolution samples are made from the linear scan.
enum Samples {
    /// Unchanged 14-bit values.
    Scan,
    /// Per-channel 14-bit to 16-bit tables, then an optional gray mix.
    Positive {
        luts: Box<[Vec<f32>; 3]>,
        gray: Option<[f32; 3]>,
    },
}

impl Samples {
    fn map(&self, px: &[u16], out: &mut [u16]) {
        match self {
            Samples::Scan => out.copy_from_slice(px),
            Samples::Positive { luts, gray } => {
                let v: [f32; 3] = std::array::from_fn(|c| luts[c][usize::from(px[c].min(CLIP))]);
                let q = |x: f32| x.round().clamp(0.0, 65535.0) as u16;
                match gray {
                    Some(w) => out.fill(q(w[0] * v[0] + w[1] * v[1] + w[2] * v[2])),
                    None => {
                        for c in 0..3 {
                            out[c] = q(v[c]);
                        }
                    }
                }
            }
        }
    }

    fn image(&self, img: &Image) -> Image {
        let mut out = Image::new(img.width, img.height);
        for (s, d) in img
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(out.data.as_chunks_mut::<3>().0)
        {
            self.map(s, d);
        }
        out
    }
}

/// Everything about the DNG's color and levels, decided before writing.
struct Plan {
    content: DngContent,
    samples: Samples,
    black: u32,
    white: u32,
    baseline_exposure: f64,
    neutral: [f64; 3],
    forward: [[f64; 3]; 3],
    profile_name: String,
    notes: Vec<String>,
    /// The scanner profile the color matrices come from.
    input: Option<ProfileUsed>,
}

fn gray_weights(mix: GrayMix) -> [f32; 3] {
    match mix {
        GrayMix::Luminance => GRAY_FLEXCOLOR_WEIGHTS.map(|w| w as f32),
        GrayMix::Red => [1.0, 0.0, 0.0],
        GrayMix::Green => [0.0, 1.0, 0.0],
        GrayMix::Blue => [0.0, 0.0, 1.0],
    }
}

/// Fitted or stored negative parameters for a setting (fitted Flat when the setting has none).
fn negative_params(doc: &ScanDocument) -> Result<NegativeParams> {
    if let Some(p) = develop::negative_params(&doc.current()) {
        return Ok(p);
    }
    let preview = doc.image.load()?.downscale(1024);
    Ok(NegativeParams::analyze(
        &preview,
        None,
        NegOutput::Flat,
        0.1,
    ))
}

/// The open-light level of the scan on the 0..16383 scale.
fn white_target(doc: &ScanDocument) -> f64 {
    doc.settings
        .metadata
        .as_ref()
        .and_then(|m| m.white_target)
        .filter(|t| *t > 0.0)
        .unwrap_or(f64::from(WHITE_TARGET))
}

/// BaselineExposure for a scan whose open light sits at `target`: lift it to white when it is
/// below the clip (headroom calibration), nothing when it is at or above (FlexColor's 17406).
pub fn baseline_exposure(target: f64) -> f64 {
    let range = f64::from(CLIP) - f64::from(PEDESTAL);
    if target > 0.0 && target < range {
        (range / target).log2()
    } else {
        0.0
    }
}

fn plan(doc: &ScanDocument, opts: &DngOptions) -> Result<Plan> {
    let setting = doc.current();
    let film = develop::film(&setting);
    let mut notes = Vec::new();
    let mut content = opts.content;
    if content == DngContent::LinearPositive && film.is_positive() {
        notes.push("positive film: the scan already is a linear positive; wrote the scan".into());
        content = DngContent::Scan;
    }
    Ok(match content {
        DngContent::Scan => {
            let input = opts.input.clone().unwrap_or_else(InputProfile::default_848);
            let LinearMatrix {
                to_xyz,
                fitted,
                mean_delta_e,
            } = input.linear_matrix()?;
            let profile_name = if fitted {
                format!("Flexdrum matrix from {}", input.name())
            } else {
                notes.push(format!(
                    "no scanner profile found; color matrices use {}",
                    input.name()
                ));
                "Flexdrum approximate (sRGB primaries)".into()
            };
            if fitted {
                log::info!(
                    "DNG matrix from {}: mean Delta E {mean_delta_e:.1}",
                    input.name()
                );
            }
            // Negatives: the film base is the neutral, so the orange mask renders gray, the first
            // step of every inversion workflow.
            let neutral = match film {
                Film::ColorNegative | Film::BwNegative => {
                    let base = negative_params(doc)?.base;
                    let open = base
                        .map(|b| (f64::from(b) * f64::from(CLIP) - f64::from(PEDESTAL)).max(1.0));
                    let max = open.iter().copied().fold(0.0, f64::max);
                    open.map(|v| v / max)
                }
                Film::Positive | Film::BwPositive => [1.0; 3],
            };
            Plan {
                content,
                samples: Samples::Scan,
                black: PEDESTAL as u32,
                white: u32::from(CLIP),
                baseline_exposure: baseline_exposure(white_target(doc)),
                neutral,
                forward: to_xyz,
                profile_name,
                notes,
                input: Some(input.used()),
            }
        }
        DngContent::LinearPositive => {
            let params = negative_params(doc)?;
            if develop::negative_params(&setting).is_none() {
                notes.push(
                    "the setting uses the classic engine; fitted Flat negative parameters".into(),
                );
            }
            let stops = params.scene_stops();
            let luts = Box::new(std::array::from_fn(|c| {
                (0..=CLIP)
                    .map(|v| params.linear_positive(v, c, stops) * POSITIVE_WHITE)
                    .collect()
            }));
            let gray = film
                .is_gray()
                .then(|| gray_weights(develop::gray_mix(&setting)));
            Plan {
                content,
                samples: Samples::Positive { luts, gray },
                black: 0,
                white: 65535,
                baseline_exposure: (65535.0 / f64::from(POSITIVE_WHITE)).log2(),
                neutral: [1.0; 3],
                forward: SRGB_TO_XYZ_D50,
                profile_name: "Flexdrum linear positive (sRGB primaries)".into(),
                notes,
                input: None,
            }
        }
    })
}

/// The raw content of a DNG written as a plain linear 16-bit RGB TIFF, oriented, for tools that
/// take TIFF rather than raw files. [`DngContent::Scan`] is the scan as it is (14-bit samples
/// scaled to 16 bits, untagged, as [`ScanDocumentExt::export_linear_tiff`] writes it): a negative
/// stays a negative. [`DngContent::LinearPositive`] is a negative's linear positive, tagged with a
/// linear sRGB profile. Returns notes for the log.
pub fn export_linear_tiff(
    doc: &ScanDocument,
    path: &Path,
    opts: &DngOptions,
) -> Result<Vec<String>> {
    let p = plan(doc, opts)?;
    if p.content == DngContent::Scan {
        doc.export_linear_tiff(path)?;
        return Ok(p.notes);
    }
    let setting = doc.current();
    let size = develop::oriented_size(doc.scan_size(), &setting);
    let icc = icc::linear_srgb_icc()?;
    let json = crate::document::provenance_json(doc, None);
    let plain = crate::document::PlainTiff {
        dpi: doc.dpi,
        enc16: |v| v,
        description: json.as_deref(),
        icc: Some(&icc),
        opts: crate::document::ExportOptions {
            color: None,
            ..Default::default()
        },
        meta: None,
    };
    let (image, dpi) = (doc.image.load()?, doc.dpi);
    let samples = p.samples;
    let bands = Box::new(move |sink: &mut develop::BandSink<'_>| {
        develop::orient_bands(&image, &setting, dpi, &mut |band: &Image| {
            sink(&samples.image(band))
        })
    });
    crate::document::write_plain_with(path, size, false, 16, &plain, bands)?;
    Ok(p.notes)
}

/// 3x3 inverse (the matrices here are well conditioned).
fn invert(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let c = |r: usize, k: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        m[r1][k1] * m[r2][k2] - m[r1][k2] * m[r2][k1]
    };
    let det = m[0][0] * c(0, 0) + m[0][1] * c(0, 1) + m[0][2] * c(0, 2);
    std::array::from_fn(|r| std::array::from_fn(|k| c(k, r) / det))
}

fn srational(v: f64) -> (i32, i32) {
    ((v * 10000.0).round() as i32, 10000)
}

fn rational(v: f64) -> (u32, u32) {
    ((v.max(0.0) * 1_000_000.0).round() as u32, 1_000_000)
}

fn matrix_entry(o: ByteOrder, tag: u16, m: &[[f64; 3]; 3]) -> Entry {
    let v: Vec<(i32, i32)> = m.iter().flatten().map(|v| srational(*v)).collect();
    Entry::srationals(o, tag, &v)
}

/// The DNG's own default rendering, without a tone curve: black and white levels, white
/// balance, BaselineExposure, ForwardMatrix to XYZ D50, then sRGB. Used for the preview.
fn render_srgb8(img: &Image, p: &Plan) -> Vec<u8> {
    let to_srgb = invert(&SRGB_TO_XYZ_D50);
    let m: [[f64; 3]; 3] = std::array::from_fn(|r| {
        std::array::from_fn(|k| (0..3).map(|i| to_srgb[r][i] * p.forward[i][k]).sum())
    });
    let gain = p.baseline_exposure.exp2() / f64::from(p.white - p.black);
    let encode = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    img.data
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|px| {
            let cam: [f64; 3] = std::array::from_fn(|c| {
                (f64::from(px[c]) - f64::from(p.black)).max(0.0) * gain / p.neutral[c]
            });
            icc::mul3(&m, cam).map(encode)
        })
        .collect()
}

fn dng_datetime(d: crate::document::DateTime) -> String {
    format!(
        "{:04}:{:02}:{:02} {:02}:{:02}:{:02}",
        d.year, d.month, d.day, d.hour, d.minute, d.second
    )
}

/// Writes the document's scan as a linear DNG (see the module docs).
pub fn export(doc: &ScanDocument, path: &Path, opts: &DngOptions) -> Result<DngReport> {
    let o = ByteOrder::Little;
    let setting = doc.current();
    let p = plan(doc, opts)?;
    let (w, h) = develop::oriented_size(doc.scan_size(), &setting);

    // "Imacon Flextight 848" from the scanner's inquiry data: the maker goes in Make. The
    // scanner stays the camera of a DNG (raw editors key profiles on it); the roll's camera goes
    // to XMP (`metadata`).
    let (_, model) = metadata::scanner_make_model(doc);
    let meta = ExportMeta::credited(ExportMeta::of(doc, opts.gps), doc, opts.gps, &opts.credit);
    let meta = meta.map(|m| m.with_input(doc, p.input.as_ref()));

    // Raw IFD.
    let mut raw_entries = vec![
        Entry::longs(o, tiff::tag::NEW_SUBFILE_TYPE, &[0]),
        Entry::shorts(o, tag::BLACK_LEVEL_REPEAT_DIM, &[1, 1]),
        Entry::longs(o, tag::BLACK_LEVEL, &[p.black; 3]),
        Entry::longs(o, tag::WHITE_LEVEL, &[p.white; 3]),
    ];
    raw_entries.extend(resolution(o, doc.dpi));
    let (pixels, dpi) = (doc.image.load()?, doc.dpi);
    let image: &Image = &pixels;
    let samples = &p.samples;
    let setting_ref = &setting;
    let raw_pixels: tiff::PixelWriter = Box::new(move |wr: &mut dyn Write| {
        let mut buf = Vec::with_capacity(w * 6);
        let mut row = vec![0u16; w * 3];
        develop::orient_bands(image, setting_ref, dpi, &mut |band: &Image| {
            for y in 0..band.height {
                for (s, d) in band
                    .row(y)
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .zip(row.as_chunks_mut::<3>().0)
                {
                    samples.map(s, d);
                }
                buf.clear();
                buf.extend(row.iter().flat_map(|v| o.u16(*v)));
                wr.write_all(&buf)?;
            }
            Ok(())
        })
    });
    let raw = IfdSpec {
        width: w as u32,
        height: h as u32,
        bits: 16,
        samples: 3,
        photometric: LINEAR_RAW,
        entries: raw_entries,
        pixels: raw_pixels,
        rows_per_strip: Some(tiff::strip_rows(w as u32, 3, 16)),
        planar_config: true,
        deflate: false,
        children: Vec::new(),
    };
    if needs_bigtiff(w, h) {
        return Err(Error::Format(
            "this scan's DNG would pass 4 GiB, and raw editors do not read BigTIFF DNG files; \
             export a TIFF instead"
                .into(),
        ));
    }

    // Preview and camera tags in IFD0.
    let small = develop::orient_image(pixels.downscale(PREVIEW_SIDE), &setting, doc.scan_size());
    let preview = render_srgb8(&p.samples.image(&small), &p);
    let color_matrix = invert(&p.forward);
    let mut ifd0 = vec![
        Entry::longs(o, tiff::tag::NEW_SUBFILE_TYPE, &[1]),
        Entry::ascii(tiff::tag::MAKE, "Hasselblad"),
        Entry::ascii(tiff::tag::MODEL, &model),
        Entry::shorts(o, tiff::tag::ORIENTATION, &[1]),
        Entry::ascii(tiff::tag::SOFTWARE, SOFTWARE),
        Entry::ascii(tiff::tag::DATE_TIME, &dng_datetime(doc.source.created)),
        Entry::bytes(tag::DNG_VERSION, ty::BYTE, vec![1, 4, 0, 0]),
        Entry::bytes(tag::DNG_BACKWARD_VERSION, ty::BYTE, vec![1, 1, 0, 0]),
        Entry::ascii(tag::UNIQUE_CAMERA_MODEL, &format!("Hasselblad {model}")),
        matrix_entry(o, tag::COLOR_MATRIX_1, &color_matrix),
        matrix_entry(o, tag::FORWARD_MATRIX_1, &p.forward),
        Entry::shorts(o, tag::CALIBRATION_ILLUMINANT_1, &[D50_ILLUMINANT]),
        Entry::rationals(o, tag::AS_SHOT_NEUTRAL, &p.neutral.map(rational)),
        Entry::srationals(o, tag::BASELINE_EXPOSURE, &[srational(p.baseline_exposure)]),
        Entry::ascii(tag::PROFILE_NAME, &p.profile_name),
        Entry::longs(o, tag::PREVIEW_COLOR_SPACE, &[2]),
    ];
    let mut children = Vec::new();
    match &meta {
        Some(m) => {
            let (entries, child) = m.tiff_entries(o, true, true);
            ifd0.extend(entries);
            children = child;
        }
        None => {
            if let Some(json) = crate::document::provenance_json(doc, p.input.as_ref()) {
                ifd0.push(Entry::ascii(tiff::tag::IMAGE_DESCRIPTION, &json));
            }
        }
    }
    // The scan's resolution in IFD0 too: readers that look only at the first IFD (Finder,
    // exiftool's summary) report the document's size from it.
    ifd0.extend(resolution(o, doc.dpi));
    let main = IfdSpec {
        width: small.width as u32,
        height: small.height as u32,
        bits: 8,
        samples: 3,
        photometric: 2,
        entries: ifd0,
        pixels: Box::new(move |wr: &mut dyn Write| wr.write_all(&preview)),
        rows_per_strip: None,
        planar_config: true,
        deflate: false,
        children,
    };
    tiff::write_with_sub_ifds(path, o, TiffKind::Classic, main, vec![raw])?;
    Ok(DngReport {
        content: p.content,
        width: w,
        height: h,
        black_level: p.black,
        white_level: p.white,
        baseline_exposure: p.baseline_exposure,
        as_shot_neutral: p.neutral,
        forward_matrix: p.forward,
        profile_name: p.profile_name,
        notes: p.notes,
    })
}

/// Whether a `width` x `height` DNG would need 64-bit offsets.
fn needs_bigtiff(width: usize, height: usize) -> bool {
    let spec = IfdSpec {
        width: width as u32,
        height: height as u32,
        bits: 16,
        samples: 3,
        photometric: LINEAR_RAW,
        entries: Vec::new(),
        pixels: Box::new(|_| Ok(())),
        rows_per_strip: Some(tiff::strip_rows(width as u32, 3, 16)),
        planar_config: true,
        deflate: false,
        children: Vec::new(),
    };
    // The writer's own margin (16 MiB) covers the preview and the tags.
    tiff::kind_for(&[spec]) == TiffKind::Big
}

fn resolution(o: ByteOrder, dpi: f64) -> Vec<Entry> {
    if dpi <= 0.0 {
        return Vec::new();
    }
    let n = (dpi * 1000.0).round().max(1.0) as u32;
    vec![
        Entry::rational(o, tiff::tag::X_RESOLUTION, n, 1000),
        Entry::rational(o, tiff::tag::Y_RESOLUTION, n, 1000),
        Entry::shorts(o, tiff::tag::RESOLUTION_UNIT, &[2]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_of_the_srgb_matrix() {
        let inv = invert(&SRGB_TO_XYZ_D50);
        for (r, row) in inv.iter().enumerate() {
            for c in 0..3 {
                let v: f64 = row
                    .iter()
                    .zip(&SRGB_TO_XYZ_D50)
                    .map(|(a, m)| a * m[c])
                    .sum();
                assert!((v - f64::from(u8::from(r == c))).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn baseline_exposure_lifts_only_headroom_targets() {
        // FlexColor's target is above the clip: nothing to lift.
        assert_eq!(baseline_exposure(17406.0), 0.0);
        assert_eq!(baseline_exposure(0.0), 0.0);
        // A headroom target of 15000 (open light 0.12 stop under the clip).
        let e = baseline_exposure(15000.0);
        assert!((e - (16348.0f64 / 15000.0).log2()).abs() < 1e-12 && e > 0.1);
    }

    #[test]
    fn dng_size_limit() {
        assert!(!needs_bigtiff(7992, 53_500));
        assert!(needs_bigtiff(30_000, 30_000));
    }

    #[test]
    fn rationals_round() {
        assert_eq!(srational(-1.61694), (-16169, 10000));
        assert_eq!(rational(0.5), (500_000, 1_000_000));
    }
}
