//! Scanner usage statistics in the window (docs/roadmap/scanner-stats.md): what each preview,
//! batch scan and export adds to `stats.sqlite`, scanner events (connected, calibrated, lost,
//! failed, focus warnings), the batch log read in once when the statistics start, and the
//! cleaning reminder over the status bar. Settings > Scanner care shows them (`prefs/scanner.rs`).

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use flexdrum_library::stats::{
    self, Event, EventKind, FileFacts, Outcome, Pass, PassKind, SerialView, Stats, Summary,
};
use flextight::scanner::ScanInfo;
use flextight::usage::{self, Usage};
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::pick::pick_new_path;
use super::status::outcome;
use super::testid::tid;
use super::{JobState, QueueItem, Workspace, config_dir};
use crate::clock::{self, Now};
use crate::icons::IconName;
use crate::joblog::{self, Record, Status};
use crate::session::{Step, StepError};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// The scanner passes and events are recorded for: the last one connected.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ScannerId {
    pub name: String,
    pub serial: String,
    pub firmware: String,
    pub simulated: bool,
    /// "Simulator" or how the transport reached it.
    pub connection: String,
}

/// Where the cleaning reminder stands for the scanner class in use (real or simulator).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Cleaning {
    /// Scans since the last cleaning (or since the first recorded scan).
    pub scans: u64,
    pub days: u64,
    /// When counting started, seconds since 1970.
    pub since: i64,
    /// `since` is a cleaning, not the first scan.
    pub cleaned: bool,
    pub due: bool,
}

/// What the Scanner pane draws, worked out again only when something was recorded or a choice
/// changed.
pub(super) struct StatsView {
    pub key: (stats::Period, bool),
    pub passes: Vec<Pass>,
    pub events: Vec<Event>,
    pub summary: Summary,
}

#[derive(Default)]
pub(super) struct StatsUi {
    pub db: Option<Arc<Stats>>,
    /// Why there is no database, shown in the pane.
    pub error: Option<String>,
    pub scanner: Option<ScannerId>,
    preview_started: Option<Instant>,
    /// What went wrong with the running preview, if anything.
    preview_error: Option<String>,
    /// When the calibration the last pass used was measured, seconds since 1970, and whether
    /// that pass measured it.
    pub last_calibration: Option<(i64, bool)>,
    pub view: Option<StatsView>,
    pub cleaning: Option<Cleaning>,
    /// The reminder was dismissed for this session.
    pub dismissed: bool,
    /// Reset was clicked once; a second click resets.
    pub confirm_reset: bool,
    /// The connected scanner's own usage log and service record, or why they could not be
    /// read. None until read (on connecting, and again when the Scanner pane opens).
    pub usage: Option<Result<Usage, String>>,
}

impl StatsUi {
    pub fn open() -> StatsUi {
        match Stats::open(&config_dir().stats()) {
            Ok(db) => StatsUi {
                db: Some(Arc::new(db)),
                ..Default::default()
            },
            Err(e) => {
                log::warn!("statistics: {e}");
                StatsUi {
                    error: Some(e.to_string()),
                    ..Default::default()
                }
            }
        }
    }
}

/// The batch log's line as a backfilled pass; None for jobs that never ran on the scanner.
/// `facts` is what the saved file says. A line counts as a real scanner's only when its file
/// names a serial that is not the simulator's, so old simulator runs stay out of real totals.
fn pass_of_record(r: &Record, facts: Option<&FileFacts>) -> Option<Pass> {
    let outcome = match r.status {
        Status::Saved => Outcome::Saved,
        Status::Failed => Outcome::Failed,
        Status::Canceled => Outcome::Canceled,
        // Removed jobs and batch exports never ran on the scanner.
        Status::Removed | Status::Exported | Status::ExportFailed => return None,
    };
    // A job that never started (canceled while waiting, not scanned after a lost connection).
    r.duration_s?;
    let time = chrono::DateTime::parse_from_rfc3339(&r.time)
        .ok()?
        .timestamp();
    let real = facts.is_some_and(|f| f.serial.is_some() && !f.simulated());
    Some(Pass {
        time,
        kind: PassKind::Scan,
        outcome,
        retry: r.retry_of.is_some(),
        scanner: facts.and_then(|f| f.scanner.clone()).unwrap_or_default(),
        serial: facts.and_then(|f| f.serial.clone()).unwrap_or_default(),
        simulated: !real,
        seconds: r.duration_s,
        dpi: r.dpi.map(f64::from),
        pixels: facts.map(|f| f.width * f.height),
        bytes: facts.map(|f| f.bytes),
        format: facts.map(|f| f.format.clone()),
        film: facts.and_then(|f| f.film.clone()),
        holder: Some(r.frame.clone()).filter(|f| !f.is_empty()),
        stock: facts.and_then(|f| f.stock.clone()),
        error: r.error.clone(),
        backfilled: true,
    })
}

