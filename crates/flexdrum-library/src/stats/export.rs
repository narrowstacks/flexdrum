//! Statistics out of Flexdrum: one CSV row per pass, or a JSON document with the all-time summary,
//! every breakdown, the passes and the events. Serial numbers show in full only when the user
//! lets them into files (Settings > Scanning > 3F files), else masked.

use chrono::{DateTime, Local, TimeZone};
use serde_json::{Value, json};

use super::{Dimension, Event, Pass, Period, SCHEMA_VERSION, Summary};

/// How much of a serial number an export or the pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialView {
    Full,
    /// The last four characters.
    Masked,
}

impl SerialView {
    pub fn of(include_serial: bool) -> SerialView {
        if include_serial {
            SerialView::Full
        } else {
            SerialView::Masked
        }
    }

    pub fn show(self, serial: &str) -> String {
        match self {
            SerialView::Full => serial.to_string(),
            SerialView::Masked => mask_serial(serial),
        }
    }

    /// The scanner a pass or event came from: "Simulator", or the model with the serial.
    pub fn scanner(self, scanner: &str, serial: &str, simulated: bool) -> String {
        if simulated {
            return "Simulator".into();
        }
        let model = if scanner.is_empty() {
            "Unknown scanner"
        } else {
            scanner
        };
        match self.show(serial) {
            s if s.is_empty() => model.to_string(),
            s => format!("{model} {s}"),
        }
    }

    pub fn of_pass(self, p: &Pass) -> String {
        self.scanner(&p.scanner, &p.serial, p.simulated)
    }
}

/// "••••0848": all but the last four characters hidden.
pub fn mask_serial(serial: &str) -> String {
    let n = serial.chars().count();
    serial
        .chars()
        .enumerate()
        .map(|(i, c)| if i + 4 < n { '•' } else { c })
        .collect()
}

fn time(t: i64) -> String {
    Local
        .timestamp_opt(t, 0)
        .earliest()
        .map_or(t.to_string(), |d| {
            d.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
        })
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

const CSV_HEADER: &str = "time,kind,outcome,retry,scanner,serial,simulated,seconds,dpi,\
megapixels,bytes,format,film,holder,stock,error,from_batch_log";

/// One line per pass, with a header.
pub fn to_csv(passes: &[Pass], view: SerialView) -> String {
    let mut out = String::from(CSV_HEADER);
    out.push('\n');
    let opt = |v: Option<String>| v.unwrap_or_default();
    for p in passes {
        let kind = super::code(p.kind);
        let outcome = super::code(p.outcome);
        let fields = [
            time(p.time),
            kind,
            outcome,
            p.retry.to_string(),
            p.scanner.clone(),
            view.show(&p.serial),
            p.simulated.to_string(),
            opt(p.seconds.map(|s| format!("{s:.1}"))),
            opt(p.dpi.map(|d| format!("{d:.0}"))),
            opt(p.pixels.map(|v| format!("{:.2}", v as f64 / 1e6))),
            opt(p.bytes.map(|b| b.to_string())),
            opt(p.format.clone()),
            opt(p.film.clone()),
            opt(p.holder.clone()),
            opt(p.stock.clone()),
            opt(p.error.clone()),
            p.backfilled.to_string(),
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
        out += &line.join(",");
        out.push('\n');
    }
    out
}

/// The JSON export: the all-time summary, each breakdown, the passes and the events.
pub fn to_json(
    passes: &[Pass],
    events: &[Event],
    simulator: bool,
    view: SerialView,
    now: DateTime<Local>,
) -> Value {
    let summary = Summary::of(Period::All, passes, events, now);
    let name = |p: &Pass| view.of_pass(p);
    let breakdowns: serde_json::Map<String, Value> = Dimension::ALL
        .iter()
        .map(|d| {
            let groups = summary.breakdown(*d, passes, &name);
            (d.code().to_string(), json!(groups))
        })
        .collect();
    let shown = |serial: &str| view.show(serial);
    let passes: Vec<Value> = passes
        .iter()
        .map(|p| {
            let mut v = json!(p);
            v["serial"] = json!(shown(&p.serial));
            v["time"] = json!(time(p.time));
            v
        })
        .collect();
    let events: Vec<Value> = events
        .iter()
        .map(|e| {
            let mut v = json!(e);
            v["serial"] = json!(shown(&e.serial));
            v["time"] = json!(time(e.time));
            v
        })
        .collect();
    json!({
        "schema": SCHEMA_VERSION,
        "exported": time(now.timestamp()),
        "simulator_included": simulator,
        "summary": summary,
        "breakdowns": breakdowns,
        "passes": passes,
        "events": events,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::pass;
    use super::super::{EventKind, Outcome, PassKind};
    use super::*;

    #[test]
    fn serials_are_masked_unless_allowed_and_the_simulator_is_named() {
        assert_eq!(mask_serial("SIM0000848"), "••••••0848");
        assert_eq!(mask_serial("AB12"), "AB12");
        assert_eq!(mask_serial(""), "");
        let m = SerialView::Masked;
        assert_eq!(
            m.scanner("Imacon Flextight 848", "AB123456", false),
            "Imacon Flextight 848 ••••3456"
        );
        assert_eq!(
            SerialView::Full.scanner("Imacon Flextight 848", "AB123456", false),
            "Imacon Flextight 848 AB123456"
        );
        assert_eq!(m.scanner("Imacon Flextight 848", "x", true), "Simulator");
        assert_eq!(m.scanner("", "", false), "Unknown scanner");
    }

    #[test]
    fn csv_has_a_header_and_one_quoted_line_per_pass() {
        let mut p = pass(1_765_000_000, PassKind::Scan, Outcome::Failed);
        p.error = Some("lost, \"really\"".into());
        p.dpi = Some(3200.0);
        p.serial = "AB123456".into();
        let csv = to_csv(&[p], SerialView::Masked);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], CSV_HEADER);
        assert_eq!(lines[1].split(',').count(), 18, "{}", lines[1]);
        assert!(lines[1].contains(",scan,failed,false,Imacon Flextight 848,••••3456,false,,3200,"));
        assert!(lines[1].contains("\"lost, \"\"really\"\"\""));
    }

    #[test]
    fn json_carries_the_summary_breakdowns_passes_and_events() {
        let mut p = pass(1_765_000_000, PassKind::Scan, Outcome::Saved);
        p.serial = "AB123456".into();
        p.dpi = Some(1600.0);
        let e = Event {
            time: 1_765_000_100,
            kind: EventKind::Calibration,
            scanner: p.scanner.clone(),
            serial: p.serial.clone(),
            simulated: false,
            detail: "integration 1200".into(),
        };
        let now = Local.timestamp_opt(1_765_001_000, 0).unwrap();
        let v = to_json(&[p], &[e], false, SerialView::Masked, now);
        assert_eq!(v["schema"], SCHEMA_VERSION);
        assert_eq!(v["summary"]["totals"]["frames"], 1);
        assert_eq!(v["breakdowns"]["resolution"][0]["label"], "1600 dpi");
        assert_eq!(v["passes"][0]["serial"], "••••3456");
        assert_eq!(v["passes"][0]["kind"], "scan");
        assert_eq!(v["events"][0]["kind"], "calibration");
        assert_eq!(
            v["breakdowns"]["scanner"][0]["label"],
            "Imacon Flextight 848 ••••3456"
        );
        assert!(!v.to_string().contains("AB123456"));
    }
}
