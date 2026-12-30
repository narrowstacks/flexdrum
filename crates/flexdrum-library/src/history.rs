//! Non-destructive editing: each scan's settings history, named snapshots and virtual copies.
//!
//! A step is a whole setting (binary plist, a few kB) with a label. The steps of a scan run in
//! order; `scans.history_seq` marks the current one, so undo and redo only move it, and a new
//! edit after an undo drops the steps after the current one, as the app's undo stack does.
//! Restoring an older step or a snapshot is a new step: nothing earlier is lost.

use flexdrum_imaging::crop::crop_key;
use flexdrum_imaging::develop::{self, Adjustments, Film};
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::settings::{FromPlist, ImageSetting, ToPlist};
use rusqlite::{Connection, OptionalExtension, params};

use crate::scans::refresh_search;
use crate::{Error, Library, Result, now};

/// The label of a scan's first step: the setting its file had when it came in.
pub const FIRST_LABEL: &str = "As scanned";

/// Steps kept per scan; older ones (but the first) are dropped. Snapshots are kept regardless.
const MAX_STEPS: i64 = 1000;

/// A setting as stored in the library (binary plist).
pub fn encode_setting(s: &ImageSetting) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    s.to_plist()
        .to_writer_binary(&mut out)
        .map_err(|e| Error::Other(format!("encoding a setting: {e}")))?;
    Ok(out)
}

pub fn decode_setting(b: &[u8]) -> Result<ImageSetting> {
    let v = plist::Value::from_reader(std::io::Cursor::new(b))
        .map_err(|e| Error::Other(format!("decoding a setting: {e}")))?;
    ImageSetting::from_plist(&v).map_err(Error::Other)
}

/// One step of a scan's history.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryStep {
    pub seq: i64,
    pub label: String,
    pub created: i64,
    pub setting: ImageSetting,
}

/// A scan's steps and which one is current.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub steps: Vec<HistoryStep>,
    /// Index into `steps`.
    pub current: usize,
}

impl History {
    pub fn current_step(&self) -> Option<&HistoryStep> {
        self.steps.get(self.current)
    }
}

/// A named state of a scan.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub id: i64,
    pub name: String,
    pub created: i64,
    pub setting: ImageSetting,
}

fn film_label(f: Film) -> &'static str {
    match f {
        Film::Positive => "Positive",
        Film::ColorNegative => "Color negative",
        Film::BwNegative => "B&W negative",
        Film::BwPositive => "B&W positive",
    }
}

/// A short label for the change from `prev` to `next`: "Exposure +0.30 EV", "Film: B&W
/// negative", "Rotate", or "Edit" when nothing named changed.
pub fn describe(prev: Option<&ImageSetting>, next: &ImageSetting) -> String {
    let Some(prev) = prev else {
        return FIRST_LABEL.into();
    };
    let (f0, f1) = (develop::film(prev), develop::film(next));
    if f0 != f1 {
        return format!("Film: {}", film_label(f1));
    }
    let (e0, e1) = (develop::engine(prev), develop::engine(next));
    if e0 != e1 {
        return format!("Engine: {e1:?}");
    }
    let (o0, o1) = (Orient::of_setting(prev), Orient::of_setting(next));
    if o0 != o1 {
        return if o0.mirror != o1.mirror {
            "Flip"
        } else {
            "Rotate"
        }
        .into();
    }
    let mut parts: Vec<String> = Vec::new();
    if crop_key(prev) != crop_key(next) {
        parts.push("Crop".into());
    }
    match (develop::adjustments(prev), develop::adjustments(next)) {
        (
            Adjustments::Classic {
                saturation: s0,
                contrast: c0,
                brightness: b0,
                sharpen: h0,
            },
            Adjustments::Classic {
                saturation: s1,
                contrast: c1,
                brightness: b1,
                sharpen: h1,
            },
        ) => {
            if s0 != s1 {
                parts.push(format!("Saturation {s1:+}"));
            }
            if c0 != c1 {
                parts.push(format!("Contrast {c1:+}"));
            }
            if b0 != b1 {
                parts.push(format!("Brightness {b1:+}"));
            }
            if h0 != h1 {
                parts.push("Sharpening".into());
            }
        }
        (
            Adjustments::Negative {
                exposure: x0,
                balance: w0,
                print_contrast: p0,
            },
            Adjustments::Negative {
                exposure: x1,
                balance: w1,
                print_contrast: p1,
            },
        ) => {
            if x0 != x1 {
                parts.push(format!("Exposure {x1:+.2} EV"));
            }
            if w0 != w1 {
                parts.push("Color balance".into());
            }
            if p0 != p1 {
                parts.push(format!("Contrast {:.2}", p1.unwrap_or(1.0)));
            }
        }
        _ => {}
    }
    if let (Some(t0), Some(t1)) = (develop::print_tone(prev), develop::print_tone(next)) {
        for (name, v0, v1) in [
            ("Highlights", t0.highlights, t1.highlights),
            ("Shadows", t0.shadows, t1.shadows),
            ("Whites", t0.whites, t1.whites),
            ("Blacks", t0.blacks, t1.blacks),
        ] {
            if v0 != v1 {
                parts.push(format!("{name} {:+.0}", v1 * 100.0));
            }
        }
    }
    if develop::print_levels(prev) != develop::print_levels(next) {
        parts.push("Levels".into());
    }
    if let (Some(r0), Some(r1)) = (
        develop::shadow_recovery(prev),
        develop::shadow_recovery(next),
    ) && r0 != r1
    {
        parts.push(format!("Dark detail {:.0} %", r1 * 100.0));
    }
    if develop::noise_reduction(prev) != develop::noise_reduction(next)
        || develop::dust(prev).grain != develop::dust(next).grain
    {
        parts.push("Noise reduction".into());
    }
    if parts.is_empty() {
        "Edit".into()
    } else {
        parts.truncate(2);
        parts.join(", ")
    }
}

