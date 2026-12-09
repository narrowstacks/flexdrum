//! Export formats beside TIFF (docs/roadmap/non-tiff-export.md): JPEG, PNG, WebP and AVIF, with an
//! optional long-edge resize and output sharpening.
//!
//! Every format starts from the render a TIFF export writes: the developed 14-bit image,
//! converted to the output space of [`ExportOptions::color`]. Then, in this order: resize
//! (Lanczos3 in linear light, through the output profile's tone curve), output sharpening (an
//! unsharp mask sized for output pixels), and quantization to the format's depth (8-bit samples
//! rounded or dithered as [`ExportOptions::rounding`] says, 16-bit PNG scaled to the full
//! 0..65535 range). The output profile is embedded wherever the format has a place for one: TIFF
//! tag 34675, JPEG APP2, PNG iCCP, WebP ICCP.
//!
//! WebP and AVIF have no gray pixels, so gray documents go out as RGB with three equal channels
//! on sRGB's tone curve. AVIF is written by ravif, which can only tag sRGB (CICP 1/13/6, no ICC
//! box), so AVIF exports are always converted to sRGB.
//!
//! DNG is the exception: [`Format::Dng`] hands the linear scan (or a negative's linear positive)
//! to the `dng` module, with no output conversion, resize or sharpening; a raw editor does those.

use std::borrow::Cow;
use std::io::{BufWriter, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ScanDocumentExt;
use crate::develop;
use crate::dng::{DngContent, DngOptions};
use crate::document::{
    ExportOptions, PlainTiff, Rounding8, SOFTWARE, ScanDocument, flexcolor16, write_plain_with,
};
use crate::icc::{self, ColorOptions, Conversion, GrayOutput, OutputSpace, Tone};
use crate::image::Image;
use crate::metadata::{self, Credit, ExportMeta};
use crate::settings::ImageSetting;
use crate::{Error, Result};

/// The file format of an export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Format {
    /// 8 or 16-bit TIFF, lossless; the only format written in bands.
    #[default]
    Tiff,
    /// 8-bit baseline JPEG.
    Jpeg,
    /// 8 or 16-bit PNG, lossless.
    Png,
    /// 8-bit lossy WebP.
    WebP,
    /// AVIF (AV1, 10 bits inside, from 8-bit samples), always sRGB.
    Avif,
    /// Linear DNG for raw editors (the `dng` module): never resized, sharpened or converted.
    Dng,
}

impl Format {
    pub const ALL: [Format; 6] = [
        Format::Tiff,
        Format::Jpeg,
        Format::Png,
        Format::WebP,
        Format::Avif,
        Format::Dng,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Format::Tiff => "TIFF",
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::WebP => "WebP",
            Format::Avif => "AVIF",
            Format::Dng => "DNG",
        }
    }

    /// The file name extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Tiff => "tif",
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::WebP => "webp",
            Format::Avif => "avif",
            Format::Dng => "dng",
        }
    }

    /// The format a file name extension stands for, in any letter case.
    pub fn from_extension(ext: &str) -> Option<Format> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "tif" | "tiff" => Format::Tiff,
            "jpg" | "jpeg" => Format::Jpeg,
            "png" => Format::Png,
            "webp" => Format::WebP,
            "avif" => Format::Avif,
            "dng" => Format::Dng,
            _ => return None,
        })
    }

    /// Sample depths the format writes, smallest first.
    pub fn bit_depths(self) -> &'static [u16] {
        match self {
            Format::Tiff | Format::Png => &[8, 16],
            Format::Jpeg | Format::WebP | Format::Avif => &[8],
            Format::Dng => &[16],
        }
    }

    /// Whether the format is lossy, with a quality setting.
    pub fn has_quality(self) -> bool {
        matches!(self, Format::Jpeg | Format::WebP | Format::Avif)
    }

    /// Whether the export is the developed image, which resize and output sharpening apply to
    /// (not the raw data of a DNG).
    pub fn is_rendered(self) -> bool {
        self != Format::Dng
    }

    /// Whether gray documents can be written as one gray channel.
    pub fn has_gray(self) -> bool {
        matches!(self, Format::Tiff | Format::Jpeg | Format::Png)
    }

    /// Whether every export is converted to sRGB, whatever the output space.
    pub fn srgb_only(self) -> bool {
        self == Format::Avif
    }

    /// The color management a rendered export in this format gets from `color`: sRGB-only
    /// formats convert to sRGB, and gray documents in formats without gray are written as RGB
    /// with sRGB's tone curve. The viewer shows the same.
    pub fn color_options(
        self,
        color: Option<ColorOptions>,
        gray_doc: bool,
    ) -> Option<ColorOptions> {
        let mut color = color;
        if self.srgb_only() || (gray_doc && !self.has_gray()) {
            let c = color.get_or_insert_with(ColorOptions::default);
            if self.srgb_only() {
                c.rgb = OutputSpace::Srgb;
            }
            c.gray = GrayOutput::Srgb;
        }
        color
    }

    /// The largest width or height the format can store.
    pub fn max_side(self) -> usize {
        match self {
            Format::Tiff | Format::Png | Format::Dng => u32::MAX as usize,
            Format::Jpeg | Format::Avif => 65535,
            Format::WebP => 16383,
        }
    }
}

/// Sharpening for the output size, after any resize; independent of the setting's own
/// (capture) sharpening.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OutputSharpening {
    #[default]
    Off,
    Low,
    Standard,
    High,
}

impl OutputSharpening {
    pub const ALL: [OutputSharpening; 4] = [
        OutputSharpening::Off,
        OutputSharpening::Low,
        OutputSharpening::Standard,
        OutputSharpening::High,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OutputSharpening::Off => "Off",
            OutputSharpening::Low => "Low",
            OutputSharpening::Standard => "Standard",
            OutputSharpening::High => "High",
        }
    }

    /// Gaussian sigma in output pixels and unsharp-mask amount.
    fn params(self) -> Option<(f32, f32)> {
        match self {
            OutputSharpening::Off => None,
            OutputSharpening::Low => Some((0.5, 0.35)),
            OutputSharpening::Standard => Some((0.6, 0.6)),
            OutputSharpening::High => Some((0.7, 1.0)),
        }
    }
}

