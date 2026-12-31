//! The Developer pane of Settings: the performance overlay, viewer debugging aids, the log and
//! bug report helpers.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::model::{AppSettings, PerfOverlay, config_dir};
use crate::diagnostics::{self, Facts, Redaction, ScannerFacts};
use crate::logging::{self, Level};
use crate::t;
use crate::theme::{TextRole, TextRoleExt};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, segment, segmented};
use crate::workspace::Workspace;
use crate::workspace::pick::pick_new_path;
use crate::workspace::testid::tid;

impl Workspace {
    pub(super) fn developer_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.settings.dev.clone();

        let mut overlay = segmented(cx);
        for o in PerfOverlay::ALL {
            overlay = overlay.child(
                segment(
                    SharedString::from(format!("pref-perf-{}", o.key().to_lowercase())),
                    &o.label(),
                    None,
                    s.perf_overlay == o,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.dev.perf_overlay = o;
                    this.save_settings(cx);
                })),
            );
        }
        let level = self.log_level_control("pref-log", cx);
        let areas = Self::stack([
            Self::pref_check(
                "pref-log-transport",
                t!("prefs-dev-log-transport"),
                s.log.transport,
                |s| s.dev.log.transport = !s.dev.log.transport,
                cx,
            ),
            Self::pref_check(
                "pref-log-imaging",
                t!("prefs-dev-log-imaging"),
                s.log.imaging,
                |s| s.dev.log.imaging = !s.dev.log.imaging,
                cx,
            ),
            Self::pref_check(
                "pref-log-batch",
                t!("prefs-dev-log-batch"),
                s.log.batch,
                |s| s.dev.log.batch = !s.dev.log.batch,
                cx,
            ),
            Self::pref_check(
                "pref-log-ui",
                t!("prefs-dev-log-ui"),
                s.log.ui,
                |s| s.dev.log.ui = !s.dev.log.ui,
                cx,
            ),
        ]);
        let file = logging::current_file();
        let exists = file.as_ref().is_some_and(|f| f.is_file());
        let backups = config_dir().scanners();
        let recordings = config_dir().recordings();
        let log_buttons = div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-log-reveal",
                button(
                    "pref-log-reveal",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("prefs-dev-show-log", os = crate::i18n::os()))
                .unavailable(!exists)
                .on_click(cx.listener(|_, _, _, cx| {
                    if let Some(f) = logging::current_file() {
                        cx.reveal_path(&f);
                    }
                })),
            ))
            .child(tid(
                "pref-log-open",
                button(
                    "pref-log-open",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("prefs-dev-open-log"))
                .unavailable(!exists)
                .on_click(cx.listener(|_, _, _, cx| {
                    if let Some(f) = logging::current_file() {
                        cx.open_with_system(&f);
                    }
                })),
            ));
        let diag_buttons = div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-diag-copy",
                button(
                    "pref-diag-copy",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("prefs-dev-copy-diagnostics"))
                .on_click(cx.listener(|this, _, _, cx| this.copy_diagnostics(cx))),
            ))
            .child(tid(
                "pref-diag-save",
                button(
                    "pref-diag-save",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("prefs-dev-save-diagnostics"))
                .on_click(cx.listener(|this, _, _, cx| this.save_diagnostics(cx))),
            ));

        div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-dev-group-performance"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-dev-overlay"),
                Some(t!("prefs-dev-overlay", "info")),
                overlay,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-dev-slow-frames"),
                Self::pref_check(
                    "pref-dev-slow",
                    t!("prefs-dev-slow-frames-check"),
                    s.warn_slow_frames,
                    |s| s.dev.warn_slow_frames = !s.dev.warn_slow_frames,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group(&t!("prefs-dev-group-viewer"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-dev-tiles"),
                Some(t!("prefs-dev-tiles", "info")),
                Self::pref_check(
                    "pref-dev-tiles",
                    t!("prefs-dev-tiles-check"),
                    s.tile_bounds,
                    |s| s.dev.tile_bounds = !s.dev.tile_bounds,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-dev-redraws"),
                Self::pref_check(
                    "pref-dev-flash",
                    t!("prefs-dev-redraws-check"),
                    s.flash_repaints,
                    |s| s.dev.flash_repaints = !s.dev.flash_repaints,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group(&t!("prefs-dev-group-log"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-dev-level"),
                Some(t!("prefs-dev-level", "info")),
                level,
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-dev-detail-for"),
                Some(t!("prefs-dev-detail-for", "info")),
                areas,
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-dev-scsi"),
                Some(t!("prefs-dev-scsi", "info")),
                Self::pref_check(
                    "pref-log-scsi",
                    t!("prefs-dev-scsi-check"),
                    s.log.scsi_trace,
                    |s| s.dev.log.scsi_trace = !s.dev.log.scsi_trace,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-dev-file"),
                div()
                    .v_flex()
                    .gap_1()
                    .child(div().text_role(TextRole::Caption, cx).truncate().child(
                        file.map_or(t!("prefs-dev-no-log-file"), |f| f.display().to_string()),
                    ))
                    .child(log_buttons),
                None,
                cx,
            ))
            .child(Self::pref_group(&t!("prefs-dev-group-bug-reports"), cx))
            .child(Self::pref_row(
                &t!("prefs-dev-privacy"),
                Self::pref_check(
                    "pref-diag-redact",
                    t!("prefs-dev-privacy-check"),
                    s.redact_paths,
                    |s| s.dev.redact_paths = !s.dev.redact_paths,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-dev-diagnostics"),
                Some(t!("prefs-dev-diagnostics", "info")),
                diag_buttons,
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-dev-scanner-state"),
                Some(t!("prefs-dev-scanner-state", "info")),
                tid(
                    "pref-scanner-backups",
                    button(
                        "pref-scanner-backups",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(t!("prefs-dev-show-state-backups", os = crate::i18n::os()))
                    .unavailable(!backups.is_dir())
                    .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&backups))),
                ),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-dev-recording"),
                Some(t!("prefs-dev-recording", "info")),
                div()
                    .v_flex()
                    .gap_2()
                    .child(Self::pref_check(
                        "pref-record-scanner",
                        t!("prefs-dev-recording-check"),
                        s.record_scanner,
                        |s| s.dev.record_scanner = !s.dev.record_scanner,
                        cx,
                    ))
                    .child(
                        div().h_flex().child(tid(
                            "pref-show-recordings",
                            button(
                                "pref-show-recordings",
                                ButtonKind::Secondary,
                                ButtonSize::Small,
                                cx,
                            )
                            .label(t!("prefs-dev-show-recordings", os = crate::i18n::os()))
                            .unavailable(!recordings.is_dir())
                            .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&recordings))),
                        )),
                    ),
                None,
                cx,
            ))
    }

    /// How much the log keeps. The welcome guide has it too.
    pub(in crate::workspace) fn log_level_control(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut level = segmented(cx);
        for l in Level::ALL {
            level = level.child(
                segment(
                    SharedString::from(format!("{id}-{}", l.label().to_lowercase())),
                    &level_label(l),
                    None,
                    self.settings.dev.log.level == l,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.dev.log.level = l;
                    this.save_settings(cx);
                })),
            );
        }
        level
    }

    /// What a diagnostics report says about this session.
    fn diagnostics_facts(&self, lines: usize) -> Facts {
        let s = &self.settings;
        let mut settings = settings_summary(s);
        settings.push(("documents open".into(), self.docs.len().to_string()));
        settings.push(("screen scale".into(), self.screen_scale.to_string()));
        settings.push(("display profile".into(), self.display.name().to_string()));
        Facts {
            os: crate::platform::os_version(),
            scanner: self.connected.as_ref().map(|(name, serial)| ScannerFacts {
                name: name.clone(),
                serial: serial.clone(),
                firmware: self.firmware_revision.clone(),
                simulated: self.simulated,
            }),
            settings,
            log_file: logging::current_file(),
            recent_log: logging::recent(lines),
        }
    }

    /// What to take out of a text for a bug report; None with the privacy option off.
    pub(in crate::workspace) fn redaction(&self) -> Option<Redaction> {
        self.settings.dev.redact_paths.then(|| {
            Redaction::new(diagnostics::known_serials(
                [&self.connected, &self.last_scanner]
                    .into_iter()
                    .flatten()
                    .map(|(_, serial)| serial.as_str()),
                self.stats.db.as_deref(),
                &super::config_dir().scanners(),
            ))
        })
    }

    fn copy_diagnostics(&mut self, cx: &mut Context<Self>) {
        let text = diagnostics::report(
            &self.diagnostics_facts(diagnostics::RECENT_LINES),
            self.redaction().as_ref(),
        );
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status = t!("status-diagnostics-copied");
        cx.notify();
    }

    /// Asks where, then writes a folder with the report, the settings file and the logs.
    fn save_diagnostics(&mut self, cx: &mut Context<Self>) {
        let name = format!(
            "Flexdrum Diagnostics {}",
            chrono::Local::now().format("%Y-%m-%d %H.%M.%S")
        );
        let start = dirs::desktop_dir().unwrap_or_else(std::env::temp_dir);
        pick_new_path(cx, &start, Some(&name), |w, dir, cx| {
            let redact = w.redaction();
            let report = diagnostics::report(&w.diagnostics_facts(500), redact.as_ref());
            let settings = super::config_dir().settings();
            w.status = match diagnostics::write_bundle(
                &dir,
                &report,
                Some(&settings),
                &logging::files(),
                redact.as_ref(),
            ) {
                Ok(files) => t!(
                    "status-diagnostics-saved",
                    count = files.len(),
                    folder = dir.display().to_string()
                ),
                Err(e) => t!("status-diagnostics-failed", error = e.to_string()),
            };
            cx.notify();
        });
    }
}

