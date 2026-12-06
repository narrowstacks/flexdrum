//! Roll cataloging (docs/roadmap/roll-cataloging-and-metadata.md): what is known about a roll of
//! film (camera, lens, stock, speed, development, dates, place, people, notes) and about each
//! frame where it differs. Frame values override roll values; unset ones inherit.
//!
//! A scan carries its roll and frame in the Flexdrum metadata block
//! (`ScanMetadata::extra["Roll"]` and `["Frame"]`), like provenance; strict FlexColor saves drop
//! the whole block and keep only their IPTC. Until the library exists, rolls also live as small
//! JSON files in the app's config folder ([`RollStore`]).
//!
//! The roll id has the roll fit's format (`roll::new_id`, "R" and 8 hex digits): when the frames
//! of a cataloged roll are fitted together, the fit takes the roll's id, so both name one roll.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::document::ScanDocument;
use crate::settings::ScanMetadata;
use crate::stocks::{Stock, StockDb};
use crate::{Error, Result};

/// Keys inside `ScanMetadata::extra`.
pub const ROLL_KEY: &str = "Roll";
pub const FRAME_KEY: &str = "Frame";
/// Bumped when a field changes meaning. Readers ignore fields they do not know.
pub const CATALOG_VERSION: i64 = 1;

/// How the film was developed. Every field is free text except the numbers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Development {
    /// C-41, E-6, ECN-2, B&W.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dilution: Option<String>,
    /// "9:30", "13 min".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temp_c: Option<f32>,
    /// Stops pushed (positive) or pulled (negative).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push_pull: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lab: Option<String>,
}

impl Development {
    pub fn is_empty(&self) -> bool {
        *self == Development::default()
    }

    /// One line: "Xtol 1:1, 9:30 at 20 C, +1".
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let dev = [&self.developer, &self.dilution]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        if !dev.is_empty() {
            parts.push(dev);
        }
        match (&self.time, self.temp_c) {
            (Some(t), Some(c)) => parts.push(format!("{t} at {c} C")),
            (Some(t), None) => parts.push(t.clone()),
            (None, Some(c)) => parts.push(format!("{c} C")),
            (None, None) => {}
        }
        if let Some(p) = self.push_pull.filter(|p| *p != 0.0) {
            parts.push(format!("{p:+}"));
        }
        if let Some(l) = &self.lab {
            parts.push(format!("lab {l}"));
        }
        parts.join(", ")
    }
}

/// A place: a name and, optionally, coordinates (decimal degrees, north and east positive).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lon: Option<f64>,
}

impl Place {
    pub fn coordinates(&self) -> Option<(f64, f64)> {
        match (self.lat, self.lon) {
            (Some(a), Some(o)) if (-90.0..=90.0).contains(&a) && (-180.0..=180.0).contains(&o) => {
                Some((a, o))
            }
            _ => None,
        }
    }
}

/// A roll of film.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Roll {
    pub version: i64,
    /// Identifies the roll (format of `roll::new_id`).
    pub id: String,
    /// The user's roll number or name, e.g. "2026-041".
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    /// "135", "120", "4x5".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// The stock as entered; resolved through the stock database.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stock: Option<String>,
    /// Box speed, when it differs from the stock database's or the stock is unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iso_box: Option<u32>,
    /// Exposure index the roll was shot at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ei: Option<u32>,
    #[serde(skip_serializing_if = "Development::is_empty")]
    pub development: Development,
    /// Dates as `YYYY-MM-DD` (see [`When::parse`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shot_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shot_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub developed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photographer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Roll {
    /// A new roll with a fresh id.
    pub fn new(label: &str) -> Roll {
        Roll {
            version: CATALOG_VERSION,
            id: crate::roll::new_id(),
            label: label.into(),
            ..Default::default()
        }
    }

    /// The roll's label, or its id when it has none.
    pub fn title(&self) -> &str {
        if self.label.trim().is_empty() {
            &self.id
        } else {
            &self.label
        }
    }
}

