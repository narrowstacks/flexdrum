//! The batch log: one JSON line per job that ended, appended to `flexcolor-log.jsonl` in the
//! output folder, and the estimates the queue draws from it.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The log file's name, in the output folder.
pub const FILE: &str = "flexcolor-log.jsonl";

/// Lines kept in memory for the log pane and the estimates.
pub const KEEP: usize = 300;

/// Earlier jobs at the same dpi that an estimate averages over.
const SAMPLE: usize = 5;

/// How a job ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Saved,
    Failed,
    Canceled,
    Removed,
    /// A batch export written and checked (`file` is the export; a source moved to the Trash
    /// is named in `warnings`).
    Exported,
    /// A batch export that was not written or did not check out.
    #[serde(rename = "export-failed")]
    ExportFailed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Saved => "saved",
            Status::Failed => "failed",
            Status::Canceled => "canceled",
            Status::Removed => "removed",
            Status::Exported => "exported",
            Status::ExportFailed => "export failed",
        }
    }

    /// The status as the log list shows it; [`Status::label`] stays the English id.
    pub fn name(self) -> String {
        match self {
            Status::Saved => crate::t!("joblog-saved"),
            Status::Failed => crate::t!("joblog-failed"),
            Status::Canceled => crate::t!("joblog-canceled"),
            Status::Removed => crate::t!("joblog-removed"),
            Status::Exported => crate::t!("joblog-exported"),
            Status::ExportFailed => crate::t!("joblog-export-failed"),
        }
    }
}

/// One finished job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// When it ended, RFC 3339 in local time.
    pub time: String,
    /// The job's number in the session that ran it.
    pub job: u64,
    /// The job it retried, when it is a retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_of: Option<u64>,
    pub name: String,
    pub frame: String,
    pub dpi: Option<f32>,
    pub status: Status,
    /// The saved file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Seconds from the scanner starting the job to its end; none for a job that never started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// What went wrong, in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// How a record of a partial scan's save starts its warnings.
const PARTIAL: &str = "partial scan";

/// The warning on a partial scan's record: "partial scan: 120 of 480 rows".
pub fn partial_note(rows: &str) -> String {
    format!("{PARTIAL}: {rows}")
}

impl Record {
    /// The save of a partial scan, logged after its job's failure under the same job number.
    pub fn is_partial(&self) -> bool {
        self.warnings.iter().any(|w| w.starts_with(PARTIAL))
    }
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Adds `record` as one line, creating the file (and the folder) when needed.
pub fn append(dir: &Path, record: &Record) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut line = serde_json::to_string(record).map_err(io::Error::other)?;
    line.push('\n');
    // One write per line, so a crash or a second writer never leaves half a record in the middle.
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path(dir))?;
    f.write_all(line.as_bytes())
}

/// The last `n` records, oldest first. A missing file is an empty log; lines that do not parse
/// (a half-written last line, a newer version's record) are skipped.
pub fn read_tail(dir: &Path, n: usize) -> Vec<Record> {
    let Ok(text) = std::fs::read_to_string(path(dir)) else {
        return Vec::new();
    };
    let mut all: Vec<Record> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let skip = all.len().saturating_sub(n);
    all.drain(..skip);
    all
}

/// How long a job at `dpi` takes, from the last few saved jobs at that dpi: the mean in seconds
/// and how many it rests on. None without any.
pub fn measured_seconds(records: &[Record], dpi: f32) -> Option<(f64, usize)> {
    let secs: Vec<f64> = records
        .iter()
        .rev()
        .filter(|r| r.status == Status::Saved && r.dpi.is_some_and(|d| (d - dpi).abs() < 0.5))
        .filter_map(|r| r.duration_s)
        .take(SAMPLE)
        .collect();
    if secs.is_empty() {
        return None;
    }
    Some((secs.iter().sum::<f64>() / secs.len() as f64, secs.len()))
}

/// "14:05" for today's records, "Dec 5 14:05" for older ones, from an RFC 3339 time.
pub fn short_time(time: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(time) else {
        return time.to_string();
    };
    let t = t.with_timezone(&chrono::Local);
    if t.date_naive() == now.date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%b %-d %H:%M").to_string()
    }
}

