//! The footer under the inspector: Preview and Scan, always in the same place.

use gpui_kit::component::StyledExt;
use gpui_kit::component::button::Button;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::batch;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{
    ButtonKind, ButtonSize, Glow, ScanGlow, ScanSpinner, Unavailable, button, density,
};
use crate::workspace::Workspace;
use crate::workspace::shortcuts;
use crate::workspace::testid::tid;

impl Workspace {
    /// Preview and Scan side by side, with what a scan makes under them. While a scan runs,
    /// Cancel takes Preview's place. With the inspector hidden, the column is narrow: Preview
    /// (or Cancel) sits above Scan, and the caption wraps.
    pub(in crate::workspace) fn scan_footer(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let stacked = !self.settings.show_right;
        let can_scan = self.can_scan();
        // Preview and Cancel may shrink below their text (min_w_0) so they never push Scan;
        // Scan's own width is fixed by its widest label (see `scan_button_content`).
        // Stacked, each button takes the column's width.
        let big = |b: Button| {
            if stacked {
                b.w_full()
            } else {
                b.flex_1().min_w_0()
            }
        };
        let left = if self.busy {
            tid(
                "cancel",
                big(button("cancel", ButtonKind::Danger, ButtonSize::Large, cx)
                    .icon(icon(IconName::X))
                    .label(crate::t!("footer-cancel"))
                    .tooltip(crate::t!("footer-cancel-tooltip"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session.cancel();
                        this.status = crate::t!("status-canceling");
                        cx.notify();
                    }))),
            )
        } else {
            tid(
                "preview",
                big(
                    button("preview", ButtonKind::Secondary, ButtonSize::Large, cx)
                        .icon(icon(IconName::Eye))
                        .label(crate::t!("footer-preview"))
                        .tooltip(shortcuts::with_hint(
                            &crate::t!("footer-preview"),
                            "Preview",
                            cx,
                        ))
                        .unavailable(!can_scan)
                        .on_click(cx.listener(|this, _, _, cx| this.start_preview(cx))),
                ),
            )
        };
        let progress = self.batch_progress(cx);
        let running = progress.is_some();
        let usable = can_scan || running;
        // While scanning, the button's spinner is a view of its own, turned by the progress (a
        // step draws only itself); the button's own would draw the whole workspace every frame.
        let spinner = self.scan_spinner.clone().zip(progress).map(|(s, b)| {
            s.update(cx, |s, cx| s.set(b.fraction, cx));
            ScanSpinner::slot(s)
        });
        let scan = tid(
            "scan",
            button("scan", ButtonKind::Primary, ButtonSize::Large, cx)
                .w_full()
                .map(|b| match spinner {
                    Some(s) => b.icon(s),
                    None => b.icon(icon(IconName::ScanLine)),
                })
                .child(self.scan_button_content(cx))
                .tooltip(shortcuts::with_hint(&crate::t!("footer-scan"), "Scan", cx))
                .loading(running)
                .unavailable(!usable)
                .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
        );
        // The ring under the button while a batch scans (a view of its own, so its pulse draws
        // only itself).
        let glow = self.scan_glow_kind(cx);
        let cycles = self.settings.performance.pulse_cycles();
        let glow_view = self.scan_glow.clone().map(|g| {
            g.update(cx, |g, cx| g.set(glow, cycles, cx));
            g.cached(ScanGlow::layout())
        });
        let scan = div()
            .relative()
            .map(|d| if stacked { d.w_full() } else { d.flex_1() })
            .children(glow_view)
            .child(scan);
        let buttons = if stacked {
            div().v_flex()
        } else {
            div().h_flex()
        };
        let caption = div()
            .text_role(TextRole::Caption, cx)
            .numeric()
            .text_color(p.muted)
            .map(|d| {
                if stacked {
                    d.line_clamp(2)
                } else {
                    d.truncate()
                }
            })
            .child(self.scan_footer_caption(cx));
        div()
            .v_flex()
            .gap_1p5()
            .p_3()
            .child(buttons.gap(px(density(cx).gap)).child(left).child(scan))
            .child(tid("scan-caption", caption))
    }

    /// How the Scan button glows: a ring that breathes while a batch scans, else none.
    pub(in crate::workspace) fn scan_glow_kind(&self, cx: &App) -> Glow {
        if self.scan_running(cx) {
            Glow::Pulse
        } else {
            Glow::Off
        }
    }

    /// "Scan 2 crops", or "Scan frame" with no crops (the caption names the frame). "Again"
    /// when every one of them is already scanned with these settings.
    pub(in crate::workspace) fn footer_scan_label(&self) -> String {
        let mut crops = self
            .target_preview()
            .map_or(0, |i| self.docs[i].crops().len());
        // No Done job, no planning: the usual case costs nothing. After a batch, the count is
        // the crops Scan still has to scan (issue 736).
        // Crops picked with Shift-click: Scan scans those (issue 787).
        let picked = self.picked_crops().len();
        if picked > 0 {
            crops = picked;
        }
        let again = picked == 0 && self.queue_has_done() && {
            let jobs = self.jobs();
            let again = self.scan_is_again(&jobs);
            if crops > 0 && !again {
                crops = self.to_scan(jobs).len();
            }
            again
        };
        match (crops, again) {
            (0, false) => crate::t!("footer-scan-frame"),
            (0, true) => crate::t!("footer-scan-frame-again"),
            (n, false) => crate::t!("scan-crops", count = n),
            (n, true) => crate::t!("scan-crops-again", count = n),
        }
    }

    /// Under the buttons: how far the running batch is ("1/2 · under 1 min left"), or what a
    /// scan makes ("60x60 / 60x45 · 3200 dpi · 689 MB").
    pub(in crate::workspace) fn scan_footer_caption(&self, cx: &App) -> String {
        if let Some(run) = self.batch_progress(cx) {
            return run.caption();
        }
        if !self.scan_settings_known() {
            return crate::t!("footer-no-scanner");
        }
        let all = self.jobs();
        if self.scan_is_again(&all) {
            return crate::t!("footer-scanned-already", count = all.len());
        }
        let jobs: Vec<_> = self.to_scan(all).into_iter().map(|(_, j)| j).collect();
        let total = batch::estimate_batch(&jobs, self.output_format());
        if total.jobs == 0 {
            return self.frame.name.to_string();
        }
        let dpi = jobs
            .iter()
            .filter_map(|j| j.plan.as_ref().ok().map(|p| p.dpi))
            .fold(0.0, f32::max);
        super::scan::break_at_separators(&crate::t!(
            "footer-scan-caption",
            frame = self.frame.name,
            dpi = dpi.round(),
            size = batch::format_bytes(total.bytes_3f)
        ))
    }
}
