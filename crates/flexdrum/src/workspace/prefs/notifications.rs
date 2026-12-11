//! The Notifications pane of Settings.

use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::model::STALL_MINUTES;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt};
use crate::widgets::tool_button;
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

impl Workspace {
    pub(super) fn notifications_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.settings.notify.clone();
        let mut pane = div()
            .v_flex()
            .child(Self::pref_group(
                &t!("prefs-notifications-group-tell-me-when"),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-batch"),
                Self::pref_check(
                    "pref-notify-done",
                    t!("prefs-notifications-notify-done"),
                    s.done,
                    |s| s.notify.done = !s.notify.done,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-failure"),
                Self::pref_check(
                    "pref-notify-failed",
                    t!("prefs-notifications-notify-failed"),
                    s.failed,
                    |s| s.notify.failed = !s.notify.failed,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-stall"),
                Self::pref_check(
                    "pref-notify-stalled",
                    t!("prefs-notifications-notify-stalled"),
                    s.stalled,
                    |s| s.notify.stalled = !s.notify.stalled,
                    cx,
                ),
                Some(Self::note(t!("prefs-notifications-stall-note"), cx)),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-stalled-after"),
                self.stall_stepper(cx),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-disconnect"),
                Self::pref_check(
                    "pref-notify-disconnected",
                    t!("prefs-notifications-notify-disconnected"),
                    s.disconnected,
                    |s| s.notify.disconnected = !s.notify.disconnected,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-holder"),
                Self::pref_check(
                    "pref-notify-holder",
                    t!("prefs-notifications-notify-holder"),
                    s.holder,
                    |s| s.notify.holder = !s.notify.holder,
                    cx,
                ),
                Some(Self::note(t!("prefs-notifications-holder-note"), cx)),
                cx,
            ))
            .child(Self::pref_group(&t!("prefs-notifications-group-how"), cx))
            .child(Self::pref_row(
                &t!("prefs-notifications-window"),
                Self::pref_check(
                    "pref-notify-background",
                    t!("prefs-notifications-notify-background"),
                    s.background_only,
                    |s| s.notify.background_only = !s.notify.background_only,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-sound"),
                Self::pref_check(
                    "pref-notify-sound",
                    t!("prefs-notifications-notify-sound"),
                    s.sound,
                    |s| s.notify.sound = !s.notify.sound,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-when-a-batch-ends"),
                Self::pref_check(
                    "pref-finish-sound",
                    t!("prefs-notifications-finish-sound"),
                    s.finish_sound,
                    |s| s.notify.finish_sound = !s.notify.finish_sound,
                    cx,
                ),
                Some(Self::note(
                    t!("prefs-notifications-when-a-batch-ends-note"),
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-dock-icon"),
                Self::pref_check(
                    "pref-notify-badge",
                    t!("prefs-notifications-notify-badge"),
                    s.badge,
                    |s| s.notify.badge = !s.notify.badge,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group(
                &t!("prefs-notifications-group-privacy"),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-notifications-sent-off-this-mac"),
                div()
                    .text_role(TextRole::Body, cx)
                    .child(t!("prefs-notifications-nothing")),
                Some(Self::note(
                    t!("prefs-notifications-sent-off-this-mac-note"),
                    cx,
                )),
                cx,
            ));
        if let Some(p) = self.notification_problem() {
            pane = pane
                .child(Self::pref_group(
                    &t!("prefs-notifications-group-status"),
                    cx,
                ))
                .child(tid("notify-problem", div().py_1().child(Self::note(p, cx))));
        }
        pane
    }

    /// Minus and plus around the stall time in minutes.
    fn stall_stepper(&self, cx: &mut Context<Self>) -> Div {
        let minutes = self.settings.notify.stall_minutes;
        div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-stall-less",
                tool_button(
                    "pref-stall-less",
                    IconName::Minus,
                    t!("prefs-scanning-idle-shorter"),
                )
                .disabled(minutes <= STALL_MINUTES.0)
                .on_click(cx.listener(|this, _, _, cx| this.step_stall(-1, cx))),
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
                "pref-stall-more",
                tool_button(
                    "pref-stall-more",
                    IconName::Plus,
                    t!("prefs-scanning-idle-longer"),
                )
                .disabled(minutes >= STALL_MINUTES.1)
                .on_click(cx.listener(|this, _, _, cx| this.step_stall(1, cx))),
            ))
    }

    fn step_stall(&mut self, by: i32, cx: &mut Context<Self>) {
        let m = self.settings.notify.stall_minutes as i32 + by;
        self.settings.notify.stall_minutes =
            m.clamp(STALL_MINUTES.0 as i32, STALL_MINUTES.1 as i32) as u32;
        self.save_settings(cx);
    }
}
