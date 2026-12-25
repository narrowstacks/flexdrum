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
//! Each step works a band of rows at a time, keeping only the rows its filter reads across a
//! band edge, and TIFF, PNG and JPEG write each band as it comes, so an export never holds a
//! full-size copy of the image. WebP and AVIF do: their encoders take the whole picture, which
//! they get as 8-bit RGB. So does a JPEG with optimized Huffman tables
//! ([`ExportOptions::optimize_jpeg`]), inside the encoder.
//!
//! WebP and AVIF have no gray pixels, so gray documents go out as RGB with three equal channels
//! on sRGB's tone curve. AVIF is written by ravif, which can only tag sRGB (CICP 1/13/6, no ICC
//! box), so AVIF exports are always converted to sRGB.
//!
//! DNG is the exception: [`Format::Dng`] hands the linear scan (or a negative's linear positive)
//! to the `dng` module, with no output conversion, resize or sharpening; a raw editor does those.

use std::borrow::Cow;
use std::cell::RefCell;
use std::io::{self, BufWriter, Write};
use std::ops::Range;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ScanDocumentExt;
use crate::develop::{self, BandSink};
use crate::dng::{DngContent, DngOptions};
use crate::document::{
    Bands, ExportOptions, PlainTiff, Rounding8, SOFTWARE, ScanDocument, flexcolor16,
    write_plain_with,
};
use crate::icc::{self, ColorOptions, Conversion, GrayOutput, OutputSpace, Tone};
use crate::image::Image;
use crate::metadata::{self, Credit, ExportMeta};
use crate::pipeline::fill_rows;
use crate::provenance::ProfileUsed;
use crate::settings::ImageSetting;
use crate::{Error, Result};

/// The file format of an export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Format {
    /// 8 or 16-bit TIFF, lossless.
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
    /// JPEG XL through libjxl: 8 or 16-bit, lossy or (quality 100) lossless, profile embedded.
    Jxl,
    /// Linear DNG for raw editors (the `dng` module): never resized, sharpened or converted.
    Dng,
}

impl Format {
    pub const ALL: [Format; 7] = [
        Format::Tiff,
        Format::Jpeg,
        Format::Png,
        Format::WebP,
        Format::Avif,
        Format::Jxl,
        Format::Dng,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Format::Tiff => "TIFF",
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::WebP => "WebP",
            Format::Avif => "AVIF",
            Format::Jxl => "JPEG XL",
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
            Format::Jxl => "jxl",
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
            "jxl" => Format::Jxl,
            "dng" => Format::Dng,
            _ => return None,
        })
    }

    /// Sample depths the format writes, smallest first.
    pub fn bit_depths(self) -> &'static [u16] {
        match self {
            Format::Tiff | Format::Png | Format::Jxl => &[8, 16],
            Format::Jpeg | Format::WebP | Format::Avif => &[8],
            Format::Dng => &[16],
        }
    }

    /// Whether the format is lossy, with a quality setting.
    pub fn has_quality(self) -> bool {
        matches!(
            self,
            Format::Jpeg | Format::WebP | Format::Avif | Format::Jxl
        )
    }

    /// Whether the export is the developed image, which resize and output sharpening apply to
    /// (not the raw data of a DNG).
    pub fn is_rendered(self) -> bool {
        self != Format::Dng
    }

    /// Whether gray documents can be written as one gray channel.
    pub fn has_gray(self) -> bool {
        matches!(
            self,
            Format::Tiff | Format::Jpeg | Format::Png | Format::Jxl
        )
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
            // libjxl's level 5 limit: 2^28 pixels, 262144 a side; one side is kept to it.
            Format::Jxl => 262_144,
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
    /// Shortest side in pixels; `None` sets no limit. Never enlarges.
    pub short_edge: Option<u32>,
    /// Fit inside this width and height in pixels, the aspect ratio kept; `None` sets no limit.
    /// Never enlarges.
    pub fit: Option<(u32, u32)>,
    /// Pixels per inch written in the file (a print size); `None` writes the scan's own,
    /// scaled with any resize.
    pub ppi: Option<u32>,
    pub sharpening: OutputSharpening,
    /// What a DNG holds (negatives: the raw scan or the linear positive).
    pub dng_content: DngContent,
    /// A TIFF that holds the raw content (`dng_content`) as linear 16-bit samples instead of the
    /// developed picture: the scan as it is (a raw negative), or a negative's linear positive.
    /// Like a DNG, it is never resized, sharpened or converted.
    pub linear: bool,
    /// Write the roll's GPS coordinates (opt-in; place names are always written).
    pub gps: bool,
    /// Default byline, copyright and keywords for every export.
    pub credit: Credit,
    /// A flat positive ([`develop::flat_positive`]): the Flat engine, unclipped, without curves
    /// or sharpening, into ProPhoto RGB.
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
            short_edge: None,
            fit: None,
            ppi: None,
            sharpening: OutputSharpening::Off,
            dng_content: DngContent::Scan,
            linear: false,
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

    /// Whether the file holds raw data (a DNG, or a linear TIFF), not the developed picture.
    pub fn is_raw(&self) -> bool {
        self.format == Format::Dng || (self.format == Format::Tiff && self.linear)
    }

    /// The output size of a `width` x `height` image: every size limit set applies, and the
    /// smallest result wins. Never enlarges; raw data keeps its size.
    pub fn output_size(&self, width: usize, height: usize) -> (usize, usize) {
        let (long, short) = (width.max(height), width.min(height));
        if long == 0 || self.is_raw() {
            return (width, height);
        }
        let ratio = |target: u32, side: usize| f64::from(target) / side as f64;
        let mut scales = Vec::new();
        if let Some(e) = self.long_edge.filter(|e| *e > 0) {
            scales.push(ratio(e, long));
        }
        if let Some(p) = self.scale_percent.filter(|p| *p > 0) {
            scales.push(f64::from(p) / 100.0);
        }
        if let Some(e) = self.short_edge.filter(|e| *e > 0) {
            scales.push(ratio(e, short.max(1)));
        }
        if let Some((w, h)) = self.fit.filter(|(w, h)| *w > 0 && *h > 0) {
            scales.push(ratio(w, width.max(1)).min(ratio(h, height.max(1))));
        }
        let s = scales.into_iter().fold(1.0_f64, f64::min);
        if s >= 1.0 {
            return (width, height);
        }
        let fit = |v: usize| ((v as f64 * s).round() as usize).clamp(1, v);
        (fit(width), fit(height))
    }

    /// Whether the image is processed beyond the plain render (resized or sharpened).
    fn processes(&self, width: usize, height: usize) -> bool {
        self.output_size(width, height) != (width, height)
            || self.sharpening != OutputSharpening::Off
    }
}

