//! Scan documents as Flexdrum uses them. The 3F container ([`ScanDocument`], its flavors, file
//! I/O) lives in the MIT `fff_format` crate and is re-exported here; this module adds what needs
//! development: renders, 3F saves with the developed preview, and plain TIFF exports
//! ([`ScanDocumentExt`]).

use std::io::Write;
use std::path::Path;

pub use fff_format::document::*;

/// The program and version Flexdrum stamps into the files it writes: the 3F's source info and
/// metadata block, the TIFF Software tag, and exports.
pub const SOFTWARE: &str = concat!("Flexdrum ", env!("CARGO_PKG_VERSION"));

use crate::catalog::Catalog;
use crate::develop;
use crate::export::ExportSpec;
use crate::hash::FileHashes;
use crate::icc::ColorOptions;
use crate::image::{Image, to16};
use crate::metadata::ExportMeta;
use crate::provenance::{ProfileUsed, Provenance};
use crate::settings::ImageSetting;
use crate::tiff::{self, ByteOrder, Entry, IfdSpec, tag, ty};
use crate::{Error, Result};

pub use crate::helpers::Rounding8;

/// Develops the corrected preview of a 3F save with the setting's engine, as a full render does.
pub struct Developed;

impl PreviewDeveloper for Developed {
    fn develop_preview(
        &self,
        preview: &Image,
        setting: &ImageSetting,
        dark_std_dev: f32,
        dpi: f64,
    ) -> Image {
        develop::develop(preview, setting, dark_std_dev, dpi, false).image
    }
}

/// What Flexdrum does with a [`ScanDocument`] beyond the container: render, save as 3F with the
/// developed preview, export.
pub trait ScanDocumentExt {
    /// Full-resolution render of the current setting, oriented.
    fn render(&self) -> Result<(Image, bool)>;

    /// Saves a 3F with the developed preview and default options. Returns the file's hashes,
    /// made while writing ([`ScanDocument::write_3f`]).
    fn save(&self, path: &Path, flavor: Flavor) -> Result<FileHashes>;

    /// Saves a 3F with the developed preview. Returns the file's hashes.
    fn save_with(&self, path: &Path, flavor: Flavor, opts: SaveOptions) -> Result<FileHashes>;

    /// Linear 16-bit RGB TIFF (scene-referred scanner data, no correction), oriented. Written in
    /// bands, like [`ScanDocumentExt::export_tiff_with`].
    fn export_linear_tiff(&self, path: &Path) -> Result<()>;

    /// The scan as a look LUT's input (`lut` module): 16-bit RGB TIFF of the linear scanner data
    /// in the log encoding [`crate::lut::log16`], untagged, oriented. Written in bands.
    fn export_log_tiff(&self, path: &Path) -> Result<()>;

    /// Linear DNG for raw editors (`dng` module docs): the scan, or a negative's linear positive.
    fn export_dng(
        &self,
        path: &Path,
        opts: &crate::dng::DngOptions,
    ) -> Result<crate::dng::DngReport>;

    /// The current setting rendered to an 8- or 16-bit TIFF (gray modes write one channel) with
    /// Flexdrum's default export options.
    fn export_tiff(&self, path: &Path, bits: u16) -> Result<()>;

    /// [`ScanDocumentExt::export_tiff`] with explicit options. Renders and writes in bands of
    /// rows, so memory stays near the scan itself plus one band (plus one output-size image when
    /// the setting turns the image a quarter turn); the pixels equal
    /// [`ScanDocumentExt::render`]'s.
    fn export_tiff_with(&self, path: &Path, bits: u16, opts: &ExportOptions) -> Result<()>;

    /// The current setting exported as `spec` says. A TIFF at full size without output
    /// sharpening is [`ScanDocumentExt::export_tiff_with`] (written in bands); everything else
    /// renders the whole image once. Returns the resolution and depth written.
    fn export(
        &self,
        path: &Path,
        spec: &ExportSpec,
        opts: &ExportOptions,
    ) -> Result<crate::export::Written>;

    /// The scan's provenance block, when it has one (Flexdrum flavor scans do).
    fn provenance(&self) -> Option<Provenance>;

    /// The scan's roll and frame, when it has them.
    fn catalog(&self) -> Option<Catalog>;

    /// Stores (or with `None` removes) the scan's roll and frame in its Flexdrum metadata.
    fn set_catalog(&mut self, c: Option<&Catalog>);
}

