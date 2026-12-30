//! Aggregating passes into what the Settings pane and `flexctl stats` show: totals and averages
//! for a period, a chart of passes over the period, and breakdowns by one dimension.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};

use super::{Event, EventKind, Outcome, Pass, PassKind};

/// The time a summary covers, counted back from now in local time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    /// Since midnight.
    Day,
    /// Today and the 6 days before.
    Week,
    /// Today and the 29 days before.
    #[default]
    Month,
    All,
}

impl Period {
    pub const ALL: [Period; 4] = [Period::Day, Period::Week, Period::Month, Period::All];

    pub fn label(self) -> &'static str {
        match self {
            Period::Day => "Today",
            Period::Week => "7 days",
            Period::Month => "30 days",
            Period::All => "All time",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Period::Day => "day",
            Period::Week => "week",
            Period::Month => "month",
            Period::All => "all",
        }
    }

    /// Days the period spans, counting today.
    fn days(self) -> Option<i64> {
        match self {
            Period::Day => Some(1),
            Period::Week => Some(7),
            Period::Month => Some(30),
            Period::All => None,
        }
    }

    /// When the period starts, seconds since 1970; None for all time.
    pub fn start(self, now: DateTime<Local>) -> Option<i64> {
        let first = now.date_naive() - Duration::days(self.days()? - 1);
        Some(local_midnight(first))
    }
}

fn local_midnight(d: NaiveDate) -> i64 {
    let t = d.and_hms_opt(0, 0, 0).expect("midnight exists");
    Local
        .from_local_datetime(&t)
        .earliest()
        // A midnight skipped by a clock change: an hour later is close enough for a bucket.
        .unwrap_or_else(|| Local.from_utc_datetime(&t))
        .timestamp()
}

/// What a breakdown groups passes by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dimension {
    #[default]
    Resolution,
    Film,
    Holder,
    Stock,
    Format,
    Scanner,
}

impl Dimension {
    pub const ALL: [Dimension; 6] = [
        Dimension::Resolution,
        Dimension::Film,
        Dimension::Holder,
        Dimension::Stock,
        Dimension::Format,
        Dimension::Scanner,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Dimension::Resolution => "Resolution",
            Dimension::Film => "Film",
            Dimension::Holder => "Holder",
            Dimension::Stock => "Stock",
            Dimension::Format => "Format",
            Dimension::Scanner => "Scanner",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Dimension::Resolution => "resolution",
            Dimension::Film => "film",
            Dimension::Holder => "holder",
            Dimension::Stock => "stock",
            Dimension::Format => "format",
            Dimension::Scanner => "scanner",
        }
    }

    /// The group a pass falls in, and a key that sorts groups sensibly (dpi numerically).
    fn key(self, p: &Pass, scanner: &dyn Fn(&Pass) -> String) -> (String, String) {
        let or_unknown = |v: &Option<String>| {
            v.as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Unknown")
                .to_string()
        };
        match self {
            Dimension::Resolution => match p.dpi {
                Some(d) if d > 0.0 => (format!("{d:.0} dpi"), format!("{:010.0}", d)),
                _ => ("Unknown".into(), "z".into()),
            },
            Dimension::Film => {
                let f = p.film.as_deref().map(film_label).unwrap_or("Unknown");
                (f.to_string(), f.to_string())
            }
            Dimension::Holder => {
                let h = or_unknown(&p.holder);
                (h.clone(), h)
            }
            Dimension::Stock => {
                let s = or_unknown(&p.stock);
                (s.clone(), s)
            }
            Dimension::Format => {
                let f = or_unknown(&p.format);
                (f.clone(), f)
            }
            Dimension::Scanner => {
                let s = scanner(p);
                (s.clone(), s)
            }
        }
    }
}

/// "Color negative" for the stored film code ("ColorNegative").
pub fn film_label(code: &str) -> &str {
    match code {
        "Positive" => "Positive",
        "ColorNegative" => "Color negative",
        "BwNegative" => "B&W negative",
        "BwPositive" => "B&W positive",
        other => other,
    }
}

/// Counts and sums over a set of passes.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Totals {
    pub previews: u64,
    /// Batch scans the scanner ran, saved or failed.
    pub scans: u64,
    /// Scans saved to a file.
    pub frames: u64,
    /// Scans (and previews) that failed.
    pub failed: u64,
    /// Scans that retried a failed one.
    pub retries: u64,
    pub canceled: u64,
    pub exports: u64,
    pub preview_seconds: f64,
    pub scan_seconds: f64,
    /// Scanner time of saved scans only, for the time per frame.
    pub frame_seconds: f64,
    /// Pixels of saved scans.
    pub pixels: u64,
    /// Bytes of saved scans.
    pub scan_bytes: u64,
    /// Bytes of exports.
    pub export_bytes: u64,
}