/// What to export: the format and its choices. Color, 8-bit rounding and TIFF compression come
/// from [`ExportOptions`], shared with the TIFF export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSpec {
    pub format: Format,
    /// 8 or 16; formats without 16-bit samples write 8.
    pub bits: u16,
    /// 1 to 100, for lossy formats.
    pub quality: u8,
    /// Longest side in pixels; `None` (or a size at least the image's) keeps the full size.
    /// Never enlarges.
    pub long_edge: Option<u32>,
    /// Longest side as a percent of the image's (1 to 99); `None` keeps the full size. With a
    /// `long_edge` too, the smaller result wins. Never enlarges.
    pub scale_percent: Option<u32>,
    /// Pixels per inch written in the file (a print size); `None` writes the scan's own,
    /// scaled with any resize.
    pub ppi: Option<u32>,
    pub sharpening: OutputSharpening,
    /// What a DNG holds (negatives: the raw scan or the linear positive).
    pub dng_content: DngContent,
    /// Write the roll's GPS coordinates (opt-in; place names are always written).
    pub gps: bool,
    /// Default byline, copyright and keywords for every export.
    pub credit: Credit,
    /// A flat positive ([`develop::flat_positive`]): negatives develop with the Flat engine,
    /// unclipped, without curves or sharpening, into ProPhoto RGB. Positives develop as set.
    pub flat: bool,
}

impl Default for ExportSpec {
    fn default() -> Self {
        ExportSpec {
            format: Format::Tiff,
            bits: 16,
            quality: 90,
            long_edge: None,
            scale_percent: None,
            ppi: None,
            sharpening: OutputSharpening::Off,
            dng_content: DngContent::Scan,
            gps: false,
            credit: Credit::default(),
            flat: false,
        }
    }
}

impl ExportSpec {
    /// The sample depth written: `bits` when the format has it, else its deepest.
    pub fn bits(&self) -> u16 {
        let depths = self.format.bit_depths();
        if depths.contains(&self.bits) {
            self.bits
        } else {
            depths[depths.len() - 1]
        }
    }

    pub fn quality(&self) -> u8 {
        self.quality.clamp(1, 100)
    }

    /// The output size of a `width` x `height` image.
    pub fn output_size(&self, width: usize, height: usize) -> (usize, usize) {
        let long = width.max(height);
        let by_percent = self
            .scale_percent
            .map(|p| (long as f64 * f64::from(p) / 100.0).round() as usize);
        let edge = [self.long_edge.map(|e| e as usize), by_percent]
            .into_iter()
            .flatten()
            .filter(|e| *e > 0)
            .min();
        match edge {
            Some(edge) if edge < long => {
                let s = edge as f64 / long as f64;
                let fit = |v: usize| ((v as f64 * s).round() as usize).clamp(1, edge);
                (fit(width), fit(height))
            }
            _ => (width, height),
        }
    }

    /// Whether the image is processed beyond the plain render (resized or sharpened).
    fn processes(&self, width: usize, height: usize) -> bool {
        self.output_size(width, height) != (width, height)
            || self.sharpening != OutputSharpening::Off
    }
}

/// What every encoder writes besides pixels.
struct Meta<'a> {
    /// Pixels per inch; 0 when unknown.
    dpi: f64,
    icc: Option<&'a [u8]>,
    /// Provenance JSON, or the caption when there is roll metadata.
    description: Option<&'a str>,
    /// Roll and frame metadata.
    export: Option<&'a ExportMeta>,
}

/// The current setting exported as `spec` says. A TIFF at full size without output sharpening
/// is [`ScanDocumentExt::export_tiff_with`] (written in bands); everything else renders the
/// whole image once.
pub(crate) fn export(
    doc: &ScanDocument,
    path: &Path,
    spec: &ExportSpec,
    opts: &ExportOptions,
) -> Result<()> {
    export_linked(doc, path, spec, opts, None)
}

/// [`export`], recording the source and setting in the file's XMP when `link` is given
/// (round-trip editing); DNG is never linked.
pub(crate) fn export_linked(
    doc: &ScanDocument,
    path: &Path,
    spec: &ExportSpec,
    opts: &ExportOptions,
    link: Option<&crate::roundtrip::Link>,
) -> Result<()> {
    let format = spec.format;
    let mut setting = doc.current();
    let flat_opts;
    let opts = if spec.flat && format != Format::Dng {
        if let Some((flat, fit)) = develop::flat_positive(&setting, &*doc.image.load()?)? {
            log::info!(
                "{}: flat positive: ranges widened x{:.3}, {:.4}% of samples clipped (was \
                 {:.4}%), output {:.4} to {:.4}",
                path.display(),
                fit.widened,
                fit.clipped * 100.0,
                fit.clipped_before * 100.0,
                fit.min,
                fit.max
            );
            setting = flat;
        }
        flat_opts = flat_options(opts);
        &flat_opts
    } else {
        opts
    };
    let (width, height) = develop::oriented_size(doc.image.width(), doc.image.height(), &setting);
    if format == Format::Dng {
        let dng = DngOptions {
            content: spec.dng_content,
            input: opts.color.as_ref().and_then(|c| c.input.clone()),
            gps: spec.gps,
            credit: spec.credit.clone(),
        };
        for note in doc.export_dng(path, &dng)?.notes {
            log::info!("{}: {note}", path.display());
        }
        return Ok(());
    }
    let export_meta = ExportMeta::credited(
        ExportMeta::for_export(doc, spec.gps, link),
        doc,
        spec.gps,
        &spec.credit,
    );
    if format == Format::Tiff && !spec.processes(width, height) {
        return crate::document::export_tiff_meta(
            doc,
            &setting,
            path,
            spec.bits(),
            opts,
            export_meta.as_ref(),
        );
    }
    let (out_w, out_h) = spec.output_size(width, height);
    if out_w.max(out_h) > format.max_side() {
        return Err(Error::Format(format!(
            "{} stores at most {} pixels a side; this export is {out_w} x {out_h} (set a \
             long edge)",
            format.label(),
            format.max_side()
        )));
    }
    let gray_doc = develop::is_gray(&setting);
    let gray = gray_doc && format.has_gray();
    let color = format.color_options(opts.color.clone(), gray_doc);
    let conversion = color
        .as_ref()
        .map(|c| c.conversion_for(&setting))
        .transpose()?;
    let mut img = render_converted(doc, &setting, conversion.as_deref())?;
    let tone = conversion.as_ref().map_or(Tone::Srgb, |c| c.tone());
    if (out_w, out_h) != (width, height) {
        img = resize(&img, out_w, out_h, tone);
    }
    sharpen(&mut img, spec.sharpening);

    // Gray pixels written as RGB carry the sRGB profile, not the gray one.
    let rgb_icc;
    let icc = match &conversion {
        Some(_) if gray_doc && !gray => {
            rgb_icc = icc::output_profile(OutputSpace::Srgb)?;
            Some(&rgb_icc[..])
        }
        Some(c) => Some(c.icc()),
        None => None,
    };
    let description = match &export_meta {
        Some(m) => m.description(),
        None => crate::document::provenance_json(doc),
    };
    let meta = Meta {
        dpi: spec
            .ppi
            .map_or(doc.dpi * out_w as f64 / width as f64, f64::from),
        icc,
        description: description.as_deref(),
        export: export_meta.as_ref(),
    };
    let rounding = opts.rounding;
    match format {
        Format::Tiff => {
            let plain = PlainTiff {
                dpi: meta.dpi,
                enc16: flexcolor16,
                description: meta.description,
                icc: meta.icc,
                opts: opts.clone(),
                meta: meta.export,
            };
            let image = &img;
            let bands = Box::new(move |sink: &mut develop::BandSink<'_>| sink(image));
            write_plain_with(path, (out_w, out_h), gray, spec.bits(), &plain, bands)
        }
        Format::Png => write_png(path, &img, gray, spec.bits(), &meta, rounding),
        Format::Jpeg => {
            std::fs::write(path, jpeg(&img, gray, &meta, spec.quality(), rounding)?)?;
            Ok(())
        }
        Format::WebP => {
            std::fs::write(path, webp(&img, &meta, spec.quality(), rounding)?)?;
            Ok(())
        }
        Format::Avif => {
            std::fs::write(path, avif(&img, &meta, spec.quality(), rounding)?)?;
            Ok(())
        }
        Format::Dng => unreachable!("written above"),
    }
}

/// Export options for a flat positive: ProPhoto RGB (wide gamut, gamma 1.8), gray as set.
fn flat_options(opts: &ExportOptions) -> ExportOptions {
    let mut o = opts.clone();
    o.color = Some(ColorOptions {
        rgb: OutputSpace::ProPhoto,
        ..opts.color.clone().unwrap_or_default()
    });
    o
}

/// The whole render, oriented and converted, built from the banded render so it is never
/// held twice.
fn render_converted(
    doc: &ScanDocument,
    setting: &ImageSetting,
    conv: Option<&Conversion>,
) -> Result<Image> {
    let (w, h) = develop::oriented_size(doc.image.width(), doc.image.height(), setting);
    let mut out = Image::new(w, h);
    let mut at = 0;
    develop::converted_bands(
        &*doc.image.load()?,
        setting,
        doc.dark_std_dev(),
        doc.dpi,
        conv,
        &mut |band| {
            let n = band.data.len();
            out.data[at..at + n].copy_from_slice(&band.data);
            at += n;
            Ok(())
        },
    )?;
    Ok(out)
}

/// Runs `f(row index, row)` over the rows of `data` (rows of `row_len` items) on every core.
fn par_rows<T: Send>(data: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let rows = data.len() / row_len.max(1);
    if rows == 0 {
        return;
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(rows);
    let per = rows.div_ceil(threads);
    std::thread::scope(|s| {
        for (i, chunk) in data.chunks_mut(per * row_len).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (j, row) in chunk.chunks_mut(row_len).enumerate() {
                    f(i * per + j, row);
                }
            });
        }
    });
}

