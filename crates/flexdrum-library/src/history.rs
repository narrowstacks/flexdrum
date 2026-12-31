//! Non-destructive editing: each scan's settings history, named snapshots and virtual copies.
//!
//! A step is a whole setting (binary plist, a few kB) with a label. The steps of a scan run in
//! order; `scans.history_seq` marks the current one, so undo and redo only move it, and a new
//! edit after an undo drops the steps after the current one, as the app's undo stack does.
//! Restoring an older step or a snapshot is a new step: nothing earlier is lost.

use flexdrum_imaging::crop::crop_key;
use flexdrum_imaging::develop::{self, Adjustments, Film};
use flexdrum_imaging::knobs::{Format, KNOBS, Knob, KnobId, Section, knob};
use flexdrum_imaging::negative::ReferenceMatch;
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::settings::{FromPlist, ImageSetting, ToPlist};
use flexdrum_imaging::tone;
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

/// The label of a knob's change to `v`: its name and value, or the name of its panel section
/// where the name alone ("Amount", "Red") does not say what it is.
fn knob_label(k: &Knob, v: f32) -> String {
    match k.section {
        Section::Levels => "Levels".into(),
        Section::OutputLevels => "Output levels".into(),
        Section::Noise => "Noise reduction".into(),
        Section::Sharpening => "Sharpening".into(),
        Section::Dust => "Remove dust".into(),
        Section::Color => "Color correction".into(),
        Section::Lut => format!("LUT {}", k.format.show(v)),
        Section::Conversion | Section::Light | Section::Balance | Section::Negative => match k.id {
            // Five sliders over the same three values: moving one moves others.
            KnobId::Red | KnobId::Green | KnobId::Blue | KnobId::Temperature | KnobId::Tint => {
                "Color balance".into()
            }
            KnobId::MatchAmount => format!("Match strength {}", k.format.show(v)),
            _ if k.format == Format::Integer && k.min < 0.0 => format!("{} {v:+.0}", k.label),
            _ => format!("{} {}", k.label, k.format.show(v)),
        },
    }
}

/// The label of knob `id` when its value changed.
fn changed_knob(id: KnobId, prev: &ImageSetting, next: &ImageSetting) -> Option<String> {
    let k = knob(id);
    match (k.get(prev), k.get(next)) {
        (Some(a), Some(b)) if a != b => Some(knob_label(k, b)),
        _ => None,
    }
}

/// What the automatic fit measured: the film base and density ranges of a negative, the black
/// and white of a slide.
fn fitted(s: &ImageSetting) -> Option<Vec<[f32; 3]>> {
    develop::negative_params(s)
        .map(|p| vec![p.base, p.d_min, p.d_max])
        .or_else(|| develop::slide_params(s).map(|p| vec![p.black, p.white]))
}

/// The changes that no knob holds: switches, choices and fits.
fn other_changes(prev: &ImageSetting, next: &ImageSetting) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |changed: bool, label: &str| {
        if changed {
            out.push(label.to_string());
        }
    };
    let curves = |s: &ImageSetting| {
        let c = &s.correction;
        let points = (0..tone::CURVES).map(|i| tone::curve(c, i));
        (c.apply_curves, points.collect::<Vec<_>>())
    };
    add(curves(prev) != curves(next), "Curves");
    let levels_on = |s: &ImageSetting| develop::levels(s).map(|c| c.apply_histogram());
    add(levels_on(prev) != levels_on(next), "Levels");
    let gray = develop::gray_mix(next);
    add(
        develop::gray_mix(prev) != gray,
        &format!("Gray from {gray:?}"),
    );
    let (l0, l1) = (develop::creative_lut(prev), develop::creative_lut(next));
    if l0.as_ref().map(|l| &l.id) != l1.as_ref().map(|l| &l.id) {
        let name = l1.as_ref().map_or("None", |l| &l.name);
        add(true, &format!("LUT: {name}"));
    }
    if let (Adjustments::Classic { sharpen: a, .. }, Adjustments::Classic { sharpen: b, .. }) =
        (develop::adjustments(prev), develop::adjustments(next))
    {
        add(a.color_noise != b.color_noise, "Noise reduction");
        add(a.usm != b.usm, "Sharpening");
    }
    let (d0, d1) = (develop::dust(prev), develop::dust(next));
    add(d0.grain != d1.grain, "Noise reduction");
    add(
        (d0.on, d0.detector, d0.fill) != (d1.on, d1.detector, d1.fill)
            || develop::dust_edits(prev) != develop::dust_edits(next),
        "Remove dust",
    );
    add(develop::skew(prev) != develop::skew(next), "Straighten");
    let roll = |s: &ImageSetting| develop::negative_params(s).and_then(|p| p.roll);
    let (r0, r1) = (roll(prev), roll(next));
    let refitted = fitted(prev) != fitted(next);
    let followed = r0.as_ref().is_some_and(|r| r.follow);
    match &r1 {
        // Auto on several pictures makes a roll of its own, which is not explicit.
        Some(r) if r.follow && r0 != r1 && (r.explicit || r0.is_some() && !followed) => {
            add(true, "Roll fit");
        }
        Some(r) if !r.follow && followed => add(true, "Own fit"),
        // The picture stays as it is: Fit roll on the others gave it a new fit to go back to.
        Some(r) if !r.follow && r0 != r1 && !refitted => add(true, "Roll fit available"),
        _ => add(refitted, "Auto"),
    }
    out
}

