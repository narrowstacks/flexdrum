//! Scans: browsing with search and filters, ratings, thumbnails.

use std::cmp::Ordering;
use std::path::PathBuf;

use rusqlite::{Connection, OptionalExtension, Row, ToSql, params};

use crate::import::Thumb;
use crate::{Library, Result, now};

/// One scan as the library lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScanRow {
    pub id: i64,
    pub file_id: i64,
    pub path: PathBuf,
    pub missing: bool,
    pub name: String,
    /// The scan this is a virtual copy of, and the copy's name.
    pub copy_of: Option<i64>,
    pub copy_name: Option<String>,
    pub roll_id: Option<String>,
    pub roll_label: Option<String>,
    pub frame_no: Option<String>,
    /// The roll's stock, else the scan's own.
    pub stock: Option<String>,
    pub camera: Option<String>,
    pub caption: Option<String>,
    /// `develop::Film` and `EngineKind` as their Debug names ("ColorNegative", "Print").
    pub film: String,
    pub engine: String,
    pub width: i64,
    pub height: i64,
    pub dpi: f64,
    pub rating: Option<u8>,
    pub captured: Option<String>,
    pub scanned: Option<i64>,
    pub imported: i64,
    pub modified: i64,
    /// Steps in the edit history.
    pub steps: i64,
    /// What the last fixity check found ("ok", "damaged", "metadata", "changed"), `None` when
    /// the file was never checked.
    pub fixity: Option<String>,
    /// When the file's content was last verified (seconds).
    pub verified_at: Option<i64>,
    /// Copies in the backup folders that match the file's recorded content.
    pub backup_copies: i64,
    pub flag: Flag,
}

/// A first-pass choice, apart from the rating: keep it (picked) or not (rejected).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flag {
    #[default]
    None,
    Picked,
    Rejected,
}

impl Flag {
    fn to_db(self) -> i64 {
        match self {
            Flag::None => 0,
            Flag::Picked => 1,
            Flag::Rejected => -1,
        }
    }

    fn from_db(v: i64) -> Flag {
        match v.signum() {
            1 => Flag::Picked,
            -1 => Flag::Rejected,
            _ => Flag::None,
        }
    }
}

impl ScanRow {
    /// "Roll 2026-041 #12", the file name, or the copy's name after it.
    pub fn title(&self) -> String {
        let base = match (&self.roll_label, &self.frame_no) {
            (Some(r), Some(f)) => format!("{r} #{f}"),
            (None, Some(f)) => format!("#{f} {}", self.name),
            _ => self.name.clone(),
        };
        match &self.copy_name {
            Some(c) => format!("{base} ({c})"),
            None => base,
        }
    }
}

/// The order of a list of scans. Scans that are equal in it follow in the order of [`Sort::Roll`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sort {
    /// By roll (newest roll first), frame number, then name; scans without a roll last.
    #[default]
    Roll,
    /// The latest scan first; scans with no scan date last.
    Newest,
    Oldest,
    /// By file name, with the numbers in it as numbers ("scan 2" before "scan 10").
    Name,
    /// The highest rating first.
    Rating,
}

impl Sort {
    /// The ORDER BY terms.
    fn terms(self) -> String {
        let first = match self {
            Sort::Roll => "",
            Sort::Newest => "s.scanned IS NULL, s.scanned DESC, ",
            Sort::Oldest => "s.scanned IS NULL, s.scanned, ",
            Sort::Name => "s.name COLLATE numbered, ",
            Sort::Rating => "COALESCE(s.rating, 0) DESC, ",
        };
        format!(
            "{first}s.roll_id IS NULL, s.roll_id DESC, s.frame_sort, s.frame_no,
             COALESCE(s.copy_of, s.id), s.copy_of IS NOT NULL, s.name, s.id"
        )
    }
}

