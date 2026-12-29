//! Scanner usage statistics (docs/roadmap/scanner-stats.md): one row per scanner pass (a preview,
//! a batch scan) or export, and one per scanner event (connected, calibrated, lost, failed, focus
//! warning, cleaned). Kept in `stats.sqlite` in the config folder, apart from the library, so it
//! can be reset or deleted on its own; never in scan files.
//!
//! The app writes a row when a pass ends (one short insert); the Settings pane and `flexctl
//! stats` read them back and aggregate in memory ([`Summary`]). Simulator rows are flagged, and
//! left out unless asked for.

mod backfill;
mod export;
mod summary;

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

pub use backfill::{FileFacts, SIMULATOR_SERIAL_PREFIX, file_facts};
pub use export::{SerialView, mask_serial, to_csv, to_json};
pub use summary::{
    Bucket, Dimension, Group, Period, Summary, Totals, film_label, format_bytes, format_seconds,
};

/// The statistics file's name in the config folder.
pub const FILE_NAME: &str = "stats.sqlite";

/// Migration `i` brings the schema to version `i + 1`. Never edit a released one: add one.
const MIGRATIONS: &[&str] = &[
    // 1: passes and events.
    r#"
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );

    -- One preview, batch scan or export that ended.
    CREATE TABLE passes (
        id         INTEGER PRIMARY KEY,
        time       INTEGER NOT NULL,          -- when it ended (seconds since 1970)
        kind       TEXT NOT NULL,             -- 'preview', 'scan', 'export'
        outcome    TEXT NOT NULL,             -- 'saved', 'failed', 'canceled'
        retry      INTEGER NOT NULL DEFAULT 0,
        scanner    TEXT NOT NULL DEFAULT '',
        serial     TEXT NOT NULL DEFAULT '',
        simulated  INTEGER NOT NULL DEFAULT 0,
        seconds    REAL,                      -- scanner time
        dpi        REAL,
        pixels     INTEGER,
        bytes      INTEGER,                   -- file written
        format     TEXT,
        film       TEXT,
        holder     TEXT,
        stock      TEXT,
        error      TEXT,
        backfilled INTEGER NOT NULL DEFAULT 0 -- read from a batch log
    );
    CREATE INDEX passes_time ON passes(simulated, time);

    -- Something that happened to a scanner.
    CREATE TABLE events (
        id        INTEGER PRIMARY KEY,
        time      INTEGER NOT NULL,
        kind      TEXT NOT NULL,              -- see EventKind
        scanner   TEXT NOT NULL DEFAULT '',
        serial    TEXT NOT NULL DEFAULT '',
        simulated INTEGER NOT NULL DEFAULT 0,
        detail    TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX events_time ON events(simulated, kind, time);
    -- Scans that reuse a calibration report it again: keep one row per calibration.
    CREATE UNIQUE INDEX events_calibration ON events(serial, simulated, time)
        WHERE kind = 'calibration';
    "#,
];

/// The schema version this build writes.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// Meta key: the batch log was read into the statistics (or there was none to read).
const BACKFILLED: &str = "backfilled";

/// What a pass was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PassKind {
    Preview,
    #[default]
    Scan,
    Export,
}

/// How a pass ended. Jobs removed before they started are not recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    #[default]
    Saved,
    Failed,
    Canceled,
}

/// One preview, batch scan or export that ended.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pass {
    /// When it ended, seconds since 1970.
    pub time: i64,
    pub kind: PassKind,
    pub outcome: Outcome,
    /// A retry of a failed job.
    pub retry: bool,
    /// Vendor and product, e.g. "Imacon Flextight 848".
    pub scanner: String,
    pub serial: String,
    pub simulated: bool,
    /// Scanner time: from the scanner starting it to its end.
    pub seconds: Option<f64>,
    pub dpi: Option<f64>,
    /// Width times height of the picture.
    pub pixels: Option<u64>,
    /// Size of the file written.
    pub bytes: Option<u64>,
    /// "3F", "TIFF", "JPEG", ...
    pub format: Option<String>,
    /// "Positive", "ColorNegative", ...
    pub film: Option<String>,
    /// The holder (frame) name, e.g. "60x60".
    pub holder: Option<String>,
    pub stock: Option<String>,
    pub error: Option<String>,
    /// Read from a batch log when the statistics started, not recorded as it happened.
    pub backfilled: bool,
}