impl Totals {
    fn add(&mut self, p: &Pass) {
        let secs = p.seconds.unwrap_or(0.0).max(0.0);
        if p.outcome == Outcome::Failed {
            self.failed += 1;
        }
        if p.outcome == Outcome::Canceled {
            self.canceled += 1;
        }
        match p.kind {
            PassKind::Preview => {
                self.previews += 1;
                self.preview_seconds += secs;
            }
            PassKind::Scan => {
                if p.scanned() {
                    self.scans += 1;
                }
                if p.retry {
                    self.retries += 1;
                }
                self.scan_seconds += secs;
                if p.frame() {
                    self.frames += 1;
                    self.frame_seconds += secs;
                    self.pixels += p.pixels.unwrap_or(0);
                    self.scan_bytes += p.bytes.unwrap_or(0);
                }
            }
            PassKind::Export => {
                if p.outcome == Outcome::Saved {
                    self.exports += 1;
                    self.export_bytes += p.bytes.unwrap_or(0);
                }
            }
        }
    }

    pub fn scanner_seconds(&self) -> f64 {
        self.preview_seconds + self.scan_seconds
    }

    pub fn megapixels(&self) -> f64 {
        self.pixels as f64 / 1e6
    }

    pub fn bytes(&self) -> u64 {
        self.scan_bytes + self.export_bytes
    }

    /// Mean scanner seconds per saved frame.
    pub fn seconds_per_frame(&self) -> Option<f64> {
        (self.frames > 0).then_some(self.frame_seconds / self.frames as f64)
    }

    /// Mean bytes per saved frame.
    pub fn bytes_per_frame(&self) -> Option<f64> {
        (self.frames > 0).then_some(self.scan_bytes as f64 / self.frames as f64)
    }

    /// Mean megapixels per saved frame.
    pub fn megapixels_per_frame(&self) -> Option<f64> {
        (self.frames > 0).then(|| self.megapixels() / self.frames as f64)
    }

    /// Failed scans and previews over all that ran, 0..1.
    pub fn failure_rate(&self) -> Option<f64> {
        let ran = self.scans + self.previews;
        (ran > 0).then_some(self.failed as f64 / ran as f64)
    }
}

/// One group of a breakdown.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    pub label: String,
    #[serde(flatten)]
    pub totals: Totals,
    #[serde(skip)]
    sort: String,
}

/// One bar of the chart: passes that ended in `[start, end)`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bucket {
    pub label: String,
    pub start: i64,
    pub end: i64,
    pub previews: u64,
    pub scans: u64,
    pub failed: u64,
}

/// What a period's passes and events add up to.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Summary {
    pub period: Period,
    /// Seconds since 1970 the period starts at; None for all time.
    pub since: Option<i64>,
    pub totals: Totals,
    pub chart: Vec<Bucket>,
    /// Events by kind in the period.
    pub events: BTreeMap<String, u64>,
    /// Distinct scanners in the period (simulator included when its passes are).
    pub scanners: usize,
    pub first: Option<i64>,
    pub last: Option<i64>,
}

/// Longest all-time chart, in months.
const MAX_MONTHS: usize = 24;

impl Summary {
    /// Adds up `passes` and `events` that fall in `period` as of `now`.
    pub fn of(period: Period, passes: &[Pass], events: &[Event], now: DateTime<Local>) -> Summary {
        let since = period.start(now);
        let inside = |t: i64| since.is_none_or(|s| t >= s);
        let mut totals = Totals::default();
        let mut scanners = std::collections::BTreeSet::new();
        let (mut first, mut last) = (None::<i64>, None::<i64>);
        for p in passes.iter().filter(|p| inside(p.time)) {
            totals.add(p);
            if p.kind != PassKind::Export {
                scanners.insert((p.scanner.clone(), p.serial.clone(), p.simulated));
            }
            first = Some(first.map_or(p.time, |f| f.min(p.time)));
            last = Some(last.map_or(p.time, |l| l.max(p.time)));
        }
        let mut counted: BTreeMap<String, u64> = BTreeMap::new();
        for e in events.iter().filter(|e| inside(e.time)) {
            *counted.entry(e.kind.code().to_string()).or_default() += 1;
        }
        let mut chart = buckets(period, now, first);
        for p in passes.iter().filter(|p| inside(p.time)) {
            if let Some(b) = chart
                .iter_mut()
                .find(|b| p.time >= b.start && p.time < b.end)
            {
                match p.kind {
                    PassKind::Preview => b.previews += 1,
                    PassKind::Scan if p.scanned() => b.scans += 1,
                    _ => {}
                }
                if p.outcome == Outcome::Failed {
                    b.failed += 1;
                }
            }
        }
        Summary {
            period,
            since,
            totals,
            chart,
            events: counted,
            scanners: scanners.len(),
            first,
            last,
        }
    }