/// `now` as a log record's `time`.
pub fn stamp(now: crate::clock::Now) -> String {
    now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(job: u64, dpi: f32, status: Status, secs: Option<f64>) -> Record {
        Record {
            time: "2026-12-06T10:00:00+00:00".into(),
            job,
            retry_of: None,
            name: format!("scan{job}"),
            frame: "60x60".into(),
            dpi: Some(dpi),
            status,
            file: None,
            duration_s: secs,
            warnings: Vec::new(),
            error: None,
        }
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flexdrum-joblog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn lines_append_and_read_back_in_order() {
        let dir = temp("append");
        let mut a = rec(1, 3200.0, Status::Saved, Some(12.5));
        a.file = Some("/out/scan1.fff".into());
        a.warnings = vec!["recalibrated".into()];
        let mut b = rec(2, 3200.0, Status::Failed, None);
        b.error = Some("the scanner did not respond".into());
        b.retry_of = Some(1);
        append(&dir, &a).unwrap();
        append(&dir, &b).unwrap();
        let text = std::fs::read_to_string(path(&dir)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().all(|l| l.starts_with('{') && l.ends_with('}')));
        assert_eq!(read_tail(&dir, 10), vec![a.clone(), b.clone()]);
        assert_eq!(read_tail(&dir, 1), vec![b]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unset_fields_are_left_out_of_the_line() {
        let line = serde_json::to_string(&rec(3, 800.0, Status::Canceled, None)).unwrap();
        assert!(!line.contains("file") && !line.contains("error") && !line.contains("warnings"));
        assert!(line.contains(r#""status":"canceled""#));
    }

    #[test]
    fn a_missing_log_is_empty_and_bad_lines_are_skipped() {
        let dir = temp("bad");
        assert!(read_tail(&dir, 10).is_empty());
        append(&dir, &rec(1, 800.0, Status::Saved, Some(1.0))).unwrap();
        let mut f = OpenOptions::new().append(true).open(path(&dir)).unwrap();
        f.write_all(b"not json\n{\"time\":\n").unwrap();
        append(&dir, &rec(2, 800.0, Status::Saved, Some(1.0))).unwrap();
        let got = read_tail(&dir, 10);
        assert_eq!(got.iter().map(|r| r.job).collect::<Vec<_>>(), [1, 2]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn estimate_averages_the_last_saved_jobs_at_the_same_dpi() {
        let mut log = vec![
            rec(1, 3200.0, Status::Saved, Some(100.0)),
            rec(2, 800.0, Status::Saved, Some(10.0)),
            rec(3, 3200.0, Status::Failed, Some(5.0)),
            rec(4, 3200.0, Status::Saved, Some(20.0)),
            rec(5, 3200.0, Status::Saved, Some(40.0)),
        ];
        assert_eq!(measured_seconds(&log, 3200.0), Some((160.0 / 3.0, 3)));
        assert_eq!(measured_seconds(&log, 800.0), Some((10.0, 1)));
        assert_eq!(measured_seconds(&log, 1600.0), None);
        // Only the last five count.
        for i in 6..11 {
            log.push(rec(i, 3200.0, Status::Saved, Some(10.0)));
        }
        assert_eq!(measured_seconds(&log, 3200.0), Some((10.0, 5)));
    }

    #[test]
    fn a_record_is_stamped_with_the_time_it_is_given() {
        use chrono::TimeZone;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 7, 9, 30, 15)
            .unwrap();
        let s = stamp(now);
        assert!(s.starts_with("2026-12-07T09:30:15"), "{s}");
        assert_eq!(
            chrono::DateTime::parse_from_rfc3339(&s)
                .unwrap()
                .timestamp(),
            now.timestamp()
        );
    }

    #[test]
    fn times_show_the_day_only_for_older_records() {
        use chrono::TimeZone;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 6, 15, 0, 0)
            .unwrap();
        let t = |d: u32| {
            chrono::Local
                .with_ymd_and_hms(2026, 12, d, 14, 5, 0)
                .unwrap()
                .to_rfc3339()
        };
        assert_eq!(short_time(&t(6), now), "14:05");
        assert_eq!(short_time(&t(5), now), "Dec 5 14:05");
        assert_eq!(short_time("garbage", now), "garbage");
    }
}