/// What an export wrote besides its pixels, as the export path decided it once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Written {
    /// Pixels per inch in the file: the spec's ppi, else the scan's scaled with any resize (a
    /// DNG keeps the scan's).
    pub dpi: f64,
    /// Bits per sample ([`ExportSpec::bits`]).
    pub bits: u16,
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
/// is [`ScanDocumentExt::export_tiff_with`]; everything else goes through [`output_bands`]. Both
/// stream the render in bands, except into WebP and AVIF, whose encoders take the whole image.
pub(crate) fn export(
    doc: &ScanDocument,
    path: &Path,
    spec: &ExportSpec,
    opts: &ExportOptions,
) -> Result<Written> {
    export_linked(doc, path, spec, opts, None).map(|(written, _)| written)
}

/// [`export`], recording the source and setting in the file's XMP when `link` is given
/// (round-trip editing); DNG is never linked. Also gives the scanner profile it recorded, None
/// for a DNG or a raw TIFF.
pub(crate) fn export_linked(
    doc: &ScanDocument,
    path: &Path,
    spec: &ExportSpec,
    opts: &ExportOptions,
    link: Option<&crate::roundtrip::Link>,
) -> Result<(Written, Option<ProfileUsed>)> {
    let format = spec.format;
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
        let written = Written {
            dpi: doc.dpi,
            bits: spec.bits(),
        };
        return Ok((written, None));
    }
    if spec.is_raw() {
        let dng = DngOptions {
            content: spec.dng_content,
            input: opts.color.as_ref().and_then(|c| c.input.clone()),
            gps: spec.gps,
            credit: spec.credit.clone(),
        };
        for note in crate::dng::export_linear_tiff(doc, path, &dng)? {
            log::info!("{}: {note}", path.display());
        }
        let written = Written {
            dpi: doc.dpi,
            bits: 16,
        };
        return Ok((written, None));
    }
    // The pixels, loaded once (read back from the 3F when unloaded) for every stage below.
    let image = doc.image.load()?;
    let mut setting = doc.current();
    let flat_opts;
    let opts = if spec.flat {
        let cm = |px: usize| (px as f64 / doc.dpi * 2.54) as f32;
        let hints = develop::FitHints {
            size_cm: (doc.dpi > 0.0).then(|| (cm(image.width), cm(image.height))),
            ..Default::default()
        };
        let (flat, fit) = develop::flat_positive(&setting, &image, hints)?;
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
        flat_opts = flat_options(opts);
        &flat_opts
    } else {
        opts
    };
    let (width, height) = develop::oriented_size(doc.scan_size(), &setting);
    let input = opts.color.as_ref().and_then(|c| c.input_used(&setting));
    let export_meta = ExportMeta::credited(
        ExportMeta::for_export(doc, spec.gps, link),
        doc,
        spec.gps,
        &spec.credit,
    );
    let export_meta = export_meta.map(|m| m.with_input(doc, input.as_ref()));
    let (out_w, out_h) = spec.output_size(width, height);
    let written = Written {
        dpi: spec
            .ppi
            .map_or_else(|| doc.dpi_resized(width, out_w), f64::from),
        bits: spec.bits(),
    };
    if format == Format::Tiff && !spec.processes(width, height) {
        crate::document::export_tiff_meta(
            doc,
            &image,
            &setting,
            path,
            written.bits,
            written.dpi,
            opts,
            export_meta.as_ref(),
        )?;
        return Ok((written, input));
    }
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
        None => crate::document::provenance_json(doc, input.as_ref()),
    };
    let meta = Meta {
        dpi: written.dpi,
        icc,
        description: description.as_deref(),
        export: export_meta.as_ref(),
    };
    let rounding = opts.rounding;
    let size = (out_w, out_h);
    let mut bands: Bands<'_> = Box::new(|sink: &mut BandSink<'_>| {
        output_bands(
            doc,
            &image,
            &setting,
            conversion.as_deref(),
            size,
            spec.sharpening,
            sink,
        )
    });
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
            write_plain_with(path, size, gray, written.bits, &plain, bands)
        }
        Format::Png => write_png(path, size, gray, written.bits, &meta, rounding, bands),
        Format::Jpeg => {
            let jpeg = Jpeg {
                quality: spec.quality(),
                optimize: opts.optimize_jpeg,
            };
            write_jpeg(path, size, gray, &meta, jpeg, rounding, bands)
        }
        // libwebp and ravif take the whole picture: these two hold it, as 8-bit RGB.
        Format::WebP => {
            let rgb = rgb8(&mut bands, size, rounding)?;
            std::fs::write(path, webp(&rgb, size, &meta, spec.quality())?)?;
            Ok(())
        }
        Format::Avif => {
            let rgb = rgb8(&mut bands, size, rounding)?;
            std::fs::write(path, avif(&rgb, size, &meta, spec.quality())?)?;
            Ok(())
        }
        // libjxl takes the whole picture too, at the export's own depth.
        Format::Jxl => {
            let exif = meta.export.map(|m| m.exif_block());
            let xmp = meta.export.map(|m| m.xmp(false).into_bytes());
            let boxes = crate::jxl::Boxes {
                icc: meta.icc,
                exif: exif.as_deref(),
                xmp: xmp.as_deref(),
            };
            let channels = if gray { 1 } else { 3 };
            let bytes = if written.bits == 16 {
                let px = samples16(&mut bands, size, gray)?;
                crate::jxl::encode(
                    crate::jxl::Samples::U16(&px),
                    size,
                    channels,
                    spec.quality(),
                    &boxes,
                )?
            } else {
                let mut px = Vec::with_capacity(size.0 * size.1 * channels as usize);
                bands8(&mut bands, gray, rounding, &mut |s| {
                    px.extend_from_slice(&s);
                    Ok(())
                })?;
                crate::jxl::encode(
                    crate::jxl::Samples::U8(&px),
                    size,
                    channels,
                    spec.quality(),
                    &boxes,
                )?
            };
            std::fs::write(path, bytes)?;
            Ok(())
        }
        Format::Dng => unreachable!("written above"),
    }?;
    Ok((written, input))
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