fn lanczos3(x: f64) -> f64 {
    let x = x.abs();
    if x < 1e-9 {
        1.0
    } else if x >= 3.0 {
        0.0
    } else {
        let px = std::f64::consts::PI * x;
        3.0 * px.sin() * (px / 3.0).sin() / (px * px)
    }
}

/// The source samples and normalized weights of one output sample.
struct Taps {
    start: usize,
    weights: Vec<f32>,
}

/// Lanczos3 taps from `src` samples to `dst`, the filter widened by the reduction so it also
/// low-passes.
fn taps(src: usize, dst: usize) -> Vec<Taps> {
    let scale = src as f64 / dst as f64;
    let stretch = scale.max(1.0);
    let support = 3.0 * stretch;
    (0..dst)
        .map(|o| {
            let center = (o as f64 + 0.5) * scale;
            let lo = (center - support).floor().max(0.0) as usize;
            let hi = ((center + support).ceil() as usize).clamp(lo + 1, src);
            let w: Vec<f64> = (lo..hi)
                .map(|i| lanczos3((i as f64 + 0.5 - center) / stretch))
                .collect();
            let sum: f64 = w.iter().sum();
            Taps {
                start: lo,
                weights: w.iter().map(|v| (v / sum) as f32).collect(),
            }
        })
        .collect()
}

/// Resamples a 14-bit image encoded with `tone` to `w` x `h` with Lanczos3, in linear light.
pub fn resize(img: &Image, w: usize, h: usize, tone: Tone) -> Image {
    let (w, h) = (w.max(1), h.max(1));
    let lut: Vec<f32> = (0..16384u32)
        .map(|v| tone.to_linear(f64::from(v) / 16383.0) as f32)
        .collect();
    let (xs, ys) = (taps(img.width, w), taps(img.height, h));
    // Horizontal pass: every source row to `w` pixels of linear light.
    let mut mid = vec![0f32; w * img.height * 3];
    par_rows(&mut mid, w * 3, |y, row| {
        let src = img.row(y);
        for (x, t) in xs.iter().enumerate() {
            let mut acc = [0f32; 3];
            for (k, &wt) in t.weights.iter().enumerate() {
                let i = (t.start + k) * 3;
                for c in 0..3 {
                    acc[c] += wt * lut[usize::from(src[i + c].min(16383))];
                }
            }
            row[x * 3..x * 3 + 3].copy_from_slice(&acc);
        }
    });
    // Vertical pass, then back to the tone curve.
    let mut out = Image::new(w, h);
    par_rows(&mut out.data, w * 3, |y, row| {
        let t = &ys[y];
        let mut acc = vec![0f32; w * 3];
        for (k, &wt) in t.weights.iter().enumerate() {
            let r = (t.start + k) * w * 3;
            for (a, v) in acc.iter_mut().zip(&mid[r..r + w * 3]) {
                *a += wt * v;
            }
        }
        for (d, l) in row.iter_mut().zip(&acc) {
            *d = (tone.from_linear(f64::from(*l)) * 16383.0).round() as u16;
        }
    });
    out
}

/// Unsharp mask on a 14-bit image (in its own tone curve) as `s` says.
pub fn sharpen(img: &mut Image, s: OutputSharpening) {
    let Some((sigma, amount)) = s.params() else {
        return;
    };
    let r = (3.0 * sigma).ceil() as isize;
    let kernel: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = kernel.iter().sum();
    let kernel: Vec<f32> = kernel.iter().map(|k| k / sum).collect();
    let (w, h) = (img.width as isize, img.height as isize);
    let clamp = |v: isize, n: isize| v.clamp(0, n - 1) as usize;
    // Horizontal blur into a copy; the vertical blur then sharpens each row in place, since it
    // only reads the copy and the row itself.
    let mut tmp = vec![0u16; img.data.len()];
    let src = &*img;
    par_rows(&mut tmp, img.width * 3, |y, row| {
        let s = src.row(y);
        for x in 0..w {
            for c in 0..3 {
                let mut acc = 0f32;
                for (j, k) in kernel.iter().enumerate() {
                    acc += k * f32::from(s[clamp(x + j as isize - r, w) * 3 + c]);
                }
                row[x as usize * 3 + c] = acc.round() as u16;
            }
        }
    });
    let row_len = img.width * 3;
    par_rows(&mut img.data, row_len, |y, row| {
        for (i, v) in row.iter_mut().enumerate() {
            let mut blur = 0f32;
            for (j, k) in kernel.iter().enumerate() {
                blur += k * f32::from(tmp[clamp(y as isize + j as isize - r, h) * row_len + i]);
            }
            let x = f32::from(*v);
            *v = (x + amount * (x - blur)).round().clamp(0.0, 16383.0) as u16;
        }
    });
}

