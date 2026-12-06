//! The footer under the inspector: Preview and Scan, always in the same place.

use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use crate::batch;
use crate::icons::IconName;
use crate::theme::{icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, density};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

impl Workspace {
    /// Preview and Scan side by side, with what a scan makes under them. While a scan runs,
    /// Cancel takes Preview's place.
    pub(in crate::workspace) fn scan_footer(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let can_scan = self.can_scan();
        let big = |b: Button| b.flex_1();
        let left = if self.busy {
            tid(
                "cancel",
                big(button("cancel", ButtonKind::Danger, ButtonSize::Large)
                    .icon(icon(IconName::X))
                    .label("Cancel")
                    .tooltip("Cancel (Esc)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session.cancel();
                        this.status = "Canceling...".into();
                        cx.notify();
                    }))),
            )
        } else {
            tid(
                "preview",
                big(button("preview", ButtonKind::Secondary, ButtonSize::Large)
                    .icon(icon(IconName::Eye))
                    .label("Preview")
                    .tooltip("Preview (Cmd/Ctrl P)")
                    .disabled(!can_scan)
                    .on_click(cx.listener(|this, _, _, cx| this.start_preview(cx)))),
            )
        };
        let scan = tid(
            "scan",
            big(button("scan", ButtonKind::Primary, ButtonSize::Large)
                .icon(icon(IconName::ScanLine))
                .child(self.scan_button_content())
                .tooltip("Scan (Cmd/Ctrl R)")
                .loading(self.scan_running())
                .disabled(!can_scan && !self.scan_running())
                .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx)))),
        );
        div()
            .v_flex()
            .gap_1p5()
            .p_3()
            .bg(p.panel)
            .child(
                div()
                    .h_flex()
                    .gap(px(density(cx).gap))
                    .child(left)
                    .child(scan),
            )
            .child(tid(
                "scan-caption",
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .truncate()
                    .child(self.scan_footer_caption()),
            ))
    }

    /// "Scan 2 crops", or "Scan frame" with no crops (the caption names the frame).
    pub(in crate::workspace) fn footer_scan_label(&self) -> String {
        let crops = self
            .target_preview()
            .map_or(0, |i| self.docs[i].crops().len());
        match crops {
            0 => "Scan frame".to_string(),
            1 => "Scan 1 crop".to_string(),
            n => format!("Scan {n} crops"),
        }
    }

    /// Under the buttons: how far the running batch is ("1/2 · under 1 min left"), or what a
    /// scan makes ("60x60 / 60x45 · 3200 dpi · 689 MB").
    pub(in crate::workspace) fn scan_footer_caption(&self) -> String {
        if let Some(run) = self.batch_progress() {
            return run.caption();
        }
        let jobs = self.jobs();
        let total = batch::estimate_batch(&jobs, self.output_format());
        if total.jobs == 0 {
            return self.frame.name.to_string();
        }
        let dpi = jobs
            .iter()
            .filter_map(|j| j.plan.as_ref().ok().map(|p| p.dpi))
            .fold(0.0, f32::max);
        format!(
            "{} \u{b7} {dpi:.0} dpi \u{b7} {}",
            self.frame.name,
            batch::format_bytes(total.bytes_3f)
        )
    }
}