/// The export's pixels, a band of rows at a time from the top: the converted render (the bands
/// a full-size TIFF streams), resized to `size` in linear light and sharpened as `sharpening`
/// says. No stage holds more than a band and the overlap rows its filter reads.
fn output_bands(
    doc: &ScanDocument,
    image: &Image,
    setting: &ImageSetting,
    conv: Option<&Conversion>,
    size: (usize, usize),
    sharpening: OutputSharpening,
    sink: &mut BandSink<'_>,
) -> io::Result<()> {
    let full = develop::oriented_size(doc.scan_size(), setting);
    let tone = conv.map_or(Tone::Srgb, |c| c.tone());
    let mut resize = (size != full).then(|| Banded::new(Resize::new(full, size, tone)));
    let mut sharpen = Sharpen::new(size, sharpening).map(Banded::new);
    let mut sharpened = |b: &Image| Banded::pass(&mut sharpen, b, sink);
    develop::converted_bands(
        image,
        setting,
        doc.dark_std_dev(),
        doc.dpi,
        conv,
        &mut |b| Banded::pass(&mut resize, b, &mut sharpened),
    )
}

/// The bands `bands` hands out, as one image.
fn collect(width: usize, bands: impl FnOnce(&mut BandSink<'_>) -> io::Result<()>) -> Result<Image> {
    let mut data = Vec::new();
    bands(&mut |b| {
        data.extend_from_slice(&b.data);
        Ok(())
    })?;
    Ok(Image::from_interleaved(width.max(1), data))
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

/// A filter in two passes, along each row and then down the columns: a resize or an unsharp
/// mask, run on bands by [`Banded`].
trait TwoPass: Sync {
    /// What the row pass makes of a row.
    type Mid: Copy + Default + Send + Sync;
    /// Rows in, and width and rows out.
    fn size(&self) -> (usize, (usize, usize));
    /// Items in a row the row pass makes.
    fn mid_len(&self) -> usize;
    /// The row pass of input row `src` into `mid`.
    fn along(&self, src: &[u16], mid: &mut [Self::Mid]);
    /// The input rows output row `y` reads; both ends rise with `y`.
    fn reads(&self, y: usize) -> Range<usize>;
    /// Output row `y` from the row pass's rows [`reads`](TwoPass::reads)`(y)`.
    fn down(&self, y: usize, rows: &MidRows<'_, Self::Mid>, out: &mut [u16]);
}

/// The row-pass rows a [`Banded`] holds, by input row.
struct MidRows<'a, T> {
    data: &'a [T],
    first: usize,
    len: usize,
}

impl<T> MidRows<'_, T> {
    fn row(&self, y: usize) -> &[T] {
        &self.data[(y - self.first) * self.len..][..self.len]
    }
}

/// A [`TwoPass`] filter fed bands from the top. It keeps the row-pass rows later output rows
/// still read (the overlap across band edges) and hands each output row on once its rows are
/// in, so the result is the same however the input is cut into bands.
struct Banded<F: TwoPass> {
    filter: F,
    /// Row-pass rows from input row `first` on.
    mid: Vec<F::Mid>,
    first: usize,
    /// Input rows received.
    received: usize,
    /// The next output row.
    next: usize,
}

impl<F: TwoPass> Banded<F> {
    fn new(filter: F) -> Self {
        Banded {
            filter,
            mid: Vec::new(),
            first: 0,
            received: 0,
            next: 0,
        }
    }

    /// `band` through `stage`, or straight to `sink` without one.
    fn pass(stage: &mut Option<Self>, band: &Image, sink: &mut BandSink<'_>) -> io::Result<()> {
        match stage {
            Some(s) => s.push(band, sink),
            None => sink(band),
        }
    }

    /// Takes the next input rows and hands `sink` every output row they complete.
    fn push(&mut self, band: &Image, sink: &mut BandSink<'_>) -> io::Result<()> {
        let f = &self.filter;
        let (in_rows, (width, out_rows)) = f.size();
        let len = f.mid_len();
        let at = self.mid.len();
        self.mid.resize(at + band.height * len, F::Mid::default());
        fill_rows(&mut self.mid[at..], len, |y, row| f.along(band.row(y), row));
        self.received += band.height;
        let all_in = self.received >= in_rows;
        let start = self.next;
        let mut end = start;
        while end < out_rows && (all_in || f.reads(end).end <= self.received) {
            end += 1;
        }
        if end > start {
            let rows = MidRows {
                data: &self.mid,
                first: self.first,
                len,
            };
            let mut out = Image::new(width, end - start);
            fill_rows(&mut out.data, width * 3, |i, row| {
                f.down(start + i, &rows, row)
            });
            self.next = end;
            sink(&out)?;
        }
        // Drop the rows no output row still to come reads.
        let keep = if end < out_rows {
            f.reads(end).start.min(self.received)
        } else {
            self.received
        };
        self.mid.drain(..(keep - self.first) * len);
        self.first = keep;
        Ok(())
    }

    /// The whole of `img` through the filter.
    fn run(filter: F, img: &Image) -> Image {
        let mut stage = Banded::new(filter);
        let width = stage.filter.size().1.0;
        collect(width, |sink| stage.push(img, sink)).expect("collecting never fails")
    }
}

/// Lanczos3 resampling of a 14-bit image encoded with a tone curve, in linear light: each row to
/// the new width, then each output row from its source rows.
struct Resize {
    tone: Tone,
    /// The tone curve to linear light, by 14-bit code.
    lut: Vec<f32>,
    xs: Vec<Taps>,
    ys: Vec<Taps>,
    src_rows: usize,
    width: usize,
}

impl Resize {
    fn new((sw, sh): (usize, usize), (w, h): (usize, usize), tone: Tone) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        Resize {
            tone,
            lut: (0..16384u32)
                .map(|v| tone.to_linear(f64::from(v) / 16383.0) as f32)
                .collect(),
            xs: taps(sw, w),
            ys: taps(sh, h),
            src_rows: sh,
            width: w,
        }
    }
}

