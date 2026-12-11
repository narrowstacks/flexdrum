//! The Scanner pane of Settings: what the connected scanner is, its maintenance (calibrations,
//! problems, cleaning reminders) and usage statistics with a chart, a breakdown, export and
//! reset. The data comes from `workspace/stats.rs`.

use flexdrum_library::stats::{
    Dimension, EventKind, Group, Outcome, Pass, Period, Summary, film_label, format_bytes,
    format_seconds,
};
use flextight::frames::FRAMES_848;
use flextight::model::f848;
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{
    ButtonKind, ButtonSize, Unavailable, button, segment, segmented, tool_button,
};
use crate::workspace::Workspace;
use crate::workspace::stats::today;
use crate::workspace::testid::tid;
use flexdrum_acquisition::report::{Fact, ScannerReport, count, plural};

/// Cleaning reminder steps: scans, and days (0 is off).
const CLEAN_SCANS: [u32; 8] = [0, 5, 10, 25, 50, 100, 250, 500];
const CLEAN_DAYS: [u32; 8] = [0, 7, 14, 30, 60, 90, 180, 365];

/// Height of the chart's bars at their tallest.
const CHART_H: f32 = 72.;
/// Widest chart column, so a short period does not draw slabs.
const COLUMN_MAX: f32 = 28.;
/// Length of a breakdown bar at the largest group.
const BAR_W: f32 = 120.;
/// Lines of calibration and problem history shown.
const HISTORY: usize = 5;

fn when(t: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(t, 0)
        .earliest()
        .map_or(String::new(), |d| d.format("%b %-d %H:%M").to_string())
}

/// The next step of `steps` from `v` by `by` (unknown values snap to the nearest below).
fn step(steps: &[u32], v: u32, by: i32) -> u32 {
    let i = steps.iter().rposition(|s| *s <= v).unwrap_or(0) as i32;
    steps[(i + by).clamp(0, steps.len() as i32 - 1) as usize]
}

