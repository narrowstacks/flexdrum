//! Shared steps between the CLI and the app: default settings per film and turning a finished
//! scan into a document. Fitting and rendering a setting live in `develop`.

use crate::document::{ENCODING_SQRT16, SOFTWARE, ScanDocument, SourceInfo};
use crate::image::Image;
use crate::settings::{ImageCorrection, ImageSetting, ScanMetadata};

pub use crate::develop::{EngineKind, Film};

pub fn default_setting(film: Film) -> ImageSetting {
    let (name, mut c) = match film {
        Film::Positive => ("Positive", ImageCorrection::positive()),
        Film::ColorNegative => ("Color negative", ImageCorrection::color_negative()),
        Film::BwNegative => ("B&W negative", ImageCorrection::bw_negative()),
        Film::BwPositive => ("B&W positive", ImageCorrection::bw_positive()),
    };
    if film == Film::ColorNegative {
        c.remove_cast_highlight = Some(true);
        c.remove_cast_shadow = Some(true);
    }
    ImageSetting::new(name, c)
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