/// A log level's name in Settings.
fn level_label(l: Level) -> String {
    match l {
        Level::Error => t!("prefs-dev-level-error"),
        Level::Warn => t!("prefs-dev-level-warn"),
        Level::Info => t!("prefs-dev-level-info"),
        Level::Debug => t!("prefs-dev-level-debug"),
        Level::Trace => t!("prefs-dev-level-trace"),
    }
}

/// The settings that change what the app does, as `name: value` lines.
fn settings_summary(s: &AppSettings) -> Vec<(String, String)> {
    let d = &s.dev;
    let areas: Vec<&str> = [
        (d.log.transport, "transport"),
        (d.log.imaging, "imaging"),
        (d.log.batch, "batch"),
        (d.log.ui, "ui"),
    ]
    .into_iter()
    .filter_map(|(on, n)| on.then_some(n))
    .collect();
    [
        ("style", format!("{:?}", s.style)),
        (
            "theme",
            s.user_theme
                .clone()
                .unwrap_or_else(|| format!("{:?}", s.brightness)),
        ),
        ("text size", format!("{:?}", s.text_size)),
        (
            "default photo engine",
            s.photo_engine
                .map_or("automatic".into(), |e| e.code().to_string()),
        ),
        ("color managed view", s.manage_display.to_string()),
        (
            "export",
            format!("{:?} {}-bit", s.export.format, s.export.bits()),
        ),
        ("output space", format!("{:?}", s.output_space)),
        ("calibrate every scan", s.calibrate_every_scan.to_string()),
        ("calibration idle minutes", s.idle_minutes.to_string()),
        ("live effect", format!("{:?}", s.live_effect)),
        (
            "effects",
            format!("{:?} {:?}", s.effects_quality, s.effects_rate),
        ),
        ("performance", format!("{:?}", s.performance)),
        ("perf overlay", d.perf_overlay.key().to_string()),
        ("log level", d.log.level.label().to_string()),
        ("log detail for", areas.join(" ")),
        ("scsi trace", d.log.scsi_trace.to_string()),
        ("tile bounds", d.tile_bounds.to_string()),
        ("flash repaints", d.flash_repaints.to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}