fn read_history(db: &Connection, scan: i64) -> Result<History> {
    let cur: Option<i64> = db
        .query_row("SELECT history_seq FROM scans WHERE id = ?1", [scan], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(cur) = cur else {
        return Ok(History::default());
    };
    let mut st = db.prepare_cached(
        "SELECT seq, label, created, setting FROM history WHERE scan_id = ?1 ORDER BY seq",
    )?;
    let rows = st.query_map([scan], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Vec<u8>>(3)?,
        ))
    })?;
    let mut steps = Vec::new();
    for row in rows {
        let (seq, label, created, blob) = row?;
        match decode_setting(&blob) {
            Ok(setting) => steps.push(HistoryStep {
                seq,
                label,
                created,
                setting,
            }),
            Err(e) => log::warn!("scan {scan} step {seq}: {e}"),
        }
    }
    let current = steps
        .iter()
        .rposition(|s| s.seq <= cur)
        .unwrap_or(steps.len().saturating_sub(1));
    Ok(History { steps, current })
}

/// Makes `setting` the scan's current one in its row (film and engine follow it).
fn set_scan_setting(db: &Connection, scan: i64, setting: &ImageSetting, seq: i64) -> Result<()> {
    db.execute(
        "UPDATE scans SET setting = ?2, history_seq = ?3, film = ?4, engine = ?5, modified = ?6
         WHERE id = ?1",
        params![
            scan,
            encode_setting(setting)?,
            seq,
            format!("{:?}", develop::film(setting)),
            format!("{:?}", develop::engine(setting)),
            now()
        ],
    )?;
    Ok(())
}

impl Library {
    pub fn history(&self, scan: i64) -> Result<History> {
        read_history(&self.db(), scan)
    }

    /// The scan's current setting from the library: its current step. None for a scan the
    /// library has no steps for.
    pub fn current_setting(&self, scan: i64) -> Result<Option<ImageSetting>> {
        Ok(self
            .history(scan)?
            .current_step()
            .map(|s| s.setting.clone()))
    }

