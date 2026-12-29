//! Shared steps between the CLI and the app: default settings per film and turning a finished
//! scan into a document. Fitting and rendering a setting live in `develop`.

use crate::document::{DateTime, ENCODING_SQRT16, SOFTWARE, ScanDocument, SourceInfo};
use crate::image::Image;
use crate::provenance::{CropCm, PartialScan, Provenance};
use crate::settings::{ImageCorrection, ImageSetting, ScanMetadata};

pub use crate::develop::{EngineKind, Film};

/// Opens a 3F scan, or a TIFF that holds FlexColor data (a 3F that another program re-saved).
pub fn open_scan_file(path: &std::path::Path) -> crate::Result<ScanDocument> {
    ScanDocument::open(path).or_else(|_| {
        ScanDocument::import_tiff(
            path,
            crate::document::PixelEncoding::FlexColorGamma2,
            default_setting(Film::ColorNegative),
            SOFTWARE,
        )
    })
}

/// A scan file's linear pixels and whether its film is positive: what the scanner simulator
/// needs to scan it again.
pub fn open_film_pixels(path: &std::path::Path) -> crate::Result<(Image, bool)> {
    let doc = open_scan_file(path)?;
    let positive = crate::develop::film(&doc.current()).is_positive();
    let image = doc.image.load()?;
    let image = std::sync::Arc::try_unwrap(image).unwrap_or_else(|a| (*a).clone());
    Ok((image, positive))
}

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
    /// Further driver facts for the provenance block; empty when unknown.
    pub driver: DriverFacts,
}

/// Provenance values beyond `ScanDetails`' core fields.
#[derive(Clone, Debug, Default)]
pub struct DriverFacts {
    pub shutter: Option<i64>,
    pub take_one_dpi: Option<f64>,
    pub firmware: Option<String>,
    pub calibration_reused: Option<bool>,
    pub calibration_age_secs: Option<i64>,
    pub calibration_taken: Option<i64>,
    pub crop_cm: Option<CropCm>,
    pub scan_time: Option<i64>,
    /// Carriage steps autofocus moved both carriages by; None when it did not move them.
    pub focus_offset: Option<f64>,
    /// Whether autofocus ran, for the 3F's `AutoFocus` flag; None when unknown.
    pub autofocus: Option<bool>,
    pub partial: Option<PartialScan>,
}

/// The document of a finished scan, created (and last modified) at `now`. It starts without a
/// crop: one in `setting` was made on another picture.
pub fn document_from_scan(
    image: Image,
    d: &ScanDetails,
    mut setting: ImageSetting,
    now: DateTime,
) -> ScanDocument {
    crate::crop::clear_crop(&mut setting);
    if let Some(on) = d.driver.autofocus {
        setting.description.get_or_insert_default().auto_focus = Some(on);
    }
    let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    let mut meta = ScanMetadata {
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
    let g = &d.driver;
    Provenance {
        scan_time: g.scan_time,
        take: Some(d.take),
        take_one_dpi: g.take_one_dpi,
        field_width_cm: Some(d.field_width_cm),
        integration_time: Some(d.integration_time),
        shutter: g.shutter,
        white_target: Some(d.white_target),
        frame_name: some(&d.frame_name),
        frame_id: Some(i64::from(d.frame_id)),
        scanner: some(&d.scanner),
        serial: some(&d.serial),
        firmware: g.firmware.clone(),
        calibration_reused: g.calibration_reused,
        calibration_age_secs: g.calibration_age_secs,
        calibration_taken: g.calibration_taken,
        crop_cm: g.crop_cm,
        focus_offset: g.focus_offset,
        partial: g.partial,
        ..Provenance::new(SOFTWARE, d.dpi)
    }
    .store(&mut meta);
    let source = SourceInfo::scanner_848_at(d.dpi, d.frame_id, 2.0, &d.serial, SOFTWARE, now);
    ScanDocument::new_at(image, d.dpi, setting, meta, source, now)
}
