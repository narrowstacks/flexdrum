//! The Scanning pane of Settings.

use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::model::{SIM_SPEEDS, speed_label};
use crate::icons::IconName;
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
        for (label, f) in [
            ("Positive", Film::Positive),
            ("Color neg", Film::ColorNegative),
            ("B&W neg", Film::BwNegative),
            ("B&W pos", Film::BwPositive),
        ] {
            film = film.child(
                segment(
                    SharedString::from(format!("pref-film-{label}")),
                    label,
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
                    label,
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
                    if v == 0.0 { "Instant" } else { &label },
                    None,
                    current == v,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_sim_speed(v, cx))),
            );
        }

        div()
            .v_flex()
            .child(Self::pref_group("New documents", cx))
            .child(Self::pref_row(
                "Holder",
                Self::pref_check(
                    "pref-detect",
                    "Detect the holder automatically",
                    s.auto_detect_holder,
                    |s| s.auto_detect_holder = !s.auto_detect_holder,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Batch",
                Self::pref_check(
                    "pref-check-holder",
                    "Check the holder before each batch scan",
                    s.check_holder,
                    |s| s.check_holder = !s.check_holder,
                    cx,
                ),
                Some(Self::note(
                    "Costs one holder read per job, and stops the batch if the holder was changed or removed. FlexColor does not check.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row("Film type", film, None, cx))
            .child(Self::pref_row(
                "Negative conversion",
                engine,
                Some(Self::note(
                    "Positives always use FlexColor's conversion.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("Calibration", cx))
            .child(Self::pref_row(
                "Every scan",
                Self::pref_check(
                    "pref-cal-every",
                    "Calibrate before every scan",
                    s.calibrate_every_scan,
                    |s| s.calibrate_every_scan = !s.calibrate_every_scan,
                    cx,
                ),
                Some(Self::note(
                    "Off: reuse the last calibration, like FlexColor.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Recalibrate after idle",
                self.idle_stepper(cx),
                None,
                cx,
            ))
            .child(Self::pref_group("Saved files", cx))
            .child(Self::pref_row(
                "3F files",
                Self::pref_check(
                    "pref-serial",
                    "Include the scanner's serial number",
                    s.include_serial,
                    |s| s.include_serial = !s.include_serial,
                    cx,
                ),
                Some(Self::note("Exported TIFFs never carry it.", cx)),
                cx,
            ))
            .when(self.simulated, |d| {
                d.child(Self::pref_group("Simulator", cx))
                    .child(Self::pref_row("Speed", sim_speed, None, cx))
            })
            .child(Self::pref_group("Negatives", cx))
            .child(Self::pref_row(
                "Batch fit",
                Self::pref_check(
                    "pref-fit-each-scan-alone",
                    "Fit each scan on its own",
                    s.batch.fit_each_scan_alone,
                    |s| s.batch.fit_each_scan_alone = !s.batch.fit_each_scan_alone,
                    cx,
                ),
                Some(Self::note(
                    "Off: the frames of a batch on Print or Flat share one roll fit over their scans once the batch is done. A roll you fitted on the preview is followed either way.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("Frame detection", cx))
            .child(Self::pref_row(
                "After preview",
                Self::pref_check(
                    "pref-detect-after-preview",
                    "Detect frames after each preview",
                    s.batch.detect_after_preview,
                    |s| s.batch.detect_after_preview = !s.batch.detect_after_preview,
                    cx,
                ),
                Some(Self::note(
                    "Crops every frame found, ready to Scan. When detection is unsure the preview stays uncropped and the status line says so.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Keep film base",
                self.margin_stepper(cx),
                Some(Self::note(
                    "Around each detected frame; below zero trims into the picture.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Skew",
                Self::pref_check(
                    "pref-straighten",
                    "Straighten skewed frames",
                    s.straighten_frames,
                    |s| s.straighten_frames = !s.straighten_frames,
                    cx,
                ),
                Some(Self::note(
                    "Flexdrum 3F and TIFF files come out straight; Save for FlexColor keeps the unturned box.",
                    cx,
                )),
                cx,
            ))
            .child(self.network_rows(cx))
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
                tool_button("pref-idle-less", IconName::Minus, "Shorter")
                    .disabled(minutes <= IDLE_MINUTES.0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_idle(-1, cx))),
            ))
            .child(
                div()
                    .w(px(64.))
                    .text_role(TextRole::Body, cx)
                    .numeric()
                    .text_center()
                    .child(format!("{minutes} min")),
            )
            .child(tid(
                "pref-idle-more",
                tool_button("pref-idle-more", IconName::Plus, "Longer")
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