impl TwoPass for Resize {
    type Mid = f32;

    fn size(&self) -> (usize, (usize, usize)) {
        (self.src_rows, (self.width, self.ys.len()))
    }

    fn mid_len(&self) -> usize {
        self.width * 3
    }

    fn along(&self, src: &[u16], row: &mut [f32]) {
        for (x, t) in self.xs.iter().enumerate() {
            let mut acc = [0f32; 3];
            for (k, &wt) in t.weights.iter().enumerate() {
                let i = (t.start + k) * 3;
                for c in 0..3 {
                    acc[c] += wt * self.lut[usize::from(src[i + c].min(16383))];
                }
            }
            row[x * 3..x * 3 + 3].copy_from_slice(&acc);
        }
    }

    fn reads(&self, y: usize) -> Range<usize> {
        let t = &self.ys[y];
        t.start..t.start + t.weights.len()
    }

    fn down(&self, y: usize, rows: &MidRows<'_, f32>, out: &mut [u16]) {
        let t = &self.ys[y];
        let mut acc = vec![0f32; self.width * 3];
        for (k, &wt) in t.weights.iter().enumerate() {
            for (a, v) in acc.iter_mut().zip(rows.row(t.start + k)) {
                *a += wt * v;
            }
        }
        for (d, l) in out.iter_mut().zip(&acc) {
            *d = (self.tone.from_linear(f64::from(*l)) * 16383.0).round() as u16;
        }
    }
}

/// Resamples a 14-bit image encoded with `tone` to `w` x `h` with Lanczos3, in linear light.
pub fn resize(img: &Image, w: usize, h: usize, tone: Tone) -> Image {
    Banded::run(Resize::new((img.width, img.height), (w, h), tone), img)
}

/// An unsharp mask on a 14-bit image (in its own tone curve): a Gaussian blur along the rows,
/// then down the columns, each sample pushed away from its blur.
struct Sharpen {
    kernel: Vec<f32>,
    /// The kernel's radius: rows read above and below.
    radius: usize,
    amount: f32,
    width: usize,
    height: usize,
}

impl Sharpen {
    /// The mask for a `width` x `height` output, `None` with sharpening off.
    fn new((width, height): (usize, usize), s: OutputSharpening) -> Option<Self> {
        let (sigma, amount) = s.params()?;
        let r = (3.0 * sigma).ceil() as isize;
        let kernel: Vec<f32> = (-r..=r)
            .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
            .collect();
        let sum: f32 = kernel.iter().sum();
        Some(Sharpen {
            kernel: kernel.iter().map(|k| k / sum).collect(),
            radius: r as usize,
            amount,
            width,
            height,
        })
    }

    /// The row or column `i + j - radius` (kernel tap `j` around `i`), held inside `0..n`.
    fn tap(&self, i: usize, j: usize, n: usize) -> usize {
        (i + j).saturating_sub(self.radius).min(n - 1)
    }
}

impl TwoPass for Sharpen {
    /// The row itself, then its blur along the row.
    type Mid = u16;

    fn size(&self) -> (usize, (usize, usize)) {
        (self.height, (self.width, self.height))
    }

    fn mid_len(&self) -> usize {
        self.width * 6
    }