/// 14-bit to 16-bit over the full range (0 to 0, 16383 to 65535), for formats without
/// FlexColor's `<< 2` convention.
pub fn full16(v: u16) -> u16 {
    ((u32::from(v.min(16383)) * 65535 + 8191) / 16383) as u16
}

/// 8-bit samples, one per pixel for gray.
fn samples8(img: &Image, gray: bool, rounding: Rounding8) -> Vec<u8> {
    let step = if gray { 3 } else { 1 };
    let mut out = Vec::with_capacity(img.data.len() / step);
    for y in 0..img.height {
        for (i, v) in img.row(y).iter().enumerate().step_by(step) {
            out.push(rounding.to8(*v, i / 3, y));
        }
    }
    out
}

fn format_err(what: &str, e: impl std::fmt::Display) -> Error {
    Error::Format(format!("{what}: {e}"))
}

fn write_png(
    path: &Path,
    img: &Image,
    gray: bool,
    bits: u16,
    meta: &Meta<'_>,
    rounding: Rounding8,
) -> Result<()> {
    let err = |e: png::EncodingError| format_err("PNG", e);
    let mut info = png::Info::with_size(img.width as u32, img.height as u32);
    info.color_type = if gray {
        png::ColorType::Grayscale
    } else {
        png::ColorType::Rgb
    };
    info.bit_depth = if bits == 16 {
        png::BitDepth::Sixteen
    } else {
        png::BitDepth::Eight
    };
    if meta.dpi > 0.0 {
        let ppm = (meta.dpi / 0.0254).round() as u32;
        info.pixel_dims = Some(png::PixelDimensions {
            xppu: ppm,
            yppu: ppm,
            unit: png::Unit::Meter,
        });
    }
    info.icc_profile = meta.icc.map(Cow::Borrowed);
    info.exif_metadata = meta.export.map(|m| Cow::Owned(m.exif_block()));
    let file = BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::with_info(file, info).map_err(err)?;
    enc.set_compression(png::Compression::Balanced);
    enc.add_text_chunk("Software".into(), SOFTWARE.into())
        .map_err(err)?;
    if let Some(d) = meta.description {
        enc.add_itxt_chunk("Description".into(), d.into())
            .map_err(err)?;
    }
    if let Some(m) = meta.export {
        // The keyword Adobe's XMP specification gives for PNG; uncompressed so readers that scan
        // for the packet find it.
        enc.add_itxt_chunk("XML:com.adobe.xmp".into(), m.xmp(false))
            .map_err(err)?;
    }
    let mut writer = enc.write_header().map_err(err)?;
    let mut stream = writer.stream_writer().map_err(err)?;
    let step = if gray { 3 } else { 1 };
    let mut buf = Vec::with_capacity(img.width * 6);
    for y in 0..img.height {
        buf.clear();
        for (i, v) in img.row(y).iter().enumerate().step_by(step) {
            if bits == 16 {
                buf.extend(full16(*v).to_be_bytes());
            } else {
                buf.push(rounding.to8(*v, i / 3, y));
            }
        }
        stream.write_all(&buf)?;
    }
    stream.finish().map_err(err)?;
    Ok(())
}

fn jpeg(
    img: &Image,
    gray: bool,
    meta: &Meta<'_>,
    quality: u8,
    rounding: Rounding8,
) -> Result<Vec<u8>> {
    use jpeg_encoder::{ColorType, Encoder, PixelDensity, SamplingFactor};
    let err = |e: jpeg_encoder::EncodingError| format_err("JPEG", e);
    let (w, h) = (img.width as u16, img.height as u16);
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, quality);
    // Full color resolution from quality 90 up, as Photoshop does for its top qualities.
    enc.set_sampling_factor(if quality >= 90 {
        SamplingFactor::R_4_4_4
    } else {
        SamplingFactor::R_4_2_0
    });
    enc.set_optimized_huffman_tables(true);
    if meta.dpi > 0.0 {
        enc.set_density(PixelDensity::dpi(
            meta.dpi.round().clamp(1.0, 65535.0) as u16
        ));
    }
    if let Some(m) = meta.export {
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend(m.exif_block());
        enc.add_app_segment(1, exif).map_err(err)?;
        let mut xmp = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
        xmp.extend(m.xmp(false).into_bytes());
        // One APP1 segment holds 65533 bytes; larger packets would need Extended XMP.
        if xmp.len() <= 65533 {
            enc.add_app_segment(1, xmp).map_err(err)?;
        } else {
            log::warn!("JPEG: XMP packet over 64 KB left out");
        }
        if let Some(iptc) = m.iptc() {
            enc.add_app_segment(13, metadata::photoshop_iptc(&iptc))
                .map_err(err)?;
        }
    }
    if let Some(icc) = meta.icc {
        enc.add_icc_profile(icc).map_err(err)?;
    }
    let data = samples8(img, gray, rounding);
    let color = if gray {
        ColorType::Luma
    } else {
        ColorType::Rgb
    };
    enc.encode(&data, w, h, color).map_err(err)?;
    Ok(out)
}

fn webp(img: &Image, meta: &Meta<'_>, quality: u8, rounding: Rounding8) -> Result<Vec<u8>> {
    let rgb = samples8(img, false, rounding);
    let mut ptr: *mut u8 = std::ptr::null_mut();
    // SAFETY: `rgb` holds width * height RGB pixels with a stride of width * 3 bytes; on success
    // libwebp hands back a buffer of `n` bytes that we copy and free with WebPFree.
    let simple = unsafe {
        let n = libwebp_sys::WebPEncodeRGB(
            rgb.as_ptr(),
            img.width as i32,
            img.height as i32,
            (img.width * 3) as i32,
            f32::from(quality),
            &mut ptr,
        );
        if n == 0 || ptr.is_null() {
            return Err(Error::Format(
                "WebP: libwebp could not encode the image".into(),
            ));
        }
        let bytes = std::slice::from_raw_parts(ptr, n).to_vec();
        libwebp_sys::WebPFree(ptr.cast());
        bytes
    };
    let exif = meta.export.map(|m| m.exif_block());
    let xmp = meta.export.map(|m| m.xmp(false).into_bytes());
    if meta.icc.is_none() && exif.is_none() {
        return Ok(simple);
    }
    extended(
        &simple,
        (img.width, img.height),
        meta.icc,
        exif.as_deref(),
        xmp.as_deref(),
    )
}

