//! Read-only backup of a scanner's per-unit state (docs/roadmap/scanner-state-backup.md): every
//! mode page the driver reads, raw and parsed, so focus points, CCD center, defect spans, board
//! ids and firmware versions are never lost. Nothing here writes to the scanner, and there is no
//! restore: restoring would mean writing flash.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::pages::{self, Select};
use crate::scanner::Scanner;
use crate::trace::hex;

/// The (page, select) reads FlexColor makes when it connects and before a scan
/// (docs/re/scanner-lifecycle.md §2.2, §2.5, §2.6): ScannerStatus, ExtConf, the user and factory
/// CCD and Focus copies, Registry, Conf, the live and factory Drum page and Mainboard.
pub const CONNECT_READS: &[(u8, Select)] = &[
    (pages::SCANNER_STATUS, Select::Live),
    (pages::EXT_CONF, Select::Live),
    (pages::CCD, Select::User),
    (pages::REGISTRY, Select::Live),
    (pages::FOCUS, Select::User),
    (pages::CCD, Select::Factory),
    (pages::FOCUS, Select::Factory),
    (pages::CONF, Select::Live),
    (pages::DRUM, Select::Live),
    (pages::DRUM, Select::Factory),
    (pages::MAINBOARD, Select::Live),
];

/// Every other page and select the driver knows (0x20..0x29, selects 0..2). FlexColor is not
/// known to read these, so they are only read on request.
pub fn extra_reads() -> Vec<(u8, Select)> {
    let mut out = Vec::new();
    for page in pages::MAINBOARD..=pages::REGISTRY {
        for sel in [Select::Live, Select::User, Select::Factory] {
            if !CONNECT_READS.contains(&(page, sel)) {
                out.push((page, sel));
            }
        }
    }
    out
}

pub fn page_name(page: u8) -> &'static str {
    match page {
        pages::MAINBOARD => "Mainboard",
        pages::CCD => "CCD",
        pages::DRUM => "Drum",
        pages::FOCUS => "Focus",
        pages::MOTOR_CONV => "MotorConv",
        pages::EXT_CONF => "ExtConf",
        pages::CONF => "Conf",
        pages::SCANNER_STATUS => "ScannerStatus",
        pages::TIMING => "Timing",
        pages::REGISTRY => "Registry",
        _ => "unknown",
    }
}

/// One MODE SENSE read: the bytes or why it failed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageRead {
    pub page: u8,
    pub select: u8,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parsed: Option<Value>,
}

/// What a scanner held at one moment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub format: u32,
    /// Seconds since the Unix epoch.
    pub taken: i64,
    pub scanner: String,
    pub serial: String,
    pub firmware: String,
    pub inquiry: String,
    pub pages: Vec<PageRead>,
    /// The optical calibration the driver derives from the Focus and CCD pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<Value>,
}