/// One frame of a roll: only what differs from the roll is set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameMeta {
    pub version: i64,
    /// The roll's id.
    pub roll: String,
    /// Frame (edge) number as printed on the film: "12", "12A", "00".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_no: Option<String>,
    /// When it was shot, `YYYY-MM-DD[ HH:MM[:SS]]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    /// f-number, e.g. 8.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aperture: Option<f32>,
    /// "1/125", "2", "1/2" (seconds).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shutter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ei: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Added to the roll's keywords.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// 0 to 5 stars.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl FrameMeta {
    pub fn new(roll: &Roll, frame_no: Option<String>) -> FrameMeta {
        FrameMeta {
            version: CATALOG_VERSION,
            roll: roll.id.clone(),
            frame_no,
            ..Default::default()
        }
    }
}

/// A scan's roll and frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub roll: Roll,
    pub frame: FrameMeta,
}

impl Catalog {
    pub fn new(roll: Roll, frame_no: Option<String>) -> Catalog {
        let frame = FrameMeta::new(&roll, frame_no);
        Catalog { roll, frame }
    }

    /// The block stored in a scan's metadata, when it has one this reader understands.
    pub fn of(meta: &ScanMetadata) -> Option<Catalog> {
        let roll: Roll = plist::from_value(meta.extra.get(ROLL_KEY)?).ok()?;
        if roll.version < 1 {
            return None;
        }
        let frame = meta
            .extra
            .get(FRAME_KEY)
            .and_then(|v| plist::from_value::<FrameMeta>(v).ok())
            .unwrap_or_else(|| FrameMeta::new(&roll, None));
        Some(Catalog { roll, frame })
    }

    pub fn store(&self, meta: &mut ScanMetadata) {
        let mut roll = self.roll.clone();
        roll.version = roll.version.max(CATALOG_VERSION);
        let mut frame = self.frame.clone();
        frame.version = frame.version.max(CATALOG_VERSION);
        frame.roll = roll.id.clone();
        if let (Ok(r), Ok(f)) = (plist::to_value(&roll), plist::to_value(&frame)) {
            meta.extra.insert(ROLL_KEY.into(), r);
            meta.extra.insert(FRAME_KEY.into(), f);
        }
    }

    pub fn remove(meta: &mut ScanMetadata) {
        meta.extra.remove(ROLL_KEY);
        meta.extra.remove(FRAME_KEY);
    }

    /// The values that apply to this frame: frame values over roll values, the stock resolved
    /// through `stocks`.
    pub fn resolve(&self, stocks: Option<&StockDb>) -> Resolved {
        let (r, f) = (&self.roll, &self.frame);
        let stock = r
            .stock
            .as_deref()
            .and_then(|s| stocks.and_then(|db| db.find(s)).cloned());
        let date = f
            .date
            .as_deref()
            .or(r.shot_from.as_deref())
            .and_then(When::parse);
        let mut keywords = r.keywords.clone();
        for k in &f.keywords {
            if !keywords.iter().any(|x| x.eq_ignore_ascii_case(k)) {
                keywords.push(k.clone());
            }
        }
        let location = f.location.clone().or_else(|| r.location.clone());
        let mut development = r.development.clone();
        if development.process.is_none() {
            development.process = stock.as_ref().map(|s| s.process.clone());
        }
        Resolved {
            roll_id: r.id.clone(),
            roll_label: Some(r.label.clone()).filter(|l| !l.trim().is_empty()),
            frame_no: f.frame_no.clone().filter(|s| !s.trim().is_empty()),
            camera: nonempty(f.camera.as_ref().or(r.camera.as_ref())),
            lens: nonempty(f.lens.as_ref().or(r.lens.as_ref())),
            format: nonempty(r.format.as_ref()),
            stock_name: stock
                .as_ref()
                .map(|s| s.name.clone())
                .or_else(|| nonempty(r.stock.as_ref())),
            iso_box: r.iso_box.or(stock.as_ref().map(|s| s.iso)),
            ei: f
                .ei
                .or(r.ei)
                .or(r.iso_box)
                .or(stock.as_ref().map(|s| s.iso)),
            stock,
            development,
            developed: r.developed.as_deref().and_then(When::parse),
            date,
            shot_from: r.shot_from.as_deref().and_then(When::parse),
            shot_to: r.shot_to.as_deref().and_then(When::parse),
            aperture: f.aperture.filter(|a| *a > 0.0),
            shutter: f.shutter.as_deref().and_then(parse_shutter),
            location,
            caption: nonempty(f.caption.as_ref()),
            keywords,
            photographer: nonempty(r.photographer.as_ref()),
            copyright: nonempty(r.copyright.as_ref()),
            rating: f.rating.map(|r| r.min(5)),
            roll_notes: Some(r.notes.clone()).filter(|n| !n.trim().is_empty()),
            frame_notes: Some(f.notes.clone()).filter(|n| !n.trim().is_empty()),
        }
    }
}