impl Workspace {
    pub(super) fn scanner_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let report = self.scanner_report();
        let pane = div()
            .v_flex()
            .child(self.scanner_info(report.as_ref(), cx))
            .child(self.maintenance(report.as_ref(), cx));
        if self.stats.db.is_none() {
            return pane
                .child(Self::pref_group(&t!("prefs-scanner-group-statistics"), cx))
                .child(Self::note(
                    format!(
                        "Statistics are not available: {}",
                        self.stats.error.as_deref().unwrap_or("no database")
                    ),
                    cx,
                ));
        }
        pane.child(self.statistics(cx))
    }

    fn text(s: impl Into<SharedString>, cx: &App) -> Div {
        div()
            .text_role(TextRole::Body, cx)
            .numeric()
            .child(s.into())
    }

    fn scanner_info(&mut self, report: Option<&ScannerReport>, cx: &mut Context<Self>) -> Div {
        let id = self.stats.scanner.clone();
        let connected = self.connected.is_some();
        let serials = self.serial_view();
        let shown = report.map(|r| &r.identity);
        let mut d = div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-scanner-group-scanner"), cx));
        let Some((id, ident)) = id.filter(|_| connected).zip(shown) else {
            return d
                .child(Self::pref_row(
                    &t!("prefs-scanner-model"),
                    Self::text("Not connected", cx),
                    Some(Self::note(t!("prefs-scanner-model-note"), cx)),
                    cx,
                ))
                .child(self.holder_rows(cx));
        };
        let model = if id.simulated {
            format!("{} (simulator)", ident.model)
        } else {
            ident.model.clone()
        };
        let serial = match serials.show(ident.serial.as_deref().unwrap_or_default()) {
            s if s.is_empty() => "Not reported".to_string(),
            s => s,
        };
        let calibration = match self.stats.last_calibration {
            Some((t, _)) => format!("Measured {}", when(t)),
            None => "Not measured yet on this connection".into(),
        };
        let policy = if self.settings.calibrate_every_scan {
            "Measured again before every scan.".to_string()
        } else {
            format!(
                "Reused like FlexColor; measured again after {} min without a scan.",
                self.settings.idle_minutes
            )
        };
        d = d
            .child(Self::pref_row(
                &t!("prefs-scanner-model-2"),
                Self::text(model, cx),
                None,
                cx,
            ))
            .child(tid(
                "pref-scanner-serial",
                Self::pref_row(
                    &t!("prefs-scanner-serial-number"),
                    Self::text(serial, cx),
                    (!self.settings.include_serial)
                        .then(|| Self::note(t!("prefs-scanner-serial-number-note"), cx)),
                    cx,
                ),
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-firmware"),
                Self::text(
                    if ident.firmware.is_empty() {
                        "Unknown".to_string()
                    } else {
                        ident.firmware.clone()
                    },
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-connection"),
                Self::text(id.connection.clone(), cx),
                None,
                cx,
            ))
            .child(self.holder_rows(cx))
            .child(Self::pref_row(
                &t!("prefs-scanner-calibration"),
                Self::text(calibration, cx),
                Some(Self::note(policy, cx)),
                cx,
            ))
            .child(self.usage_rows(report, cx));
        d
    }

    /// The scanner's own counters (LOG SENSE page 0x30), as FlexColor's Scanner Info shows them.
    fn usage_rows(&self, report: Option<&ScannerReport>, cx: &mut Context<Self>) -> Div {
        let d = div().v_flex();
        let report = match report {
            Some(r) if self.stats.usage.is_some() && r.usage.is_ok() => r,
            other => {
                let (value, note) = match other
                    .filter(|_| self.stats.usage.is_some())
                    .map(|r| &r.usage)
                {
                    Some(Err(e)) => (
                        "Not available".to_string(),
                        format!("Could not read them: {e}"),
                    ),
                    _ => (
                        "Reading...".to_string(),
                        "Read from the scanner when it connects and when this pane opens.".into(),
                    ),
                };
                return d.child(tid(
                    "pref-scanner-usage",
                    Self::pref_row(
                        &t!("prefs-scanner-scanner-counters"),
                        Self::text(value, cx),
                        Some(Self::note(note, cx)),
                        cx,
                    ),
                ));
            }
        };
        report
            .usage_facts()
            .into_iter()
            .fold(d, |d, f| d.child(Self::fact_row(f, cx)))
    }

    /// A settings row for one fact of the shared report.
    fn fact_row(f: Fact, cx: &mut Context<Self>) -> Div {
        div().child(tid(
            format!("pref-scanner-{}", f.key),
            Self::pref_row(
                f.label,
                Self::text(f.value, cx),
                f.note.map(|n| Self::note(n, cx)),
                cx,
            ),
        ))
    }

    /// Last service and FlexColor's verdict on it, from the service record in the scanner.
    fn service_row(report: Option<&ScannerReport>, cx: &mut Context<Self>) -> Option<Div> {
        report?.service_fact().map(|f| Self::fact_row(f, cx))
    }

    /// The shared report from what the app holds: the identity and the usage log it read.
    /// None when no scanner is connected. Until the log is read its usage is an error that
    /// the pane never shows (it says "Reading..." instead).
    fn scanner_report(&self) -> Option<ScannerReport> {
        let id = self
            .stats
            .scanner
            .as_ref()
            .filter(|_| self.connected.is_some())?;
        let usage = self
            .stats
            .usage
            .clone()
            .unwrap_or_else(|| Err("not read yet".into()));
        Some(ScannerReport::from_known(
            &id.name,
            &id.firmware,
            &id.serial,
            usage,
            today(crate::clock::now()),
        ))
    }

    /// Holders and resolutions: the same with or without a scanner (the driver knows the 848).
    fn holder_rows(&self, cx: &mut Context<Self>) -> Div {
        let film: Vec<&str> = FRAMES_848
            .iter()
            .filter(|f| !f.reflective)
            .map(|f| f.name)
            .collect();
        let reflective = FRAMES_848.iter().filter(|f| f.reflective).count();
        let custom = self.profiles.read(cx).store.holders.len();
        let mut holders = format!("{} film, {} reflective", film.len(), reflective);
        if custom > 0 {
            holders += &format!(", {custom} custom");
        }
        div()
            .v_flex()
            .child(Self::pref_row(
                &t!("prefs-scanner-holders"),
                Self::text(holders, cx),
                Some(Self::note(film.join(", "), cx)),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-resolutions"),
                Self::text(
                    format!("{:.0} to {:.0} dpi", f848::MIN_DPI, f848::MAX_DPI),
                    cx,
                ),
                Some(Self::note(
                    format!(
                        "{:.0} dpi native for the {} holder; higher with the lens zoomed to a crop.",
                        self.native_dpi(),
                        self.frame.name
                    ),
                    cx,
                )),
                cx,
            ))
    }

    fn maintenance(&mut self, report: Option<&ScannerReport>, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let mut d = div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-scanner-group-maintenance"), cx));
        let lines = |items: Vec<String>, cx: &App| {
            div().v_flex().children(items.into_iter().map(|l| {
                div()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .truncate()
                    .child(l)
            }))
        };
        if let Some(v) = self.stats_view() {
            let cals: Vec<String> = v
                .events
                .iter()
                .rev()
                .filter(|e| e.kind == EventKind::Calibration)
                .take(HISTORY)
                .map(|e| format!("{}  {}", when(e.time), e.detail))
                .collect();
            let s = &v.summary;
            let n = s.event_count(EventKind::Calibration);
            let head = match cals.first() {
                Some(_) => format!(
                    "{} in {}",
                    plural(n, "calibration", "calibrations"),
                    s.period.label().to_lowercase()
                ),
                None => "None recorded".into(),
            };
            let mut problems: Vec<(i64, String)> = v
                .events
                .iter()
                .filter(|e| e.kind.is_problem())
                .map(|e| {
                    let what = match e.kind {
                        EventKind::Disconnect => "Connection lost",
                        EventKind::Focus => "Focus warning",
                        _ => "Error",
                    };
                    (e.time, format!("{what}: {}", e.detail))
                })
                .chain(
                    v.passes
                        .iter()
                        .filter(|p| p.outcome == Outcome::Failed)
                        .map(|p| {
                            (
                                p.time,
                                format!(
                                    "Failed {}: {}",
                                    if p.kind == flexdrum_library::stats::PassKind::Preview {
                                        "preview"
                                    } else {
                                        "scan"
                                    },
                                    p.error.as_deref().unwrap_or("no reason given")
                                ),
                            )
                        }),
                )
                .collect();
            problems.sort_by_key(|p| std::cmp::Reverse(p.0));
            let recent: Vec<String> = problems
                .iter()
                .take(HISTORY)
                .map(|(t, l)| format!("{}  {l}", when(*t)))
                .collect();
            let summary_line = format!(
                "{}, {}, {}, {} in {}",
                plural(s.totals.failed, "failed pass", "failed passes"),
                plural(
                    s.event_count(EventKind::Disconnect),
                    "lost connection",
                    "lost connections"
                ),
                plural(s.event_count(EventKind::Error), "error", "errors"),
                plural(
                    s.event_count(EventKind::Focus),
                    "focus warning",
                    "focus warnings"
                ),
                s.period.label().to_lowercase()
            );
            d = d
                .child(tid(
                    "pref-stats-calibrations",
                    Self::pref_row(
                        &t!("prefs-scanner-calibrations"),
                        Self::text(head, cx),
                        Some(lines(cals, cx).into_any_element()),
                        cx,
                    ),
                ))
                .child(tid(
                    "pref-stats-problems",
                    Self::pref_row(
                        &t!("prefs-scanner-problems"),
                        Self::text(summary_line, cx),
                        Some(lines(recent, cx).into_any_element()),
                        cx,
                    ),
                ));
        }
        let s = self.settings.stats.clone();
        let status = match self.stats.cleaning {
            Some(c) => format!(
                "{} and {} since {} {}.",
                plural(c.scans, "scan", "scans"),
                plural(c.days, "day", "days"),
                if c.cleaned {
                    "the last cleaning on"
                } else {
                    "statistics began on"
                },
                when(c.since)
            ),
            None => "No scans recorded yet.".into(),
        };
        let note = if self.stats_simulated() {
            format!("{status} Counting the simulator's scans while it is connected.")
        } else {
            status
        };
        d.child(Self::pref_row(
            &t!("prefs-scanner-clean-every"),
            div()
                .h_flex()
                .gap_4()
                .child(self.clean_stepper(
                    "pref-clean-scans",
                    s.clean_every_scans,
                    "scans",
                    true,
                    cx,
                ))
                .child(self.clean_stepper(
                    "pref-clean-days",
                    s.clean_every_days,
                    "days",
                    false,
                    cx,
                )),
            Some(
                div()
                    .v_flex()
                    .gap_1()
                    .child(Self::note(t!("prefs-scanner-clean-every-note"), cx))
                    .child(tid(
                        "pref-clean-official",
                        Self::note(t!("prefs-scanner-clean-every-note-2"), cx),
                    ))
                    .child(Self::note(note, cx))
                    .into_any_element(),
            ),
            cx,
        ))
        .child(Self::pref_row(
            "",
            div()
                .h_flex()
                .gap_2()
                .child(tid(
                    "pref-stats-cleaned",
                    button(
                        "pref-stats-cleaned",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label("Mark cleaned now")
                    .on_click(cx.listener(|this, _, _, cx| this.mark_cleaned(cx))),
                ))
                .child(tid(
                    "pref-clean-yearly",
                    button(
                        "pref-clean-yearly",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label("Every 12 months, like service")
                    .unavailable(s.clean_every_days == 365)
                    .on_click(cx.listener(|this, _, _, cx| this.clean_yearly(cx))),
                )),
            None,
            cx,
        ))
        .children(Self::service_row(report, cx))
    }

    /// Minus and plus through the cleaning steps, showing "Off" for zero.
    fn clean_stepper(
        &self,
        id: &'static str,
        value: u32,
        unit: &'static str,
        scans: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let steps: &'static [u32] = if scans { &CLEAN_SCANS } else { &CLEAN_DAYS };
        let set = move |this: &mut Workspace, by: i32, cx: &mut Context<Workspace>| {
            let s = &mut this.settings.stats;
            if scans {
                s.clean_every_scans = step(steps, s.clean_every_scans, by);
            } else {
                s.clean_every_days = step(steps, s.clean_every_days, by);
            }
            this.stats.dismissed = false;
            this.save_settings(cx);
        };
        let less = SharedString::from(format!("{id}-less"));
        let more = SharedString::from(format!("{id}-more"));
        div()
            .h_flex()
            .gap_1()
            .child(tid(
                &less,
                tool_button(less.clone(), IconName::Minus, "Less often")
                    .unavailable(value == 0)
                    .on_click(cx.listener(move |this, _, _, cx| set(this, -1, cx))),
            ))
            .child(
                div()
                    .w(px(78.))
                    .text_center()
                    .text_role(TextRole::Body, cx)
                    .numeric()
                    .child(if value == 0 {
                        format!("Off ({unit})")
                    } else {
                        format!("{value} {unit}")
                    }),
            )
            .child(tid(
                &more,
                tool_button(more.clone(), IconName::Plus, "More often")
                    .unavailable(value >= *steps.last().unwrap_or(&0))
                    .on_click(cx.listener(move |this, _, _, cx| set(this, 1, cx))),
            ))
    }

    fn statistics(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.settings.stats.clone();
        let mut period = segmented(cx);
        for pd in Period::ALL {
            period = period.child(
                segment(
                    SharedString::from(format!("pref-stats-{}", pd.code())),
                    pd.label(),
                    None,
                    s.period == pd,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.stats.period = pd;
                    this.save_settings(cx);
                })),
            );
        }
        let mut by = segmented(cx);
        for dim in Dimension::ALL {
            by = by.child(
                segment(
                    SharedString::from(format!("pref-stats-by-{}", dim.code())),
                    dim.label(),
                    None,
                    s.by == dim,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.stats.by = dim;
                    this.save_settings(cx);
                })),
            );
        }
        let serials = self.serial_view();
        let Some(v) = self.stats_view() else {
            return div();
        };
        let sum = v.summary.clone();
        let name = |p: &Pass| serials.of_pass(p);
        let groups = sum.breakdown(s.by, &v.passes, &name);
        let t = &sum.totals;
        let empty = t.previews + t.scans + t.exports == 0;

        let mut d = div()
            .v_flex()
            .child(Self::pref_group(
                &t!("prefs-scanner-group-statistics-2"),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-period"),
                period,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-simulator"),
                Self::pref_check(
                    "pref-stats-sim",
                    t!("prefs-scanner-stats-sim"),
                    s.include_simulator,
                    |s| s.stats.include_simulator = !s.stats.include_simulator,
                    cx,
                ),
                Some(Self::note(t!("prefs-scanner-simulator-note"), cx)),
                cx,
            ));
        if empty {
            return d.child(tid(
                "pref-stats-empty",
                Self::pref_row(
                    "",
                    Self::note(t!("prefs-scanner-stats-empty-note"), cx),
                    None,
                    cx,
                ),
            ));
        }
        let opt = |v: Option<String>| v.unwrap_or_else(|| "-".into());
        d = d
            .child(tid(
                "pref-stats-time",
                Self::pref_row(
                    &t!("prefs-scanner-scanning-time"),
                    Self::text(format_seconds(t.scanner_seconds()), cx),
                    Some(Self::note(
                        format!(
                            "Previews {}, scans {}",
                            format_seconds(t.preview_seconds),
                            format_seconds(t.scan_seconds)
                        ),
                        cx,
                    )),
                    cx,
                ),
            ))
            .child(tid(
                "pref-stats-counts",
                Self::pref_row(
                    &t!("prefs-scanner-passes"),
                    Self::text(
                        format!(
                            "{}, {}, {} saved",
                            plural(t.previews, "preview", "previews"),
                            plural(t.scans, "scan", "scans"),
                            plural(t.frames, "frame", "frames"),
                        ),
                        cx,
                    ),
                    Some(Self::note(
                        format!(
                            "{} failed, {} retried, {} canceled; {} exported",
                            count(t.failed),
                            count(t.retries),
                            count(t.canceled),
                            plural(t.exports, "file", "files"),
                        ),
                        cx,
                    )),
                    cx,
                ),
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-written"),
                Self::text(
                    format!(
                        "{} in {:.0} megapixels",
                        format_bytes(t.bytes() as f64),
                        t.megapixels()
                    ),
                    cx,
                ),
                Some(Self::note(
                    format!(
                        "Scans {}, exports {}",
                        format_bytes(t.scan_bytes as f64),
                        format_bytes(t.export_bytes as f64)
                    ),
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-per-frame"),
                Self::text(
                    format!(
                        "{}, {}",
                        opt(t.seconds_per_frame().map(format_seconds)),
                        opt(t.bytes_per_frame().map(format_bytes)),
                    ),
                    cx,
                ),
                t.failure_rate()
                    .map(|r| Self::note(format!("{:.1} % of passes failed", r * 100.0), cx)),
                cx,
            ))
            .child(self.stats_chart(&sum, cx))
            .child(Self::pref_row(&t!("prefs-scanner-breakdown"), by, None, cx))
            .child(self.breakdown_table(s.by, &groups, cx));
        d.child(self.stats_buttons(cx))
    }

    /// Bars of scans (and previews, lighter) over the period.
    fn stats_chart(&self, sum: &Summary, cx: &App) -> Div {
        let p = palette(cx);
        let max = sum
            .chart
            .iter()
            .map(|b| b.scans + b.previews)
            .max()
            .unwrap_or(0)
            .max(1) as f32;
        let n = sum.chart.len();
        // Every label for a week, about six otherwise.
        let every = if n <= 7 { 1 } else { n.div_ceil(6) };
        let bars = div()
            .h_flex()
            .items_end()
            .gap(px(2.))
            .h(px(CHART_H))
            .border_b_1()
            .border_color(p.border)
            .children(sum.chart.iter().map(|b| {
                let h = |v: u64| px(CHART_H * v as f32 / max);
                div()
                    .flex_1()
                    .max_w(px(COLUMN_MAX))
                    .v_flex()
                    .justify_end()
                    .h_full()
                    .child(div().h(h(b.previews)).bg(p.accent.opacity(0.35)))
                    .child(div().h(h(b.scans)).bg(p.accent))
            }));
        let labels = div()
            .h_flex()
            .gap(px(2.))
            .children(sum.chart.iter().enumerate().map(|(i, b)| {
                div()
                    .flex_1()
                    .max_w(px(COLUMN_MAX))
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .whitespace_nowrap()
                    .child(if i % every == 0 {
                        b.label.clone()
                    } else {
                        String::new()
                    })
            }));
        Self::pref_row(
            &t!("prefs-scanner-activity"),
            tid(
                "pref-stats-chart",
                div().v_flex().gap_1().w_full().child(bars).child(labels),
            ),
            Some(Self::note(t!("prefs-scanner-activity-note"), cx)),
            cx,
        )
    }

    fn breakdown_table(&self, dim: Dimension, groups: &[Group], cx: &App) -> Div {
        let p = palette(cx);
        let max = groups
            .iter()
            .map(|g| g.totals.scans + g.totals.exports)
            .max()
            .unwrap_or(0)
            .max(1) as f32;
        let cell = |w: f32, s: String| {
            div()
                .w(px(w))
                .flex_shrink_0()
                .text_right()
                .text_role(TextRole::Caption, cx)
                .numeric()
                .child(s)
        };
        let head = div()
            .h_flex()
            .w_full()
            .gap_2()
            .text_color(p.muted)
            .child(div().flex_1().text_role(TextRole::Caption, cx).child(""))
            .child(cell(52., "Scans".into()))
            .child(cell(52., "Frames".into()))
            .child(cell(72., "Per frame".into()))
            .child(cell(64., "MB/frame".into()));
        let rows = groups.iter().enumerate().map(|(i, g)| {
            let t = &g.totals;
            let n = t.scans + t.exports;
            let label = if dim == Dimension::Film {
                film_label(&g.label).to_string()
            } else {
                g.label.clone()
            };
            tid(
                format_args!("pref-stats-row-{i}"),
                div()
                    .h_flex()
                    .w_full()
                    .gap_2()
                    .h(px(22.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(130.))
                                    .flex_shrink_0()
                                    .truncate()
                                    .text_role(TextRole::Caption, cx)
                                    .child(label),
                            )
                            .child(
                                div().w(px(BAR_W)).flex_shrink_0().h(px(8.)).child(
                                    div()
                                        .h_full()
                                        .rounded(px(2.))
                                        .bg(p.accent.opacity(0.7))
                                        .w(px(BAR_W * n as f32 / max)),
                                ),
                            ),
                    )
                    .child(cell(
                        52.,
                        if dim == Dimension::Format && t.exports > 0 {
                            format!("{} exp.", count(t.exports))
                        } else {
                            count(t.scans)
                        },
                    ))
                    .child(cell(52., count(t.frames)))
                    .child(cell(
                        72.,
                        t.seconds_per_frame().map_or("-".into(), format_seconds),
                    ))
                    .child(cell(
                        64.,
                        t.bytes_per_frame()
                            .map_or("-".into(), |b| format!("{:.0}", b / 1e6)),
                    )),
            )
        });
        div().pl(px(24.)).pb_2().v_flex().child(head).children(rows)
    }

    fn stats_buttons(&self, cx: &mut Context<Self>) -> Div {
        let confirm = self.stats.confirm_reset;
        Self::pref_row(
            "",
            div()
                .h_flex()
                .gap_2()
                .child(tid(
                    "pref-stats-csv",
                    button(
                        "pref-stats-csv",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label("Export CSV...")
                    .on_click(cx.listener(|this, _, _, cx| this.export_stats(false, cx))),
                ))
                .child(tid(
                    "pref-stats-json",
                    button(
                        "pref-stats-json",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label("Export JSON...")
                    .on_click(cx.listener(|this, _, _, cx| this.export_stats(true, cx))),
                ))
                .child(tid(
                    "pref-stats-reset",
                    button(
                        "pref-stats-reset",
                        if confirm {
                            ButtonKind::Danger
                        } else {
                            ButtonKind::Ghost
                        },
                        ButtonSize::Small,
                        cx,
                    )
                    .label(if confirm {
                        "Reset all statistics"
                    } else {
                        "Reset..."
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.reset_stats(cx))),
                )),
            Some(Self::note(
                if confirm {
                    "Click again to delete every recorded pass and event (cleanings are kept)."
                } else {
                    "Exports cover all time; serial numbers are partly hidden unless 3F files include them."
                },
                cx,
            )),
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{CLEAN_DAYS, CLEAN_SCANS, step};

    #[test]
    fn cleaning_steps_stop_at_the_ends_and_snap_unknown_values() {
        assert_eq!(step(&CLEAN_SCANS, 0, 1), 5);
        assert_eq!(step(&CLEAN_SCANS, 0, -1), 0);
        assert_eq!(step(&CLEAN_SCANS, 500, 1), 500);
        assert_eq!(step(&CLEAN_SCANS, 30, 1), 50);
        assert_eq!(step(&CLEAN_DAYS, 30, -1), 14);
    }
}
