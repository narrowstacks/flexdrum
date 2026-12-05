//! Shared steps between the CLI and the app: default settings per film, fitting a setting to a
//! scan, and turning a finished scan into a document.

use crate::Result;
use crate::document::{ENCODING_SQRT16, SOFTWARE, ScanDocument, SourceInfo};
use crate::image::Image;
use crate::negative::{NegOutput, NegativeParams};
use crate::pipeline::{self, EngineChoice};
use crate::settings::{ImageCorrection, ImageSetting, ScanMetadata};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Film {
    Positive,
    ColorNegative,
    BwNegative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    /// FlexColor 4.8's pipeline.
    Classic,
    /// Density-based negative conversion, low contrast and unclipped.
    Flat,
    /// Density-based negative conversion with a print-like curve.
    Print,
}

impl EngineKind {
    pub fn of(setting: &ImageSetting) -> EngineKind {
        match ScanDocument::engine_choice(setting) {
            EngineChoice::Classic => EngineKind::Classic,
            EngineChoice::Modern(p) => match p.output {
                NegOutput::Flat => EngineKind::Flat,
                NegOutput::Print { .. } => EngineKind::Print,
            },
        }
    }
}

pub fn default_setting(film: Film) -> ImageSetting {
    let (name, mut c) = match film {
        Film::Positive => ("Positive", ImageCorrection::positive()),
        Film::ColorNegative => ("Color negative", ImageCorrection::color_negative()),
        Film::BwNegative => ("B&W negative", ImageCorrection::bw_negative()),
    };
    if film == Film::ColorNegative {
        c.remove_cast_highlight = Some(true);
        c.remove_cast_shadow = Some(true);
    }
    ImageSetting::new(name, c)
}

/// Fits a setting to a scan (any size; it is downscaled for analysis). `auto_levels` re-derives
/// the classic Highlight/Shadow values; leave it off to keep levels from a preset or the file.
pub fn fit(
    mut s: ImageSetting,
    engine: EngineKind,
    image: &Image,
    auto_levels: bool,
) -> Result<ImageSetting> {
    let preview = image.downscale(1024);
    let choice = match engine {
        EngineKind::Classic => {
            if auto_levels {
                pipeline::auto_levels(&mut s.correction, &preview);
            }
            EngineChoice::Classic
        }
        EngineKind::Flat => EngineChoice::Modern(NegativeParams::analyze(
            &preview,
            None,
            NegOutput::Flat,
            0.1,
        )),
        EngineKind::Print => EngineChoice::Modern(NegativeParams::analyze(
            &preview,
            None,
            NegOutput::Print { contrast: 1.0 },
            0.5,
        )),
    };
    ScanDocument::set_engine_choice(&mut s, &choice)?;
    Ok(s)
}

/// What the scanner side knows about a finished scan.
#[derive(Clone, Debug, Default)]
pub struct ScanDetails {
    pub dpi: f64,
    pub frame_name: String,
    pub frame_id: i16,
    pub take: i64,
    pub field_width_cm: f64,
    pub integration_time: i64,
    pub white_target: f64,
    pub scanner: String,
    pub serial: String,
}

impl ScanDetails {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dpi: f64,
        frame_name: &str,
        frame_id: i16,
        take: i64,
        field_width_cm: f64,
        integration_time: i64,
        white_target: f64,
        scanner: &str,
        serial: &str,
    ) -> ScanDetails {
        ScanDetails {
            dpi,
            frame_name: frame_name.into(),
            frame_id,
            take,
            field_width_cm,
            integration_time,
            white_target,
            scanner: scanner.into(),
            serial: serial.into(),
        }
    }
}

pub fn document_from_scan(image: Image, d: &ScanDetails, setting: ImageSetting) -> ScanDocument {
    let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    let meta = ScanMetadata {
        format_version: 1,
        encoding: ENCODING_SQRT16.into(),
        dpi: d.dpi,
        software: SOFTWARE.into(),
        scanner: some(&d.scanner),
        serial: some(&d.serial),
        frame_name: some(&d.frame_name),
        take: Some(d.take),
        field_width_cm: Some(d.field_width_cm),
        integration_time: Some(d.integration_time),
        dark_std_dev: None,
        white_target: Some(d.white_target),
        extra: Default::default(),
    };
    let source = SourceInfo::scanner_848(d.dpi, d.frame_id, 2.0, &d.serial);
    ScanDocument::new(image, d.dpi, setting, meta, source)
}