fn nonempty(s: Option<&String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// What applies to one frame, ready for the metadata writers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    pub roll_id: String,
    pub roll_label: Option<String>,
    pub frame_no: Option<String>,
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub format: Option<String>,
    pub stock: Option<Stock>,
    /// The stock database's name when it knows the stock, else the text entered.
    pub stock_name: Option<String>,
    pub iso_box: Option<u32>,
    /// The speed the frame was exposed at: frame EI, roll EI, else the box speed.
    pub ei: Option<u32>,
    pub development: Development,
    pub developed: Option<When>,
    /// When the frame was shot: its own date, else the roll's first day.
    pub date: Option<When>,
    pub shot_from: Option<When>,
    pub shot_to: Option<When>,
    pub aperture: Option<f32>,
    /// Exposure time in seconds as a fraction.
    pub shutter: Option<(u32, u32)>,
    pub location: Option<Place>,
    pub caption: Option<String>,
    pub keywords: Vec<String>,
    pub photographer: Option<String>,
    pub copyright: Option<String>,
    pub rating: Option<u8>,
    pub roll_notes: Option<String>,
    pub frame_notes: Option<String>,
}

impl Resolved {
    /// The camera's maker (its first word) and model (the whole name), as EXIF wants them.
    pub fn camera_make_model(&self) -> Option<(String, String)> {
        let c = self.camera.as_ref()?;
        let make = c.split_whitespace().next().unwrap_or(c).to_string();
        Some((make, c.clone()))
    }

    /// The frame number as an integer, when it is one ("12" yes, "12A" no).
    pub fn exposure_number(&self) -> Option<u32> {
        self.frame_no.as_ref()?.trim().parse().ok()
    }
}

/// A date with an optional time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct When {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub time: Option<(u8, u8, u8)>,
}

impl When {
    /// `YYYY-MM-DD`, `YYYY:MM:DD`, optionally followed by ` HH:MM[:SS]` or `THH:MM[:SS]`.
    pub fn parse(s: &str) -> Option<When> {
        let s = s.trim();
        let (date, time) = match s.find(['T', ' ']) {
            Some(i) => (&s[..i], Some(s[i + 1..].trim())),
            None => (s, None),
        };
        let mut d = date.split(['-', ':', '/']);
        let year: u16 = d.next()?.parse().ok()?;
        let month: u8 = d.next()?.parse().ok()?;
        let day: u8 = d.next()?.parse().ok()?;
        if d.next().is_some()
            || !(1800..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
        {
            return None;
        }
        let time = match time.filter(|t| !t.is_empty()) {
            None => None,
            Some(t) => {
                let mut p = t.split(':');
                let h: u8 = p.next()?.parse().ok()?;
                let m: u8 = p.next()?.parse().ok()?;
                let sec: u8 = p.next().map_or(Some(0), |v| v.parse().ok())?;
                if h > 23 || m > 59 || sec > 59 || p.next().is_some() {
                    return None;
                }
                Some((h, m, sec))
            }
        };
        Some(When {
            year,
            month,
            day,
            time,
        })
    }

    /// EXIF's `YYYY:MM:DD HH:MM:SS`; a date without a time gets midnight.
    pub fn exif(&self) -> String {
        let (h, m, s) = self.time.unwrap_or((0, 0, 0));
        format!(
            "{:04}:{:02}:{:02} {h:02}:{m:02}:{s:02}",
            self.year, self.month, self.day
        )
    }

    /// ISO 8601 as XMP writes it: the date alone when there is no time.
    pub fn iso(&self) -> String {
        let date = format!("{:04}-{:02}-{:02}", self.year, self.month, self.day);
        match self.time {
            Some((h, m, s)) => format!("{date}T{h:02}:{m:02}:{s:02}"),
            None => date,
        }
    }

    /// IPTC's `CCYYMMDD`.
    pub fn iptc_date(&self) -> String {
        format!("{:04}{:02}{:02}", self.year, self.month, self.day)
    }
}

/// "1/125", "1/2", "2", "2s", "0.5" as a fraction of seconds.
pub fn parse_shutter(s: &str) -> Option<(u32, u32)> {
    let s = s.trim().trim_end_matches(['s', '"']).trim();
    if let Some((n, d)) = s.split_once('/') {
        let (n, d): (u32, u32) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
        return (n > 0 && d > 0).then_some((n, d));
    }
    let v: f64 = s.parse().ok()?;
    if !(v > 0.0 && v < 100_000.0) {
        return None;
    }
    if v.fract() == 0.0 {
        Some((v as u32, 1))
    } else {
        Some(((v * 1000.0).round() as u32, 1000))
    }
}

/// The frame number after `prev`: its leading number plus one, with the same zero padding.
/// "12" gives "13", "09" gives "10", "12A" gives "13", nothing numeric gives "1".
pub fn next_frame_no(prev: Option<&str>) -> String {
    let Some(p) = prev.map(str::trim) else {
        return "1".into();
    };
    let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<u32>() {
        Ok(n) => format!("{:0width$}", n + 1, width = digits.len()),
        Err(_) => "1".into(),
    }
}

impl ScanDocument {
    /// The scan's roll and frame, when it has them.
    pub fn catalog(&self) -> Option<Catalog> {
        Catalog::of(self.settings.metadata.as_ref()?)
    }