impl Pass {
    /// A scan the scanner ran (saved or failed); canceled ones did not finish.
    pub fn scanned(&self) -> bool {
        self.kind == PassKind::Scan && self.outcome != Outcome::Canceled
    }

    /// A scan saved to a file: a frame.
    pub fn frame(&self) -> bool {
        self.kind == PassKind::Scan && self.outcome == Outcome::Saved
    }
}

/// What happened to a scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Connected,
    /// Dark and white were measured; `detail` holds the integration time.
    Calibration,
    /// The connection was lost (not a disconnect the user asked for).
    Disconnect,
    /// A preview or holder read failed.
    Error,
    /// A scan came out with one side softer than the rest.
    Focus,
    /// The user marked the drum and glass cleaned.
    Cleaned,
}

impl EventKind {
    pub const ALL: [EventKind; 6] = [
        EventKind::Connected,
        EventKind::Calibration,
        EventKind::Disconnect,
        EventKind::Error,
        EventKind::Focus,
        EventKind::Cleaned,
    ];

    pub fn code(self) -> &'static str {
        match self {
            EventKind::Connected => "connected",
            EventKind::Calibration => "calibration",
            EventKind::Disconnect => "disconnect",
            EventKind::Error => "error",
            EventKind::Focus => "focus",
            EventKind::Cleaned => "cleaned",
        }
    }

    fn from_code(s: &str) -> Option<EventKind> {
        Self::ALL.into_iter().find(|k| k.code() == s)
    }

    /// A problem worth showing under Maintenance.
    pub fn is_problem(self) -> bool {
        matches!(
            self,
            EventKind::Disconnect | EventKind::Error | EventKind::Focus
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub time: i64,
    pub kind: EventKind,
    pub scanner: String,
    pub serial: String,
    pub simulated: bool,
    pub detail: String,
}

fn code<T: Serialize>(v: T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn parse<T: for<'de> Deserialize<'de> + Default>(s: &str) -> T {
    serde_json::from_value(serde_json::Value::String(s.into())).unwrap_or_default()
}

/// The statistics database. One connection behind a mutex, like the library.
pub struct Stats {
    conn: Mutex<Connection>,
}

impl Stats {
    /// Opens (creating when needed) the statistics at `path`. A file from a newer Flexdrum is
    /// refused and left alone.
    pub fn open(path: &Path) -> Result<Stats> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::setup(conn)
    }

    pub fn open_in_memory() -> Result<Stats> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(mut conn: Connection) -> Result<Stats> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(Stats {
            conn: Mutex::new(conn),
        })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn schema_version(&self) -> i64 {
        version(&self.db())
    }

    /// Whether the batch log still has to be read in: once, before anything else is recorded.
    pub fn needs_backfill(&self) -> bool {
        let empty = self
            .db()
            .query_row("SELECT NOT EXISTS (SELECT 1 FROM passes)", [], |r| {
                r.get::<_, bool>(0)
            })
            .unwrap_or(false);
        empty && self.meta(BACKFILLED).is_none()
    }

    fn meta(&self, key: &str) -> Option<String> {
        self.db()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn add_pass(&self, p: &Pass) -> Result<()> {
        insert_pass(&self.db(), p)
    }

    /// Adds batch log passes in one transaction and notes that the log was read. Returns how
    /// many were added.
    pub fn backfill(&self, passes: &[Pass]) -> Result<usize> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for p in passes {
            insert_pass(&tx, p)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
            params![BACKFILLED, passes.len().to_string()],
        )?;
        tx.commit()?;
        Ok(passes.len())
    }

    /// Records an event. A calibration already recorded (same scanner and time) is ignored.
    pub fn add_event(&self, e: &Event) -> Result<()> {
        self.db().execute(
            "INSERT OR IGNORE INTO events(time, kind, scanner, serial, simulated, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                e.time,
                e.kind.code(),
                e.scanner,
                e.serial,
                e.simulated,
                e.detail
            ],
        )?;
        Ok(())
    }

    /// Passes that ended at or after `since` (all with None), oldest first, the simulator's only
    /// with `simulator`.
    pub fn passes(&self, since: Option<i64>, simulator: bool) -> Result<Vec<Pass>> {
        let db = self.db();
        let mut st = db.prepare_cached(
            "SELECT time, kind, outcome, retry, scanner, serial, simulated, seconds, dpi, pixels,
                    bytes, format, film, holder, stock, error, backfilled
             FROM passes WHERE time >= ?1 AND (?2 OR simulated = 0) ORDER BY time, id",
        )?;
        let rows = st.query_map(params![since.unwrap_or(i64::MIN), simulator], pass_of)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Events since `since`, oldest first, the simulator's only with `simulator`.
    pub fn events(&self, since: Option<i64>, simulator: bool) -> Result<Vec<Event>> {
        let db = self.db();
        let mut st = db.prepare_cached(
            "SELECT time, kind, scanner, serial, simulated, detail FROM events
             WHERE time >= ?1 AND (?2 OR simulated = 0) ORDER BY time, id",
        )?;
        let rows = st.query_map(params![since.unwrap_or(i64::MIN), simulator], |r| {
            let kind: String = r.get(1)?;
            Ok((
                kind,
                Event {
                    time: r.get(0)?,
                    kind: EventKind::Connected,
                    scanner: r.get(2)?,
                    serial: r.get(3)?,
                    simulated: r.get(4)?,
                    detail: r.get(5)?,
                },
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (kind, mut e) = r?;
            // A kind from a newer Flexdrum is skipped.
            if let Some(k) = EventKind::from_code(&kind) {
                e.kind = k;
                out.push(e);
            }
        }
        Ok(out)
    }

    /// The serial number of every scanner a pass or event names.
    pub fn serials(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut st = db.prepare_cached(
            "SELECT serial FROM passes WHERE serial <> ''
             UNION SELECT serial FROM events WHERE serial <> ''",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The last event of `kind` for real scanners or the simulator.
    pub fn last_event(&self, kind: EventKind, simulated: bool) -> Result<Option<Event>> {
        Ok(self
            .events(None, simulated)?
            .into_iter()
            .rev()
            .find(|e| e.kind == kind && e.simulated == simulated))
    }

    /// Where cleaning reminders count from for real scanners or the simulator: the last
    /// cleaning, else the first scan recorded. None before any scan.
    pub fn cleaning_since(&self, simulated: bool) -> Result<Option<(i64, bool)>> {
        if let Some(e) = self.last_event(EventKind::Cleaned, simulated)? {
            return Ok(Some((e.time, true)));
        }
        let first: Option<i64> = self.db().query_row(
            "SELECT min(time) FROM passes WHERE kind = 'scan' AND simulated = ?1",
            [simulated],
            |r| r.get(0),
        )?;
        Ok(first.map(|t| (t, false)))
    }

    /// Scans the scanner ran (saved or failed) after `since` (from `since` on with `inclusive`).
    pub fn scans_since(&self, since: i64, inclusive: bool, simulated: bool) -> Result<u64> {
        let n: i64 = self.db().query_row(
            "SELECT count(*) FROM passes WHERE kind = 'scan' AND outcome != 'canceled'
             AND simulated = ?1 AND (time > ?2 OR (?3 AND time = ?2))",
            params![simulated, since, inclusive],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }

    /// Deletes every pass and event except the cleaning records, so reminders keep counting.
    pub fn reset(&self) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM passes", [])?;
        tx.execute("DELETE FROM events WHERE kind != 'cleaned'", [])?;
        // A reset is not a fresh start: the batch log is not read in again.
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, 'reset')",
            [BACKFILLED],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Marks the batch log as read without adding anything (no log to read).
    pub fn mark_backfilled(&self) -> Result<()> {
        self.set_meta(BACKFILLED, "0")
    }
}

fn insert_pass(db: &Connection, p: &Pass) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO passes(time, kind, outcome, retry, scanner, serial, simulated, seconds, dpi,
                            pixels, bytes, format, film, holder, stock, error, backfilled)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
    )?
    .execute(params![
        p.time,
        code(p.kind),
        code(p.outcome),
        p.retry,
        p.scanner,
        p.serial,
        p.simulated,
        p.seconds,
        p.dpi,
        p.pixels.map(|v| v as i64),
        p.bytes.map(|v| v as i64),
        p.format,
        p.film,
        p.holder,
        p.stock,
        p.error,
        p.backfilled,
    ])?;
    Ok(())
}

fn pass_of(r: &Row) -> rusqlite::Result<Pass> {
    let kind: String = r.get(1)?;
    let outcome: String = r.get(2)?;
    Ok(Pass {
        time: r.get(0)?,
        kind: parse(&kind),
        outcome: parse(&outcome),
        retry: r.get(3)?,
        scanner: r.get(4)?,
        serial: r.get(5)?,
        simulated: r.get(6)?,
        seconds: r.get(7)?,
        dpi: r.get(8)?,
        pixels: r.get::<_, Option<i64>>(9)?.map(|v| v.max(0) as u64),
        bytes: r.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u64),
        format: r.get(11)?,
        film: r.get(12)?,
        holder: r.get(13)?,
        stock: r.get(14)?,
        error: r.get(15)?,
        backfilled: r.get(16)?,
    })
}

fn version(conn: &Connection) -> i64 {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap_or(0)
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let found = version(conn);
    if found > SCHEMA_VERSION {
        return Err(Error::NewerSchema {
            found,
            known: SCHEMA_VERSION,
        });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn pass(time: i64, kind: PassKind, outcome: Outcome) -> Pass {
        Pass {
            time,
            kind,
            outcome,
            scanner: "Imacon Flextight 848".into(),
            serial: "AB1234".into(),
            ..Pass::default()
        }
    }

    fn event(time: i64, kind: EventKind, simulated: bool) -> Event {
        Event {
            time,
            kind,
            scanner: "Imacon Flextight 848".into(),
            serial: "AB1234".into(),
            simulated,
            detail: String::new(),
        }
    }

    #[test]
    fn passes_round_trip_and_the_simulator_stays_out_unless_asked() {
        let s = Stats::open_in_memory().unwrap();
        assert_eq!(s.schema_version(), SCHEMA_VERSION);
        let mut a = pass(100, PassKind::Scan, Outcome::Saved);
        a.seconds = Some(61.5);
        a.dpi = Some(3200.0);
        a.pixels = Some(7000 * 7000);
        a.bytes = Some(294_000_000);
        a.format = Some("3F".into());
        a.film = Some("ColorNegative".into());
        a.holder = Some("60x60".into());
        a.stock = Some("Portra 400".into());
        let mut b = pass(200, PassKind::Preview, Outcome::Failed);
        b.simulated = true;
        b.error = Some("the scanner did not respond".into());
        b.retry = true;
        s.add_pass(&a).unwrap();
        s.add_pass(&b).unwrap();
        assert_eq!(s.passes(None, false).unwrap(), vec![a.clone()]);
        assert_eq!(s.passes(None, true).unwrap(), vec![a.clone(), b.clone()]);
        assert_eq!(s.passes(Some(150), true).unwrap(), vec![b]);
    }

    #[test]
    fn serials_lists_each_scanner_once() {
        let s = Stats::open_in_memory().unwrap();
        assert!(s.serials().unwrap().is_empty());
        s.add_pass(&pass(100, PassKind::Scan, Outcome::Saved))
            .unwrap();
        s.add_event(&event(100, EventKind::Error, false)).unwrap();
        let mut other = event(200, EventKind::Error, false);
        other.serial = "ZZ9".into();
        s.add_event(&other).unwrap();
        other.serial.clear();
        s.add_event(&other).unwrap();
        assert_eq!(s.serials().unwrap(), ["AB1234", "ZZ9"]);
    }

    #[test]
    fn a_calibration_reported_by_several_scans_is_kept_once() {
        let s = Stats::open_in_memory().unwrap();
        let mut c = event(500, EventKind::Calibration, false);
        c.detail = "integration 1200".into();
        s.add_event(&c).unwrap();
        s.add_event(&c).unwrap();
        s.add_event(&event(500, EventKind::Error, false)).unwrap();
        s.add_event(&event(500, EventKind::Error, false)).unwrap();
        s.add_event(&event(600, EventKind::Calibration, true))
            .unwrap();
        let real = s.events(None, false).unwrap();
        assert_eq!(real.len(), 3);
        assert_eq!(real[0], c);
        assert_eq!(s.events(None, true).unwrap().len(), 4);
        assert_eq!(
            s.last_event(EventKind::Calibration, true)
                .unwrap()
                .unwrap()
                .time,
            600
        );
    }

    #[test]
    fn cleaning_counts_from_the_first_scan_then_from_the_last_cleaning() {
        let s = Stats::open_in_memory().unwrap();
        assert_eq!(s.cleaning_since(false).unwrap(), None);
        for t in [10, 20, 30] {
            s.add_pass(&pass(t, PassKind::Scan, Outcome::Saved))
                .unwrap();
        }
        s.add_pass(&pass(35, PassKind::Scan, Outcome::Canceled))
            .unwrap();
        s.add_pass(&pass(36, PassKind::Preview, Outcome::Saved))
            .unwrap();
        let (since, cleaned) = s.cleaning_since(false).unwrap().unwrap();
        assert_eq!((since, cleaned), (10, false));
        assert_eq!(s.scans_since(since, !cleaned, false).unwrap(), 3);
        s.add_event(&event(20, EventKind::Cleaned, false)).unwrap();
        let (since, cleaned) = s.cleaning_since(false).unwrap().unwrap();
        assert_eq!((since, cleaned), (20, true));
        assert_eq!(s.scans_since(since, !cleaned, false).unwrap(), 1);
        // The simulator counts on its own.
        assert_eq!(s.cleaning_since(true).unwrap(), None);
    }

    #[test]
    fn reset_keeps_cleanings_and_never_reads_the_log_again() {
        let s = Stats::open_in_memory().unwrap();
        assert!(s.needs_backfill());
        s.backfill(&[pass(1, PassKind::Scan, Outcome::Saved)])
            .unwrap();
        assert!(!s.needs_backfill());
        s.add_event(&event(2, EventKind::Cleaned, false)).unwrap();
        s.add_event(&event(3, EventKind::Disconnect, false))
            .unwrap();
        s.reset().unwrap();
        assert!(s.passes(None, true).unwrap().is_empty());
        let left = s.events(None, true).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].kind, EventKind::Cleaned);
        assert!(!s.needs_backfill());
    }

    #[test]
    fn a_file_is_created_once_and_a_newer_one_is_refused() {
        let dir = crate::test_util::temp_dir("stats-file");
        let path = dir.join(FILE_NAME);
        let s = Stats::open(&path).unwrap();
        assert!(s.needs_backfill());
        s.mark_backfilled().unwrap();
        s.add_pass(&pass(5, PassKind::Scan, Outcome::Saved))
            .unwrap();
        drop(s);
        let again = Stats::open(&path).unwrap();
        assert!(!again.needs_backfill());
        assert_eq!(again.passes(None, false).unwrap().len(), 1);
        drop(again);
        let c = Connection::open(&path).unwrap();
        c.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        drop(c);
        assert!(matches!(Stats::open(&path), Err(Error::NewerSchema { .. })));
    }

    #[test]
    fn statistics_recorded_before_the_log_was_read_keep_it_from_being_read() {
        // The log would count those passes twice.
        let s = Stats::open_in_memory().unwrap();
        s.add_pass(&pass(5, PassKind::Preview, Outcome::Saved))
            .unwrap();
        assert!(!s.needs_backfill());
    }
}
