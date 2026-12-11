//! The Developer pane of Settings: the performance overlay, viewer debugging aids, the log and
//! bug report helpers.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::model::{AppSettings, PerfOverlay, config_dir};
use crate::diagnostics::{self, Facts, ScannerFacts};
use crate::logging::{self, Level};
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
                    SharedString::from(format!("pref-perf-{}", o.label().to_lowercase())),
                    o.label(),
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
        let mut level = segmented(cx);
        for l in Level::ALL {
            level = level.child(
                segment(
                    SharedString::from(format!("pref-log-{}", l.label().to_lowercase())),
                    l.label(),
                    None,
                    s.log.level == l,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.dev.log.level = l;
                    this.save_settings(cx);
                })),
            );
        }
        let areas = Self::stack([
            Self::pref_check(
                "pref-log-transport",
                "Scanner and transport",
                s.log.transport,
                |s| s.dev.log.transport = !s.dev.log.transport,
                cx,
            ),
            Self::pref_check(
                "pref-log-imaging",
                "Imaging, files and library",
                s.log.imaging,
                |s| s.dev.log.imaging = !s.dev.log.imaging,
                cx,
            ),
            Self::pref_check(
                "pref-log-batch",
                "Scanning sessions and batch",
                s.log.batch,
                |s| s.dev.log.batch = !s.dev.log.batch,
                cx,
            ),
            Self::pref_check(
                "pref-log-ui",
                "Interface",
                s.log.ui,
                |s| s.dev.log.ui = !s.dev.log.ui,
                cx,
            ),
        ]);
        let file = logging::current_file();
        let exists = file.as_ref().is_some_and(|f| f.is_file());
        let backups = config_dir().scanners();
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
                .label(crate::platform::reveal_label().replacen("Show", "Show log", 1))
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
                .label("Open log")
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
                .label("Copy diagnostics")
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
                .label("Save diagnostics bundle...")
                .on_click(cx.listener(|this, _, _, cx| this.save_diagnostics(cx))),
            ));

        div()
            .v_flex()
            .child(Self::pref_group("Performance", cx))
            .child(Self::pref_row(
                "Overlay",
                overlay,
                Some(Self::note(
                    "Frame rate and frame times of the viewer, in its top left corner. Full adds tiles, GPU images, memory and background jobs.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Slow frames",
                Self::pref_check(
                    "pref-dev-slow",
                    "Log viewer frames that take over 50 ms",
                    s.warn_slow_frames,
                    |s| s.dev.warn_slow_frames = !s.dev.warn_slow_frames,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group("Viewer", cx))
            .child(Self::pref_row(
                "Tiles",
                Self::pref_check(
                    "pref-dev-tiles",
                    "Outline full-resolution tiles",
                    s.tile_bounds,
                    |s| s.dev.tile_bounds = !s.dev.tile_bounds,
                    cx,
                ),
                Some(Self::note(
                    "White when a tile is ready, red while it renders. Tiles appear when zoomed in past the view's resolution.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Redraws",
                Self::pref_check(
                    "pref-dev-flash",
                    "Ring each area in a new color when it redraws",
                    s.flash_repaints,
                    |s| s.dev.flash_repaints = !s.dev.flash_repaints,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group("Log", cx))
            .child(Self::pref_row(
                "Level",
                level,
                Some(Self::note(
                    "Errors and warnings are always kept. Debug and Trace can grow the file quickly; it rotates at 5 MB.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Detail for",
                areas,
                Some(Self::note(
                    "Areas switched off keep only warnings and errors.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "SCSI",
                Self::pref_check(
                    "pref-log-scsi",
                    "Log every command sent to the scanner",
                    s.log.scsi_trace,
                    |s| s.dev.log.scsi_trace = !s.dev.log.scsi_trace,
                    cx,
                ),
                Some(Self::note(
                    "One line per command with the reply's length; image lines are never logged.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "File",
                div()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .truncate()
                            .child(file.map_or("No log file".into(), |f| {
                                f.display().to_string()
                            })),
                    )
                    .child(log_buttons),
                None,
                cx,
            ))
            .child(Self::pref_group("Bug reports", cx))
            .child(Self::pref_row(
                "Privacy",
                Self::pref_check(
                    "pref-diag-redact",
                    "Leave out my home folder, user name and serial number",
                    s.redact_paths,
                    |s| s.dev.redact_paths = !s.dev.redact_paths,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Diagnostics",
                diag_buttons,
                Some(Self::note(
                    "Version, system, scanner, the main settings and the recent log. The bundle adds the settings file and the full logs. No image data is included.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Scanner state",
                tid(
                    "pref-scanner-backups",
                    button(
                        "pref-scanner-backups",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(
                        crate::platform::reveal_label().replacen("Show", "Show state backups", 1),
                    )
                    .unavailable(!backups.is_dir())
                    .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&backups))),
                ),
                Some(Self::note(
                    "Each scanner's calibration and settings pages, read (never written) whenever it connects and kept when they change, one folder per serial number. For a first connection, `flexctl bringup run` records a full session to send with a bug report.",
                    cx,
                )),
                cx,
            ))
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

    fn copy_diagnostics(&mut self, cx: &mut Context<Self>) {
        let text = diagnostics::report(
            &self.diagnostics_facts(diagnostics::RECENT_LINES),
            self.settings.dev.redact_paths,
        );
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status = "Diagnostics copied".into();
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
            let redact = w.settings.dev.redact_paths;
            let report = diagnostics::report(&w.diagnostics_facts(500), redact);
            let settings = super::config_dir().settings();
            w.status = match diagnostics::write_bundle(
                &dir,
                &report,
                Some(&settings),
                &logging::files(),
                redact,
            ) {
                Ok(files) => format!(
                    "Diagnostics saved: {} files in {}",
                    files.len(),
                    dir.display()
                ),
                Err(e) => format!("Could not save diagnostics: {e}"),
            };
            cx.notify();
        });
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
        ("default film", format!("{:?}", s.default_film)),
        ("default engine", format!("{:?}", s.default_engine)),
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
        ("perf overlay", d.perf_overlay.label().to_string()),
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
