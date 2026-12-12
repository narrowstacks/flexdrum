//! The Scanning pane of Settings.

use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::model::{SIM_SPEEDS, speed_label};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt};
use crate::widgets::{segment, segmented, tool_button};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

/// Range of the idle recalibration setting, in minutes.
const IDLE_MINUTES: (u32, u32) = (1, 120);

impl Workspace {
    pub(super) fn scanning_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.settings.clone();

        let mut film = segmented(cx);
        for (key, label, f) in [
            ("Positive", t!("film-short-positive"), Film::Positive),
            (
                "Color neg",
                t!("film-short-color-negative"),
                Film::ColorNegative,
            ),
            ("B&W neg", t!("film-short-bw-negative"), Film::BwNegative),
            ("B&W pos", t!("film-short-bw-positive"), Film::BwPositive),
        ] {
            film = film.child(
                segment(
                    SharedString::from(format!("pref-film-{key}")),
                    &label,
                    None,
                    s.default_film == f,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.default_film = f;
                    this.save_settings(cx)
                })),
            );
        }
        let mut engine = segmented(cx);
        for e in EngineKind::ALL {
            let label = e.label();
            engine = engine.child(
                segment(
                    SharedString::from(format!("pref-engine-{label}")),
                    &crate::labels::engine(e),
                    None,
                    s.default_engine == e,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.default_engine = e;
                    this.save_settings(cx)
                })),
            );
        }
        let mut sim_speed = segmented(cx);
        let current = self.sim_speed();
        for v in SIM_SPEEDS {
            let label = speed_label(v);
            sim_speed = sim_speed.child(
                segment(
                    SharedString::from(format!("pref-sim-{label}")),
                    &if v == 0.0 {
                        t!("prefs-scanning-sim-instant")
                    } else {
                        label.clone()
                    },
                    None,
                    current == v,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_sim_speed(v, cx))),
            );
        }

        // How to reach the scanner comes first: without it, nothing below matters.
        div()
            .v_flex()
            .child(self.network_rows(cx))
            .child(Self::pref_group(
                &t!("prefs-scanning-group-new-documents"),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanning-holder"),
                Self::pref_check(
                    "pref-detect",
                    t!("prefs-scanning-detect"),
                    s.auto_detect_holder,
                    |s| s.auto_detect_holder = !s.auto_detect_holder,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-batch"),
                Some(t!("prefs-scanning-batch", "info")),
                Self::pref_check(
                    "pref-check-holder",
                    t!("prefs-scanning-check-holder"),
                    s.check_holder,
                    |s| s.check_holder = !s.check_holder,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanning-film-type"),
                film,
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-negative-conversion"),
                Some(t!("prefs-scanning-negative-conversion", "info")),
                engine,
                None,
                cx,
            ))
            .child(Self::pref_group(
                &t!("prefs-scanning-group-calibration"),
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-every-scan"),
                Some(t!("prefs-scanning-every-scan", "info")),
                Self::pref_check(
                    "pref-cal-every",
                    t!("prefs-scanning-cal-every"),
                    s.calibrate_every_scan,
                    |s| s.calibrate_every_scan = !s.calibrate_every_scan,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-scanning-recalibrate-after-idle"),
                self.idle_stepper(cx),
                None,
                cx,
            ))
            .child(Self::pref_group(
                &t!("prefs-scanning-group-saved-files"),
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-3f-files"),
                Some(t!("prefs-scanning-3f-files", "info")),
                Self::pref_check(
                    "pref-serial",
                    t!("prefs-scanning-serial"),
                    s.include_serial,
                    |s| s.include_serial = !s.include_serial,
                    cx,
                ),
                None,
                cx,
            ))
            .when(self.simulated, |d| {
                d.child(Self::pref_group(&t!("prefs-scanning-group-simulator"), cx))
                    .child(Self::pref_row(
                        &t!("prefs-scanning-speed"),
                        sim_speed,
                        None,
                        cx,
                    ))
            })
            .child(Self::pref_group(&t!("prefs-scanning-group-negatives"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-batch-fit"),
                Some(t!("prefs-scanning-batch-fit", "info")),
                Self::pref_check(
                    "pref-fit-each-scan-alone",
                    t!("prefs-scanning-fit-each-scan-alone"),
                    s.batch.fit_each_scan_alone,
                    |s| s.batch.fit_each_scan_alone = !s.batch.fit_each_scan_alone,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group(
                &t!("prefs-scanning-group-frame-detection"),
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-after-preview"),
                Some(t!("prefs-scanning-after-preview", "info")),
                Self::pref_check(
                    "pref-detect-after-preview",
                    t!("prefs-scanning-detect-after-preview"),
                    s.batch.detect_after_preview,
                    |s| s.batch.detect_after_preview = !s.batch.detect_after_preview,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-keep-film-base"),
                Some(t!("prefs-scanning-keep-film-base", "info")),
                self.margin_stepper(cx),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-skew"),
                Some(t!("prefs-scanning-skew", "info")),
                Self::pref_check(
                    "pref-straighten",
                    t!("prefs-scanning-straighten"),
                    s.straighten_frames,
                    |s| s.straighten_frames = !s.straighten_frames,
                    cx,
                ),
                None,
                cx,
            ))
            .child(self.firmware_prefs(cx))
    }

    /// Minus and plus around the idle limit in minutes.
    fn idle_stepper(&self, cx: &mut Context<Self>) -> Div {
        let minutes = self.settings.idle_minutes;
        div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-idle-less",
                tool_button(
                    "pref-idle-less",
                    IconName::Minus,
                    t!("prefs-scanning-idle-shorter"),
                )
                .disabled(minutes <= IDLE_MINUTES.0)
                .on_click(cx.listener(|this, _, _, cx| this.step_idle(-1, cx))),
            ))
            .child(
                div()
                    .w(px(64.))
                    .text_role(TextRole::Body, cx)
                    .numeric()
                    .text_center()
                    .child(t!("prefs-scanning-idle-minutes", minutes = minutes)),
            )
            .child(tid(
                "pref-idle-more",
                tool_button(
                    "pref-idle-more",
                    IconName::Plus,
                    t!("prefs-scanning-idle-longer"),
                )
                .disabled(minutes >= IDLE_MINUTES.1)
                .on_click(cx.listener(|this, _, _, cx| this.step_idle(1, cx))),
            ))
    }

    fn step_idle(&mut self, by: i32, cx: &mut Context<Self>) {
        let m = self.settings.idle_minutes as i32 + by;
        self.settings.idle_minutes = m.clamp(IDLE_MINUTES.0 as i32, IDLE_MINUTES.1 as i32) as u32;
        self.save_settings(cx);
    }
}