/// Every line of the batch log in `dir`, as passes.
fn backfill_passes(dir: &Path) -> Vec<Pass> {
    joblog::read_tail(dir, usize::MAX)
        .iter()
        .filter_map(|r| {
            let facts = r
                .file
                .as_deref()
                .filter(|_| r.status == Status::Saved)
                .and_then(|f| stats::file_facts(Path::new(f)));
            pass_of_record(r, facts.as_ref())
        })
        .collect()
}

impl Workspace {
    /// Reads the output folder's batch log into statistics that have just started.
    pub(super) fn stats_startup(&mut self, cx: &mut Context<Self>) {
        let Some(db) = self.stats.db.clone().filter(|d| d.needs_backfill()) else {
            self.refresh_cleaning(clock::now());
            return;
        };
        let dir = self.output_dir();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    let passes = backfill_passes(&dir);
                    db.backfill(&passes)
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                match done {
                    Ok(n) if n > 0 => log::info!("statistics: {n} batch log line(s) read in"),
                    Ok(_) => {}
                    Err(e) => log::warn!("statistics: batch log not read: {e}"),
                }
                w.stats_changed(clock::now());
                cx.notify();
            });
        })
        .detach();
    }

    /// Something was recorded: the pane and the reminder look again.
    fn stats_changed(&mut self, now: Now) {
        self.stats.view = None;
        self.refresh_cleaning(now);
    }

    fn pass_for_scanner(&self, kind: PassKind, outcome: Outcome, now: Now) -> Pass {
        let id = self.stats.scanner.clone().unwrap_or_default();
        Pass {
            time: now.timestamp(),
            kind,
            outcome,
            scanner: id.name,
            serial: id.serial,
            simulated: id.simulated,
            ..Pass::default()
        }
    }

    fn record_pass(&mut self, p: Pass, now: Now) {
        if let Some(db) = &self.stats.db
            && let Err(e) = db.add_pass(&p)
        {
            log::warn!("statistics: pass not recorded: {e}");
        }
        self.stats_changed(now);
    }

    fn record_event(&mut self, kind: EventKind, detail: String, time: Option<i64>, now: Now) {
        let id = self.stats.scanner.clone().unwrap_or_default();
        let e = Event {
            time: time.unwrap_or_else(|| now.timestamp()),
            kind,
            scanner: id.name,
            serial: id.serial,
            simulated: id.simulated,
            detail,
        };
        if let Some(db) = &self.stats.db
            && let Err(err) = db.add_event(&e)
        {
            log::warn!("statistics: event not recorded: {err}");
        }
        self.stats_changed(now);
    }

    pub(super) fn stats_connected(
        &mut self,
        name: &str,
        serial: &str,
        firmware: &str,
        simulated: bool,
        now: Now,
    ) {
        let connection = if simulated {
            "Simulator".to_string()
        } else {
            match self.devices.iter().find(|d| d.name == name) {
                Some(d) => format!("SCSI target {}", d.id),
                None => "SCSI".to_string(),
            }
        };
        self.stats.scanner = Some(ScannerId {
            name: name.into(),
            serial: serial.into(),
            firmware: firmware.into(),
            simulated,
            connection,
        });
        self.stats.last_calibration = None;
        self.stats.usage = None;
        self.record_event(
            EventKind::Connected,
            format!("firmware {firmware}"),
            None,
            now,
        );
    }

    /// The connection ended; `reason` is set when it was lost rather than asked for.
    pub(super) fn stats_disconnected(&mut self, reason: Option<&str>, now: Now) {
        self.stats.usage = None;
        if let Some(r) = reason {
            if self.stats.preview_started.is_some() {
                self.stats.preview_error = Some(r.to_string());
            }
            self.record_event(EventKind::Disconnect, r.to_string(), None, now);
        }
    }

    pub(super) fn stats_preview_started(&mut self) {
        self.stats.preview_started = Some(Instant::now());
        self.stats.preview_error = None;
    }

    /// The scanner reported an error: a failed preview or holder read is a problem worth keeping.
    pub(super) fn stats_error(&mut self, during: Step, cause: &StepError, error: &str, now: Now) {
        // A preview or holder read the scanner failed; not one refused for want of a scanner.
        let scanner_failed = matches!(during, Step::Preview | Step::HolderRead)
            && !matches!(cause, StepError::NoScanner { .. });
        if !scanner_failed {
            return;
        }
        if self.stats.preview_started.is_some() {
            self.stats.preview_error = Some(error.to_string());
        }
        self.record_event(EventKind::Error, error.to_string(), None, now);
    }

    /// The session went idle: a preview that never arrived failed if something went wrong (a
    /// holder read that found no holder is not a failure, and is not counted).
    pub(super) fn stats_idle(&mut self, now: Now) {
        let Some(started) = self.stats.preview_started.take() else {
            return;
        };
        if let Some(e) = self.stats.preview_error.take() {
            let mut p = self.pass_for_scanner(PassKind::Preview, Outcome::Failed, now);
            p.seconds = Some(started.elapsed().as_secs_f64());
            p.holder = Some(self.frame.name.to_string());
            p.error = Some(e);
            self.record_pass(p, now);
        }
    }

    /// A pass's calibration: recorded once when measured, remembered for the scanner info.
    fn stats_calibration(&mut self, info: &ScanInfo, now: Now) {
        let c = info.calibration;
        self.stats.last_calibration = Some((c.taken, !c.reused));
        if !c.reused && c.taken > 0 {
            self.record_event(
                EventKind::Calibration,
                format!(
                    "integration {}, shutter {}",
                    info.integration_time, info.shutter
                ),
                Some(c.taken),
                now,
            );
        }
    }

    pub(super) fn stats_preview(&mut self, info: &ScanInfo, width: usize, height: usize, now: Now) {
        self.stats_calibration(info, now);
        let started = self.stats.preview_started.take();
        self.stats.preview_error = None;
        let mut p = self.pass_for_scanner(PassKind::Preview, Outcome::Saved, now);
        p.seconds = started.map(|s| s.elapsed().as_secs_f64());
        p.dpi = Some(f64::from(info.plan.dpi));
        p.pixels = Some((width * height) as u64);
        p.holder = Some(info.frame.name.to_string());
        p.film = Some(format!("{:?}", self.film));
        self.record_pass(p, now);
    }

    pub(super) fn stats_scanned(&mut self, info: &ScanInfo, now: Now) {
        self.stats_calibration(info, now);
    }

    /// A batch job ended. Jobs that never reached the scanner are not counted.
    pub(super) fn stats_job_end(
        &mut self,
        q: &QueueItem,
        state: &JobState,
        film: Option<String>,
        stock: Option<String>,
        now: Now,
    ) {
        let outcome = match state {
            JobState::Done(_) => Outcome::Saved,
            JobState::Failed(_) => Outcome::Failed,
            JobState::Canceled => Outcome::Canceled,
            _ => return,
        };
        let Some(took) = q.took else {
            return;
        };
        let mut p = self.pass_for_scanner(PassKind::Scan, outcome, now);
        p.seconds = Some(took);
        p.retry = q.retry_of.is_some();
        p.dpi = q.job.plan.as_ref().ok().map(|pl| f64::from(pl.dpi));
        p.holder = Some(q.frame.clone()).filter(|f| !f.is_empty());
        p.film = film;
        p.stock = stock;
        if let JobState::Done(path) = state {
            p.pixels = q.job.output_px().map(|(w, h)| u64::from(w) * u64::from(h));
            p.bytes = std::fs::metadata(path).ok().map(|m| m.len());
            p.format = Some("3F".into());
        }
        if let JobState::Failed(e) = state {
            p.error = Some(e.to_string());
        }
        if let Some(w) = &q.focus_warning {
            self.record_event(EventKind::Focus, format!("{}: {w}", q.name), None, now);
        }
        self.record_pass(p, now);
    }

    /// An export was written.
    pub(super) fn stats_export(
        &mut self,
        path: &Path,
        format: &str,
        pixels: Option<u64>,
        now: Now,
    ) {
        let mut p = self.pass_for_scanner(PassKind::Export, Outcome::Saved, now);
        // Exports are not scanner time; only the simulator flag carries over.
        p.scanner.clear();
        p.serial.clear();
        p.format = Some(format.to_string());
        p.bytes = std::fs::metadata(path).ok().map(|m| m.len());
        p.pixels = pixels;
        self.record_pass(p, now);
    }

    // ---- cleaning reminder -------------------------------------------------------------------

    /// Whether the simulator's statistics are the ones in use (it is, or was last, connected).
    pub(super) fn stats_simulated(&self) -> bool {
        self.stats.scanner.as_ref().is_some_and(|s| s.simulated)
    }

    /// Works out where the cleaning reminder stands for the scanner in use.
    pub(super) fn refresh_cleaning(&mut self, now: Now) {
        let s = &self.settings.stats;
        let sim = self.stats_simulated();
        let Some(db) = &self.stats.db else {
            self.stats.cleaning = None;
            return;
        };
        let Ok(Some((since, cleaned))) = db.cleaning_since(sim) else {
            self.stats.cleaning = None;
            return;
        };
        let scans = db.scans_since(since, !cleaned, sim).unwrap_or(0);
        let days = (now.timestamp() - since).max(0) as u64 / 86_400;
        let due = (s.clean_every_scans > 0 && scans >= u64::from(s.clean_every_scans))
            || (s.clean_every_days > 0 && days >= u64::from(s.clean_every_days));
        self.stats.cleaning = Some(Cleaning {
            scans,
            days,
            since,
            cleaned,
            due,
        });
    }

    /// Reads the scanner's usage log again, unless nothing is connected or it is scanning.
    pub(super) fn request_usage(&mut self) {
        if self.connected.is_some() && !self.busy {
            self.session.send(crate::session::Command::ReadUsage);
        }
    }

    /// Sets the cleaning reminder to a year, Imacon's service interval.
    pub(super) fn clean_yearly(&mut self, cx: &mut Context<Self>) {
        self.settings.stats.clean_every_days = 365;
        self.stats.dismissed = false;
        self.save_settings(cx);
    }

    pub(super) fn mark_cleaned(&mut self, cx: &mut Context<Self>) {
        self.record_event(EventKind::Cleaned, String::new(), None, clock::now());
        self.stats.dismissed = false;
        self.status = t!("clean-marked");
        cx.notify();
    }

    fn dismiss_cleaning(&mut self, cx: &mut Context<Self>) {
        self.stats.dismissed = true;
        cx.notify();
    }

    /// The reminder's text when it is due and not dismissed.
    pub(super) fn cleaning_due(&self) -> Option<String> {
        let c = self.stats.cleaning.filter(|c| c.due)?;
        if self.stats.dismissed {
            return None;
        }
        let since = if c.cleaned { "cleaning" } else { "start" };
        Some(t!(
            "clean-due",
            scans = c.scans,
            days = c.days,
            since = since
        ))
    }

    /// The reminder strip over the status bar.
    pub(super) fn cleaning_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.cleaning_due()?;
        let p = palette(cx);
        Some(
            tid(
                "cleaning-notice",
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .mx_2()
                    .mb_1()
                    .px_3()
                    .py_1()
                    .rounded(px(6.))
                    .bg(p.accent.opacity(0.12))
                    .border_1()
                    .border_color(p.accent.opacity(0.4))
                    .text_role(TextRole::Caption, cx)
                    .child(icon(IconName::WandSparkles).text_color(p.accent))
                    .child(div().flex_1().min_w_0().truncate().child(text))
                    .child(tid(
                        "cleaning-done",
                        button(
                            "cleaning-done",
                            ButtonKind::Secondary,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .label(t!("clean-mark"))
                        .on_click(cx.listener(|this, _, _, cx| this.mark_cleaned(cx))),
                    ))
                    .child(tid(
                        "cleaning-dismiss",
                        button(
                            "cleaning-dismiss",
                            ButtonKind::Ghost,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .label(t!("clean-later"))
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_cleaning(cx))),
                    )),
            )
            .into_any_element(),
        )
    }

    // ---- the pane's data ---------------------------------------------------------------------

    /// The passes, events and summary the pane shows, read again when stale.
    pub(super) fn stats_view(&mut self) -> Option<&StatsView> {
        let key = (
            self.settings.stats.period,
            self.settings.stats.include_simulator,
        );
        if self.stats.view.as_ref().is_some_and(|v| v.key != key) {
            self.stats.view = None;
        }
        if self.stats.view.is_none() {
            let db = self.stats.db.as_ref()?;
            let passes = db.passes(None, key.1).unwrap_or_default();
            let events = db.events(None, key.1).unwrap_or_default();
            let summary = Summary::of(key.0, &passes, &events, clock::now());
            self.stats.view = Some(StatsView {
                key,
                passes,
                events,
                summary,
            });
        }
        self.stats.view.as_ref()
    }

    /// How serial numbers show in the pane and its exports.
    pub(super) fn serial_view(&self) -> SerialView {
        SerialView::of(self.settings.include_serial)
    }

    pub(super) fn export_stats(&mut self, json: bool, cx: &mut Context<Self>) {
        let Some(db) = self.stats.db.clone() else {
            return;
        };
        let sim = self.settings.stats.include_simulator;
        let view = self.serial_view();
        let dir = self.output_dir();
        let name = if json {
            t!("stats-file-json")
        } else {
            t!("stats-file-csv")
        };
        pick_new_path(cx, &dir, Some(&name), move |w, path, cx| {
            let passes = db.passes(None, sim).unwrap_or_default();
            let text = if json {
                let events = db.events(None, sim).unwrap_or_default();
                let v = stats::to_json(&passes, &events, sim, view, clock::now());
                serde_json::to_string_pretty(&v).unwrap_or_default()
            } else {
                stats::to_csv(&passes, view)
            };
            let result = std::fs::write(&path, text);
            let mark = outcome(&result);
            w.status = match result {
                Ok(()) => t!("stats-exported", path = path.display().to_string()),
                Err(e) => t!("stats-not-exported", error = e.to_string()),
            };
            w.mark_status(mark);
            cx.notify();
        });
    }

    pub(super) fn reset_stats(&mut self, cx: &mut Context<Self>) {
        if !self.stats.confirm_reset {
            self.stats.confirm_reset = true;
            cx.notify();
            return;
        }
        self.stats.confirm_reset = false;
        if let Some(db) = &self.stats.db {
            let result = db.reset();
            let mark = outcome(&result);
            self.status = match result {
                Ok(()) => t!("stats-reset-done"),
                Err(e) => t!("stats-reset-failed", error = e.to_string()),
            };
            self.mark_status(mark);
        }
        self.stats_changed(clock::now());
        cx.notify();
    }

    /// The part of the state dump about the statistics.
    pub(super) fn stats_state(&self) -> String {
        let Some(db) = &self.stats.db else {
            return format!(
                "stats: none ({})\n",
                self.stats.error.as_deref().unwrap_or("?")
            );
        };
        let line = |label: &str, sim: bool| {
            let passes = db.passes(None, sim).unwrap_or_default();
            let events = db.events(None, sim).unwrap_or_default();
            let s = Summary::of(stats::Period::All, &passes, &events, clock::now());
            let t = &s.totals;
            format!(
                "stats {label}: previews={} scans={} frames={} failed={} retries={} exports={} calibrations={} problems={} backfilled={}\n",
                t.previews,
                t.scans,
                t.frames,
                t.failed,
                t.retries,
                t.exports,
                s.event_count(EventKind::Calibration),
                s.problems(),
                passes.iter().filter(|p| p.backfilled).count(),
            )
        };
        let mut out = line("real", false) + &line("all", true);
        let s = &self.settings.stats;
        out += &format!(
            "stats shown: period={} by={} simulator={} clean_scans={} clean_days={}\n",
            s.period.code(),
            s.by.code(),
            s.include_simulator,
            s.clean_every_scans,
            s.clean_every_days
        );
        out += &match self.stats.cleaning {
            Some(c) => format!(
                "cleaning: scans={} days={} cleaned={} due={} shown={}\n",
                c.scans,
                c.days,
                c.cleaned,
                c.due,
                self.cleaning_due().is_some()
            ),
            None => "cleaning: none\n".into(),
        };
        out += &self.usage_state();
        out
    }

    fn usage_state(&self) -> String {
        let u = match &self.stats.usage {
            None => return "usage: none\n".into(),
            Some(Err(e)) => return format!("usage: error {e}\n"),
            Some(Ok(u)) => u,
        };
        let l = &u.log;
        let mut out = format!(
            "usage: power_on={} power_ups={} film={} film_light={} reflective={} feeder={}",
            l.power_on_time,
            l.power_ups,
            l.transmission_scans,
            l.transmission_time,
            l.reflective_scans,
            l.frame_feeder_scans + l.slide_feeder_scans,
        );
        match (
            u.service.filter(|s| s.valid()),
            u.maintenance(today(clock::now())),
        ) {
            (Some(s), Some(m)) => {
                out += &format!(
                    " service={} since={} percent={} state={:?}\n",
                    s.date(),
                    m.scans_without_feeder + m.scans_with_feeder,
                    m.percent,
                    m.state
                )
            }
            _ => out += " service=none\n",
        }
        out
    }
}

