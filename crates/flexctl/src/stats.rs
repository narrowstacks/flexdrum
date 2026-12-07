//! `flexctl stats`: the scanner usage statistics the app records (`stats.sqlite` in the config
//! folder, `$FLEXDRUM_CONFIG_DIR` when set): totals for a period, a breakdown, maintenance
//! counts, as text, JSON or the passes as CSV. Reads only; `flexctl` scans are not recorded.

use std::path::PathBuf;

use clap::{Args, ValueEnum};
use flexdrum_library::ConfigDir;
use flexdrum_library::stats::{
    Dimension, EventKind, Pass, Period, SerialView, Stats, Summary, film_label, format_bytes,
    format_seconds,
};
use serde_json::json;

use crate::Result;

#[derive(Clone, Copy, ValueEnum)]
enum PeriodArg {
    Day,
    Week,
    Month,
    All,
}

#[derive(Clone, Copy, ValueEnum)]
enum ByArg {
    Resolution,
    Film,
    Holder,
    Stock,
    Format,
    Scanner,
}

#[derive(Args)]
pub struct StatsArgs {
    /// Today, the last 7 or 30 days (counting today), or everything.
    #[arg(long, value_enum, default_value = "month")]
    period: PeriodArg,
    /// What the breakdown groups by.
    #[arg(long, value_enum, default_value = "resolution")]
    by: ByArg,
    /// Count the simulator's passes too (left out by default, as in the app).
    #[arg(long)]
    simulator: bool,
    /// Print one JSON object instead of text.
    #[arg(long)]
    json: bool,
    /// Print the period's passes as CSV, one line each, instead.
    #[arg(long, conflicts_with = "json")]
    csv: bool,
    /// The statistics file (default: stats.sqlite in the app's config folder).
    #[arg(long)]
    stats: Option<PathBuf>,
}

pub fn run(a: StatsArgs) -> Result<()> {
    let config = ConfigDir::resolve();
    let path = a.stats.unwrap_or_else(|| config.stats());
    eprintln!("stats {}", path.display());
    // Reading never creates the file.
    let db = if path.exists() {
        Stats::open(&path)?
    } else {
        Stats::open_in_memory()?
    };
    let period = match a.period {
        PeriodArg::Day => Period::Day,
        PeriodArg::Week => Period::Week,
        PeriodArg::Month => Period::Month,
        PeriodArg::All => Period::All,
    };
    let by = match a.by {
        ByArg::Resolution => Dimension::Resolution,
        ByArg::Film => Dimension::Film,
        ByArg::Holder => Dimension::Holder,
        ByArg::Stock => Dimension::Stock,
        ByArg::Format => Dimension::Format,
        ByArg::Scanner => Dimension::Scanner,
    };
    let view = SerialView::of(config.include_serial());
    let now = chrono::Local::now();
    let since = period.start(now);
    let passes = db.passes(since, a.simulator)?;
    if a.csv {
        print!("{}", flexdrum_library::stats::to_csv(&passes, view));
        return Ok(());
    }
    let events = db.events(since, a.simulator)?;
    let sum = Summary::of(period, &passes, &events, now);
    let name = |p: &Pass| view.of_pass(p);
    let groups = sum.breakdown(by, &passes, &name);
    let cleaned = db.last_event(EventKind::Cleaned, false)?;
    let t = &sum.totals;
    if a.json {
        let breakdown: Vec<_> = groups
            .iter()
            .map(|g| {
                json!({
                    "label": g.label,
                    "scans": g.totals.scans,
                    "frames": g.totals.frames,
                    "failed": g.totals.failed,
                    "exports": g.totals.exports,
                    "seconds": round(g.totals.scan_seconds),
                    "seconds_per_frame": g.totals.seconds_per_frame().map(round),
                    "bytes": g.totals.bytes(),
                    "bytes_per_frame": g.totals.bytes_per_frame().map(round),
                })
            })
            .collect();
        return crate::print_json(&json!({
            "file": path,
            "period": period.code(),
            "since": since.map(local),
            "simulator": a.simulator,
            "previews": t.previews,
            "scans": t.scans,
            "frames": t.frames,
            "failed": t.failed,
            "retries": t.retries,
            "canceled": t.canceled,
            "exports": t.exports,
            "preview_seconds": round(t.preview_seconds),
            "scan_seconds": round(t.scan_seconds),
            "megapixels": round(t.megapixels()),
            "bytes": t.bytes(),
            "scan_bytes": t.scan_bytes,
            "export_bytes": t.export_bytes,
            "seconds_per_frame": t.seconds_per_frame().map(round),
            "bytes_per_frame": t.bytes_per_frame().map(round),
            "calibrations": sum.event_count(EventKind::Calibration),
            "lost_connections": sum.event_count(EventKind::Disconnect),
            "errors": sum.event_count(EventKind::Error),
            "focus_warnings": sum.event_count(EventKind::Focus),
            "last_cleaned": cleaned.as_ref().map(|e| local(e.time)),
            "by": by.code(),
            "breakdown": breakdown,
        }));
    }
    let opt = |v: Option<String>| v.unwrap_or_else(|| "-".into());
    println!(
        "{}{}",
        period.label(),
        if a.simulator {
            ", simulator included"
        } else {
            ""
        }
    );
    println!(
        "scanning time\t{} (previews {}, scans {})",
        format_seconds(t.scanner_seconds()),
        format_seconds(t.preview_seconds),
        format_seconds(t.scan_seconds)
    );
    println!("previews\t{}", t.previews);
    println!(
        "scans\t{} ({} failed, {} retried, {} canceled)",
        t.scans, t.failed, t.retries, t.canceled
    );
    println!("frames saved\t{}", t.frames);
    println!("exports\t{}", t.exports);
    println!("megapixels\t{:.0}", t.megapixels());
    println!(
        "written\t{} (scans {}, exports {})",
        format_bytes(t.bytes() as f64),
        format_bytes(t.scan_bytes as f64),
        format_bytes(t.export_bytes as f64)
    );
    println!(
        "per frame\t{}, {}",
        opt(t.seconds_per_frame().map(format_seconds)),
        opt(t.bytes_per_frame().map(format_bytes))
    );
    println!("calibrations\t{}", sum.event_count(EventKind::Calibration));
    println!(
        "problems\t{} lost connections, {} errors, {} focus warnings",
        sum.event_count(EventKind::Disconnect),
        sum.event_count(EventKind::Error),
        sum.event_count(EventKind::Focus)
    );
    println!(
        "last cleaned\t{}",
        cleaned
            .and_then(|e| chrono::DateTime::from_timestamp(e.time, 0))
            .map_or("never".into(), |d| d
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string())
    );
    if groups.is_empty() {
        return Ok(());
    }
    println!();
    println!(
        "{}\tscans\tframes\tper frame\tMB/frame",
        by.label().to_lowercase()
    );
    for g in &groups {
        let label = if by == Dimension::Film {
            film_label(&g.label).to_string()
        } else {
            g.label.clone()
        };
        let gt = &g.totals;
        println!(
            "{label}\t{}\t{}\t{}\t{}",
            if by == Dimension::Format && gt.exports > 0 {
                format!("{} exports", gt.exports)
            } else {
                gt.scans.to_string()
            },
            gt.frames,
            opt(gt.seconds_per_frame().map(format_seconds)),
            opt(gt.bytes_per_frame().map(|b| format!("{:.0}", b / 1e6)))
        );
    }
    Ok(())
}

/// RFC 3339 in local time.
fn local(t: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(t, 0)
        .earliest()
        .map_or(t.to_string(), |d| d.to_rfc3339())
}

fn round(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}
