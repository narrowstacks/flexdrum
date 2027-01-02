//! The Scanner pane of Settings: what the connected scanner is, its maintenance (calibrations,
//! problems, cleaning reminders) and usage statistics with a chart, a breakdown, export and
//! reset. The data comes from `workspace/stats.rs`.

use flexdrum_library::stats::{
    Dimension, EventKind, Group, Outcome, Pass, Period, Summary, film_label, format_bytes,
    format_seconds,
};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{
    ButtonKind, ButtonSize, Unavailable, button, segment, segmented, tool_button,
};
use crate::workspace::Workspace;
use crate::workspace::help_panel::help_area;
use crate::workspace::scanner_models::standard_frames;
use crate::workspace::stats::today;
use crate::workspace::testid::tid;
use flexdrum_acquisition::report::{Fact, ScannerReport, count};
use flextight::model::Protocol;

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

/// A statistics period's name on its button.
fn period_name(p: Period) -> String {
    match p {
        Period::Day => t!("prefs-scanner-period-day"),
        Period::Week => t!("prefs-scanner-period-week"),
        Period::Month => t!("prefs-scanner-period-month"),
        Period::All => t!("prefs-scanner-period-all"),
    }
}

/// A statistics period inside a sentence ("3 calibrations in the last 30 days").
fn period_lower(p: Period) -> String {
    match p {
        Period::Day => t!("prefs-scanner-period-day-lower"),
        Period::Week => t!("prefs-scanner-period-week-lower"),
        Period::Month => t!("prefs-scanner-period-month-lower"),
        Period::All => t!("prefs-scanner-period-all-lower"),
    }
}

/// What the breakdown table groups by.
fn dimension_name(d: Dimension) -> String {
    match d {
        Dimension::Resolution => t!("prefs-scanner-by-resolution"),
        Dimension::Film => t!("prefs-scanner-by-film"),
        Dimension::Holder => t!("prefs-scanner-by-holder"),
        Dimension::Stock => t!("prefs-scanner-by-stock"),
        Dimension::Format => t!("prefs-scanner-by-format"),
        Dimension::Scanner => t!("prefs-scanner-by-scanner"),
    }
}

/// The next step of `steps` from `v` by `by` (unknown values snap to the nearest below).
fn step(steps: &[u32], v: u32, by: i32) -> u32 {
    let i = steps.iter().rposition(|s| *s <= v).unwrap_or(0) as i32;
    steps[(i + by).clamp(0, steps.len() as i32 - 1) as usize]
}