    /// Records an edit: `setting` becomes the step after the current one, and the steps that
    /// followed it (undone ones) are dropped. Returns the new step's number. A setting equal to
    /// the current step's changes nothing.
    pub fn commit(&self, scan: i64, setting: &ImageSetting, label: &str) -> Result<i64> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let h = read_history(&tx, scan)?;
        if let Some(cur) = h.current_step()
            && cur.setting == *setting
        {
            return Ok(cur.seq);
        }
        let cur_seq = h.current_step().map_or(0, |s| s.seq);
        tx.execute(
            "DELETE FROM history WHERE scan_id = ?1 AND seq > ?2",
            params![scan, cur_seq],
        )?;
        let seq = cur_seq + 1;
        tx.execute(
            "INSERT INTO history(scan_id, seq, label, setting, created)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![scan, seq, label, encode_setting(setting)?, now()],
        )?;
        tx.execute(
            "DELETE FROM history WHERE scan_id = ?1 AND seq > 1 AND seq <= ?2",
            params![scan, seq - MAX_STEPS],
        )?;
        set_scan_setting(&tx, scan, setting, seq)?;
        tx.commit()?;
        Ok(seq)
    }

    /// Makes step `seq` current without adding one (undo and redo). False when there is no
    /// such step.
    pub fn set_current_step(&self, scan: i64, seq: i64) -> Result<bool> {
        let blob: Option<Vec<u8>> = self
            .db()
            .query_row(
                "SELECT setting FROM history WHERE scan_id = ?1 AND seq = ?2",
                params![scan, seq],
                |r| r.get(0),
            )
            .optional()?;
        let Some(blob) = blob else {
            return Ok(false);
        };
        let setting = decode_setting(&blob)?;
        set_scan_setting(&self.db(), scan, &setting, seq)?;
        Ok(true)
    }

    pub fn snapshots(&self, scan: i64) -> Result<Vec<Snapshot>> {
        let db = self.db();
        let mut st = db.prepare_cached(
            "SELECT id, name, created, setting FROM snapshots WHERE scan_id = ?1 ORDER BY id",
        )?;
        let rows = st.query_map([scan], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Vec<u8>>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, created, blob) = row?;
            out.push(Snapshot {
                id,
                name,
                created,
                setting: decode_setting(&blob)?,
            });
        }
        Ok(out)
    }

    /// Pins `setting` under `name`; a snapshot of the same name is replaced.
    pub fn add_snapshot(&self, scan: i64, name: &str, setting: &ImageSetting) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Other("a snapshot needs a name".into()));
        }
        let db = self.db();
        db.execute(
            "INSERT INTO snapshots(scan_id, name, setting, created) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(scan_id, name) DO UPDATE SET setting = excluded.setting,
                created = excluded.created",
            params![scan, name, encode_setting(setting)?, now()],
        )?;
        Ok(db.query_row(
            "SELECT id FROM snapshots WHERE scan_id = ?1 AND name = ?2",
            params![scan, name],
            |r| r.get(0),
        )?)
    }

    pub fn delete_snapshot(&self, id: i64) -> Result<()> {
        self.db()
            .execute("DELETE FROM snapshots WHERE id = ?1", [id])?;
        Ok(())
    }

    /// A virtual copy of a scan: the same file with its own settings and history, starting
    /// from the scan's current setting. A copy of a copy belongs to the original scan.
    pub fn virtual_copy(&self, scan: i64, name: &str) -> Result<i64> {
        let setting = self.current_setting(scan)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let master: i64 = tx.query_row(
            "SELECT COALESCE(copy_of, id) FROM scans WHERE id = ?1",
            [scan],
            |r| r.get(0),
        )?;
        let t = now();
        tx.execute(
            "INSERT INTO scans(file_id, copy_of, copy_name, name, roll_id, frame_no, frame_sort,
                stock, camera, caption, film, engine, width, height, dpi, rating, captured,
                scanned, imported, modified, setting, history_seq)
             SELECT file_id, ?2, ?3, name, roll_id, frame_no, frame_sort, stock, camera,
                caption, film, engine, width, height, dpi, NULL, captured, scanned, ?4, ?4,
                setting, 0
             FROM scans WHERE id = ?1",
            params![scan, master, name, t],
        )?;
        let id = tx.last_insert_rowid();
        if let Some(s) = &setting {
            tx.execute(
                "INSERT INTO history(scan_id, seq, label, setting, created)
                 VALUES (?1, 1, ?2, ?3, ?4)",
                params![id, format!("Virtual copy: {name}"), encode_setting(s)?, t],
            )?;
            set_scan_setting(&tx, id, s, 1)?;
        }
        refresh_search(&tx, id)?;
        tx.commit()?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::workflow;

    fn setting(brightness: i64) -> ImageSetting {
        let mut s = workflow::default_setting(Film::ColorNegative);
        s.correction.brightness = Some(brightness);
        s
    }

    #[test]
    fn settings_round_trip_through_the_blob() {
        let s = setting(3);
        assert_eq!(decode_setting(&encode_setting(&s).unwrap()).unwrap(), s);
    }

    #[test]
    fn labels_name_what_changed() {
        let a = setting(0);
        let b = setting(5);
        assert_eq!(describe(None, &a), FIRST_LABEL);
        assert_eq!(describe(Some(&a), &b), "Brightness +5");
        let bw = workflow::default_setting(Film::BwNegative);
        assert_eq!(describe(Some(&a), &bw), "Film: B&W negative");
        assert_eq!(describe(Some(&a), &a), "Edit");
        let mut grain = a.clone();
        let dust = develop::Dust {
            grain: true,
            ..develop::dust(&a)
        };
        develop::set_dust(&mut grain, &dust);
        assert_eq!(describe(Some(&a), &grain), "Noise reduction");
    }
}