impl ScanDocumentExt for ScanDocument {
    fn render(&self) -> Result<(Image, bool)> {
        let d = develop::develop(
            &*self.image.load()?,
            &self.current(),
            self.dark_std_dev(),
            self.dpi,
            true,
        );
        Ok((d.image, d.gray))
    }

    fn save(&self, path: &Path, flavor: Flavor) -> Result<FileHashes> {
        self.save_with(path, flavor, SaveOptions::default())
    }

    fn save_with(&self, path: &Path, flavor: Flavor, mut opts: SaveOptions) -> Result<FileHashes> {
        opts.software.get_or_insert_with(|| SOFTWARE.into());
        self.write_3f(path, flavor, opts, &Developed)
    }

    fn export_linear_tiff(&self, path: &Path) -> Result<()> {
        export_scan_tiff(self, path, to16)
    }

    fn export_log_tiff(&self, path: &Path) -> Result<()> {
        export_scan_tiff(self, path, crate::lut::log16)
    }

    fn export_dng(
        &self,
        path: &Path,
        opts: &crate::dng::DngOptions,
    ) -> Result<crate::dng::DngReport> {
        crate::dng::export(self, path, opts)
    }

    fn export_tiff(&self, path: &Path, bits: u16) -> Result<()> {
        self.export_tiff_with(path, bits, &ExportOptions::default())
    }

    fn export_tiff_with(&self, path: &Path, bits: u16, opts: &ExportOptions) -> Result<()> {
        let input = (opts.color.as_ref()).and_then(|c| c.input_used(&self.current()));
        let meta = ExportMeta::of(self, false).map(|m| m.with_input(self, input.as_ref()));
        export_tiff_meta(
            self,
            &*self.image.load()?,
            &self.current(),
            path,
            bits,
            self.dpi,
            opts,
            meta.as_ref(),
        )
    }

    fn export(
        &self,
        path: &Path,
        spec: &ExportSpec,
        opts: &ExportOptions,
    ) -> Result<crate::export::Written> {
        crate::export::export(self, path, spec, opts)
    }

    fn provenance(&self) -> Option<Provenance> {
        Provenance::of(self.settings.metadata.as_ref()?)
    }

    fn catalog(&self) -> Option<Catalog> {
        Catalog::of(self.settings.metadata.as_ref()?)
    }

    fn set_catalog(&mut self, c: Option<&Catalog>) {
        let dpi = self.dpi;
        let m = self
            .settings
            .metadata
            .get_or_insert_with(|| flexdrum_metadata(dpi, crate::document::SOFTWARE));
        match c {
            Some(c) => c.store(m),
            None => Catalog::remove(m),
        }
    }
}

/// The uncorrected scan, oriented, as a 16-bit RGB TIFF with each 14-bit sample encoded by `enc16`.
fn export_scan_tiff(doc: &ScanDocument, path: &Path, enc16: fn(u16) -> u16) -> Result<()> {
    let setting = doc.current();
    let json = provenance_json(doc, None);
    let plain = PlainTiff {
        dpi: doc.dpi,
        enc16,
        description: json.as_deref(),
        icc: None,
        opts: ExportOptions {
            color: None,
            ..ExportOptions::default()
        },
        meta: None,
    };
    let size = develop::oriented_size(doc.scan_size(), &setting);
    let (image, dpi) = (doc.image.load()?, doc.dpi);
    let bands = Box::new(move |sink: &mut develop::BandSink<'_>| {
        develop::orient_bands(&image, &setting, dpi, sink)
    });
    write_plain_with(path, size, false, 16, &plain, bands)
}

/// [`ScanDocumentExt::export_tiff_with`] of `setting` (the document's own, or a flat positive's)
/// at `dpi`, with the roll metadata to write (or none). `image` is the document's pixels, loaded
/// once by the caller.
#[allow(clippy::too_many_arguments)] // one export's inputs, each needed and all distinct
pub(crate) fn export_tiff_meta(
    doc: &ScanDocument,
    image: &Image,
    setting: &ImageSetting,
    path: &Path,
    bits: u16,
    dpi: f64,
    opts: &ExportOptions,
    meta: Option<&ExportMeta>,
) -> Result<()> {
    let setting = setting.clone();
    let gray = develop::is_gray(&setting);
    let input = opts.color.as_ref().and_then(|c| c.input_used(&setting));
    let json = provenance_json(doc, input.as_ref());
    let conversion = opts
        .color
        .as_ref()
        .map(|c| c.conversion_for(&setting))
        .transpose()?;
    let plain = PlainTiff {
        dpi,
        enc16: flexcolor16,
        description: json.as_deref(),
        icc: conversion.as_ref().map(|c| c.icc()),
        opts: opts.clone(),
        meta,
    };
    let size = develop::oriented_size(doc.scan_size(), &setting);
    let (dark, scan_dpi) = (doc.dark_std_dev(), doc.dpi);
    let convert = conversion.clone();
    let bands = Box::new(move |sink: &mut develop::BandSink<'_>| {
        develop::converted_bands(image, &setting, dark, scan_dpi, convert.as_deref(), sink)
    });
    write_plain_with(path, size, gray, bits, &plain, bands)
}