/// Rewraps a simple WebP (RIFF, WEBP, one VP8 chunk) in the extended format with ICCP, EXIF and
/// XMP chunks as given (WebP container spec: VP8X, ICCP, the image data, EXIF, XMP).
fn extended(
    simple: &[u8],
    (width, height): (usize, usize),
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    xmp: Option<&[u8]>,
) -> Result<Vec<u8>> {
    if simple.len() < 20 || &simple[..4] != b"RIFF" || &simple[8..12] != b"WEBP" {
        return Err(Error::Format("WebP: unexpected libwebp output".into()));
    }
    let body = &simple[12..];
    if &body[..4] != b"VP8 " {
        return Err(Error::Format("WebP: expected a lossy VP8 chunk".into()));
    }
    fn chunk(out: &mut Vec<u8>, fourcc: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(fourcc);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    }
    // Flags (ICC profile 0x20, EXIF 0x08, XMP 0x04), three reserved bytes, then canvas width
    // and height minus one as 24-bit little-endian numbers.
    let mut vp8x = [0u8; 10];
    vp8x[0] = [
        (icc.is_some(), 0x20),
        (exif.is_some(), 0x08),
        (xmp.is_some(), 0x04),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .fold(0, |f, (_, bit)| f | bit);
    vp8x[4..7].copy_from_slice(&((width - 1) as u32).to_le_bytes()[..3]);
    vp8x[7..10].copy_from_slice(&((height - 1) as u32).to_le_bytes()[..3]);
    let mut chunks = Vec::with_capacity(body.len() + icc.map_or(0, <[u8]>::len) + 64);
    chunk(&mut chunks, b"VP8X", &vp8x);
    if let Some(icc) = icc {
        chunk(&mut chunks, b"ICCP", icc);
    }
    chunks.extend_from_slice(body);
    if let Some(exif) = exif {
        chunk(&mut chunks, b"EXIF", exif);
    }
    if let Some(xmp) = xmp {
        chunk(&mut chunks, b"XMP ", xmp);
    }
    let mut out = Vec::with_capacity(chunks.len() + 12);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((chunks.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&chunks);
    Ok(out)
}

/// AVIF through ravif, which writes EXIF (an Exif item) but no XMP.
fn avif(img: &Image, meta: &Meta<'_>, quality: u8, rounding: Rounding8) -> Result<Vec<u8>> {
    let rgb: Vec<ravif::RGB8> = samples8(img, false, rounding)
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| ravif::RGB8::new(p[0], p[1], p[2]))
        .collect();
    let mut enc = ravif::Encoder::new()
        .with_quality(f32::from(quality))
        .with_speed(6);
    if let Some(m) = meta.export {
        enc = enc.with_exif(m.exif_block());
    }
    let encoded = enc
        .encode_rgb(ravif::Img::new(&rgb[..], img.width, img.height))
        .map_err(|e| format_err("AVIF", e))?;
    Ok(encoded.avif_file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::Film;
    use crate::document::{ENCODING_SQRT16, SourceInfo};
    use crate::settings::{ImageCorrection, ScanMetadata};
    use crate::workflow;
    use std::path::PathBuf;

    /// A smooth test scan (lossy formats are compared against the render): gradients with a
    /// soft bump, so JPEG and WebP errors stay small.
    fn scan(w: usize, h: usize, film: Option<Film>) -> ScanDocument {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                let bump = (-((u - 0.5).powi(2) + (v - 0.5).powi(2)) * 8.0).exp();
                let p = [
                    0.05 + 0.6 * u + 0.2 * bump,
                    0.05 + 0.5 * v + 0.3 * bump,
                    0.1 + 0.3 * (1.0 - u) + 0.2 * bump,
                ];
                for c in 0..3 {
                    img.data[(y * w + x) * 3 + c] = (p[c] * 16383.0) as u16;
                }
            }
        }
        let meta = ScanMetadata {
            format_version: 1,
            encoding: ENCODING_SQRT16.into(),
            dpi: 3200.0,
            software: SOFTWARE.into(),
            scanner: Some("Flextight 848".into()),
            serial: None,
            frame_name: Some("60x60".into()),
            take: Some(1),
            field_width_cm: Some(6.344),
            integration_time: None,
            dark_std_dev: Some(2.0),
            white_target: Some(17406.0),
            extra: Default::default(),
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
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM"),
        )
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fd-export-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Export options with an explicit (approximate) scanner profile, so the result does not
    /// depend on what is installed on the machine.
    fn opts(rgb: OutputSpace) -> ExportOptions {
        ExportOptions {
            color: Some(ColorOptions {
                rgb,
                gray: GrayOutput::Gamma22,
                input: Some(std::sync::Arc::new(icc::InputProfile::approximate())),
            }),
            ..ExportOptions::default()
        }
    }

    /// What an export should hold before quantization: the render converted as `opts` says.
    fn expected(doc: &ScanDocument, color: &ColorOptions) -> (Image, Vec<u8>) {
        let s = doc.current();
        let c = color.conversion_for(&s).unwrap();
        let mut img = doc.render().unwrap().0;
        c.apply(&mut img);
        (img, c.icc().to_vec())
    }

    /// Decodes with the `image` crate (zune-jpeg, png, image-webp): an independent decoder.
    fn decode(path: &Path) -> (image::DynamicImage, Option<Vec<u8>>) {
        use image::ImageDecoder;
        let mut dec = image::ImageReader::open(path)
            .unwrap()
            .with_guessed_format()
            .unwrap()
            .into_decoder()
            .unwrap();
        let icc = dec.icc_profile().unwrap();
        (image::DynamicImage::from_decoder(dec).unwrap(), icc)
    }

    fn mean_abs_diff8(a: &[u8], b: &[u8]) -> f64 {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .map(|(x, y)| f64::from(x.abs_diff(*y)))
            .sum::<f64>()
            / a.len() as f64
    }

    #[test]
    fn extensions_and_depths() {
        for f in Format::ALL {
            assert_eq!(Format::from_extension(f.extension()), Some(f));
            assert_eq!(
                Format::from_extension(&f.extension().to_uppercase()),
                Some(f)
            );
        }
        assert_eq!(Format::from_extension("jpeg"), Some(Format::Jpeg));
        assert_eq!(Format::from_extension("tiff"), Some(Format::Tiff));
        assert_eq!(Format::from_extension("fff"), None);
        let spec = |format, bits| ExportSpec {
            format,
            bits,
            ..ExportSpec::default()
        };
        assert_eq!(spec(Format::Jpeg, 16).bits(), 8);
        assert_eq!(spec(Format::Png, 16).bits(), 16);
        assert_eq!(spec(Format::Png, 8).bits(), 8);
        assert_eq!(spec(Format::Tiff, 12).bits(), 16);
    }

    #[test]
    fn long_edge_never_enlarges_and_keeps_the_aspect() {
        let spec = |e| ExportSpec {
            long_edge: e,
            ..ExportSpec::default()
        };
        assert_eq!(spec(Some(2048)).output_size(8000, 6000), (2048, 1536));
        assert_eq!(spec(Some(2048)).output_size(6000, 8000), (1536, 2048));
        assert_eq!(spec(Some(2048)).output_size(1000, 800), (1000, 800));
        assert_eq!(spec(None).output_size(8000, 6000), (8000, 6000));
        assert_eq!(spec(Some(10)).output_size(10000, 3), (10, 1));
    }

    #[test]
    fn full16_spans_the_range() {
        assert_eq!(full16(0), 0);
        assert_eq!(full16(16383), 65535);
        assert_eq!(full16(20000), 65535);
        // Monotonic and nearly v << 2.
        for v in 1..16384u16 {
            assert!(full16(v) > full16(v - 1));
            assert!(full16(v).abs_diff(v << 2) <= 3);
        }
    }

    #[test]
    fn resize_keeps_flat_areas_and_averages_in_linear_light() {
        let mut flat = Image::new(37, 23);
        flat.data.fill(9000);
        let r = resize(&flat, 10, 6, Tone::Srgb);
        assert_eq!((r.width, r.height), (10, 6));
        assert!(
            r.data.iter().all(|&v| v.abs_diff(9000) <= 1),
            "{:?}",
            r.data
        );

        // Black and white columns, halved: the mean in linear light is 0.5, which sRGB encodes
        // at about 0.735, far above the 0.5 an average of encoded values would give.
        let mut cols = Image::new(64, 8);
        for y in 0..8 {
            for x in 0..64 {
                let v = if x % 2 == 0 { 0 } else { 16383 };
                cols.row_mut(y)[x * 3..x * 3 + 3].fill(v);
            }
        }
        let r = resize(&cols, 32, 4, Tone::Srgb);
        let mid = r.pixel(16, 2)[0];
        let want = (Tone::Srgb.from_linear(0.5) * 16383.0) as i32;
        assert!((i32::from(mid) - want).abs() < 120, "{mid} vs {want}");
    }

    #[test]
    fn sharpening_leaves_flat_areas_and_steepens_edges() {
        let mut img = Image::new(20, 10);
        for y in 0..10 {
            for x in 0..20 {
                let v = if x < 10 { 4000 } else { 12000 };
                img.row_mut(y)[x * 3..x * 3 + 3].fill(v);
            }
        }
        let before = img.clone();
        sharpen(&mut img, OutputSharpening::Off);
        assert_eq!(img, before);
        sharpen(&mut img, OutputSharpening::Standard);
        assert_eq!(img.pixel(2, 5), [4000; 3]);
        assert_eq!(img.pixel(17, 5), [12000; 3]);
        assert!(img.pixel(9, 5)[0] < 4000, "undershoot on the dark side");
        assert!(img.pixel(10, 5)[0] > 12000, "overshoot on the light side");
    }

    #[test]
    fn png_16_and_8_bit_carry_the_profile_and_the_exact_pixels() {
        let doc = scan(48, 32, None);
        let d = dir("png");
        let o = opts(OutputSpace::AdobeRgb);
        let (want, icc) = expected(&doc, o.color.as_ref().unwrap());

        let p16 = d.join("a.png");
        let spec = ExportSpec {
            format: Format::Png,
            bits: 16,
            ..ExportSpec::default()
        };
        doc.export(&p16, &spec, &o).unwrap();
        let (img, got_icc) = decode(&p16);
        assert_eq!(got_icc.as_deref(), Some(&icc[..]));
        let img = img.into_rgb16();
        assert_eq!(img.dimensions(), (48, 32));
        let want16: Vec<u16> = want.data.iter().map(|&v| full16(v)).collect();
        assert_eq!(img.as_raw(), &want16);

        let p8 = d.join("a8.png");
        let spec = ExportSpec { bits: 8, ..spec };
        doc.export(&p8, &spec, &o).unwrap();
        let (img, got_icc) = decode(&p8);
        assert_eq!(got_icc.as_deref(), Some(&icc[..]));
        let img = img.into_rgb8();
        assert_eq!(img.as_raw(), &samples8(&want, false, Rounding8::Round));
        std::fs::remove_dir_all(d).ok();
    }

    /// The TIFF export streams the converted bands and the buffered path collects them: both
    /// hold the same pixels, for a color and a gray document, under a conversion that changes
    /// them.
    #[test]
    fn streamed_and_buffered_tiffs_hold_the_same_pixels() {
        let d = dir("streamed");
        let o = opts(OutputSpace::AdobeRgb);
        for film in [None, Some(Film::BwPositive)] {
            let doc = scan(40, 30, film);
            let s = doc.current();
            let gray = develop::is_gray(&s);
            let conv = o.color.as_ref().unwrap().conversion_for(&s).unwrap();
            assert!(!conv.is_identity(), "gray {gray}");
            let streamed = d.join(format!("streamed-{gray}.tif"));
            crate::document::export_tiff_meta(&doc, &s, &streamed, 16, &o, None).unwrap();
            let buffered = d.join(format!("buffered-{gray}.tif"));
            let img = render_converted(&doc, &s, Some(&conv)).unwrap();
            crate::document::write_plain(&buffered, &img, gray, 16, doc.dpi).unwrap();
            let ((a, _), (b, _)) = (decode(&streamed), decode(&buffered));
            assert_eq!(a.color(), b.color(), "gray {gray}");
            assert_eq!(a.as_bytes(), b.as_bytes(), "gray {gray}");
        }
    }

    #[test]
    fn gray_documents_write_one_channel_where_the_format_has_gray() {
        let doc = scan(40, 30, Some(Film::BwPositive));
        assert!(develop::is_gray(&doc.current()));
        let d = dir("gray");
        let o = opts(OutputSpace::AdobeRgb);
        let (want, icc) = expected(&doc, o.color.as_ref().unwrap());
        for (format, bits) in [(Format::Png, 8), (Format::Jpeg, 8)] {
            let p = d.join(format!("g.{}", format.extension()));
            let spec = ExportSpec {
                format,
                bits,
                quality: 95,
                ..ExportSpec::default()
            };
            doc.export(&p, &spec, &o).unwrap();
            let (img, got_icc) = decode(&p);
            assert_eq!(
                got_icc.as_deref(),
                Some(&icc[..]),
                "{format:?} gray profile"
            );
            assert!(
                matches!(img.color(), image::ColorType::L8),
                "{format:?}: {:?}",
                img.color()
            );
            let diff = mean_abs_diff8(
                img.into_luma8().as_raw(),
                &samples8(&want, true, Rounding8::Round),
            );
            assert!(diff < 1.5, "{format:?} gray mean difference {diff}");
        }
        // WebP has no gray: RGB on sRGB's curve, tagged sRGB.
        let p = d.join("g.webp");
        let spec = ExportSpec {
            format: Format::WebP,
            quality: 95,
            ..ExportSpec::default()
        };
        doc.export(&p, &spec, &o).unwrap();
        let (img, got_icc) = decode(&p);
        let srgb = icc::output_profile(OutputSpace::Srgb).unwrap();
        assert_eq!(got_icc.as_deref(), Some(&srgb[..]));
        let rgb = img.into_rgb8();
        assert!(
            rgb.pixels()
                .all(|p| p[0].abs_diff(p[1]) <= 3 && p[1].abs_diff(p[2]) <= 3),
            "gray stays neutral"
        );
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn jpeg_and_webp_decode_close_to_the_render_with_the_profile() {
        let doc = scan(64, 48, None);
        let d = dir("lossy");
        for space in [OutputSpace::Srgb, OutputSpace::ProPhoto] {
            let o = opts(space);
            let (want, icc) = expected(&doc, o.color.as_ref().unwrap());
            let want8 = samples8(&want, false, Rounding8::Round);
            for (format, limit) in [(Format::Jpeg, 1.5), (Format::WebP, 3.0)] {
                let p = d.join(format!("x.{}", format.extension()));
                let spec = ExportSpec {
                    format,
                    quality: 95,
                    ..ExportSpec::default()
                };
                doc.export(&p, &spec, &o).unwrap();
                let (img, got_icc) = decode(&p);
                assert_eq!(got_icc.as_deref(), Some(&icc[..]), "{format:?} {space:?}");
                assert_eq!((img.width(), img.height()), (64, 48));
                let diff = mean_abs_diff8(img.into_rgb8().as_raw(), &want8);
                assert!(diff < limit, "{format:?} {space:?}: mean difference {diff}");
            }
        }
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn output_size_follows_the_long_edge_and_the_percent() {
        let spec = |long_edge, scale_percent| ExportSpec {
            long_edge,
            scale_percent,
            ..ExportSpec::default()
        };
        assert_eq!(spec(None, None).output_size(120, 80), (120, 80));
        assert_eq!(spec(None, Some(50)).output_size(120, 80), (60, 40));
        assert_eq!(spec(Some(100), None).output_size(120, 80), (100, 67));
        // The smaller of the two; never an enlargement.
        assert_eq!(spec(Some(30), Some(50)).output_size(120, 80), (30, 20));
        assert_eq!(spec(Some(500), None).output_size(120, 80), (120, 80));
        assert_eq!(spec(None, Some(100)).output_size(120, 80), (120, 80));
    }

    #[test]
    fn a_print_resolution_is_written_as_the_files_dpi() {
        let doc = scan(120, 80, None);
        let d = dir("ppi");
        let p = d.join("p.tif");
        let spec = ExportSpec {
            long_edge: Some(60),
            ppi: Some(300),
            ..ExportSpec::default()
        };
        doc.export(&p, &spec, &opts(OutputSpace::Srgb)).unwrap();
        let t = crate::tiff::TiffFile::open(&p).unwrap();
        let x = t.ifds[0].get(crate::tiff::tag::X_RESOLUTION).unwrap();
        let (n, dn) = (
            u32::from_le_bytes(x.bytes[0..4].try_into().unwrap()),
            u32::from_le_bytes(x.bytes[4..8].try_into().unwrap()),
        );
        assert!((f64::from(n) / f64::from(dn) - 300.0).abs() < 0.01);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn resized_and_sharpened_exports_have_the_output_size_and_scaled_dpi() {
        let doc = scan(120, 80, None);
        let d = dir("resize");
        let o = opts(OutputSpace::Srgb);
        for format in [Format::Jpeg, Format::Png, Format::Tiff] {
            let p = d.join(format!("r.{}", format.extension()));
            let spec = ExportSpec {
                format,
                bits: 8,
                long_edge: Some(60),
                sharpening: OutputSharpening::Standard,
                ..ExportSpec::default()
            };
            doc.export(&p, &spec, &o).unwrap();
            if format == Format::Tiff {
                use crate::tiff::{TiffFile, tag};
                let t = TiffFile::open(&p).unwrap();
                let size = |g| t.ifds[0].u64s(t.order, g).unwrap()[0];
                assert_eq!((size(tag::IMAGE_WIDTH), size(tag::IMAGE_LENGTH)), (60, 40));
                assert!(t.ifds[0].get(tag::ICC_PROFILE).is_some());
                continue;
            }
            let (img, icc) = decode(&p);
            assert_eq!((img.width(), img.height()), (60, 40), "{format:?}");
            assert!(icc.is_some(), "{format:?} profile");
        }
        // The TIFF's resolution is halved with the pixels, so the print size stays.
        let t = crate::tiff::TiffFile::open(&d.join("r.tif")).unwrap();
        let x = t.ifds[0].get(crate::tiff::tag::X_RESOLUTION).unwrap();
        let (n, dn) = (
            u32::from_le_bytes(x.bytes[0..4].try_into().unwrap()),
            u32::from_le_bytes(x.bytes[4..8].try_into().unwrap()),
        );
        assert!((f64::from(n) / f64::from(dn) - 1600.0).abs() < 0.01);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn full_size_tiff_is_the_banded_export() {
        let doc = scan(40, 30, None);
        let d = dir("tiff");
        let o = opts(OutputSpace::AdobeRgb);
        doc.export(&d.join("a.tif"), &ExportSpec::default(), &o)
            .unwrap();
        doc.export_tiff_with(&d.join("b.tif"), 16, &o).unwrap();
        assert_eq!(
            std::fs::read(d.join("a.tif")).unwrap(),
            std::fs::read(d.join("b.tif")).unwrap()
        );
        std::fs::remove_dir_all(d).ok();
    }

    /// The flat positive export: a negative on the Print engine (with a curve and sharpening)
    /// comes out through the Flat engine, 16-bit, tagged ProPhoto, within 2 % to 98 % of the
    /// range; a positive is exported as developed.
    #[test]
    fn flat_positive_is_16_bit_prophoto_and_unclipped() {
        let mut doc = scan(48, 36, Some(Film::ColorNegative));
        let mut s = develop::fit(
            doc.current(),
            develop::EngineKind::Print,
            &doc.image.load().unwrap(),
            false,
        )
        .unwrap();
        s.correction.apply_curves = Some(true);
        let mut g = s.correction.gradation(0);
        g.points[1].y = 200;
        let mut all = vec![crate::settings::Gradation::identity(); 7];
        all[0] = g;
        s.correction.gradations = Some(all);
        develop::set_modern_sharpening(
            &mut s,
            &develop::ModernSharpening {
                amount: 100.0,
                ..develop::ModernSharpening::DEFAULT
            },
        );
        *doc.settings.current_mut().unwrap() = s;
        let d = dir("flat");
        let flat = ExportSpec {
            flat: true,
            bits: 8,
            ..ExportSpec::default()
        };
        let read = |p: &Path| {
            let mut t = crate::tiff::TiffFile::open(p).unwrap();
            let icc = t.ifds[0]
                .get(crate::tiff::tag::ICC_PROFILE)
                .map(|e| e.bytes.clone())
                .unwrap();
            (t.read_pixels(0).unwrap(), icc)
        };
        doc.export(
            &d.join("flat.tif"),
            &ExportSpec {
                bits: 16,
                ..flat.clone()
            },
            &opts(OutputSpace::Srgb),
        )
        .unwrap();
        let (px, icc) = read(&d.join("flat.tif"));
        assert_eq!(px.bits, 16);
        assert_eq!(
            icc,
            &icc::output_profile(OutputSpace::ProPhoto).unwrap()[..],
            "ProPhoto whatever the output space"
        );
        let clipped = px.data.iter().filter(|&&v| v == 0 || v == 65535).count();
        assert!(clipped as f64 <= px.data.len() as f64 * crate::negative::FLAT_CLIP_SHARE);
        let (lo, hi) = (
            *px.data.iter().min().unwrap(),
            *px.data.iter().max().unwrap(),
        );
        // Low contrast with room at both ends.
        assert!(lo > 65535 / 50 && hi < 65535 - 65535 / 50, "{lo}..{hi}");
        // The document's own setting is untouched.
        assert_eq!(develop::engine(&doc.current()), develop::EngineKind::Print);
        // A positive goes out as developed, in ProPhoto.
        let pos = scan(48, 36, None);
        pos.export(
            &d.join("pos.tif"),
            &ExportSpec { bits: 16, ..flat },
            &opts(OutputSpace::Srgb),
        )
        .unwrap();
        pos.export(
            &d.join("pos-pp.tif"),
            &ExportSpec::default(),
            &opts(OutputSpace::ProPhoto),
        )
        .unwrap();
        assert_eq!(
            read(&d.join("pos.tif")).0.data,
            read(&d.join("pos-pp.tif")).0.data
        );
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn dng_is_the_dng_writer_and_ignores_resize() {
        let doc = scan(40, 30, Some(Film::ColorNegative));
        let d = dir("dng");
        let o = opts(OutputSpace::AdobeRgb);
        let spec = ExportSpec {
            format: Format::Dng,
            long_edge: Some(10),
            sharpening: OutputSharpening::High,
            dng_content: DngContent::LinearPositive,
            ..ExportSpec::default()
        };
        doc.export(&d.join("a.dng"), &spec, &o).unwrap();
        let direct = DngOptions {
            content: DngContent::LinearPositive,
            input: o.color.as_ref().unwrap().input.clone(),
            gps: false,
            credit: Credit::default(),
        };
        doc.export_dng(&d.join("b.dng"), &direct).unwrap();
        assert_eq!(
            std::fs::read(d.join("a.dng")).unwrap(),
            std::fs::read(d.join("b.dng")).unwrap()
        );
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn webp_iccp_wrapper_follows_the_container_layout() {
        let doc = scan(33, 17, None);
        let d = dir("webp");
        let p = d.join("w.webp");
        let spec = ExportSpec {
            format: Format::WebP,
            ..ExportSpec::default()
        };
        doc.export(&p, &spec, &opts(OutputSpace::DisplayP3))
            .unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(&b[..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize,
            b.len() - 8
        );
        assert_eq!(&b[12..16], b"VP8X");
        assert_eq!(b[20] & 0x20, 0x20, "ICC flag");
        let w = u32::from_le_bytes([b[24], b[25], b[26], 0]) + 1;
        let h = u32::from_le_bytes([b[27], b[28], b[29], 0]) + 1;
        assert_eq!((w, h), (33, 17));
        assert_eq!(&b[30..34], b"ICCP");
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn avif_is_srgb_and_decodes_where_the_os_can() {
        let doc = scan(64, 48, None);
        let d = dir("avif");
        let p = d.join("a.avif");
        let spec = ExportSpec {
            format: Format::Avif,
            quality: 90,
            ..ExportSpec::default()
        };
        // Asked for ProPhoto, written as sRGB: AVIF here can only say sRGB.
        doc.export(&p, &spec, &opts(OutputSpace::ProPhoto)).unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(&b[4..12], b"ftypavif");
        // sRGB is AVIF's default: ravif states it in the AV1 sequence header and leaves out the
        // colr box, which it only writes for other spaces.
        assert!(!b.windows(4).any(|w| w == b"nclx" || w == b"prof"));

        // macOS's ImageIO decodes AVIF (independent of rav1e, and it reports the file as sRGB);
        // compare with the sRGB render.
        let png = d.join("a.png");
        let sips = std::process::Command::new("sips")
            .args(["-s", "format", "png"])
            .arg(&p)
            .arg("--out")
            .arg(&png)
            .output();
        if !matches!(sips, Ok(o) if o.status.success()) {
            eprintln!("sips unavailable; AVIF decode check skipped");
            std::fs::remove_dir_all(d).ok();
            return;
        }
        let (img, _) = decode(&png);
        assert_eq!((img.width(), img.height()), (64, 48));
        let o = opts(OutputSpace::Srgb);
        let (want, _) = expected(&doc, o.color.as_ref().unwrap());
        let diff = mean_abs_diff8(
            img.into_rgb8().as_raw(),
            &samples8(&want, false, Rounding8::Round),
        );
        assert!(diff < 4.0, "AVIF mean difference {diff}");
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn oversized_exports_fail_unless_resized() {
        let doc = scan(16400, 2, None);
        let d = dir("big");
        let p = d.join("w.webp");
        let mut spec = ExportSpec {
            format: Format::WebP,
            ..ExportSpec::default()
        };
        let e = doc.export(&p, &spec, &opts(OutputSpace::Srgb)).unwrap_err();
        assert!(e.to_string().contains("16383"), "{e}");
        assert!(!p.exists());
        spec.long_edge = Some(4000);
        doc.export(&p, &spec, &opts(OutputSpace::Srgb)).unwrap();
        let (img, _) = decode(&p);
        assert_eq!(img.width(), 4000);
        std::fs::remove_dir_all(d).ok();
    }
}