    /// Stores (or with `None` removes) the scan's roll and frame in its Flexdrum metadata.
    pub fn set_catalog(&mut self, c: Option<&Catalog>) {
        let dpi = self.dpi;
        let m = self
            .settings
            .metadata
            .get_or_insert_with(|| crate::document::flexdrum_metadata(dpi));
        match c {
            Some(c) => c.store(m),
            None => Catalog::remove(m),
        }
    }
}

/// A roll as saved in the config folder, with the next frame number to hand out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredRoll {
    pub roll: Roll,
    /// The frame number the next crop scanned on this roll gets.
    pub next_frame: String,
}

/// Rolls kept as one JSON file each (`<id>.json`) in a folder, until the library replaces it.
#[derive(Clone, Debug)]
pub struct RollStore {
    pub dir: PathBuf,
}

impl RollStore {
    pub fn new(dir: impl Into<PathBuf>) -> RollStore {
        RollStore { dir: dir.into() }
    }

    fn path(&self, id: &str) -> PathBuf {
        let safe: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        self.dir.join(format!("{safe}.json"))
    }

    pub fn save(&self, r: &StoredRoll) -> Result<()> {
        if r.roll.id.is_empty() {
            return Err(Error::Format("a roll needs an id".into()));
        }
        std::fs::create_dir_all(&self.dir)?;
        let json = serde_json::to_vec_pretty(r).map_err(|e| Error::Format(e.to_string()))?;
        let path = self.path(&r.roll.id);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn load(&self, id: &str) -> Option<StoredRoll> {
        let bytes = std::fs::read(self.path(id)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        match std::fs::remove_file(self.path(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Every roll in the folder, newest id first (ids grow with time).
    pub fn list(&self) -> Vec<StoredRoll> {
        let Ok(dir) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<StoredRoll> = dir
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
            .filter(|r: &StoredRoll| !r.roll.id.is_empty())
            .collect();
        out.sort_by(|a, b| b.roll.id.cmp(&a.roll.id));
        out
    }

    /// Distinct values earlier rolls used for a field (cameras, lenses), most recent first.
    pub fn suggestions(&self, field: impl Fn(&Roll) -> Option<&String>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.list() {
            if let Some(v) = field(&r.roll).map(|v| v.trim()).filter(|v| !v.is_empty())
                && !out.iter().any(|o| o.eq_ignore_ascii_case(v))
            {
                out.push(v.to_string());
            }
        }
        out
    }
}

/// A roll with its frames, for import and export as a roll sheet (JSON or CSV).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RollSheet {
    pub roll: Roll,
    pub frames: Vec<FrameMeta>,
}

/// Roll sheet CSV columns: roll columns (only the first row's are read) then frame columns.
pub const CSV_COLUMNS: [&str; 26] = [
    "roll_id",
    "roll",
    "camera",
    "lens",
    "format",
    "stock",
    "iso",
    "ei",
    "process",
    "developer",
    "dilution",
    "dev_time",
    "dev_temp_c",
    "push_pull",
    "lab",
    "shot_from",
    "shot_to",
    "developed",
    "photographer",
    "copyright",
    "frame",
    "date",
    "aperture",
    "shutter",
    "caption",
    "keywords",
];

/// Frame columns after [`CSV_COLUMNS`].
pub const CSV_EXTRA: [&str; 7] = [
    "frame_lens",
    "frame_ei",
    "location",
    "lat",
    "lon",
    "rating",
    "notes",
];

impl RollSheet {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<RollSheet> {
        let mut s: RollSheet =
            serde_json::from_str(text).map_err(|e| Error::Format(format!("roll sheet: {e}")))?;
        s.normalize();
        Ok(s)
    }

    /// One row per frame (one row with the roll alone when there are no frames). Keywords are
    /// separated by `;`.
    pub fn to_csv(&self) -> String {
        let r = &self.roll;
        let d = &r.development;
        let o = |v: &Option<String>| v.clone().unwrap_or_default();
        let n = |v: Option<f32>| v.map(|x| x.to_string()).unwrap_or_default();
        let u = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or_default();
        let roll_cols = vec![
            r.id.clone(),
            r.label.clone(),
            o(&r.camera),
            o(&r.lens),
            o(&r.format),
            o(&r.stock),
            u(r.iso_box),
            u(r.ei),
            o(&d.process),
            o(&d.developer),
            o(&d.dilution),
            o(&d.time),
            n(d.temp_c),
            n(d.push_pull),
            o(&d.lab),
            o(&r.shot_from),
            o(&r.shot_to),
            o(&r.developed),
            o(&r.photographer),
            o(&r.copyright),
        ];
        let mut out = String::new();
        let header: Vec<&str> = CSV_COLUMNS.iter().chain(&CSV_EXTRA).copied().collect();
        out.push_str(&csv_row(header.iter().map(|s| s.to_string())));
        let empty = [FrameMeta::default()];
        let frames: &[FrameMeta] = if self.frames.is_empty() {
            &empty
        } else {
            &self.frames
        };
        for f in frames {
            let loc = f.location.clone().unwrap_or_default();
            let mut row = roll_cols.clone();
            row.extend([
                o(&f.frame_no),
                o(&f.date),
                n(f.aperture),
                o(&f.shutter),
                o(&f.caption),
                f.keywords.join("; "),
                o(&f.lens),
                u(f.ei),
                o(&loc.name),
                loc.lat.map(|v| v.to_string()).unwrap_or_default(),
                loc.lon.map(|v| v.to_string()).unwrap_or_default(),
                f.rating.map(|v| v.to_string()).unwrap_or_default(),
                f.notes.clone(),
            ]);
            out.push_str(&csv_row(row.into_iter()));
        }
        out
    }

    /// Reads a CSV with a header row naming any of [`CSV_COLUMNS`] and [`CSV_EXTRA`] (unknown
    /// columns are ignored). Roll values come from the first row that has them.
    pub fn from_csv(text: &str) -> Result<RollSheet> {
        let mut rows = parse_csv(text).into_iter();
        let header: Vec<String> = rows
            .next()
            .ok_or_else(|| Error::Format("roll sheet: empty CSV".into()))?
            .into_iter()
            .map(|h| h.trim().to_lowercase())
            .collect();
        let col = |name: &str| header.iter().position(|h| h == name);
        if col("frame").is_none() && col("roll").is_none() {
            return Err(Error::Format(
                "roll sheet: the CSV needs a `frame` or `roll` column".into(),
            ));
        }
        let mut sheet = RollSheet::default();
        for row in rows {
            let get = |name: &str| -> Option<String> {
                col(name)
                    .and_then(|i| row.get(i))
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            };
            let num = |name: &str| get(name).and_then(|v| v.parse::<f32>().ok());
            let int = |name: &str| get(name).and_then(|v| v.parse::<u32>().ok());
            let r = &mut sheet.roll;
            let fill = |slot: &mut Option<String>, v: Option<String>| {
                if slot.is_none() {
                    *slot = v;
                }
            };
            if r.id.is_empty() {
                r.id = get("roll_id").unwrap_or_default();
            }
            if r.label.is_empty() {
                r.label = get("roll").unwrap_or_default();
            }
            fill(&mut r.camera, get("camera"));
            fill(&mut r.lens, get("lens"));
            fill(&mut r.format, get("format"));
            fill(&mut r.stock, get("stock"));
            r.iso_box = r.iso_box.or(int("iso"));
            r.ei = r.ei.or(int("ei"));
            let d = &mut r.development;
            fill(&mut d.process, get("process"));
            fill(&mut d.developer, get("developer"));
            fill(&mut d.dilution, get("dilution"));
            fill(&mut d.time, get("dev_time"));
            d.temp_c = d.temp_c.or(num("dev_temp_c"));
            d.push_pull = d.push_pull.or(num("push_pull"));
            fill(&mut d.lab, get("lab"));
            fill(&mut r.shot_from, get("shot_from"));
            fill(&mut r.shot_to, get("shot_to"));
            fill(&mut r.developed, get("developed"));
            fill(&mut r.photographer, get("photographer"));
            fill(&mut r.copyright, get("copyright"));
            let lat = get("lat").and_then(|v| v.parse().ok());
            let lon = get("lon").and_then(|v| v.parse().ok());
            let name = get("location");
            let f = FrameMeta {
                version: CATALOG_VERSION,
                roll: String::new(),
                frame_no: get("frame"),
                date: get("date"),
                camera: None,
                lens: get("frame_lens"),
                aperture: num("aperture"),
                shutter: get("shutter"),
                ei: int("frame_ei"),
                location: (name.is_some() || lat.is_some() || lon.is_some()).then_some(Place {
                    name,
                    lat,
                    lon,
                }),
                caption: get("caption"),
                keywords: get("keywords")
                    .map(|k| {
                        k.split([';', ','])
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default(),
                rating: int("rating").map(|v| v.min(5) as u8),
                notes: get("notes").unwrap_or_default(),
            };
            if f != FrameMeta::default() && (f.frame_no.is_some() || has_values(&f)) {
                sheet.frames.push(f);
            }
        }
        sheet.normalize();
        Ok(sheet)
    }

    /// Gives the roll an id when it has none and points every frame at it.
    fn normalize(&mut self) {
        self.roll.version = self.roll.version.max(CATALOG_VERSION);
        if self.roll.id.is_empty() {
            self.roll.id = crate::roll::new_id();
        }
        for f in &mut self.frames {
            f.version = f.version.max(CATALOG_VERSION);
            f.roll = self.roll.id.clone();
        }
    }

    /// The frame of the sheet for frame number `no`.
    pub fn frame(&self, no: &str) -> Option<&FrameMeta> {
        self.frames
            .iter()
            .find(|f| f.frame_no.as_deref().map(str::trim) == Some(no.trim()))
    }

    pub fn read(path: &Path) -> Result<RollSheet> {
        let text = std::fs::read_to_string(path)?;
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
        {
            RollSheet::from_csv(&text)
        } else {
            RollSheet::from_json(&text)
        }
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let text = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
        {
            self.to_csv()
        } else {
            self.to_json()
        };
        std::fs::write(path, text)?;
        Ok(())
    }
}

fn has_values(f: &FrameMeta) -> bool {
    f.date.is_some()
        || f.aperture.is_some()
        || f.shutter.is_some()
        || f.caption.is_some()
        || f.location.is_some()
        || !f.keywords.is_empty()
        || !f.notes.is_empty()
}

fn csv_row(cells: impl Iterator<Item = String>) -> String {
    let cells: Vec<String> = cells
        .map(|c| {
            if c.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", c.replace('"', "\"\""))
            } else {
                c
            }
        })
        .collect();
    let mut s = cells.join(",");
    s.push('\n');
    s
}

/// RFC 4180 CSV: quoted fields with doubled quotes and embedded newlines; blank lines skipped.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (true, c) => cell.push(c),
            (false, '"') if cell.is_empty() => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut cell)),
            (false, '\r') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut cell));
                if row.iter().any(|c| !c.is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            (false, c) => cell.push(c),
        }
    }
    row.push(cell);
    if row.iter().any(|c| !c.is_empty()) {
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roll() -> Roll {
        Roll {
            label: "2026-041".into(),
            camera: Some("Nikon F3".into()),
            lens: Some("Nikkor 50mm f/1.4".into()),
            format: Some("135".into()),
            stock: Some("Tri-X".into()),
            ei: Some(800),
            development: Development {
                developer: Some("D-76".into()),
                dilution: Some("1:1".into()),
                time: Some("13:00".into()),
                temp_c: Some(20.0),
                push_pull: Some(1.0),
                ..Default::default()
            },
            shot_from: Some("2026-04-12".into()),
            location: Some(Place {
                name: Some("Lisbon".into()),
                lat: Some(38.7223),
                lon: Some(-9.1393),
            }),
            photographer: Some("A. Photographer".into()),
            keywords: vec!["street".into()],
            notes: "Rainy week".into(),
            ..Roll::new("")
        }
    }

    #[test]
    fn frame_values_override_roll_values_and_the_rest_inherits() {
        let db = StockDb::built_in();
        let mut c = Catalog::new(roll(), Some("12".into()));
        let r = c.resolve(Some(&db));
        assert_eq!(r.camera.as_deref(), Some("Nikon F3"));
        assert_eq!(r.stock_name.as_deref(), Some("Kodak Tri-X 400"));
        assert_eq!((r.iso_box, r.ei), (Some(400), Some(800)));
        assert_eq!(r.development.process.as_deref(), Some("B&W"));
        assert_eq!(r.date.unwrap().iso(), "2026-04-12");
        assert_eq!(r.exposure_number(), Some(12));
        assert_eq!(
            r.camera_make_model(),
            Some(("Nikon".into(), "Nikon F3".into()))
        );
        c.frame.lens = Some("Nikkor 28mm f/2.8".into());
        c.frame.ei = Some(1600);
        c.frame.date = Some("2026-04-13 17:05".into());
        c.frame.keywords = vec!["Street".into(), "night".into()];
        c.frame.shutter = Some("1/60".into());
        let r = c.resolve(Some(&db));
        assert_eq!(r.lens.as_deref(), Some("Nikkor 28mm f/2.8"));
        assert_eq!(r.ei, Some(1600));
        assert_eq!(r.date.unwrap().exif(), "2026:04:13 17:05:00");
        assert_eq!(r.keywords, vec!["street".to_string(), "night".into()]);
        assert_eq!(r.shutter, Some((1, 60)));
        // Unknown stocks keep their text and no speed.
        c.roll.stock = Some("Mystery 100".into());
        c.roll.ei = None;
        c.frame.ei = None;
        let r = c.resolve(Some(&db));
        assert_eq!((r.stock_name.as_deref(), r.ei), (Some("Mystery 100"), None));
    }

    #[test]
    fn catalog_round_trips_through_the_metadata_block_and_a_3f() {
        let mut meta = crate::document::flexdrum_metadata(3200.0);
        let c = Catalog::new(roll(), Some("07".into()));
        c.store(&mut meta);
        assert_eq!(Catalog::of(&meta), Some(c.clone()));
        Catalog::remove(&mut meta);
        assert_eq!(Catalog::of(&meta), None);

        let dir = std::env::temp_dir().join(format!("fd-catalog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut doc = crate::document::test_document();
        doc.set_catalog(Some(&c));
        let p = dir.join("a.fff");
        doc.save(&p, crate::document::Flavor::Flexdrum).unwrap();
        assert_eq!(ScanDocument::open(&p).unwrap().catalog(), Some(c.clone()));
        // The strict flavor has no Flexdrum block, and its IPTC is what it was.
        let q = dir.join("b.fff");
        doc.save(&q, crate::document::Flavor::FlexColor).unwrap();
        let back = ScanDocument::open(&q).unwrap();
        assert_eq!(back.catalog(), None);
        assert_eq!(back.iptc, doc.iptc);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dates_and_shutter_speeds_parse() {
        let w = When::parse("2026-04-12").unwrap();
        assert_eq!((w.year, w.month, w.day, w.time), (2026, 4, 12, None));
        assert_eq!(
            When::parse("2026:04:12 09:30:15").unwrap().iso(),
            "2026-04-12T09:30:15"
        );
        assert_eq!(
            When::parse("2026-04-12T9:30").unwrap().exif(),
            "2026:04:12 09:30:00"
        );
        for bad in ["", "2026-13-01", "12/04", "2026-04-12 25:00", "soon"] {
            assert_eq!(When::parse(bad), None, "{bad}");
        }
        assert_eq!(parse_shutter("1/125"), Some((1, 125)));
        assert_eq!(parse_shutter("2s"), Some((2, 1)));
        assert_eq!(parse_shutter("0.5"), Some((500, 1000)));
        assert_eq!(parse_shutter("B"), None);
    }

    #[test]
    fn frame_numbers_count_up_keeping_their_padding() {
        assert_eq!(next_frame_no(None), "1");
        assert_eq!(next_frame_no(Some("12")), "13");
        assert_eq!(next_frame_no(Some("09")), "10");
        assert_eq!(next_frame_no(Some("12A")), "13");
        assert_eq!(next_frame_no(Some("00")), "01");
        assert_eq!(next_frame_no(Some("X")), "1");
    }

    #[test]
    fn roll_store_saves_lists_and_suggests() {
        let dir = std::env::temp_dir().join(format!("fd-rolls-{}", std::process::id()));
        let store = RollStore::new(&dir);
        assert!(store.list().is_empty());
        let mut a = roll();
        a.id = "R00000001".into();
        let mut b = roll();
        b.id = "R00000002".into();
        b.camera = Some("Mamiya 7".into());
        for r in [&a, &b] {
            store
                .save(&StoredRoll {
                    roll: r.clone(),
                    next_frame: "1".into(),
                })
                .unwrap();
        }
        let list = store.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].roll.id, "R00000002");
        assert_eq!(store.load("R00000001").unwrap().roll, a);
        assert_eq!(
            store.suggestions(|r| r.camera.as_ref()),
            vec!["Mamiya 7".to_string(), "Nikon F3".into()]
        );
        store.delete("R00000001").unwrap();
        store.delete("R00000001").unwrap();
        assert_eq!(store.list().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn roll_sheets_round_trip_as_json_and_csv() {
        let mut sheet = RollSheet {
            roll: roll(),
            frames: vec![
                FrameMeta {
                    frame_no: Some("1".into()),
                    caption: Some("Tram, \"28\"".into()),
                    keywords: vec!["tram".into(), "yellow".into()],
                    aperture: Some(8.0),
                    shutter: Some("1/250".into()),
                    ..FrameMeta::default()
                },
                FrameMeta {
                    frame_no: Some("2".into()),
                    date: Some("2026-04-13".into()),
                    location: Some(Place {
                        name: Some("Alfama, Lisbon".into()),
                        lat: Some(38.71),
                        lon: Some(-9.13),
                    }),
                    notes: "two\nlines".into(),
                    rating: Some(4),
                    ..FrameMeta::default()
                },
            ],
        };
        sheet.normalize();
        let back = RollSheet::from_json(&sheet.to_json()).unwrap();
        assert_eq!(back, sheet);
        let csv = sheet.to_csv();
        let back = RollSheet::from_csv(&csv).unwrap();
        // CSV keeps the roll fields it has columns for.
        let mut want = sheet.clone();
        want.roll.keywords.clear();
        want.roll.notes.clear();
        want.roll.location = None;
        want.roll.version = back.roll.version;
        assert_eq!(back, want, "{csv}");
        assert_eq!(back.frame("2").unwrap().rating, Some(4));
    }

    #[test]
    fn csv_from_a_shot_log_app_reads_known_columns() {
        let csv = "Frame,Date,Aperture,Shutter,Caption,Other\n\
                   1,2026-05-01,5.6,1/125,First,x\n\
                   \n\
                   2,2026-05-01,8,1/60,\"Second, with comma\",y\n";
        let s = RollSheet::from_csv(csv).unwrap();
        assert_eq!(s.frames.len(), 2);
        assert!(!s.roll.id.is_empty());
        assert_eq!(s.frames[1].caption.as_deref(), Some("Second, with comma"));
        assert_eq!(s.frames[1].roll, s.roll.id);
        assert!(RollSheet::from_csv("a,b\n1,2\n").is_err());
    }
}
