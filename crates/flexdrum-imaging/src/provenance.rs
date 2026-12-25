//! Scan provenance: what the driver knew when the scan was made, kept in a versioned block of the
//! Flexdrum metadata (`ScanMetadata::extra["Provenance"]`) like the gray mix key. Strict FlexColor
//! saves drop the whole Flexdrum block, so FlexColor files never carry it.
//!
//! Every value is optional except the version and software name. Values only the hardware can
//! supply (focus offset) stay empty until the driver reports them.

use serde::{Deserialize, Serialize};

use crate::settings::ScanMetadata;

/// Key inside `ScanMetadata::extra`.
pub const PROVENANCE_KEY: &str = "Provenance";
/// Bumped when a field changes meaning. Readers ignore fields they do not know.
pub const PROVENANCE_VERSION: i64 = 1;

/// Crop in cm from the frame's top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CropCm {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Provenance {
    pub version: i64,
    /// Software name and version that wrote the scan.
    pub software: String,
    /// Scan start, seconds since the Unix epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scan_time: Option<i64>,
    /// True optical resolution of the delivered pixels.
    pub optical_dpi: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take: Option<i64>,
    /// Optical resolution at take 1 for the same field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take_one_dpi: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_width_cm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub integration_time: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shutter: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub white_target: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_name: Option<String>,
    /// Frame or holder code (FlexColor's frame id).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scanner: Option<String>,
    /// Identifies the owner's unit: left out of TIFF exports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// Scanner firmware revision from the inquiry, e.g. "R185".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration_reused: Option<bool>,
    /// Age of the dark/white calibration at scan time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration_age_secs: Option<i64>,
    /// When the dark/white calibration was measured, seconds since the Unix epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration_taken: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop_cm: Option<CropCm>,
    /// Carriage steps autofocus moved both carriages by (`flextight::focus`); absent when it
    /// did not run or found no clear peak.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus_offset: Option<f64>,
    /// The scan stopped early (the connection was lost) and holds only the rows received.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partial: Option<PartialScan>,
}

/// How much of a scan that stopped early was received.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartialScan {
    pub rows: u32,
    pub planned_rows: u32,
}

/// The scanner profile an export's colors came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProfileUsed {
    pub name: String,
    /// SHA-256 of the profile file, in hex.
    pub sha256: String,
}

/// JSON for the ImageDescription tag of an export: the scan's provenance without the serial,
/// and the scanner profile when the export used one. None when there is neither.
pub fn export_json(scan: Option<&Provenance>, input: Option<&ProfileUsed>) -> Option<String> {
    #[derive(Serialize)]
    struct Block<'a> {
        #[serde(flatten)]
        scan: Option<Provenance>,
        #[serde(skip_serializing_if = "Option::is_none")]
        input_profile: Option<&'a ProfileUsed>,
    }
    if scan.is_none() && input.is_none() {
        return None;
    }
    let scan = scan.map(|p| Provenance {
        serial: None,
        ..p.clone()
    });
    let block = Block {
        scan,
        input_profile: input,
    };
    serde_json::to_string(&serde_json::json!({ "flexdrum": block })).ok()
}

impl Provenance {
    pub fn new(software: &str, optical_dpi: f64) -> Provenance {
        Provenance {
            version: PROVENANCE_VERSION,
            software: software.into(),
            optical_dpi,
            ..Default::default()
        }
    }

    /// The block stored in a scan's metadata, if it has one this reader understands.
    pub fn of(meta: &ScanMetadata) -> Option<Provenance> {
        let p: Provenance = plist::from_value(meta.extra.get(PROVENANCE_KEY)?).ok()?;
        (p.version >= 1).then_some(p)
    }

    pub fn store(&self, meta: &mut ScanMetadata) {
        if let Ok(v) = plist::to_value(self) {
            meta.extra.insert(PROVENANCE_KEY.into(), v);
        }
    }