    fn along(&self, src: &[u16], row: &mut [u16]) {
        let (own, blur) = row.split_at_mut(self.width * 3);
        own.copy_from_slice(src);
        for x in 0..self.width {
            for c in 0..3 {
                let mut acc = 0f32;
                for (j, k) in self.kernel.iter().enumerate() {
                    acc += k * f32::from(src[self.tap(x, j, self.width) * 3 + c]);
                }
                blur[x * 3 + c] = acc.round() as u16;
            }
        }
    }

    fn reads(&self, y: usize) -> Range<usize> {
        let last = self.kernel.len() - 1;
        self.tap(y, 0, self.height)..self.tap(y, last, self.height) + 1
    }

    fn down(&self, y: usize, rows: &MidRows<'_, u16>, out: &mut [u16]) {
        let n = self.width * 3;
        let blurs: Vec<&[u16]> = (0..self.kernel.len())
            .map(|j| &rows.row(self.tap(y, j, self.height))[n..])
            .collect();
        let own = &rows.row(y)[..n];
        for (i, v) in out.iter_mut().enumerate() {
            let mut blur = 0f32;
            for (k, b) in self.kernel.iter().zip(&blurs) {
                blur += k * f32::from(b[i]);
            }
            let x = f32::from(own[i]);
            *v = (x + self.amount * (x - blur)).round().clamp(0.0, 16383.0) as u16;
        }
    }
}

/// 14-bit to 16-bit over the full range (0 to 0, 16383 to 65535), for formats without
/// FlexColor's `<< 2` convention.
pub fn full16(v: u16) -> u16 {
    ((u32::from(v.min(16383)) * 65535 + 8191) / 16383) as u16
}

/// 8-bit samples of a band whose first row is image row `y0`, one a pixel for gray.
fn samples8(img: &Image, gray: bool, rounding: Rounding8, y0: usize) -> Vec<u8> {
    let step = if gray { 3 } else { 1 };
    let mut out = Vec::with_capacity(img.data.len() / step);
    for y in 0..img.height {
        for (i, v) in img.row(y).iter().enumerate().step_by(step) {
            out.push(rounding.to8(*v, i / 3, y0 + y));
        }
    }
    out
}

/// `bands` as 8-bit samples ([`samples8`]), a band at a time.
fn bands8(
    bands: &mut Bands<'_>,
    gray: bool,
    rounding: Rounding8,
    sink: &mut dyn FnMut(Vec<u8>) -> io::Result<()>,
) -> io::Result<()> {
    let mut y0 = 0;
    bands(&mut |b| {
        let s = samples8(b, gray, rounding, y0);
        y0 += b.height;
        sink(s)
    })
}

/// The whole image of `bands` as 8-bit RGB, for encoders that take nothing less.
fn rgb8(bands: &mut Bands<'_>, (w, h): (usize, usize), rounding: Rounding8) -> io::Result<Vec<u8>> {
    let mut rgb = Vec::with_capacity(w * h * 3);
    bands8(bands, false, rounding, &mut |s| {
        rgb.extend_from_slice(&s);
        Ok(())
    })?;
    Ok(rgb)
}

/// `bands` as full-range 16-bit samples ([`full16`]), one a pixel for gray, the whole picture.
fn samples16(bands: &mut Bands<'_>, (w, h): (usize, usize), gray: bool) -> io::Result<Vec<u16>> {
    let step = if gray { 3 } else { 1 };
    let mut out = Vec::with_capacity(w * h * 3 / step);
    bands(&mut |b| {
        for y in 0..b.height {
            out.extend(b.row(y).iter().step_by(step).map(|v| full16(*v)));
        }
        Ok(())
    })?;
    Ok(out)
}

fn format_err(what: &str, e: impl std::fmt::Display) -> Error {
    Error::Format(format!("{what}: {e}"))
}

/// A PNG of `size`, written row by row as `bands` hands them out.
fn write_png(
    path: &Path,
    (width, height): (usize, usize),
    gray: bool,
    bits: u16,
    meta: &Meta<'_>,
    rounding: Rounding8,
    mut bands: Bands<'_>,
) -> Result<()> {
    let err = |e: png::EncodingError| format_err("PNG", e);
    let mut info = png::Info::with_size(width as u32, height as u32);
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
    if bits == 16 {
        let step = if gray { 3 } else { 1 };
        bands(&mut |b| {
            let bytes: Vec<u8> = b
                .data
                .iter()
                .step_by(step)
                .flat_map(|v| full16(*v).to_be_bytes())
                .collect();
            stream.write_all(&bytes)
        })?;
    } else {
        bands8(&mut bands, gray, rounding, &mut |s| stream.write_all(&s))?;
    }
    stream.finish().map_err(err)?;
    Ok(())
}

/// A JPEG's quality and Huffman tables.
#[derive(Clone, Copy)]
struct Jpeg {
    quality: u8,
    /// Tables made for the picture (`ExportOptions::optimize_jpeg`).
    optimize: bool,
}