/// The local date of `now`, for the service interval.
pub(super) fn today(now: Now) -> usage::Date {
    flexdrum_acquisition::usage_date(now.date_naive())
}

#[cfg(test)]
mod tests {
    use super::{
        FileFacts, Outcome, PassKind, Record, Status, backfill_passes, joblog, pass_of_record,
    };

    fn record(status: Status, duration: Option<f64>) -> Record {
        Record {
            time: "2026-12-06T10:00:00+01:00".into(),
            job: 3,
            retry_of: Some(2),
            name: "60x60 3".into(),
            frame: "60x60".into(),
            dpi: Some(3200.0),
            status,
            file: None,
            duration_s: duration,
            warnings: Vec::new(),
            error: None,
        }
    }

    fn facts(serial: Option<&str>) -> FileFacts {
        FileFacts {
            width: 7000,
            height: 6000,
            bytes: 252_000_000,
            format: "3F".into(),
            scanner: Some("Imacon Flextight 848".into()),
            serial: serial.map(str::to_string),
            film: Some("ColorNegative".into()),
            stock: Some("Portra 400".into()),
        }
    }

    #[test]
    fn a_saved_line_with_a_real_serial_counts_as_the_real_scanner() {
        let f = facts(Some("AB123456"));
        let p = pass_of_record(&record(Status::Saved, Some(95.0)), Some(&f)).unwrap();
        assert_eq!(p.time, 1_796_547_600);
        assert_eq!((p.kind, p.outcome), (PassKind::Scan, Outcome::Saved));
        assert!(p.retry && p.backfilled && !p.simulated);
        assert_eq!(p.serial, "AB123456");
        assert_eq!(p.pixels, Some(42_000_000));
        assert_eq!(p.bytes, Some(252_000_000));
        assert_eq!(p.dpi, Some(3200.0));
        assert_eq!(p.seconds, Some(95.0));
        assert_eq!(p.holder.as_deref(), Some("60x60"));
        assert_eq!(p.stock.as_deref(), Some("Portra 400"));
    }