    /// Human readable lines for `flexctl inspect` and info panels.
    pub fn lines(&self) -> Vec<String> {
        fn opt<T: std::fmt::Display>(v: &Option<T>) -> String {
            v.as_ref().map_or("-".into(), |v| v.to_string())
        }
        let age = age_text;
        let mut out = vec![
            format!("{} (provenance v{})", self.software, self.version),
            format!(
                "scanned {}, {:.0} dpi optical, take {} (take 1: {} dpi), field {} cm",
                self.scan_time.map_or("-".into(), utc),
                self.optical_dpi,
                opt(&self.take),
                self.take_one_dpi.map_or("-".into(), |v| format!("{v:.0}")),
                self.field_width_cm
                    .map_or("-".into(), |v| format!("{v:.3}")),
            ),
            format!(
                "exposure integration {}, shutter {}, white target {}, focus offset {}",
                opt(&self.integration_time),
                opt(&self.shutter),
                self.white_target.map_or("-".into(), |v| format!("{v:.0}")),
                opt(&self.focus_offset),
            ),
            format!(
                "frame {} (code {}), scanner {} serial {} firmware {}",
                opt(&self.frame_name),
                opt(&self.frame_id),
                opt(&self.scanner),
                opt(&self.serial),
                opt(&self.firmware),
            ),
        ];
        let cal = match self.calibration_reused {
            None => "unknown".to_string(),
            Some(r) => format!(
                "{}, {} old, taken {}",
                if r {
                    "reused"
                } else {
                    "measured for this scan"
                },
                self.calibration_age_secs.map_or("-".into(), age),
                self.calibration_taken.map_or("-".into(), utc),
            ),
        };
        out.push(format!("calibration {cal}"));
        if let Some(c) = &self.crop_cm {
            out.push(format!(
                "crop {:.2}, {:.2}, {:.2} x {:.2} cm",
                c.left, c.top, c.width, c.height
            ));
        }
        if let Some(p) = &self.partial {
            out.push(format!(
                "partial scan: {} of {} rows (the scan stopped early)",
                p.rows, p.planned_rows
            ));
        }
        out
    }
}

/// "40 s", "3 min" or "1.5 h".
pub fn age_text(s: i64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{:.1} h", s as f64 / 3600.0),
    }
}

/// `2026-12-05 14:03 UTC` from Unix seconds.
pub fn utc(t: i64) -> String {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y}-{m:02}-{d:02} {:02}:{:02} UTC",
        secs / 3600,
        secs % 3600 / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_formats_known_instants() {
        assert_eq!(utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc(1_780_000_000), "2026-05-28 20:26 UTC");
    }

    #[test]
    fn lines_describe_calibration_and_blanks() {
        let mut p = Provenance::new("Flexdrum 0.1.0", 3200.0);
        p.calibration_reused = Some(true);
        p.calibration_age_secs = Some(95);
        p.calibration_taken = Some(1_780_000_000);
        p.integration_time = Some(1234);
        let t = p.lines().join("\n");
        assert!(
            t.contains("calibration reused, 1 min old, taken 2026-05-28 20:26 UTC"),
            "{t}"
        );
        assert!(
            t.contains("integration 1234") && t.contains("focus offset -"),
            "{t}"
        );
    }

    #[test]
    fn export_json_drops_the_serial_and_empty_fields() {
        let mut p = Provenance::new("Flexdrum 0.1.0", 3200.0);
        p.serial = Some("X1".into());
        p.take = Some(1);
        let j = export_json(Some(&p), None).unwrap();
        assert!(!j.contains("X1") && !j.contains("focus_offset"), "{j}");
        assert!(j.contains("\"take\":1"), "{j}");
        assert!(!j.contains("input_profile"), "{j}");
    }

    #[test]
    fn export_json_names_the_scanner_profile_with_or_without_a_scan_block() {
        let used = ProfileUsed {
            name: "My 848".into(),
            sha256: "ab12".into(),
        };
        let want = r#""input_profile":{"name":"My 848","sha256":"ab12"}"#;
        let p = Provenance::new("Flexdrum 0.1.0", 3200.0);
        let j = export_json(Some(&p), Some(&used)).unwrap();
        assert!(j.contains(want) && j.contains("optical_dpi"), "{j}");
        let j = export_json(None, Some(&used)).unwrap();
        assert_eq!(j, format!("{{\"flexdrum\":{{{want}}}}}"));
        assert_eq!(export_json(None, None), None);
    }
}