    /// Breaks the period's passes down by `dim`, biggest group first (resolutions by dpi).
    /// Format groups count exports too; the others only previews and scans. `scanner` names a
    /// pass's scanner (the caller decides how much of the serial shows).
    pub fn breakdown(
        &self,
        dim: Dimension,
        passes: &[Pass],
        scanner: &dyn Fn(&Pass) -> String,
    ) -> Vec<Group> {
        let mut groups: BTreeMap<String, Group> = BTreeMap::new();
        for p in passes {
            if self.since.is_some_and(|s| p.time < s) {
                continue;
            }
            let counts = match dim {
                Dimension::Format => p.kind != PassKind::Preview,
                _ => p.kind == PassKind::Scan,
            };
            if !counts {
                continue;
            }
            let (label, sort) = dim.key(p, scanner);
            groups
                .entry(label.clone())
                .or_insert_with(|| Group {
                    label,
                    totals: Totals::default(),
                    sort,
                })
                .totals
                .add(p);
        }
        let mut out: Vec<Group> = groups.into_values().collect();
        if dim == Dimension::Resolution {
            out.sort_by(|a, b| a.sort.cmp(&b.sort));
        } else {
            let size = |g: &Group| g.totals.scans + g.totals.exports;
            out.sort_by(|a, b| size(b).cmp(&size(a)).then(a.sort.cmp(&b.sort)));
        }
        out
    }

    /// Problems (lost connections, errors, focus warnings) and failed passes in the period.
    pub fn problems(&self) -> u64 {
        let ev: u64 = self
            .events
            .iter()
            .filter(|(k, _)| {
                EventKind::ALL
                    .iter()
                    .any(|e| e.code() == k.as_str() && e.is_problem())
            })
            .map(|(_, n)| n)
            .sum();
        ev + self.totals.failed
    }

    pub fn event_count(&self, kind: EventKind) -> u64 {
        self.events.get(kind.code()).copied().unwrap_or(0)
    }
}

/// The empty bars of a period's chart: hours of today, days of the week or month, or months
/// from the first pass (at most [`MAX_MONTHS`], the last ones).
fn buckets(period: Period, now: DateTime<Local>, first: Option<i64>) -> Vec<Bucket> {
    let bucket = |label: String, start: i64, end: i64| Bucket {
        label,
        start,
        end,
        previews: 0,
        scans: 0,
        failed: 0,
    };
    let today = now.date_naive();
    match period {
        Period::Day => {
            let midnight = local_midnight(today);
            (0..24)
                .map(|h| {
                    let start = midnight + h * 3600;
                    bucket(format!("{h:02}"), start, start + 3600)
                })
                .collect()
        }
        Period::Week | Period::Month => {
            let n = period.days().unwrap_or(1);
            (0..n)
                .rev()
                .map(|back| {
                    let d = today - Duration::days(back);
                    let label = if period == Period::Week {
                        d.format("%a").to_string()
                    } else {
                        d.format("%-d").to_string()
                    };
                    bucket(
                        label,
                        local_midnight(d),
                        local_midnight(d + Duration::days(1)),
                    )
                })
                .collect()
        }
        Period::All => {
            let Some(first) = first else {
                return Vec::new();
            };
            let start = Local
                .timestamp_opt(first, 0)
                .earliest()
                .map_or(today, |t| t.date_naive());
            let month = |d: NaiveDate| d.year() * 12 + d.month0() as i32;
            let (from, to) = (month(start), month(today));
            let from = from.max(to - MAX_MONTHS as i32 + 1);
            (from..=to)
                .map(|m| {
                    let d = NaiveDate::from_ymd_opt(m / 12, m as u32 % 12 + 1, 1).expect("a month");
                    let next = NaiveDate::from_ymd_opt((m + 1) / 12, (m + 1) as u32 % 12 + 1, 1)
                        .expect("a month");
                    bucket(
                        d.format("%b %y").to_string(),
                        local_midnight(d),
                        local_midnight(next),
                    )
                })
                .collect()
        }
    }
}