/// A baseline JPEG of `size`, encoded as `bands` hands the rows out. jpeg-encoder asks for rows
/// one at a time from the top while it encodes, so it runs on a thread of its own, fed a band
/// at a time over a channel. With the standard Huffman tables it writes as the rows come;
/// optimized tables need every block before the first is written, so the encoder holds the
/// whole image (about three times its 8-bit size). The pixels are the same either way, the
/// standard tables' file a few percent larger.
fn write_jpeg(
    path: &Path,
    (width, height): (usize, usize),
    gray: bool,
    meta: &Meta<'_>,
    jpeg: Jpeg,
    rounding: Rounding8,
    mut bands: Bands<'_>,
) -> Result<()> {
    use jpeg_encoder::{Encoder, PixelDensity, SamplingFactor};
    let err = |e: jpeg_encoder::EncodingError| format_err("JPEG", e);
    let mut file = BufWriter::new(std::fs::File::create(path)?);
    let quality = jpeg.quality;
    let mut enc = Encoder::new(&mut file, quality);
    enc.set_optimized_huffman_tables(jpeg.optimize);
    // Full color resolution from quality 90 up, as Photoshop does for its top qualities.
    enc.set_sampling_factor(if quality >= 90 {
        SamplingFactor::R_4_4_4
    } else {
        SamplingFactor::R_4_2_0
    });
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
    // One band in the channel, one being encoded and one being rendered.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let feed = JpegFeed {
        rx,
        width: width as u16,
        height: height as u16,
        gray,
        band: RefCell::new((Vec::new(), 0..0)),
    };
    let (fed, encoded) = std::thread::scope(|s| {
        let encoder = flexdrum_pool::spawn(s, "jpeg-encoder", move || enc.encode_image(feed));
        let fed = bands8(&mut bands, gray, rounding, &mut |b| {
            tx.send(b)
                .map_err(|_| io::Error::other("the JPEG encoder stopped"))
        });
        drop(tx);
        let encoded = encoder
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p));
        (fed, encoded)
    });
    // An encoder failure stops the render too; a render failure leaves the encoder rows of 0.
    encoded.map_err(err)?;
    fed?;
    file.flush()?;
    Ok(())
}

/// The rows of a JPEG for jpeg-encoder, which asks for them one at a time from the top: 8-bit
/// bands received from the render, converted to YCbCr as jpeg-encoder's own RGB input is.
struct JpegFeed {
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    width: u16,
    height: u16,
    gray: bool,
    /// The band holding the rows asked for, and those rows.
    band: RefCell<(Vec<u8>, Range<usize>)>,
}

impl jpeg_encoder::ImageBuffer for JpegFeed {
    fn get_jpeg_color_type(&self) -> jpeg_encoder::JpegColorType {
        if self.gray {
            jpeg_encoder::JpegColorType::Luma
        } else {
            jpeg_encoder::JpegColorType::Ycbcr
        }
    }

    fn width(&self) -> u16 {
        self.width
    }

    fn height(&self) -> u16 {
        self.height
    }

    fn fill_buffers(&self, y: u16, buffers: &mut [Vec<u8>; 4]) {
        let y = usize::from(y);
        let line = usize::from(self.width) * if self.gray { 1 } else { 3 };
        let mut band = self.band.borrow_mut();
        let (data, rows) = &mut *band;
        while y >= rows.end {
            // A closed channel is a failed render, whose error the export returns.
            *data = self.rx.recv().unwrap_or_else(|_| vec![0; line]);
            *rows = rows.end..rows.end + data.len() / line;
        }
        let row = &data[(y - rows.start) * line..][..line];
        if self.gray {
            buffers[0].extend_from_slice(row);
            return;
        }
        for p in row.as_chunks::<3>().0 {
            let (l, cb, cr) = jpeg_encoder::rgb_to_ycbcr(p[0], p[1], p[2]);
            buffers[0].push(l);
            buffers[1].push(cb);
            buffers[2].push(cr);
        }
    }
}