    #[test]
    fn lines_that_cannot_name_a_real_scanner_count_as_the_simulator() {
        let sim = facts(Some("SIM0000848"));
        let none = facts(None);
        for f in [Some(&sim), Some(&none), None] {
            let p = pass_of_record(&record(Status::Saved, Some(1.0)), f).unwrap();
            assert!(p.simulated);
        }
        let mut failed = record(Status::Failed, Some(3.0));
        failed.error = Some("the scanner did not respond".into());
        let p = pass_of_record(&failed, None).unwrap();
        assert_eq!(p.outcome, Outcome::Failed);
        assert_eq!(p.error.as_deref(), Some("the scanner did not respond"));
    }

    #[test]
    fn jobs_that_never_reached_the_scanner_are_left_out() {
        assert_eq!(
            pass_of_record(&record(Status::Removed, Some(1.0)), None),
            None
        );
        assert_eq!(pass_of_record(&record(Status::Canceled, None), None), None);
        assert_eq!(pass_of_record(&record(Status::Failed, None), None), None);
        let mut bad = record(Status::Saved, Some(1.0));
        bad.time = "yesterday".into();
        assert_eq!(pass_of_record(&bad, None), None);
    }

    #[test]
    fn the_whole_log_is_read_in() {
        let dir = std::env::temp_dir().join(format!("flexdrum-stats-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (i, s) in [Status::Saved, Status::Removed, Status::Failed]
            .into_iter()
            .enumerate()
        {
            let mut r = record(s, Some(2.0));
            r.job = i as u64;
            r.file = Some(dir.join("missing.fff").display().to_string());
            joblog::append(&dir, &r).unwrap();
        }
        let passes = backfill_passes(&dir);
        assert_eq!(passes.len(), 2);
        assert!(passes.iter().all(|p| p.backfilled && p.simulated));
        assert!(backfill_passes(&dir.join("none")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