fn parse(page: u8, b: &[u8]) -> Option<Value> {
    Some(match page {
        pages::MAINBOARD => {
            let m = pages::Mainboard::parse(b).ok()?;
            json!({
                "black_pixels": m.black_pixels,
                "shutter": m.shutter,
                "black_offset": m.black_offset,
                "common_gain": m.common_gain,
                "integration_time": m.integration_time,
                "buffer_lines": m.buffer_lines,
            })
        }
        pages::EXT_CONF => {
            let x = pages::ExtConf::parse(b).ok()?;
            json!({
                "sdram_size": x.sdram_size,
                "mainboard_id": x.mainboard_id,
                "ccd_board_id": x.ccd_board_id,
                "main_fpga_id": x.main_fpga_id,
                "ccd_fpga_id": x.ccd_fpga_id,
                "main_fpga_hw_id": x.main_fpga_hw_id,
                "sensor_id": x.sensor_id,
                "line_gap": x.line_gap,
                "ccd_temperature": x.ccd_temperature,
                "outside_temperature": x.outside_temperature,
            })
        }
        pages::CONF => {
            let c = pages::Conf::parse(b).ok()?;
            json!({
                "imacon_id": c.imacon_id,
                "scanner_id": c.scanner_id,
                "mainboard_id": c.mainboard_id,
                "ccd_board_id": c.ccd_board_id,
            })
        }
        pages::SCANNER_STATUS => {
            let s = pages::ScannerStatus::parse(b).ok()?;
            json!({
                "table_down": s.table_down,
                "slide_mode": s.slide_mode,
                "feeder_type": s.feeder_type,
                "drawer_state": s.drawer_state,
                "zoom_box_state": s.zoom_box_state,
                "foil_mounted": s.foil_mounted,
                "bottom_drawer_out": s.bottom_drawer_out,
            })
        }
        pages::FOCUS => {
            let pts = pages::parse_focus(b).ok()?;
            Value::Array(
                pts.iter()
                    .map(|p| json!({"ccd_pos": p.ccd_pos, "optic_pos": p.optic_pos, "dpi_x100": p.dpi_x100}))
                    .collect(),
            )
        }
        pages::CCD => {
            let c = pages::parse_ccd(b).ok()?;
            json!({ "x_center": c.x_center, "y_center": c.y_center, "bad": c.bad })
        }
        pages::DRUM => json!({ "drum_home": pages::drum_home(b) }),
        _ => return None,
    })
}

/// Reads one page with the driver's own MODE SENSE logic.
pub fn read(scanner: &mut Scanner, page: u8, select: Select) -> PageRead {
    let r = scanner.read_page(page, select);
    let (raw, error, parsed) = match &r {
        Ok(b) => (Some(hex(b)), None, parse(page, b)),
        Err(e) => (None, Some(e.to_string()), None),
    };
    PageRead {
        page,
        select: select as u8,
        name: page_name(page).into(),
        raw,
        error,
        parsed,
    }
}

/// Reads `reads` and the derived optical calibration. A page that fails is kept with its error.
pub fn capture(scanner: &mut Scanner, reads: &[(u8, Select)], taken: i64) -> Snapshot {
    let pages = reads.iter().map(|&(p, s)| read(scanner, p, s)).collect();
    let calibration = scanner.load_calibration().ok().map(|c| {
        json!({
            "points": c.points,
            "x_center": c.x_center,
            "drum_start": c.drum_start,
            "factory": c != crate::optics::Calibration::DEFAULT,
        })
    });
    let (name, serial) = scanner.identity();
    Snapshot {
        format: 1,
        taken,
        scanner: name.to_string(),
        serial: serial.to_string(),
        firmware: scanner.inquiry.revision(),
        inquiry: hex(&scanner.inquiry.raw),
        pages,
        calibration,
    }
}

/// What changed between two snapshots of one scanner, one line per difference.
pub fn diff(old: &Snapshot, new: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    if old.firmware != new.firmware {
        out.push(format!("firmware {} -> {}", old.firmware, new.firmware));
    }
    if old.serial != new.serial {
        out.push(format!("serial {} -> {}", old.serial, new.serial));
    }
    for n in &new.pages {
        let Some(o) = old
            .pages
            .iter()
            .find(|o| o.page == n.page && o.select == n.select)
        else {
            continue;
        };
        // The live status pages change with every scan; their values are not unit state.
        if matches!(n.page, pages::SCANNER_STATUS | pages::MAINBOARD) && n.select == 0 {
            continue;
        }
        if o.raw != n.raw {
            let what = match (&o.parsed, &n.parsed) {
                (Some(a), Some(b)) if a != b => format!("{a} -> {b}"),
                _ => format!(
                    "{} -> {}",
                    o.raw.as_deref().or(o.error.as_deref()).unwrap_or("-"),
                    n.raw.as_deref().or(n.error.as_deref()).unwrap_or("-")
                ),
            };
            out.push(format!(
                "page {:#04x} ({}) select {}: {what}",
                n.page, n.name, n.select
            ));
        }
    }
    out
}