/// Provenance as JSON for export descriptions (without the serial), with the scanner profile
/// that the export used.
pub(crate) fn provenance_json(doc: &ScanDocument, input: Option<&ProfileUsed>) -> Option<String> {
    crate::provenance::export_json(doc.provenance().as_ref(), input)
}

/// A small positive scan for tests in other modules.
#[cfg(test)]
pub(crate) fn test_document() -> ScanDocument {
    use crate::settings::{ImageCorrection, ScanMetadata};
    let mut img = Image::new(40, 30);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = ((i * 37) % 16384) as u16;
    }
    let meta = ScanMetadata {
        scanner: Some("Flextight 848".into()),
        dark_std_dev: Some(2.0),
        ..flexdrum_metadata(3200.0, crate::document::SOFTWARE)
    };
    ScanDocument::new(
        img,
        3200.0,
        ImageSetting::new("Scan", ImageCorrection::positive()),
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", crate::document::SOFTWARE),
    )
}

/// What a plain TIFF export does. 3F files are not affected by any of it (FlexColor never puts
/// a profile in a 3F's IFD0, and neither does Flexdrum).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportOptions {
    pub rounding: Rounding8,
    /// Deflate with the horizontal predictor (lossless). Off writes plain strips.
    pub compress: bool,
    /// Conversion to an output space and the embedded ICC profile; `None` writes the developed
    /// pixels with no profile at all.
    pub color: Option<ColorOptions>,
    /// JPEG exports get Huffman tables made for their own pixels: a few percent smaller, but the
    /// encoder holds the whole picture (about three times its 8-bit size) before it writes.
    /// Off, the standard tables stream (the performance profile's Reduced JPEG).
    pub optimize_jpeg: bool,
}

impl Default for ExportOptions {
    /// Flexdrum exports.
    fn default() -> Self {
        ExportOptions {
            rounding: Rounding8::Round,
            compress: true,
            color: Some(ColorOptions::default()),
            optimize_jpeg: true,
        }
    }
}

impl ExportOptions {
    /// Bit-for-bit what FlexColor's output handlers write with ColorSync off: truncated,
    /// uncompressed, unconverted, tagged with the source profile.
    pub fn flexcolor() -> Self {
        ExportOptions {
            rounding: Rounding8::Truncate,
            compress: false,
            color: Some(ColorOptions::unconverted()),
            optimize_jpeg: true,
        }
    }
}

/// FlexColor's 16-bit output samples: 14-bit `v << 2` for both RGB 16 and Gray 16
/// (`CRGB16LineHandler`, `CGray16LineHandler`, docs/re/image-pipeline.md §I.6). The top code is
/// 65532, not 65535.
pub fn flexcolor16(v: u16) -> u16 {
    v.min(16383) << 2
}

/// Plain little-endian TIFF from a 14-bit image, 16-bit samples encoded like FlexColor's output.
/// 8-bit samples truncate like FlexColor's, so this stays valid for parity comparisons.
pub fn write_plain(path: &Path, img: &Image, gray: bool, bits: u16, dpi: f64) -> Result<()> {
    let plain = PlainTiff {
        dpi,
        enc16: flexcolor16,
        description: None,
        icc: None,
        meta: None,
        opts: ExportOptions {
            color: None,
            ..ExportOptions::flexcolor()
        },
    };
    let bands = Box::new(move |sink: &mut develop::BandSink<'_>| sink(img));
    write_plain_with(path, (img.width, img.height), gray, bits, &plain, bands)
}

/// Hands an image to a [`develop::BandSink`] in bands of rows from the top.
pub(crate) type Bands<'a> = Box<dyn FnMut(&mut develop::BandSink<'_>) -> std::io::Result<()> + 'a>;