/// A short label for the change from `prev` to `next`: "Exposure +0.30 EV", "Film: B&W
/// negative", "Rotate", or "Edit" when nothing named changed. A new knob in [`KNOBS`] gets its
/// name here by itself.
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
    // A match and these knobs move other knobs with them, so they name the step alone.
    let matched = |s: &ImageSetting| {
        let m = develop::negative_params(s)?.reference_match?;
        Some(ReferenceMatch { amount: 1.0, ..m })
    };
    let m1 = matched(next);
    if m1.is_some() && matched(prev) != m1 {
        return "Match reference".into();
    }
    for id in [KnobId::MatchAmount, KnobId::FadeRestore] {
        if let Some(label) = changed_knob(id, prev, next) {
            return label;
        }
    }
    let mut parts: Vec<String> = Vec::new();
    if crop_key(prev) != crop_key(next) {
        parts.push("Crop".into());
    }
    // Temperature and tint are read from the balance and the fit, so a new fit moves them; Red,
    // Green and Blue hold what is stored.
    let knobs = KNOBS
        .iter()
        .filter(|k| !matches!(k.id, KnobId::Temperature | KnobId::Tint))
        .filter_map(|k| changed_knob(k.id, prev, next));
    for label in knobs.chain(other_changes(prev, next)) {
        if !parts.contains(&label) {
            parts.push(label);
        }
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
    use flexdrum_imaging::cube_look::CreativeLut;
    use flexdrum_imaging::develop::{EngineKind, GrayMix};
    use flexdrum_imaging::image::Image;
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

    /// A setting on `engine`, fitted to a small picture.
    fn fitted_to(film: Film, engine: EngineKind) -> ImageSetting {
        let mut img = Image::new(64, 64);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = 2000 + (i * 7 % 9000) as u16;
        }
        develop::fit(workflow::default_setting(film), engine, &img, true).unwrap()
    }

    #[test]
    fn every_knob_names_its_step() {
        for film in [Film::ColorNegative, Film::BwNegative, Film::Positive] {
            for engine in [EngineKind::Classic, EngineKind::Flat, EngineKind::Print] {
                let a = fitted_to(film, engine);
                for k in KNOBS {
                    let Some(v) = k.get(&a) else { continue };
                    let mut b = a.clone();
                    let to = if v < k.max { k.max } else { k.min };
                    if !k.set(&mut b, to) || a == b {
                        continue;
                    }
                    let label = describe(Some(&a), &b);
                    assert_ne!(label, "Edit", "{film:?} {engine:?} {:?}", k.id);
                }
            }
        }
    }

    #[test]
    fn flat_edits_are_named() {
        let a = fitted_to(Film::ColorNegative, EngineKind::Flat);
        let step = |f: &dyn Fn(&mut ImageSetting)| {
            let mut b = a.clone();
            f(&mut b);
            describe(Some(&a), &b)
        };
        let set = |id, v| {
            step(&move |s| {
                knob(id).set(s, v);
            })
        };
        assert_eq!(set(KnobId::Exposure, 0.3), "Exposure +0.30 EV");
        assert_eq!(set(KnobId::PrintSaturation, 120.0), "Saturation 120%");
        assert_eq!(set(KnobId::Temperature, 5000.0), "Color balance");
        assert_eq!(set(KnobId::Crosstalk, 50.0), "Crosstalk 50%");
        assert_eq!(set(KnobId::ModernAmount, 80.0), "Sharpening");
        assert_eq!(set(KnobId::DustLevel, 70.0), "Remove dust");
        assert_eq!(
            step(&|s| {
                tone::set_curve(&mut s.correction, 0, &[(0, 0), (100, 140), (255, 255)]);
            }),
            "Curves"
        );
        assert_eq!(
            step(&|s| develop::set_gray_mix(s, GrayMix::Red)),
            "Gray from Red"
        );
        assert_eq!(step(&|s| develop::set_skew(s, 1.5)), "Straighten");
        let lut = CreativeLut {
            name: "Warm".into(),
            id: "0".into(),
            amount: 1.0,
        };
        assert_eq!(
            step(&|s| {
                develop::set_creative_lut(s, Some(&lut));
            }),
            "LUT: Warm"
        );
        assert_eq!(
            step(&|s| {
                // Cyan, with the curves already on.
                tone::set_curve(&mut s.correction, 4, &[(0, 0), (100, 140), (255, 255)]);
            }),
            "Curves"
        );
    }

    #[test]
    fn levels_are_named_on_every_engine_that_has_them() {
        for engine in [EngineKind::Print, EngineKind::Classic] {
            let a = fitted_to(Film::ColorNegative, engine);
            let mut moved = a.clone();
            develop::edit_levels(&mut moved, |c| tone::set_level(c, 2, tone::End::Shadow, 40));
            assert_eq!(describe(Some(&a), &moved), "Levels", "{engine:?}");
            let mut off = moved.clone();
            develop::edit_levels(&mut off, |c| {
                c.apply_histogram = Some(false);
                true
            });
            assert_eq!(describe(Some(&moved), &off), "Levels", "{engine:?}");
        }
    }

    #[test]
    fn fits_and_matches_are_named() {
        let mut a = fitted_to(Film::ColorNegative, EngineKind::Flat);
        knob(KnobId::Red).set(&mut a, 0.1);
        knob(KnobId::Blue).set(&mut a, -0.05);
        let own = develop::negative_params(&a).unwrap();
        let mut fit = own.clone();
        fit.d_max[0] += 0.1;

        // Auto on several pictures makes a roll of its own.
        let mut auto = a.clone();
        develop::join_roll(&mut auto, "r", 2, &fit, false);
        assert_eq!(describe(Some(&a), &auto), "Auto");

        let mut on_roll = a.clone();
        develop::join_roll(&mut on_roll, "r", 3, &fit, true);
        assert_eq!(describe(Some(&a), &on_roll), "Roll fit");
        let mut left = on_roll.clone();
        develop::follow_roll(&mut left, false, &own);
        assert_eq!(describe(Some(&on_roll), &left), "Own fit");
        assert_eq!(describe(Some(&left), &on_roll), "Roll fit");
        let mut roll = develop::negative_params(&on_roll).unwrap().roll.unwrap();
        roll.d_max[1] += 0.1;
        let mut offered = left.clone();
        develop::offer_roll(&mut offered, &roll);
        assert_eq!(describe(Some(&left), &offered), "Roll fit available");

        let look = |exposure: f32| {
            let mut p = own.clone();
            p.exposure = exposure;
            p
        };
        let mut first = a.clone();
        develop::take_look(&mut first, &own, &look(0.5), 1.0);
        assert_eq!(describe(Some(&a), &first), "Match reference");
        let mut half = first.clone();
        knob(KnobId::MatchAmount).set(&mut half, 50.0);
        assert_eq!(describe(Some(&first), &half), "Match strength 50%");
        let mut second = half.clone();
        develop::take_look(&mut second, &own, &look(0.9), 1.0);
        assert_eq!(describe(Some(&half), &second), "Match reference");
    }
}
