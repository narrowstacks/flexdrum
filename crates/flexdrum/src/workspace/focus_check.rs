//! Check focus: sweep the focus for a crop without scanning it, and show how sharp each lens
//! position was in a popover under the Scan section's button (`flextight::focus`).

use flextight::focus::Sweep;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use crate::batch;
use crate::icons::IconName;
use crate::session::Command;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::popover::{float, popover_surface};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, tool_button};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

/// Bars in the popover's chart.
const BARS: usize = 80;
/// Height of the chart, points.
const CHART_H: f32 = 64.;

/// A focus check under way or done, for crop `crop` (0-based) of the target preview.
pub(super) enum FocusCheck {
    Running { crop: usize },
    Done { crop: usize, sweep: Sweep },
    Failed(String),
}

/// The sweep's scores as `n` bars from the nearest lens position to the farthest (left to
/// right: steps below the planned focus to steps above), each the highest score of its lines,
/// scaled so the sharpest is 1.
pub(super) fn chart(sweep: &Sweep, n: usize) -> Vec<f32> {
    let lines = sweep.scores.len();
    if lines == 0 || n == 0 {
        return Vec::new();
    }
    // Line 0 is the farthest past the planned focus: reverse so offsets rise left to right.
    let rising: Vec<f64> = sweep.scores.iter().rev().copied().collect();
    let n = n.min(lines);
    let bars: Vec<f64> = (0..n)
        .map(|b| {
            let (lo, hi) = (b * lines / n, ((b + 1) * lines / n).max(b * lines / n + 1));
            rising[lo..hi].iter().copied().fold(0.0, f64::max)
        })
        .collect();
    let top = bars.iter().copied().fold(0.0, f64::max);
    bars.iter()
        .map(|&v| if top > 0.0 { (v / top) as f32 } else { 0.0 })
        .collect()
}

/// What the check found, in a sentence.
pub(super) fn summary(sweep: &Sweep) -> String {
    match sweep.offset {
        None if sweep.scores.is_empty() => {
            "The crop is too narrow to check; it scans at the planned focus.".into()
        }
        None => "No clear peak: the line checked has too little detail, or the sharpest \
                 position is outside the sweep. Autofocus would keep the planned focus."
            .into(),
        Some(by) if by.abs() <= flextight::focus::STEP => {
            "Sharpest at the planned focus: nothing to correct.".into()
        }
        Some(by) => format!(
            "Sharpest {} steps {} the planned focus. Autofocus moves the lens there.",
            by.abs(),
            if by > 0 { "above" } else { "below" }
        ),
    }
}

impl Workspace {
    /// The crop a focus check looks at: the selected one, else the first.
    fn focus_check_crop(&self, jobs: usize) -> usize {
        self.crop_sel.filter(|&i| i < jobs).unwrap_or(0)
    }

    pub(super) fn can_check_focus(&self) -> bool {
        self.can_scan() && self.target_preview().is_some()
    }

