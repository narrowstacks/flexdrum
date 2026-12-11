//! The one place a scanner's `ScanInfo` becomes the imaging crate's `ScanDetails`, and a
//! received scan becomes its document ([`finish_scan`]).
//!
//! `flexdrum-imaging` cannot see `flextight` types, and the scanner crates must not depend on
//! imaging, so the app and `flexctl` share this thin crate instead of each copying the mapping.

pub mod finish;
pub mod report;

pub use finish::{FitRequest, FramePlan, ScanLook, finish_scan};

use flexdrum_imaging::provenance::{CropCm, PartialScan};
use flexdrum_imaging::workflow::{DriverFacts, ScanDetails};
use flextight::focus::FocusUse;
use flextight::scanner::ScanInfo;
use flextight::usage::Date;

/// The calendar date of a local time, for the service interval. The one conversion the app and
/// `flexctl` share.
pub fn usage_date(date: chrono::NaiveDate) -> Date {
    use chrono::Datelike;
    Date {
        year: date.year() as u16,
        month: date.month() as u8,
        day: date.day() as u8,
    }
}

/// Everything a scan's metadata needs, straight from the acquisition. The scanner serial is
/// left empty unless `include_serial` is set.
pub fn scan_details(info: &ScanInfo, include_serial: bool) -> ScanDetails {
    ScanDetails {
        dpi: f64::from(info.plan.dpi),
        frame_name: info.frame.name.into(),
        frame_id: info.frame.id as i16,
        take: i64::from(info.plan.take),
        field_width_cm: f64::from(info.plan.field_width_cm),
        integration_time: i64::from(info.integration_time),
        white_target: f64::from(info.white_target),
        scanner: info.scanner.clone(),
        serial: if include_serial {
            info.serial.clone()
        } else {
            String::new()
        },
        driver: DriverFacts {
            shutter: Some(i64::from(info.shutter)),
            take_one_dpi: Some(f64::from(info.plan.take_one_dpi)),
            firmware: Some(info.firmware.clone()).filter(|f| !f.is_empty()),
            calibration_reused: Some(info.calibration.reused),
            calibration_age_secs: Some(info.calibration.age.as_secs() as i64),
            calibration_taken: Some(info.calibration.taken),
            crop_cm: Some(CropCm {
                left: f64::from(info.crop_cm.left),
                top: f64::from(info.crop_cm.top),
                width: f64::from(info.crop_cm.width),
                height: f64::from(info.crop_cm.height),
            }),
            scan_time: Some(info.scan_time),
            focus_offset: match info.focus {
                FocusUse::Corrected(by) => Some(f64::from(by)),
                FocusUse::Off | FocusUse::NoPeak => None,
            },
            autofocus: Some(info.focus != FocusUse::Off),
            partial: None,
        },
    }
}

/// [`scan_details`] for a scan that stopped after `rows` of its planned rows: the crop's height
/// is what was received, and the provenance says the scan is partial.
pub fn partial_details(info: &ScanInfo, rows: u32, include_serial: bool) -> ScanDetails {
    let mut d = scan_details(info, include_serial);
    let planned = info.plan.lines;
    if let Some(c) = d.driver.crop_cm.as_mut() {
        c.height *= f64::from(rows) / f64::from(planned.max(1));
    }
    d.driver.partial = Some(PartialScan {
        rows,
        planned_rows: planned,
    });
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use flextight::frames::FRAMES_848;

    #[test]
    fn usage_date_is_the_calendar_date() {
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        assert_eq!(
            usage_date(d),
            Date {
                year: 2026,
                month: 12,
                day: 7
            }
        );
    }

    use flextight::scanner::{CalibrationUse, ScanPlan};
    use std::time::Duration;

    pub(crate) fn info() -> ScanInfo {
        ScanInfo {
            plan: ScanPlan {
                dpi: 1600.0,
                take: 2,
                field_width_cm: 4.5,
                take_one_dpi: 3200.0,
                x: 0,
                y: 0,
                width: 100,
                lines: 100,
                ccd_pos: 0,
                optic_pos: 0,
                drum_pos: 0,
            },
            integration_time: 5000,
            shutter: 7,
            frame: FRAMES_848[0],
            white_target: 15000.5,
            scanner: "Hasselblad Flextight 848".into(),
            serial: "SN123".into(),
            firmware: "R185".into(),
            crop_cm: flextight::scanner::CropCm {
                left: 0.5,
                top: 1.5,
                width: 2.5,
                height: 3.5,
            },
            calibration: CalibrationUse {
                reused: true,
                age: Duration::from_secs(90),
                taken: 1_700_000_000,
            },
            scan_time: 1_700_000_100,
            focus: Default::default(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn every_field_lands_where_it_should() {
        let i = info();
        let d = scan_details(&i, true);
        assert_eq!(d.dpi, 1600.0);
        assert_eq!(d.frame_name, i.frame.name);
        assert_eq!(d.frame_id, i.frame.id as i16);
        assert_eq!(d.take, 2);
        assert_eq!(d.field_width_cm, 4.5);
        assert_eq!(d.integration_time, 5000);
        assert_eq!(d.white_target, 15000.5);
        assert_eq!(d.scanner, "Hasselblad Flextight 848");
        assert_eq!(d.serial, "SN123");
        let f = d.driver;
        assert_eq!(f.shutter, Some(7));
        assert_eq!(f.take_one_dpi, Some(3200.0));
        assert_eq!(f.firmware.as_deref(), Some("R185"));
        assert_eq!(f.calibration_reused, Some(true));
        assert_eq!(f.calibration_age_secs, Some(90));
        assert_eq!(f.calibration_taken, Some(1_700_000_000));
        let c = f.crop_cm.unwrap();
        assert_eq!((c.left, c.top, c.width, c.height), (0.5, 1.5, 2.5, 3.5));
        assert_eq!(f.scan_time, Some(1_700_000_100));
        assert_eq!(f.focus_offset, None);
        assert_eq!(f.autofocus, Some(false));
        let mut focused = info();
        focused.focus = flextight::focus::FocusUse::Corrected(-350);
        let f = scan_details(&focused, false).driver;
        assert_eq!((f.focus_offset, f.autofocus), (Some(-350.0), Some(true)));
        focused.focus = flextight::focus::FocusUse::NoPeak;
        let f = scan_details(&focused, false).driver;
        assert_eq!((f.focus_offset, f.autofocus), (None, Some(true)));
    }

    #[test]
    fn a_partial_scan_is_cropped_to_the_rows_received_and_says_so() {
        let d = partial_details(&info(), 40, false);
        let c = d.driver.crop_cm.unwrap();
        assert!((c.height - 3.5 * 0.4).abs() < 1e-9, "{c:?}");
        assert_eq!((c.left, c.top, c.width), (0.5, 1.5, 2.5));
        assert_eq!(
            d.driver.partial,
            Some(PartialScan {
                rows: 40,
                planned_rows: 100
            })
        );
        assert_eq!(scan_details(&info(), false).driver.partial, None);
    }

    #[test]
    fn serial_is_dropped_unless_included() {
        assert_eq!(scan_details(&info(), false).serial, "");
    }

    #[test]
    fn empty_firmware_is_unknown() {
        let mut i = info();
        i.firmware.clear();
        assert_eq!(scan_details(&i, true).driver.firmware, None);
    }
}