/// Lossy WebP from 8-bit RGB: libwebp's simple encoder takes the whole picture at once.
fn webp(
    rgb: &[u8],
    (width, height): (usize, usize),
    meta: &Meta<'_>,
    quality: u8,
) -> Result<Vec<u8>> {
    let mut ptr: *mut u8 = std::ptr::null_mut();
    // SAFETY: `rgb` holds width * height RGB pixels with a stride of width * 3 bytes; on success
    // libwebp hands back a buffer of `n` bytes that we copy and free with WebPFree.
    let simple = unsafe {
        let n = libwebp_sys::WebPEncodeRGB(
            rgb.as_ptr(),
            width as i32,
            height as i32,
            (width * 3) as i32,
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
        (width, height),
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

/// AVIF from 8-bit RGB through ravif, which takes the whole picture at once and writes EXIF
/// (an Exif item) but no XMP.
fn avif(
    rgb: &[u8],
    (width, height): (usize, usize),
    meta: &Meta<'_>,
    quality: u8,
) -> Result<Vec<u8>> {
    let rgb: Vec<ravif::RGB8> = rgb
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
        .encode_rgb(ravif::Img::new(&rgb[..], width, height))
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
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", crate::document::SOFTWARE),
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
        assert!(Sharpen::new((20, 10), OutputSharpening::Off).is_none());
        let sharpen = Sharpen::new((20, 10), OutputSharpening::Standard).unwrap();
        let img = Banded::run(sharpen, &img);
        assert_eq!(img.pixel(2, 5), [4000; 3]);
        assert_eq!(img.pixel(17, 5), [12000; 3]);
        assert!(img.pixel(9, 5)[0] < 4000, "undershoot on the dark side");
        assert!(img.pixel(10, 5)[0] > 12000, "overshoot on the light side");
    }

    /// A noisy test image: every sample differs, so a misplaced row shows.
    fn noise(w: usize, h: usize) -> Image {
        let mut img = Image::new(w, h);
        let mut seed = 11u32;
        for v in &mut img.data {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *v = (seed >> 18) as u16;
        }
        img
    }

    /// `img` handed out in bands of `rows` rows.
    fn in_bands(img: &Image, rows: usize) -> Bands<'_> {
        Box::new(move |sink: &mut BandSink<'_>| {
            for band in img.data.chunks(rows * img.width * 3) {
                sink(&Image::from_interleaved(img.width, band.to_vec()))?;
            }
            Ok(())
        })
    }

    /// A resize and every sharpening give the same pixels however the input is cut into
    /// bands (one row, a few, ragged, all at once): the rows kept across band edges are the
    /// ones the filter reads.
    #[test]
    fn banded_filters_match_the_whole_image_at_any_band_height() {
        let img = noise(37, 29);
        let check = |name: &str, whole: Image, banded: &dyn Fn(usize) -> Image| {
            for rows in [1, 2, 5, 7, 28] {
                assert_eq!(banded(rows), whole, "{name}, bands of {rows} rows");
            }
        };
        for (w, h) in [(13, 11), (36, 3), (5, 29), (1, 1)] {
            let resize = || Resize::new((37, 29), (w, h), Tone::Srgb);
            check(
                &format!("resize to {w} x {h}"),
                Banded::run(resize(), &img),
                &|rows| {
                    let mut stage = Banded::new(resize());
                    collect(w, |sink| in_bands(&img, rows)(&mut |b| stage.push(b, sink))).unwrap()
                },
            );
        }
        for s in &OutputSharpening::ALL[1..] {
            let sharpen = || Sharpen::new((37, 29), *s).unwrap();
            check(&format!("{s:?}"), Banded::run(sharpen(), &img), &|rows| {
                let mut stage = Banded::new(sharpen());
                collect(37, |sink| {
                    in_bands(&img, rows)(&mut |b| stage.push(b, sink))
                })
                .unwrap()
            });
        }
    }

    /// JPEG and PNG written a band at a time hold exactly the pixels of the whole image: PNG
    /// its samples, JPEG the file jpeg-encoder makes of the whole 8-bit image in one call, for
    /// 4:4:4 and 4:2:0, standard and optimized tables, color and gray, dithered.
    #[test]
    fn jpeg_and_png_written_in_bands_hold_the_whole_images_pixels() {
        let d = dir("bands");
        let img = noise(37, 29);
        let size = (37, 29);
        let meta = Meta {
            dpi: 0.0,
            icc: None,
            description: None,
            export: None,
        };
        let r = Rounding8::Dither;
        for gray in [false, true] {
            let want = samples8(&img, gray, r, 0);
            for (quality, optimize) in [(95, false), (80, false), (95, true), (80, true)] {
                let p = d.join(format!("{gray}-{quality}-{optimize}.jpg"));
                let jpeg = Jpeg { quality, optimize };
                write_jpeg(&p, size, gray, &meta, jpeg, r, in_bands(&img, 5)).unwrap();
                let mut whole = Vec::new();
                let mut enc = jpeg_encoder::Encoder::new(&mut whole, quality);
                enc.set_optimized_huffman_tables(optimize);
                enc.set_sampling_factor(if quality >= 90 {
                    jpeg_encoder::SamplingFactor::R_4_4_4
                } else {
                    jpeg_encoder::SamplingFactor::R_4_2_0
                });
                let color = if gray {
                    jpeg_encoder::ColorType::Luma
                } else {
                    jpeg_encoder::ColorType::Rgb
                };
                enc.encode(&want, 37, 29, color).unwrap();
                // The same file, byte for byte, either way.
                assert_eq!(
                    std::fs::read(&p).unwrap(),
                    whole,
                    "gray {gray}, quality {quality}, optimized {optimize}"
                );
            }
            let p = d.join(format!("{gray}.png"));
            write_png(&p, size, gray, 8, &meta, r, in_bands(&img, 3)).unwrap();
            assert_eq!(decode(&p).0.as_bytes(), &want[..], "gray {gray}");
        }
        std::fs::remove_dir_all(d).ok();
    }

    /// A resized and sharpened export is the whole render resized, then sharpened.
    #[test]
    fn resized_and_sharpened_exports_are_the_render_resized_then_sharpened() {
        let doc = scan(48, 32, None);
        let d = dir("processed");
        let o = opts(OutputSpace::AdobeRgb);
        let (want, _) = expected(&doc, o.color.as_ref().unwrap());
        let tone = o
            .color
            .as_ref()
            .unwrap()
            .conversion_for(&doc.current())
            .unwrap()
            .tone();
        let want = resize(&want, 30, 20, tone);
        let want = Banded::run(
            Sharpen::new((30, 20), OutputSharpening::High).unwrap(),
            &want,
        );
        let p = d.join("p.png");
        let spec = ExportSpec {
            format: Format::Png,
            bits: 16,
            long_edge: Some(30),
            sharpening: OutputSharpening::High,
            ..ExportSpec::default()
        };
        doc.export(&p, &spec, &o).unwrap();
        let img = decode(&p).0.into_rgb16();
        assert_eq!(img.dimensions(), (30, 20));
        let want16: Vec<u16> = want.data.iter().map(|&v| full16(v)).collect();
        assert_eq!(img.as_raw(), &want16);
        std::fs::remove_dir_all(d).ok();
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
        assert_eq!(img.as_raw(), &samples8(&want, false, Rounding8::Round, 0));
        std::fs::remove_dir_all(d).ok();
    }

    /// JPEG XL: lossless 16-bit holds exactly the PNG's samples and the profile; lossy 8-bit
    /// stays close to the render and is smaller; gray documents stay one channel; every file
    /// reads back through `verify`.
    #[test]
    fn jpeg_xl_lossless_is_exact_and_lossy_is_close() {
        let doc = scan(48, 32, None);
        let d = dir("jxl");
        let o = opts(OutputSpace::AdobeRgb);
        let (want, icc) = expected(&doc, o.color.as_ref().unwrap());
        let lossless = d.join("a.jxl");
        let spec = ExportSpec {
            format: Format::Jxl,
            bits: 16,
            quality: 100,
            ..ExportSpec::default()
        };
        doc.export(&lossless, &spec, &o).unwrap();
        let got = crate::jxl::decode(&std::fs::read(&lossless).unwrap(), true).unwrap();
        assert_eq!(
            (got.width, got.height, got.channels, got.bits),
            (48, 32, 3, 16)
        );
        let want16: Vec<u16> = want.data.iter().map(|&v| full16(v)).collect();
        assert_eq!(got.pixels, want16);
        assert_eq!(&got.icc[..], &icc[..]);
        assert_eq!(
            crate::verify::check_written(&lossless, Format::Jxl),
            Ok((48, 32))
        );

        let lossy = d.join("b.jxl");
        let spec = ExportSpec {
            bits: 8,
            quality: 90,
            ..spec
        };
        doc.export(&lossy, &spec, &o).unwrap();
        let got = crate::jxl::decode(&std::fs::read(&lossy).unwrap(), true).unwrap();
        assert_eq!((got.width, got.height, got.bits), (48, 32, 8));
        let got8: Vec<u8> = got.pixels.iter().map(|v| (v >> 8) as u8).collect();
        let want8 = samples8(&want, false, Rounding8::Round, 0);
        let diff = mean_abs_diff8(&got8, &want8);
        assert!(diff < 3.0, "mean difference {diff}");

        // A gray document is one channel, lossless or lossy.
        let gray = scan(20, 10, Some(Film::BwPositive));
        for q in [100, 90] {
            let g = d.join(format!("g{q}.jxl"));
            gray.export(
                &g,
                &ExportSpec {
                    quality: q,
                    ..spec.clone()
                },
                &o,
            )
            .unwrap();
            let got = crate::jxl::decode(&std::fs::read(&g).unwrap(), false).unwrap();
            assert_eq!(got.channels, 1, "quality {q}");
        }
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
            let image = doc.image.load().unwrap();
            crate::document::export_tiff_meta(&doc, &image, &s, &streamed, 16, doc.dpi, &o, None)
                .unwrap();
            let buffered = d.join(format!("buffered-{gray}.tif"));
            let size = develop::oriented_size(doc.scan_size(), &s);
            let img = collect(size.0, |sink| {
                output_bands(
                    &doc,
                    &image,
                    &s,
                    Some(&conv),
                    size,
                    OutputSharpening::Off,
                    sink,
                )
            })
            .unwrap();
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
                &samples8(&want, true, Rounding8::Round, 0),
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
            let want8 = samples8(&want, false, Rounding8::Round, 0);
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
    fn output_size_follows_the_short_edge_and_the_fit_box() {
        let short = |e| ExportSpec {
            short_edge: Some(e),
            ..ExportSpec::default()
        };
        let fit = |w, h| ExportSpec {
            fit: Some((w, h)),
            ..ExportSpec::default()
        };
        assert_eq!(short(40).output_size(120, 80), (60, 40));
        assert_eq!(short(40).output_size(80, 120), (40, 60));
        assert_eq!(short(200).output_size(120, 80), (120, 80));
        // The box holds the whole picture, whichever side limits it.
        assert_eq!(fit(60, 60).output_size(120, 80), (60, 40));
        assert_eq!(fit(100, 20).output_size(120, 80), (30, 20));
        assert_eq!(fit(500, 500).output_size(120, 80), (120, 80));
        // Limits together: the smallest wins.
        let both = ExportSpec {
            long_edge: Some(90),
            short_edge: Some(40),
            ..ExportSpec::default()
        };
        assert_eq!(both.output_size(120, 80), (60, 40));
    }

    #[test]
    fn a_print_resolution_is_written_as_the_files_dpi() {
        let doc = scan(120, 80, None);
        let d = dir("ppi");
        // Resized, and full size (the streamed TIFF).
        for long_edge in [Some(60), None] {
            let p = d.join(format!("p-{long_edge:?}.tif"));
            let spec = ExportSpec {
                long_edge,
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
            let dpi = f64::from(n) / f64::from(dn);
            assert!((dpi - 300.0).abs() < 0.01, "{long_edge:?}: {dpi}");
        }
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
    /// range; a slide on the classic engine comes out through the slide engine's Flat, unclipped.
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
        // So does a slide, with its brightest and darkest samples inside the range.
        let pos = scan(48, 36, None);
        pos.export(
            &d.join("pos.tif"),
            &ExportSpec { bits: 16, ..flat },
            &opts(OutputSpace::Srgb),
        )
        .unwrap();
        let (px, icc) = read(&d.join("pos.tif"));
        assert_eq!(
            icc,
            &icc::output_profile(OutputSpace::ProPhoto).unwrap()[..]
        );
        let clipped = px.data.iter().filter(|&&v| v == 65535).count();
        assert!(clipped as f64 <= px.data.len() as f64 * crate::negative::FLAT_CLIP_SHARE);
        let (setting, _) = develop::flat_positive(
            &pos.current(),
            &pos.image.load().unwrap(),
            Default::default(),
        )
        .unwrap();
        assert_eq!(develop::engine(&setting), develop::EngineKind::Flat);
        assert_eq!(
            develop::engine(&pos.current()),
            develop::EngineKind::Classic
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
            &samples8(&want, false, Rounding8::Round, 0),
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
