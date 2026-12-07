//! The Notifications pane of Settings.

use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::model::STALL_MINUTES;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt};
use crate::widgets::tool_button;
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

impl Workspace {
    pub(super) fn notifications_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.settings.notify.clone();
        let mut pane = div()
            .v_flex()
            .child(Self::pref_group("Tell me when", cx))
            .child(Self::pref_row(
                "Batch",
                Self::pref_check(
                    "pref-notify-done",
                    "A batch finishes",
                    s.done,
                    |s| s.notify.done = !s.notify.done,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Failure",
                Self::pref_check(
                    "pref-notify-failed",
                    "A scan fails",
                    s.failed,
                    |s| s.notify.failed = !s.notify.failed,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Stall",
                Self::pref_check(
                    "pref-notify-stalled",
                    "The scanner stops making progress",
                    s.stalled,
                    |s| s.notify.stalled = !s.notify.stalled,
                    cx,
                ),
                Some(Self::note(
                    "Judged from the time without progress, not from the scanner itself.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Stalled after",
                self.stall_stepper(cx),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Disconnect",
                Self::pref_check(
                    "pref-notify-disconnected",
                    "The scanner disconnects during a batch",
                    s.disconnected,
                    |s| s.notify.disconnected = !s.notify.disconnected,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Holder",
                Self::pref_check(
                    "pref-notify-holder",
                    "The holder is changed or removed during a batch",
                    s.holder,
                    |s| s.notify.holder = !s.notify.holder,
                    cx,
                ),
                Some(Self::note(
                    "Only happens when Settings > Scanning checks the holder before each batch scan.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("How", cx))
            .child(Self::pref_row(
                "Window",
                Self::pref_check(
                    "pref-notify-background",
                    "Only while Flexdrum is in the background",
                    s.background_only,
                    |s| s.notify.background_only = !s.notify.background_only,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Sound",
                Self::pref_check(
                    "pref-notify-sound",
                    "Play the notification sound",
                    s.sound,
                    |s| s.notify.sound = !s.notify.sound,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "When a batch ends",
                Self::pref_check(
                    "pref-finish-sound",
                    "Play a sound",
                    s.finish_sound,
                    |s| s.notify.finish_sound = !s.notify.finish_sound,
                    cx,
                ),
                Some(Self::note(
                    "Plays even with the batch notification off, and takes the place of the \
                     notification's own sound. FlexColor has no such sound.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Dock icon",
                Self::pref_check(
                    "pref-notify-badge",
                    "Show the number of failed jobs",
                    s.badge,
                    |s| s.notify.badge = !s.notify.badge,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group("Privacy", cx))
            .child(Self::pref_row(
                "Sent off this Mac",
                div()
                    .text_role(TextRole::Body, cx)
                    .child("Nothing"),
                Some(Self::note(
                    "Notifications stay on this Mac. A phone or webhook option is not available yet.",
                    cx,
                )),
                cx,
            ));
        if let Some(p) = self.notification_problem() {
            pane = pane
                .child(Self::pref_group("Status", cx))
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
                tool_button("pref-stall-less", IconName::Minus, "Shorter")
                    .disabled(minutes <= STALL_MINUTES.0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_stall(-1, cx))),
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
                "pref-stall-more",
                tool_button("pref-stall-more", IconName::Plus, "Longer")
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