impl Workspace {
    /// Connect: how to reach the scanner (network host, firmware), then what it reports.
    pub(super) fn connect_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let report = self.scanner_report();
        div()
            .v_flex()
            .children(self.access_card("pref-access", true, cx))
            .children(
                self.driver_card("pref-driver", cx)
                    .map(|c| help_area("pref-driver", c)),
            )
            .child(self.sharing_rows(cx))
            .child(self.network_rows(cx))
            .child(self.scanner_model_rows(cx))
            .child(self.firmware_prefs(cx))
            .child(self.scanner_info(report.as_ref(), cx))
    }

    /// The Flextights the person plans to use.
    fn scanner_model_rows(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-scanners-group"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-scanners-models"),
                Some(t!("prefs-scanners-models", "info")),
                Self::text(t!("prefs-scanners-select"), cx),
                None,
                cx,
            ))
            // Above the list, which is long: a scanner that it finds is then already selected there.
            .child(
                div()
                    .pt_2()
                    .child(self.find_scanners_row("pref-find-scanners", cx)),
            )
            .child(
                div()
                    .pt_3()
                    .child(self.scanner_model_list(&self.settings.scanner_models(), cx)),
            )
            .children(
                self.unproven_note(&self.settings.scanner_models(), cx)
                    .map(|n| div().pt_2().child(n)),
            )
    }

    /// Scanner care: cleaning and service, and the scan statistics.
    pub(super) fn scanner_care_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let report = self.scanner_report();
        let pane = div().v_flex().child(self.maintenance(report.as_ref(), cx));
        if self.stats.db.is_none() {
            return pane
                .child(Self::pref_group(&t!("prefs-scanner-group-statistics"), cx))
                .child(Self::note(
                    match self.stats.error.as_deref() {
                        Some(e) => t!("prefs-scanner-stats-unavailable", error = e),
                        None => t!("prefs-scanner-stats-no-database"),
                    },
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
                    Self::text(t!("status-not-connected"), cx),
                    Some(Self::note(t!("prefs-scanner-model-note"), cx)),
                    cx,
                ))
                .child(self.holder_rows(cx));
        };
        let model = if id.simulated {
            t!(
                "prefs-scanner-model-simulated",
                model = ident.model.as_str()
            )
        } else {
            ident.model.clone()
        };
        let serial = match serials.show(ident.serial.as_deref().unwrap_or_default()) {
            s if s.is_empty() => t!("prefs-scanner-not-reported"),
            s => s,
        };
        let calibration = match self.stats.last_calibration {
            Some((t, _)) => t!("prefs-scanner-calibration-measured", when = when(t)),
            None => t!("prefs-scanner-calibration-not-measured"),
        };
        let policy = if self.settings.calibrate_every_scan {
            t!("prefs-scanner-calibration-every-scan")
        } else {
            t!(
                "prefs-scanner-calibration-reused",
                minutes = self.settings.idle_minutes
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
                        t!("prefs-scanner-unknown")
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
        let model = self.model();
        let report = match report {
            // The older scanners keep no counters: that is no error.
            Some(_) if model.protocol() == Protocol::One => {
                return d.child(tid(
                    "pref-scanner-usage",
                    Self::pref_row(
                        &t!("prefs-scanner-scanner-counters"),
                        Self::text(t!("prefs-scanner-counters-unavailable"), cx),
                        Some(Self::note(
                            t!("prefs-scanner-counters-none", scanner = model.name()),
                            cx,
                        )),
                        cx,
                    ),
                ));
            }
            Some(r) if self.stats.usage.is_some() && r.usage.is_ok() => r,
            other => {
                let (value, note) = match other
                    .filter(|_| self.stats.usage.is_some())
                    .map(|r| &r.usage)
                {
                    Some(Err(e)) => (
                        t!("prefs-scanner-counters-unavailable"),
                        t!("prefs-scanner-counters-error", error = e.to_string()),
                    ),
                    _ => (
                        t!("prefs-scanner-counters-reading"),
                        t!("prefs-scanner-counters-reading-note"),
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
            .unwrap_or_else(|| Err(crate::t!("scanner-usage-not-read")));
        Some(ScannerReport::from_known(
            &id.name,
            &id.firmware,
            &id.serial,
            usage,
            today(crate::clock::now()),
        ))
    }

    /// Show List / Hide List, and the film holder names in columns when open.
    fn holder_list(&self, film: &[&str], cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let open = self.settings_search.holders_open;
        let toggle = tid(
            "pref-holders-list",
            div()
                .id("pref-holders-list")
                .h_flex()
                .gap_1()
                .text_role(TextRole::Caption, cx)
                .text_color(p.accent_text)
                .cursor_pointer()
                .hover(|d| d.underline())
                .child(
                    icon(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(11.)),
                )
                .child(if open {
                    t!("prefs-scanner-holders-hide")
                } else {
                    t!("prefs-scanner-holders-show")
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings_search.holders_open = !this.settings_search.holders_open;
                    cx.notify();
                })),
        );
        let names = film.iter().fold(div().h_flex().flex_wrap().pt_1(), |d, n| {
            d.child(
                div()
                    .w(px(150.))
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .truncate()
                    .child(n.to_string()),
            )
        });
        div()
            .v_flex()
            .child(div().h_flex().child(toggle))
            .when(open, |d| d.child(tid("pref-holder-names", names)))
    }

    /// Holders and resolutions of the connected scanner, or of the one the person plans to use.
    fn holder_rows(&self, cx: &mut Context<Self>) -> Div {
        let model = self.model();
        let frames = standard_frames(model);
        let film: Vec<&str> = frames
            .iter()
            .filter(|f| !f.reflective)
            .map(|f| f.name)
            .collect();
        let reflective = frames.iter().filter(|f| f.reflective).count();
        let custom = self.profiles.read(cx).store.holders.len();
        let holders = if custom > 0 {
            t!(
                "prefs-scanner-holders-count-custom",
                film = film.len(),
                reflective = reflective,
                custom = custom
            )
        } else {
            t!(
                "prefs-scanner-holders-count",
                film = film.len(),
                reflective = reflective
            )
        };
        div()
            .v_flex()
            .child(Self::pref_row(
                &t!("prefs-scanner-holders"),
                Self::text(holders, cx),
                Some(self.holder_list(&film, cx).into_any_element()),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-resolutions"),
                Self::text(
                    // A lens that does not move has one resolution.
                    if model.fixed_optics() {
                        t!(
                            "prefs-scanner-resolution-fixed",
                            dpi = model.max_dpi().round()
                        )
                    } else {
                        t!(
                            "prefs-scanner-resolution-range",
                            low = model.min_dpi().round(),
                            high = model.max_dpi().round()
                        )
                    },
                    cx,
                ),
                model.zooms_to_crop().then(|| {
                    Self::note(
                        t!(
                            "prefs-scanner-resolution-note",
                            dpi = self.native_dpi().round(),
                            holder = self.frame.name
                        ),
                        cx,
                    )
                }),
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
                Some(_) => t!(
                    "prefs-scanner-calibrations-in",
                    count = n,
                    shown = count(n),
                    period = period_lower(s.period)
                ),
                None => t!("prefs-scanner-none-recorded"),
            };
            let mut problems: Vec<(i64, String)> = v
                .events
                .iter()
                .filter(|e| e.kind.is_problem())
                .map(|e| {
                    let line = match e.kind {
                        EventKind::Disconnect => {
                            t!("prefs-scanner-event-disconnect", detail = e.detail.as_str())
                        }
                        EventKind::Focus => {
                            t!("prefs-scanner-event-focus", detail = e.detail.as_str())
                        }
                        _ => t!("prefs-scanner-event-error", detail = e.detail.as_str()),
                    };
                    (e.time, line)
                })
                .chain(
                    v.passes
                        .iter()
                        .filter(|p| p.outcome == Outcome::Failed)
                        .map(|p| {
                            (p.time, {
                                let reason = match p.error.as_deref() {
                                    Some(e) => e.to_string(),
                                    None => t!("prefs-scanner-no-reason"),
                                };
                                if p.kind == flexdrum_library::stats::PassKind::Preview {
                                    t!("prefs-scanner-failed-preview", reason = reason)
                                } else {
                                    t!("prefs-scanner-failed-scan", reason = reason)
                                }
                            })
                        }),
                )
                .collect();
            problems.sort_by_key(|p| std::cmp::Reverse(p.0));
            let recent: Vec<String> = problems
                .iter()
                .take(HISTORY)
                .map(|(t, l)| format!("{}  {l}", when(*t)))
                .collect();
            let (failed, lost) = (s.totals.failed, s.event_count(EventKind::Disconnect));
            let (errors, focus) = (
                s.event_count(EventKind::Error),
                s.event_count(EventKind::Focus),
            );
            let summary_line = t!(
                "prefs-scanner-problems-summary",
                failed = failed,
                failed_shown = count(failed),
                lost = lost,
                lost_shown = count(lost),
                errors = errors,
                errors_shown = count(errors),
                focus = focus,
                focus_shown = count(focus),
                period = period_lower(s.period)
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
            Some(c) => {
                let args = (
                    c.scans,
                    count(c.scans),
                    c.days,
                    count(c.days),
                    when(c.since),
                );
                if c.cleaned {
                    t!(
                        "prefs-scanner-since-cleaning",
                        scans = args.0,
                        scans_shown = args.1,
                        days = args.2,
                        days_shown = args.3,
                        date = args.4
                    )
                } else {
                    t!(
                        "prefs-scanner-since-stats-began",
                        scans = args.0,
                        scans_shown = args.1,
                        days = args.2,
                        days_shown = args.3,
                        date = args.4
                    )
                }
            }
            None => t!("prefs-scanner-no-scans-yet"),
        };
        let note = if self.stats_simulated() {
            t!("prefs-scanner-counting-simulator", status = status)
        } else {
            status
        };
        d.child(Self::pref_row_info(
            &t!("prefs-scanner-clean-every"),
            Some(t!("prefs-scanner-clean-every", "info")),
            div()
                .h_flex()
                .gap_4()
                .child(self.clean_stepper("pref-clean-scans", s.clean_every_scans, true, cx))
                .child(self.clean_stepper("pref-clean-days", s.clean_every_days, false, cx)),
            Some(tid("pref-clean-status", Self::note(note, cx)).into_any_element()),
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
                    .label(t!("prefs-scanner-mark-cleaned"))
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
                    .label(t!("prefs-scanner-clean-yearly"))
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
                tool_button(
                    less.clone(),
                    IconName::Minus,
                    t!("prefs-scanner-less-often"),
                )
                .unavailable(value == 0)
                .on_click(cx.listener(move |this, _, _, cx| set(this, -1, cx))),
            ))
            .child(
                div()
                    .w(px(78.))
                    .text_center()
                    .text_role(TextRole::Body, cx)
                    .numeric()
                    .child(match (value, scans) {
                        (0, true) => t!("prefs-scanner-clean-off-scans"),
                        (0, false) => t!("prefs-scanner-clean-off-days"),
                        (v, true) => t!("prefs-scanner-clean-scans", count = v),
                        (v, false) => t!("prefs-scanner-clean-days", count = v),
                    }),
            )
            .child(tid(
                &more,
                tool_button(more.clone(), IconName::Plus, t!("prefs-scanner-more-often"))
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
                    &period_name(pd),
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
                    &dimension_name(dim),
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
            .child(Self::pref_row_info(
                &t!("prefs-scanner-simulator"),
                Some(t!("prefs-scanner-simulator", "info")),
                Self::pref_check(
                    "pref-stats-sim",
                    t!("prefs-scanner-stats-sim"),
                    s.include_simulator,
                    |s| s.stats.include_simulator = !s.stats.include_simulator,
                    cx,
                ),
                None,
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
                        t!(
                            "prefs-scanner-time-split",
                            previews = format_seconds(t.preview_seconds),
                            scans = format_seconds(t.scan_seconds)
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
                        t!(
                            "prefs-scanner-passes-line",
                            previews = t.previews,
                            previews_shown = count(t.previews),
                            scans = t.scans,
                            scans_shown = count(t.scans),
                            frames = t.frames,
                            frames_shown = count(t.frames)
                        ),
                        cx,
                    ),
                    Some(Self::note(
                        t!(
                            "prefs-scanner-passes-note",
                            failed = count(t.failed),
                            retried = count(t.retries),
                            canceled = count(t.canceled),
                            exports = t.exports,
                            exports_shown = count(t.exports)
                        ),
                        cx,
                    )),
                    cx,
                ),
            ))
            .child(Self::pref_row(
                &t!("prefs-scanner-written"),
                Self::text(
                    t!(
                        "prefs-scanner-written-line",
                        size = format_bytes(t.bytes() as f64),
                        megapixels = t.megapixels().round()
                    ),
                    cx,
                ),
                Some(Self::note(
                    t!(
                        "prefs-scanner-written-split",
                        scans = format_bytes(t.scan_bytes as f64),
                        exports = format_bytes(t.export_bytes as f64)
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
                t.failure_rate().map(|r| {
                    let percent = crate::i18n::decimal(r * 100.0, 1);
                    Self::note(t!("prefs-scanner-failure-rate", percent = percent), cx)
                }),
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
            .child(cell(52., t!("prefs-scanner-col-scans")))
            .child(cell(52., t!("prefs-scanner-col-frames")))
            .child(cell(72., t!("prefs-scanner-col-per-frame")))
            .child(cell(64., t!("prefs-scanner-col-mb-per-frame")));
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
                            t!("prefs-scanner-exports-short", count = count(t.exports))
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
                    .label(t!("prefs-scanner-export-csv"))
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
                    .label(t!("prefs-scanner-export-json"))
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
                        t!("prefs-scanner-reset-confirm")
                    } else {
                        t!("prefs-scanner-reset")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.reset_stats(cx))),
                )),
            Some(Self::note(
                if confirm {
                    t!("prefs-scanner-reset-confirm-note")
                } else {
                    t!("prefs-scanner-export-note")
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