    /// Sweeps the focus for the selected crop (or the first, or the whole frame) on its most
    /// detailed preview line, as its scan would with autofocus on.
    pub(super) fn check_focus(&mut self, cx: &mut Context<Self>) {
        if !self.can_check_focus() {
            return;
        }
        let mut jobs = self.jobs();
        if jobs.is_empty() {
            return;
        }
        let crop = self.focus_check_crop(jobs.len());
        let job = &mut jobs[crop..=crop];
        batch::autofocus_jobs(job, self.focus_preview());
        self.session
            .send(Command::CheckFocus(job[0].request.clone()));
        self.busy = true;
        self.focus_check = Some(FocusCheck::Running { crop });
        self.status = format!("Checking the focus of crop {}...", crop + 1);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// The session's answer to [`Command::CheckFocus`].
    pub(super) fn focus_checked(&mut self, sweep: Sweep) {
        let crop = match self.focus_check {
            Some(FocusCheck::Running { crop }) => crop,
            _ => 0,
        };
        self.status = format!("Crop {}: {}", crop + 1, summary(&sweep));
        self.focus_check = Some(FocusCheck::Done { crop, sweep });
    }

    /// The Scan section's Check focus button, with its popover when open.
    pub(super) fn check_focus_button(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .child(tid(
                "check-focus",
                button("check-focus", ButtonKind::Ghost, ButtonSize::Small, cx)
                    .icon(icon(IconName::Aperture))
                    .label("Check focus")
                    .tooltip("Sweep the focus on the selected crop without scanning it")
                    .unavailable(!self.can_check_focus())
                    .on_click(cx.listener(|this, _, _, cx| this.check_focus(cx))),
            ))
            .children(self.focus_check.as_ref().map(|c| self.focus_popover(c, cx)))
            .into_any_element()
    }

    fn focus_popover(&self, check: &FocusCheck, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let title = match check {
            FocusCheck::Running { crop } | FocusCheck::Done { crop, .. } => {
                format!("Focus of crop {}", crop + 1)
            }
            FocusCheck::Failed(_) => "Focus check".into(),
        };
        let head = div()
            .h_flex()
            .justify_between()
            .text_role(TextRole::Label, cx)
            .child(title)
            .child(tid(
                "focus-check-close",
                tool_button("focus-check-close", IconName::X, "Close")
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.focus_check = None;
                        cx.notify();
                    })),
            ));
        let body = match check {
            FocusCheck::Running { .. } => div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child("Calibrating and sweeping the lens..."),
            FocusCheck::Failed(e) => div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.warn)
                .child(e.clone()),
            FocusCheck::Done { sweep, .. } => {
                let bars = chart(sweep, BARS);
                let peak = bars.iter().position(|&b| b >= 1.0);
                let mut plot = div()
                    .id("focus-chart")
                    .h(px(CHART_H))
                    .w_full()
                    .h_flex()
                    .items_end()
                    .gap(px(1.));
                for (i, b) in bars.iter().enumerate() {
                    let found = sweep.offset.is_some() && Some(i) == peak;
                    plot = plot.child(div().flex_1().h(px((CHART_H * b).max(1.))).bg(if found {
                        p.accent
                    } else {
                        p.muted.opacity(0.5)
                    }));
                }
                let half = sweep.range / 2;
                div()
                    .v_flex()
                    .gap_1()
                    .child(plot)
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(format!("-{half}"))
                            .child("planned focus")
                            .child(format!("+{half} steps")),
                    )
                    .child(div().text_role(TextRole::Caption, cx).child(summary(sweep)))
            }
        };
        let card = popover_surface(cx)
            .id("focus-check-popover")
            .w(px(280.))
            .p_2()
            .v_flex()
            .gap_1p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(body)
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(icon(IconName::Info).xsmall())
                    .child("Not yet checked on a real 848."),
            );
        float(
            div()
                .absolute()
                .top(px(28.))
                .left_0()
                .child(anchored().snap_to_window_with_margin(px(8.)).child(card)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Sweep, chart, summary};

    fn sweep(peak_line: usize, offset: Option<i32>) -> Sweep {
        Sweep {
            scores: (0..400)
                .map(|i| 1.0 / (1.0 + ((i as f64 - peak_line as f64) / 10.0).powi(2)))
                .collect(),
            offset,
            range: 20000,
        }
    }

    #[test]
    fn the_chart_runs_from_below_to_above_the_planned_focus() {
        // Line 40 is 8000 steps above the planned focus: near the right end.
        let bars = chart(&sweep(40, Some(8000)), 80);
        assert_eq!(bars.len(), 80);
        let peak = bars.iter().position(|&b| b == 1.0).unwrap();
        assert_eq!(peak, 71);
        assert!(bars.iter().all(|b| (0.0..=1.0).contains(b)));
        assert_eq!(chart(&Sweep::default(), 80), Vec::<f32>::new());
        // Fewer lines than bars: one bar a line.
        let short = Sweep {
            scores: vec![1.0, 2.0, 4.0],
            offset: None,
            range: 150,
        };
        assert_eq!(chart(&short, 80), vec![1.0, 0.5, 0.25]);
    }

    #[test]
    fn the_summary_says_where_and_which_way() {
        assert!(summary(&sweep(40, Some(8000))).starts_with("Sharpest 8000 steps above"));
        assert!(summary(&sweep(300, Some(-5000))).starts_with("Sharpest 5000 steps below"));
        assert!(summary(&sweep(200, Some(25))).starts_with("Sharpest at the planned focus"));
        assert!(summary(&sweep(200, None)).starts_with("No clear peak"));
        assert!(summary(&Sweep::default()).contains("too narrow"));
    }
}