/// Compares names without case and with each run of digits as one number. Names that differ only
/// in case or leading zeros still have an order.
pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let (mut x, mut y) = (a, b);
    loop {
        let (n, m) = (digits(x), digits(y));
        let order = if n > 0 && m > 0 {
            let (p, q) = (
                x[..n].trim_start_matches('0'),
                y[..m].trim_start_matches('0'),
            );
            (x, y) = (&x[n..], &y[m..]);
            p.len().cmp(&q.len()).then_with(|| p.cmp(q))
        } else {
            let (mut p, mut q) = (x.chars(), y.chars());
            match (p.next(), q.next()) {
                (Some(c), Some(d)) => {
                    (x, y) = (p.as_str(), q.as_str());
                    c.to_lowercase().cmp(d.to_lowercase())
                }
                (c, d) => return c.cmp(&d).then_with(|| a.cmp(b)),
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// What to list, and in which order. Empty fields do not filter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Words, each of which must start a word of the scan's name, roll, stock, camera, lens,
    /// caption, notes or keywords.
    pub text: String,
    pub roll: Option<String>,
    /// Matches the roll's or scan's stock, case-insensitively.
    pub stock: Option<String>,
    /// A `develop::Film` Debug name.
    pub film: Option<String>,
    /// Shot (or else scanned) on or after / before, `YYYY-MM-DD`.
    pub from: Option<String>,
    pub to: Option<String>,
    pub min_rating: Option<u8>,
    /// Only scans with this flag.
    pub flag: Option<Flag>,
    pub missing_only: bool,
    /// Only scans whose file is missing, damaged, or changed outside Flexdrum.
    pub problems_only: bool,
    /// Leave out virtual copies.
    pub masters_only: bool,
    pub limit: Option<usize>,
    pub sort: Sort,
}

pub(crate) const SELECT: &str = "SELECT s.id, s.file_id, f.path, f.missing, s.name, s.copy_of,
    s.copy_name, s.roll_id, r.label, s.frame_no, COALESCE(r.stock, s.stock),
    COALESCE(s.camera, r.camera), s.caption, s.film, s.engine, s.width, s.height, s.dpi,
    s.rating, s.captured, s.scanned, s.imported, s.modified,
    (SELECT count(*) FROM history h WHERE h.scan_id = s.id), f.fixity, f.verified_at,
    (SELECT count(*) FROM backup_files b WHERE b.hash = f.content_hash AND b.path <> f.path),
    s.flag
    FROM scans s JOIN files f ON f.id = s.file_id LEFT JOIN rolls r ON r.id = s.roll_id";

pub(crate) fn row(r: &Row) -> rusqlite::Result<ScanRow> {
    Ok(ScanRow {
        id: r.get(0)?,
        file_id: r.get(1)?,
        path: PathBuf::from(r.get::<_, String>(2)?),
        missing: r.get(3)?,
        name: r.get(4)?,
        copy_of: r.get(5)?,
        copy_name: r.get(6)?,
        roll_id: r.get(7)?,
        roll_label: r
            .get::<_, Option<String>>(8)?
            .filter(|l| !l.trim().is_empty()),
        frame_no: r.get(9)?,
        stock: r.get(10)?,
        camera: r.get(11)?,
        caption: r.get(12)?,
        film: r.get(13)?,
        engine: r.get(14)?,
        width: r.get(15)?,
        height: r.get(16)?,
        dpi: r.get(17)?,
        rating: r.get::<_, Option<i64>>(18)?.map(|v| v.clamp(0, 5) as u8),
        captured: r.get(19)?,
        scanned: r.get(20)?,
        imported: r.get(21)?,
        modified: r.get(22)?,
        steps: r.get(23)?,
        fixity: r.get(24)?,
        verified_at: r.get(25)?,
        backup_copies: r.get(26)?,
        flag: Flag::from_db(r.get(27)?),
    })
}

/// An FTS5 query: each word as a quoted prefix ("portra"* "400"*), so punctuation is literal.
fn fts_query(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The frame number as a number for sorting ("12A" sorts as 12).
pub(crate) fn frame_sort(frame_no: Option<&str>) -> Option<i64> {
    let digits: String = frame_no?
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Rewrites the scan's search words from its row and its roll.
pub(crate) fn refresh_search(db: &Connection, scan: i64) -> rusqlite::Result<()> {
    let words: Option<String> = db
        .query_row(
            "SELECT concat_ws(' ', s.name, s.copy_name, s.frame_no, s.stock, s.camera, s.caption,
                    s.film, r.label, r.stock, r.camera, r.lens, r.json, f.path)
             FROM scans s JOIN files f ON f.id = s.file_id LEFT JOIN rolls r ON r.id = s.roll_id
             WHERE s.id = ?1",
            [scan],
            |r| r.get(0),
        )
        .optional()?;
    db.execute("DELETE FROM scans_fts WHERE rowid = ?1", [scan])?;
    if let Some(w) = words {
        db.execute(
            "INSERT INTO scans_fts(rowid, text) VALUES (?1, ?2)",
            params![scan, searchable(&w)],
        )?;
    }
    Ok(())
}

/// The words of a text as FTS indexes them: JSON punctuation and path separators become spaces.
fn searchable(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect()
}

/// The WHERE clause (with a leading space, or empty) and its arguments for a filter.
fn conditions(f: &Filter) -> (String, Vec<Box<dyn ToSql>>) {
    let mut conds: Vec<&str> = Vec::new();
    let mut args: Vec<Box<dyn ToSql>> = Vec::new();
    if let Some(q) = fts_query(&f.text) {
        conds.push("s.id IN (SELECT rowid FROM scans_fts WHERE scans_fts MATCH ?)");
        args.push(Box::new(q));
    }
    if let Some(r) = &f.roll {
        conds.push("s.roll_id = ?");
        args.push(Box::new(r.clone()));
    }
    if let Some(st) = &f.stock {
        conds.push("COALESCE(r.stock, s.stock) = ? COLLATE NOCASE");
        args.push(Box::new(st.clone()));
    }
    if let Some(film) = &f.film {
        conds.push("s.film = ?");
        args.push(Box::new(film.clone()));
    }
    if let Some(d) = &f.from {
        conds.push("COALESCE(s.captured, date(s.scanned, 'unixepoch')) >= ?");
        args.push(Box::new(d.clone()));
    }
    if let Some(d) = &f.to {
        // Dates may carry a time: compare the day.
        conds.push("substr(COALESCE(s.captured, date(s.scanned, 'unixepoch')), 1, 10) <= ?");
        args.push(Box::new(d.clone()));
    }
    if let Some(n) = f.min_rating.filter(|n| *n > 0) {
        conds.push("s.rating >= ?");
        args.push(Box::new(i64::from(n)));
    }
    if let Some(flag) = f.flag {
        conds.push("s.flag = ?");
        args.push(Box::new(flag.to_db()));
    }
    if f.missing_only {
        conds.push("f.missing = 1");
    }
    if f.problems_only {
        conds.push(crate::fixity::HAS_PROBLEM);
    }
    if f.masters_only {
        conds.push("s.copy_of IS NULL");
    }
    if conds.is_empty() {
        (String::new(), args)
    } else {
        (format!(" WHERE {}", conds.join(" AND ")), args)
    }
}

impl Library {
    /// Scans matching `f`, in its order.
    pub fn scans(&self, f: &Filter) -> Result<Vec<ScanRow>> {
        let (cond, args) = conditions(f);
        let mut sql = format!("{SELECT}{cond}");
        sql += &format!(" ORDER BY {}", f.sort.terms());
        if let Some(n) = f.limit {
            sql += &format!(" LIMIT {n}");
        }
        let db = self.db();
        let mut st = db.prepare_cached(&sql)?;
        let params: Vec<&dyn ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let rows = st.query_map(params.as_slice(), row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many scans match `f` (ignoring its limit).
    pub fn count(&self, f: &Filter) -> Result<usize> {
        let (cond, args) = conditions(f);
        let sql = format!(
            "SELECT count(*) FROM scans s JOIN files f ON f.id = s.file_id
             LEFT JOIN rolls r ON r.id = s.roll_id{cond}"
        );
        let db = self.db();
        let mut st = db.prepare_cached(&sql)?;
        let params: Vec<&dyn ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let n: i64 = st.query_row(params.as_slice(), |r| r.get(0))?;
        Ok(n as usize)
    }

    pub fn scan(&self, id: i64) -> Result<Option<ScanRow>> {
        let db = self.db();
        let sql = format!("{SELECT} WHERE s.id = ?1");
        Ok(db.query_row(&sql, [id], row).optional()?)
    }

    /// The scan (not a virtual copy) of the file at `path`.
    pub fn scan_at(&self, path: &std::path::Path) -> Result<Option<ScanRow>> {
        let db = self.db();
        let sql = format!("{SELECT} WHERE f.path = ?1 AND s.copy_of IS NULL");
        Ok(db
            .query_row(&sql, [path.to_string_lossy()], row)
            .optional()?)
    }

    /// Virtual copies of a scan.
    pub fn copies(&self, scan: i64) -> Result<Vec<ScanRow>> {
        let db = self.db();
        let sql = format!("{SELECT} WHERE s.copy_of = ?1 ORDER BY s.id");
        let mut st = db.prepare_cached(&sql)?;
        let rows = st.query_map([scan], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Distinct film stocks of the library's rolls and scans, for the stock filter.
    pub fn stocks(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut st = db.prepare_cached(
            "SELECT DISTINCT COALESCE(r.stock, s.stock) AS st FROM scans s
             LEFT JOIN rolls r ON r.id = s.roll_id WHERE st IS NOT NULL AND st != ''
             ORDER BY st COLLATE NOCASE",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Rolls with how many scans each has: (id, label, scans), newest first.
    pub fn roll_counts(&self) -> Result<Vec<(String, String, i64)>> {
        let db = self.db();
        let mut st = db.prepare_cached(
            "SELECT r.id, r.label, (SELECT count(*) FROM scans s WHERE s.roll_id = r.id)
             FROM rolls r ORDER BY r.id DESC",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Rates `scans` 0 to 5 stars, `None` for no rating: all of them or, on an error, none.
    pub fn set_rating(&self, scans: &[i64], rating: Option<u8>) -> Result<()> {
        let rating = rating.map(|r| i64::from(r.min(5)));
        self.set_all(scans, "rating", &rating)
    }

    /// Picks, rejects or clears the flag of `scans`: all of them or, on an error, none.
    pub fn set_flag(&self, scans: &[i64], flag: Flag) -> Result<()> {
        self.set_all(scans, "flag", &flag.to_db())
    }

    fn set_all(&self, scans: &[i64], column: &str, value: &dyn ToSql) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        {
            let sql = format!("UPDATE scans SET {column} = ?2, modified = ?3 WHERE id = ?1");
            let mut st = tx.prepare_cached(&sql)?;
            let at = now();
            for scan in scans {
                st.execute(params![scan, value, at])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The scan's thumbnail; a virtual copy without its own shows its scan's.
    pub fn thumbnail(&self, scan: i64) -> Result<Option<Thumb>> {
        let db = self.db();
        let got = db
            .query_row(
                "SELECT p.width, p.height, p.data FROM previews p
                 WHERE p.kind = 'thumb' AND p.scan_id IN
                    (?1, (SELECT copy_of FROM scans WHERE id = ?1))
                 ORDER BY p.scan_id = ?1 DESC LIMIT 1",
                [scan],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                },
            )
            .optional()?;
        Ok(got.and_then(|(w, h, data)| Thumb::from_jpeg(w as usize, h as usize, &data)))
    }

    /// Stores a scan's thumbnail (8-bit RGB), replacing the one it had.
    pub fn set_thumbnail(&self, scan: i64, t: &Thumb) -> Result<()> {
        let jpeg = t.to_jpeg()?;
        self.db().execute(
            "INSERT INTO previews(scan_id, kind, width, height, data, created)
             VALUES (?1, 'thumb', ?2, ?3, ?4, ?5)
             ON CONFLICT(scan_id, kind) DO UPDATE SET width = excluded.width,
                height = excluded.height, data = excluded.data, created = excluded.created",
            params![scan, t.width as i64, t.height as i64, jpeg, now()],
        )?;
        Ok(())
    }

    /// Puts a scan on a roll with a frame number (or takes it off with `None`), in the library
    /// only (the file keeps what it has until it is saved).
    pub fn set_roll(&self, scan: i64, roll: Option<&str>, frame_no: Option<&str>) -> Result<()> {
        let db = self.db();
        db.execute(
            "UPDATE scans SET roll_id = ?2, frame_no = ?3, frame_sort = ?4, modified = ?5
             WHERE id = ?1",
            params![scan, roll, frame_no, frame_sort(frame_no), now()],
        )?;
        refresh_search(&db, scan)?;
        Ok(())
    }

    /// Removes a scan (and its copies, history and thumbnail) from the library; the file stays.
    pub fn remove_scan(&self, scan: i64) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let file: Option<i64> = tx
            .query_row("SELECT file_id FROM scans WHERE id = ?1", [scan], |r| {
                r.get(0)
            })
            .optional()?;
        tx.execute(
            "DELETE FROM scans_fts WHERE rowid IN
                (SELECT id FROM scans WHERE id = ?1 OR copy_of = ?1)",
            [scan],
        )?;
        tx.execute("DELETE FROM scans WHERE id = ?1", [scan])?;
        if let Some(f) = file {
            tx.execute(
                "DELETE FROM files WHERE id = ?1
                 AND NOT EXISTS (SELECT 1 FROM scans WHERE file_id = ?1)",
                [f],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_numbers_sort_by_their_leading_number() {
        assert_eq!(frame_sort(Some("12A")), Some(12));
        assert_eq!(frame_sort(Some(" 3")), Some(3));
        assert_eq!(frame_sort(Some("00")), Some(0));
        assert_eq!(frame_sort(Some("X")), None);
        assert_eq!(frame_sort(None), None);
    }

    #[test]
    fn names_sort_with_their_numbers_as_numbers() {
        let mut names = [
            "scan 10", "Scan 2", "b", "scan 002", "scan", "scan 2b", "A1",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            [
                "A1", "b", "scan", "Scan 2", "scan 002", "scan 2b", "scan 10"
            ]
        );
    }

    #[test]
    fn search_words_are_quoted_prefixes() {
        assert_eq!(fts_query("  "), None);
        assert_eq!(
            fts_query("portra 4\"00").as_deref(),
            Some("\"portra\"* \"4\"\"00\"*")
        );
        assert_eq!(searchable("a/b.fff {\"x\":1}"), "a b fff   x  1 ");
    }
}