/// What [`store`] did.
#[derive(Debug)]
pub struct Stored {
    /// The snapshot written, or None when nothing changed since the last one.
    pub written: Option<PathBuf>,
    /// The snapshot compared against, if there was one.
    pub previous: Option<PathBuf>,
    pub changes: Vec<String>,
}

/// Keeps `snap` in `dir` (one folder per scanner serial): the first snapshot always, later ones
/// only when something differs from the newest one there. Files are `state-<label>.json`.
pub fn store(dir: &Path, snap: &Snapshot, label: &str) -> std::io::Result<Stored> {
    std::fs::create_dir_all(dir)?;
    let mut existing: Vec<(i64, PathBuf)> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("state-") && n.ends_with(".json"))
        })
        .filter_map(|p| {
            let s: Snapshot = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
            Some((s.taken, p))
        })
        .collect();
    existing.sort();
    let previous = existing.last().map(|(_, p)| p.clone());
    let changes = match &previous {
        Some(p) => {
            let old: Snapshot =
                serde_json::from_slice(&std::fs::read(p)?).map_err(std::io::Error::other)?;
            diff(&old, snap)
        }
        None => Vec::new(),
    };
    let written = if previous.is_none() || !changes.is_empty() {
        let path = dir.join(format!("state-{label}.json"));
        let json = serde_json::to_vec_pretty(snap).map_err(std::io::Error::other)?;
        std::fs::write(&path, json)?;
        Some(path)
    } else {
        None
    };
    Ok(Stored {
        written,
        previous,
        changes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Sim848, test_chart};

    fn snapshot() -> Snapshot {
        let mut s = Scanner::open(Box::new(Sim848::new(test_chart))).unwrap();
        capture(&mut s, CONNECT_READS, 1_700_000_000)
    }

    #[test]
    fn snapshot_holds_every_page_the_driver_parses() {
        let snap = snapshot();
        assert_eq!(snap.serial, "SIM0000848");
        assert_eq!(snap.firmware, "R185");
        for page in [
            pages::MAINBOARD,
            pages::EXT_CONF,
            pages::CONF,
            pages::SCANNER_STATUS,
            pages::FOCUS,
            pages::CCD,
            pages::DRUM,
        ] {
            let r = snap
                .pages
                .iter()
                .find(|r| r.page == page)
                .unwrap_or_else(|| panic!("{page:#x}"));
            assert!(r.raw.is_some() && r.parsed.is_some(), "{r:?}");
        }
        assert_eq!(snap.calibration.as_ref().unwrap()["factory"], false);
        // Extra reads cover the rest without repeating the connect reads.
        let extra = extra_reads();
        assert_eq!(extra.len() + CONNECT_READS.len(), 30);
    }

    #[test]
    fn store_keeps_the_first_and_changed_snapshots_only() {
        let dir = std::env::temp_dir().join(format!("flextight-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let snap = snapshot();
        let first = store(&dir, &snap, "1").unwrap();
        assert!(first.written.is_some() && first.previous.is_none());
        let mut later = snap.clone();
        later.taken += 60;
        let same = store(&dir, &later, "2").unwrap();
        assert!(same.written.is_none() && same.changes.is_empty());
        // A changed factory focus page is reported and kept.
        let focus = later
            .pages
            .iter_mut()
            .find(|p| p.page == pages::FOCUS && p.select == 2)
            .unwrap();
        focus.raw = Some(focus.raw.as_ref().unwrap().replace("0", "1"));
        later.taken += 60;
        let changed = store(&dir, &later, "3").unwrap();
        assert!(changed.written.is_some(), "{changed:?}");
        assert_eq!(changed.changes.len(), 1, "{:?}", changed.changes);
        assert!(changed.changes[0].contains("Focus"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