/// How a plain TIFF is written, beyond its pixels.
pub(crate) struct PlainTiff<'a> {
    pub dpi: f64,
    /// 14-bit to 16-bit mapping.
    pub enc16: fn(u16) -> u16,
    pub description: Option<&'a str>,
    /// ICC profile for tag 34675.
    pub icc: Option<&'a [u8]>,
    pub opts: ExportOptions,
    /// Roll and frame metadata (EXIF, XMP, IPTC); its description replaces `description`.
    pub meta: Option<&'a ExportMeta>,
}

pub(crate) fn write_plain_with(
    path: &Path,
    (width, height): (usize, usize),
    gray: bool,
    bits: u16,
    plain: &PlainTiff<'_>,
    mut bands: Bands<'_>,
) -> Result<()> {
    let PlainTiff {
        dpi,
        enc16,
        description,
        icc,
        opts,
        meta,
    } = plain;
    let (dpi, enc16, description) = (*dpi, *enc16, *description);
    if bits != 8 && bits != 16 {
        return Err(Error::Format("bit depth must be 8 or 16".into()));
    }
    let o = ByteOrder::Little;
    let mut entries = if dpi > 0.0 {
        resolution(o, dpi)
    } else {
        Vec::new()
    };
    entries.push(Entry::ascii(tag::SOFTWARE, SOFTWARE));
    let mut children = Vec::new();
    match meta {
        Some(m) => {
            let (ifd0, child) = m.tiff_entries(o, false, true);
            entries.extend(ifd0);
            children = child;
        }
        None => {
            if let Some(d) = description {
                entries.insert(0, Entry::ascii(tag::IMAGE_DESCRIPTION, d));
            }
        }
    }
    if let Some(icc) = icc {
        entries.push(Entry::bytes(tag::ICC_PROFILE, ty::UNDEFINED, icc.to_vec()));
    }
    let rounding = opts.rounding;
    let pixels: tiff::PixelWriter = Box::new(move |w: &mut dyn Write| {
        let step = if gray { 3 } else { 1 };
        let mut buf = Vec::with_capacity(width * 6);
        let mut y = 0usize;
        bands(&mut |band: &Image| {
            debug_assert_eq!(band.width, width, "band width");
            for r in 0..band.height {
                buf.clear();
                for (i, v) in band.row(r).iter().enumerate().step_by(step) {
                    if bits == 16 {
                        buf.extend(o.u16(enc16(*v)));
                    } else {
                        buf.push(rounding.to8(*v, i / 3, y));
                    }
                }
                w.write_all(&buf)?;
                y += 1;
            }
            Ok(())
        })
    });
    let samples = if gray { 1 } else { 3 };
    tiff::write(
        path,
        o,
        vec![IfdSpec {
            width: width as u32,
            height: height as u32,
            bits,
            samples,
            photometric: if gray { 1 } else { 2 },
            entries,
            pixels,
            rows_per_strip: Some(tiff::strip_rows(width as u32, samples, bits)),
            planar_config: true,
            deflate: opts.compress,
            children,
        }],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{ImageCorrection, ScanMetadata};

    fn doc() -> ScanDocument {
        let mut img = Image::new(40, 30);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = ((i * 37) % 16384) as u16;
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
        ScanDocument::new(
            img,
            3200.0,
            ImageSetting::new("Scan", ImageCorrection::positive()),
            meta,
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", crate::document::SOFTWARE),
        )
    }

    /// Flexdrum's export options without the output conversion.
    fn unconverted() -> ExportOptions {
        ExportOptions {
            color: Some(ColorOptions::unconverted()),
            ..ExportOptions::default()
        }
    }

    fn embedded_profile(path: &Path) -> Option<Vec<u8>> {
        let t = tiff::TiffFile::open(path).unwrap();
        t.ifds[0].get(tag::ICC_PROFILE).map(|e| e.bytes.clone())
    }

    /// Issue 122: a crop goes out with the file in both flavors, in FlexColor's keys, and the
    /// file read back shows and exports the same part of the same whole scan.
    #[test]
    fn a_crop_survives_saves_and_exports_the_same_pixels() {
        let dir = std::env::temp_dir().join(format!("fd-crop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (turn, crop) in [
            (0, (4, 3, 20, 11)),
            (1, (0, 7, 40, 23)),
            (3, (30, 0, 10, 30)),
        ] {
            let mut d = doc();
            let whole = d.image.load().unwrap();
            let mut s = d.current();
            s.description.get_or_insert_default().rotation = Some(turn);
            assert!(d.scan_size().set_crop(&mut s, crop));
            *d.settings.current_mut().unwrap() = s;
            let (w, h) = (crop.2, crop.3);
            let size = if turn == 0 { (w, h) } else { (h, w) };
            for flavor in [Flavor::Flexdrum, Flavor::FlexColor] {
                let path = dir.join(format!("{turn}-{flavor:?}.fff"));
                d.save(&path, flavor).unwrap();
                let back = ScanDocument::open(&path).unwrap();
                assert_eq!((back.image.width(), back.image.height()), (40, 30));
                // FlexColor's own encoding is a level off at places; the crop is not.
                let read = back.image.load().unwrap();
                let off = |(a, b): (&u16, &u16)| a.abs_diff(*b);
                let off = read.data.iter().zip(&whole.data).map(off).max();
                let most = if flavor == Flavor::FlexColor { 2 } else { 0 };
                assert!(off <= Some(most), "{flavor:?}: {off:?}");
                d.image = back.image.clone();
                assert_eq!(back.scan_size().crop(&back.current()), Some(crop));
                let export = |d: &ScanDocument, name: &str| {
                    let p = dir.join(name);
                    d.export_tiff_with(&p, 16, &unconverted()).unwrap();
                    tiff::TiffFile::open(&p).unwrap().read_pixels(0).unwrap()
                };
                let (a, b) = (export(&d, "a.tif"), export(&back, "b.tif"));
                assert_eq!((a.width, a.height), size);
                assert_eq!((b.width, b.height), size);
                assert_eq!(a.data, b.data, "{flavor:?}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Brush edits of the dust mask survive a save and reopen in the Flexdrum flavor; the
    /// FlexColor flavor keeps FlexColor's ApplyDust and DustLevel only.
    #[test]
    fn dust_edits_survive_the_flexdrum_flavor_only() {
        use crate::develop::{self, Dust, DustDetector};
        use crate::dust_edits::{DustEdits, Mode, Stroke};
        let dir = std::env::temp_dir().join(format!("fd-dust-edits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = doc();
        let mut s = d.current();
        let dust = Dust {
            on: true,
            level: 40,
            grain: false,
            detector: DustDetector::Auto,
            fill: None,
        };
        develop::set_dust(&mut s, &dust);
        let edits = DustEdits {
            width: 40,
            height: 30,
            strokes: vec![Stroke {
                mode: Mode::Add,
                radius: 2.5,
                points: vec![(10.0, 10.0), (20.5, 12.25)],
            }],
        };
        develop::set_dust_edits(&mut s, Some(&edits));
        let ix = d.settings.current_ix as usize;
        d.settings.settings[ix] = s;
        let (a, b) = (dir.join("edits.fff"), dir.join("strict.fff"));
        d.save(&a, Flavor::Flexdrum).unwrap();
        d.save(&b, Flavor::FlexColor).unwrap();
        let back = ScanDocument::open(&a).unwrap().current();
        assert_eq!(develop::dust_edits(&back), Some(edits));
        assert_eq!(develop::dust(&back), dust);
        let strict = ScanDocument::open(&b).unwrap().current();
        assert_eq!(develop::dust_edits(&strict), None);
        assert_eq!(
            (strict.correction.apply_dust, strict.correction.dust_level),
            (Some(true), Some(40))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn exports_convert_and_embed_the_output_profile() {
        use crate::icc::{self, GrayOutput, InputProfile, OutputSpace};
        let dir = std::env::temp_dir().join(format!("fc-icc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = doc();
        let input = std::sync::Arc::new(InputProfile::approximate());
        let opts = |rgb, gray| ExportOptions {
            color: Some(ColorOptions {
                rgb,
                gray,
                input: Some(input.clone()),
            }),
            ..ExportOptions::default()
        };
        let (img, _) = d.render().unwrap();
        for space in OutputSpace::ALL {
            let p = dir.join(format!("{space:?}.tif"));
            let o = opts(space, GrayOutput::Gamma22);
            d.export_tiff_with(&p, 16, &o).unwrap();
            let c = o
                .color
                .as_ref()
                .unwrap()
                .conversion(icc::Source::Scanner, false)
                .unwrap();
            let icc = embedded_profile(&p).expect("profile tag");
            assert_eq!(icc, c.icc());
            assert_eq!(
                icc::profile_description(&icc).as_deref(),
                Some(c.description())
            );
            let mut want = img.clone();
            c.apply(&mut want);
            let px = tiff::TiffFile::open(&p).unwrap().read_pixels(0).unwrap();
            let want: Vec<u16> = want.data.iter().map(|&v| flexcolor16(v)).collect();
            assert_eq!(px.data, want, "{space:?}");
        }
        // Unconverted: the pixels as rendered, tagged with the scanner profile.
        let p = dir.join("none.tif");
        d.export_tiff_with(&p, 16, &opts(OutputSpace::Unconverted, GrayOutput::Gamma22))
            .unwrap();
        assert_eq!(embedded_profile(&p).as_deref(), Some(input.icc()));
        // Gray documents carry a gray profile.
        *d.settings.current_mut().unwrap() =
            crate::workflow::default_setting(develop::Film::BwPositive);
        let p = dir.join("gray.tif");
        d.export_tiff_with(&p, 16, &opts(OutputSpace::AdobeRgb, GrayOutput::Gamma18))
            .unwrap();
        let icc = embedded_profile(&p).unwrap();
        assert_eq!(
            icc::profile_description(&icc).as_deref(),
            Some("Flexdrum Gray gamma 1.8")
        );
        // No color options, linear exports and 3F files carry no profile.
        let p = dir.join("plain.tif");
        d.export_tiff_with(
            &p,
            16,
            &ExportOptions {
                color: None,
                ..ExportOptions::default()
            },
        )
        .unwrap();
        assert!(embedded_profile(&p).is_none());
        let p = dir.join("linear.tif");
        d.export_linear_tiff(&p).unwrap();
        assert!(embedded_profile(&p).is_none());
        for flavor in [Flavor::FlexColor, Flavor::Flexdrum] {
            let p = dir.join(format!("{flavor:?}.fff"));
            d.save(&p, flavor).unwrap();
            let t = tiff::TiffFile::open(&p).unwrap();
            assert!(t.ifds.iter().all(|i| i.get(tag::ICC_PROFILE).is_none()));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn gray_exports_one_sample_per_pixel() {
        let dir = std::env::temp_dir().join(format!("fc-gray-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = doc();
        *d.settings.current_mut().unwrap() =
            crate::workflow::default_setting(develop::Film::BwPositive);
        let (img, gray) = d.render().unwrap();
        assert!(gray);
        for bits in [8u16, 16] {
            let p = dir.join(format!("g{bits}.tif"));
            d.export_tiff_with(&p, bits, &ExportOptions::flexcolor())
                .unwrap();
            let mut t = tiff::TiffFile::open(&p).unwrap();
            assert_eq!(t.ifds[0].uint(t.order, tag::PHOTOMETRIC), Some(1));
            let px = t.read_pixels(0).unwrap();
            assert_eq!((px.samples, px.bits), (1, bits));
            assert_eq!((px.width, px.height), (img.width, img.height));
            // Gray 8 truncates like FlexColor's CGrayLineHandler; Gray 16 is `v << 2` like RGB 16.
            let want: Vec<u16> = img
                .data
                .as_chunks::<3>()
                .0
                .iter()
                .map(|c| {
                    if bits == 8 {
                        c[0] >> 6
                    } else {
                        flexcolor16(c[0])
                    }
                })
                .collect();
            assert_eq!(px.data, want);
        }
        // A color setting still exports RGB.
        let p = dir.join("rgb.tif");
        doc().export_tiff(&p, 8).unwrap();
        let mut t = tiff::TiffFile::open(&p).unwrap();
        assert_eq!(t.read_pixels(0).unwrap().samples, 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rounding_modes_map_14_to_8_bits() {
        // Truncation is FlexColor's `v >> 6`; rounding is nearest and tops out at 255.
        assert_eq!(Rounding8::Truncate.to8(63, 0, 0), 0);
        assert_eq!(Rounding8::Round.to8(31, 0, 0), 0);
        assert_eq!(Rounding8::Round.to8(32, 0, 0), 1);
        assert_eq!(Rounding8::Truncate.to8(16383, 0, 0), 255);
        assert_eq!(Rounding8::Round.to8(16383, 0, 0), 255);
        assert_eq!(Rounding8::Round.to8(u16::MAX, 0, 0), 255);
        // Over one 8x8 cell the dither is unbiased: the codes sum to exactly the 14-bit value.
        for v in 0..=16320u16 {
            let sum: u32 = (0..64)
                .map(|i| u32::from(Rounding8::Dither.to8(v, i % 8, i / 8)))
                .sum();
            assert_eq!(sum, u32::from(v), "v {v}");
        }
    }

    #[test]
    fn eight_bit_ramp_exports_have_no_missing_codes() {
        // A full-range 14-bit ramp, 16384 wide, so every pixel is a distinct input level.
        let mut img = Image::new(16384, 8);
        for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            px.fill((i % 16384) as u16);
        }
        let dir = std::env::temp_dir().join(format!("fc-ramp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (rounding, mean_error) in [
            (Rounding8::Truncate, -0.5),
            (Rounding8::Round, 0.0),
            (Rounding8::Dither, 0.0),
        ] {
            let p = dir.join(format!("{rounding:?}.tif"));
            let opts = ExportOptions {
                rounding,
                compress: false,
                color: None,
                optimize_jpeg: true,
            };
            let plain = PlainTiff {
                dpi: 0.0,
                enc16: flexcolor16,
                description: None,
                icc: None,
                opts,
                meta: None,
            };
            let size = (img.width, img.height);
            let bands = Box::new(|sink: &mut develop::BandSink<'_>| sink(&img));
            write_plain_with(&p, size, false, 8, &plain, bands).unwrap();
            let px = tiff::TiffFile::open(&p).unwrap().read_pixels(0).unwrap();
            let mut seen = [false; 256];
            let mut err = 0.0f64;
            for (i, v) in px.data.iter().enumerate() {
                seen[*v as usize] = true;
                err += f64::from(*v) - f64::from(img.data[i]) / 64.0;
            }
            assert!(seen.iter().all(|s| *s), "{rounding:?} misses a code");
            let mean = err / px.data.len() as f64;
            assert!((mean - mean_error).abs() < 0.02, "{rounding:?} mean {mean}");
            // The first row is monotone for the deterministic modes (no banding is added).
            if rounding != Rounding8::Dither {
                let row = &px.data[..16384 * 3];
                assert!(
                    row.as_chunks::<3>()
                        .0
                        .windows(2)
                        .all(|w| w[0][0] <= w[1][0])
                );
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flexdrum_exports_round_and_strict_exports_truncate() {
        let dir = std::env::temp_dir().join(format!("fc-round-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc();
        let (img, _) = d.render().unwrap();
        let read = |name: &str, opts: Option<ExportOptions>| {
            let p = dir.join(name);
            match opts {
                Some(o) => d.export_tiff_with(&p, 8, &o).unwrap(),
                None => d.export_tiff_with(&p, 8, &unconverted()).unwrap(),
            }
            tiff::TiffFile::open(&p)
                .unwrap()
                .read_pixels(0)
                .unwrap()
                .data
        };
        let strict = read("s.tif", Some(ExportOptions::flexcolor()));
        let flexdrum = read("f.tif", None);
        let trunc: Vec<u16> = img.data.iter().map(|v| v >> 6).collect();
        let round: Vec<u16> = img
            .data
            .iter()
            .map(|v| ((v.min(&16383) + 32) >> 6).min(255))
            .collect();
        assert_eq!(strict, trunc);
        assert_eq!(flexdrum, round);
        assert_ne!(strict, flexdrum);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn gray_settings_survive_both_save_flavors() {
        let dir = std::env::temp_dir().join(format!("fc-grayfff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = doc();
        let mut s = crate::workflow::default_setting(develop::Film::BwPositive);
        develop::set_gray_mix(&mut s, crate::color::GrayMix::Green);
        *d.settings.current_mut().unwrap() = s;
        for (flavor, name) in [(Flavor::Flexdrum, "a.fff"), (Flavor::FlexColor, "b.fff")] {
            let p = dir.join(name);
            d.save(&p, flavor).unwrap();
            let back = ScanDocument::open(&p).unwrap().current();
            assert_eq!(develop::film(&back), develop::Film::BwPositive);
            assert_eq!(
                (back.correction.film_type, back.correction.mode),
                (Some(0), Some(2))
            );
            let mix = develop::gray_mix(&back);
            if flavor == Flavor::FlexColor {
                assert_eq!(mix, crate::color::GrayMix::Luminance);
            } else {
                assert_eq!(mix, crate::color::GrayMix::Green);
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rgb16_exports_match_flexcolor_and_linear_keeps_full_range() {
        let dir = std::env::temp_dir().join(format!("fc-rgb16-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc();
        let (img, gray) = d.render().unwrap();
        assert!(!gray);
        let p = dir.join("c.tif");
        d.export_tiff_with(&p, 16, &unconverted()).unwrap();
        let px = tiff::TiffFile::open(&p).unwrap().read_pixels(0).unwrap();
        let want: Vec<u16> = img.data.iter().map(|&v| flexcolor16(v)).collect();
        assert_eq!(px.data, want);
        assert!(px.data.iter().all(|v| v & 3 == 0));
        assert!(
            img.data.iter().any(|v| *v >= 4096),
            "fixture must reach the top bits"
        );

        // Linear scanner data is not FlexColor output and keeps the full 16-bit range.
        let q = dir.join("l.tif");
        d.export_linear_tiff(&q).unwrap();
        let lin = tiff::TiffFile::open(&q).unwrap().read_pixels(0).unwrap();
        assert!(lin.data.iter().any(|v| v & 3 != 0));
        assert_eq!(flexcolor16(16383), 65532);
        assert_eq!(flexcolor16(u16::MAX), 65532);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn doc_with_provenance() -> ScanDocument {
        let mut d = doc();
        let mut p = Provenance::new(SOFTWARE, 3200.0);
        p.scan_time = Some(1_780_000_000);
        p.take = Some(1);
        p.integration_time = Some(1234);
        p.shutter = Some(3);
        p.serial = Some("SIM0000848".into());
        p.firmware = Some("R185".into());
        p.calibration_reused = Some(true);
        p.calibration_age_secs = Some(95);
        p.calibration_taken = Some(1_779_999_905);
        p.crop_cm = Some(crate::provenance::CropCm {
            left: 0.5,
            top: 1.0,
            width: 2.0,
            height: 3.5,
        });
        p.store(d.settings.metadata.as_mut().unwrap());
        d
    }

    #[test]
    fn provenance_round_trips_in_the_flexdrum_flavor() {
        let dir = std::env::temp_dir().join(format!("fc-prov-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc_with_provenance();
        let want = d.provenance().unwrap();
        let p = dir.join("a.fff");
        d.save(&p, Flavor::Flexdrum).unwrap();
        let back = ScanDocument::open(&p).unwrap();
        assert_eq!(back.provenance(), Some(want));
        // A file without the block (older Flexdrum files) opens with none.
        let plain = dir.join("plain.fff");
        doc().save(&plain, Flavor::Flexdrum).unwrap();
        assert_eq!(ScanDocument::open(&plain).unwrap().provenance(), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn strict_save_omits_provenance_and_changes_nothing_else() {
        let dir = std::env::temp_dir().join(format!("fc-prov-strict-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let with = dir.join("with.fff");
        let without = dir.join("without.fff");
        let with_doc = doc_with_provenance();
        let mut plain = doc();
        // Each document stamps Created/Modified when built; share one stamp so a second
        // boundary between the two builds cannot make the files differ.
        for key in ["Created", "Modified"] {
            let stamp = with_doc.settings.current().unwrap().extra[key].clone();
            plain
                .settings
                .current_mut()
                .unwrap()
                .extra
                .insert(key.into(), stamp);
        }
        with_doc.save(&with, Flavor::FlexColor).unwrap();
        plain.save(&without, Flavor::FlexColor).unwrap();
        let (a, b) = (
            std::fs::read(&with).unwrap(),
            std::fs::read(&without).unwrap(),
        );
        assert!(!String::from_utf8_lossy(&a).contains("Provenance"));
        assert!(ScanDocument::open(&with).unwrap().provenance().is_none());
        assert_eq!(a, b, "strict files must not depend on provenance");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tiff_exports_carry_software_and_provenance_without_the_serial() {
        let dir = std::env::temp_dir().join(format!("fc-prov-tif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, with) in [("a.tif", true), ("b.tif", false)] {
            let d = if with { doc_with_provenance() } else { doc() };
            let p = dir.join(name);
            d.export_tiff(&p, 16).unwrap();
            let t = tiff::TiffFile::open(&p).unwrap();
            let text = |tag| {
                t.ifds[0].get(tag).map(|e| {
                    String::from_utf8_lossy(&e.bytes)
                        .trim_end_matches('\0')
                        .to_owned()
                })
            };
            assert_eq!(text(tag::SOFTWARE).as_deref(), Some(SOFTWARE));
            let j = text(tag::IMAGE_DESCRIPTION).unwrap();
            let v: serde_json::Value = serde_json::from_str(&j).unwrap();
            // The scanner profile is there with or without a scan block.
            assert!(v["flexdrum"]["input_profile"]["sha256"].is_string(), "{j}");
            if with {
                assert_eq!(v["flexdrum"]["integration_time"], 1234);
                assert_eq!(v["flexdrum"]["calibration_reused"], true);
                assert!(!j.contains("SIM0000848"), "serial must not be exported");
            } else {
                assert!(v["flexdrum"]["integration_time"].is_null(), "{j}");
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