/// "1 h 05 min", "4 min 10 s", "12 s".
pub fn format_seconds(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {:02} s", s / 60, s % 60),
        _ => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
    }
}

/// "812 KB", "4.3 GB" (decimal units, as Finder shows file sizes).
pub fn format_bytes(b: f64) -> String {
    let b = b.max(0.0);
    let units = ["bytes", "KB", "MB", "GB", "TB"];
    let mut v = b;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    match i {
        0 => format!("{v:.0} {}", units[0]),
        _ if v < 10.0 => format!("{v:.1} {}", units[i]),
        _ => format!("{v:.0} {}", units[i]),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::pass;
    use super::*;

    fn at(d: u32, h: u32) -> i64 {
        Local
            .with_ymd_and_hms(2026, 12, d, h, 0, 0)
            .unwrap()
            .timestamp()
    }

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 7, 15, 30, 0).unwrap()
    }

    fn scan(t: i64, dpi: f64, secs: f64, mb: u64, outcome: Outcome) -> Pass {
        let mut p = pass(t, PassKind::Scan, outcome);
        p.dpi = Some(dpi);
        p.seconds = Some(secs);
        if outcome == Outcome::Saved {
            p.bytes = Some(mb * 1_000_000);
            p.pixels = Some(mb * 1_000_000 / 6);
            p.format = Some("3F".into());
        }
        p.film = Some("ColorNegative".into());
        p.holder = Some("60x60".into());
        p
    }

    fn sample() -> Vec<Pass> {
        let mut prev = pass(at(7, 9), PassKind::Preview, Outcome::Saved);
        prev.seconds = Some(30.0);
        let mut old = scan(at(1, 10), 1600.0, 40.0, 60, Outcome::Saved);
        old.stock = Some("Portra 400".into());
        let mut retry = scan(at(7, 11), 3200.0, 100.0, 200, Outcome::Saved);
        retry.retry = true;
        let mut export = pass(at(7, 12), PassKind::Export, Outcome::Saved);
        export.format = Some("TIFF".into());
        export.bytes = Some(50_000_000);
        vec![
            old,
            prev,
            scan(at(7, 10), 3200.0, 120.0, 200, Outcome::Saved),
            scan(at(7, 10), 3200.0, 30.0, 0, Outcome::Failed),
            retry,
            scan(at(7, 11), 3200.0, 5.0, 0, Outcome::Canceled),
            export,
        ]
    }

    #[test]
    fn periods_start_at_local_midnight() {
        assert_eq!(Period::Day.start(now()), Some(at(7, 0)));
        assert_eq!(Period::Week.start(now()), Some(at(1, 0)));
        assert_eq!(
            Period::Month.start(now()),
            Some(
                Local
                    .with_ymd_and_hms(2026, 11, 8, 0, 0, 0)
                    .unwrap()
                    .timestamp()
            )
        );
        assert_eq!(Period::All.start(now()), None);
    }

    #[test]
    fn totals_count_previews_scans_frames_failures_and_retries() {
        let s = Summary::of(Period::Day, &sample(), &[], now());
        let t = &s.totals;
        assert_eq!((t.previews, t.scans, t.frames), (1, 3, 2));
        assert_eq!((t.failed, t.retries, t.canceled, t.exports), (1, 1, 1, 1));
        assert_eq!(t.preview_seconds, 30.0);
        assert_eq!(t.scan_seconds, 255.0);
        assert_eq!(t.seconds_per_frame(), Some(110.0));
        assert_eq!(t.bytes_per_frame(), Some(200e6));
        assert_eq!(t.bytes(), 450_000_000);
        assert_eq!(t.failure_rate(), Some(0.25));
        // The week reaches back to the 1st.
        let w = Summary::of(Period::Week, &sample(), &[], now());
        assert_eq!(w.totals.frames, 3);
        assert_eq!(w.first, Some(at(1, 10)));
    }

    #[test]
    fn the_chart_has_a_bar_per_hour_day_or_month() {
        let d = Summary::of(Period::Day, &sample(), &[], now());
        assert_eq!(d.chart.len(), 24);
        assert_eq!((d.chart[10].scans, d.chart[10].failed), (2, 1));
        assert_eq!(d.chart[9].previews, 1);
        // The canceled scan did not run to the end; it is not a bar.
        assert_eq!(d.chart[11].scans, 1);
        let w = Summary::of(Period::Week, &sample(), &[], now());
        assert_eq!(w.chart.len(), 7);
        assert_eq!(w.chart[0].scans, 1);
        assert_eq!(w.chart[6].scans, 3);
        assert_eq!(w.chart[6].label, "Mon");
        assert_eq!(
            Summary::of(Period::Month, &sample(), &[], now())
                .chart
                .len(),
            30
        );
        let a = Summary::of(Period::All, &sample(), &[], now());
        assert_eq!(a.chart.len(), 1);
        assert_eq!(a.chart[0].label, "Dec 26");
        assert_eq!(a.chart[0].scans, 4);
        assert!(Summary::of(Period::All, &[], &[], now()).chart.is_empty());
    }

    #[test]
    fn an_old_first_pass_keeps_the_all_time_chart_to_two_years() {
        let old = Local
            .with_ymd_and_hms(2020, 3, 1, 12, 0, 0)
            .unwrap()
            .timestamp();
        let a = Summary::of(
            Period::All,
            &[scan(old, 800.0, 1.0, 1, Outcome::Saved)],
            &[],
            now(),
        );
        assert_eq!(a.chart.len(), MAX_MONTHS);
        assert_eq!(a.chart.last().unwrap().label, "Dec 26");
        assert_eq!(a.totals.frames, 1);
    }

    #[test]
    fn breakdowns_group_scans_and_formats_count_exports() {
        let all = sample();
        let s = Summary::of(Period::Week, &all, &[], now());
        let name = |p: &Pass| p.scanner.clone();
        let by_dpi = s.breakdown(Dimension::Resolution, &all, &name);
        let labels: Vec<&str> = by_dpi.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(labels, ["1600 dpi", "3200 dpi"]);
        assert_eq!(by_dpi[1].totals.frames, 2);
        assert_eq!(by_dpi[1].totals.seconds_per_frame(), Some(110.0));
        let by_format = s.breakdown(Dimension::Format, &all, &name);
        let f: Vec<(&str, u64, u64)> = by_format
            .iter()
            .map(|g| (g.label.as_str(), g.totals.frames, g.totals.exports))
            .collect();
        // Failed and canceled scans wrote no file: their format is unknown.
        assert_eq!(f, [("3F", 3, 0), ("TIFF", 0, 1), ("Unknown", 0, 0)]);
        let by_stock = s.breakdown(Dimension::Stock, &all, &name);
        assert_eq!(by_stock[0].label, "Unknown");
        assert_eq!(by_stock[1].label, "Portra 400");
        let by_film = s.breakdown(Dimension::Film, &all, &name);
        assert_eq!(by_film[0].label, "Color negative");
        let by_scanner = s.breakdown(Dimension::Scanner, &all, &name);
        assert_eq!(by_scanner.len(), 1);
        assert_eq!(by_scanner[0].totals.scans, 4);
    }

    #[test]
    fn problems_add_failed_passes_to_lost_connections_errors_and_focus_warnings() {
        let ev = |t, kind| Event {
            time: t,
            kind,
            scanner: String::new(),
            serial: String::new(),
            simulated: false,
            detail: String::new(),
        };
        let events = [
            ev(at(7, 1), EventKind::Disconnect),
            ev(at(7, 2), EventKind::Focus),
            ev(at(7, 3), EventKind::Calibration),
            ev(at(6, 3), EventKind::Error),
        ];
        let s = Summary::of(Period::Day, &sample(), &events, now());
        assert_eq!(s.event_count(EventKind::Calibration), 1);
        assert_eq!(s.event_count(EventKind::Error), 0);
        assert_eq!(s.problems(), 3);
    }

    #[test]
    fn durations_and_sizes_read_naturally() {
        assert_eq!(format_seconds(12.4), "12 s");
        assert_eq!(format_seconds(250.0), "4 min 10 s");
        assert_eq!(format_seconds(3900.0), "1 h 05 min");
        assert_eq!(format_bytes(812.0), "812 bytes");
        assert_eq!(format_bytes(4_300_000_000.0), "4.3 GB");
        assert_eq!(format_bytes(294_000_000.0), "294 MB");
    }
}
