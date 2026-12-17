//! The job pill at the right of the toolbar (issue 684): what the scanner does, in every mode,
//! so a scan that runs while the user is in Library or Edit stays in view. A click goes to Scan.
//!
//! It is a readout region of its own (`regions::Part::JobPill`): a progress report draws it,
//! not the panels.

use gpui_kit::component::StyledExt;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::help_panel::help_id;
use super::testid::tid;
use super::{JobState, Mode, Workspace};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};

/// What the pill says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Pill {
    /// A preview runs (0..1 when the scanner reports how far).
    Previewing(Option<f32>),
    /// A batch runs: the job scanning now (from 1), of how many, and the batch's 0..1.
    Scanning {
        index: usize,
        total: usize,
        fraction: f32,
    },
    /// Jobs of the queue that failed.
    Failed(usize),
}

/// The pill for a scanner that is (`busy`) or is not working, the running batch (index, total,
/// 0..1) if any, its latest report's fraction, and the failed jobs in the queue. None: no pill.
pub(super) fn pill(
    busy: bool,
    batch: Option<(usize, usize, f32)>,
    report: Option<f32>,
    failed: usize,
) -> Option<Pill> {
    if let Some((index, total, fraction)) = batch {
        return Some(Pill::Scanning {
            index,
            total,
            fraction,
        });
    }
    if busy {
        return Some(Pill::Previewing(report));
    }
    (failed > 0).then_some(Pill::Failed(failed))
}

impl Pill {
    fn text(self) -> String {
        match self {
            Pill::Previewing(_) => t!("job-pill-previewing"),
            Pill::Scanning { index, total, .. } => {
                t!("job-pill-scanning", index = index, total = total)
            }
            Pill::Failed(n) => t!("job-pill-failed", count = n),
        }
    }

    fn fraction(self) -> Option<f32> {
        match self {
            Pill::Previewing(f) => f,
            Pill::Scanning { fraction, .. } => Some(fraction),
            Pill::Failed(_) => None,
        }
    }
}

impl Workspace {
    /// The pill's state now.
    pub(super) fn job_pill_state(&self, cx: &App) -> Option<Pill> {
        let failed = self
            .queue
            .iter()
            .filter(|q| matches!(q.state, JobState::Failed(_)))
            .count();
        pill(
            self.busy,
            self.batch_progress(cx)
                .map(|b| (b.index, b.total, b.fraction)),
            self.progress(cx).map(|(f, _)| *f),
            failed,
        )
    }

    /// The pill, or nothing when the scanner is idle and no job failed.
    pub(super) fn job_pill(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = self.job_pill_state(cx) else {
            return div().into_any_element();
        };
        let p = palette(cx);
        let failed = matches!(state, Pill::Failed(_));
        let (border, fg) = if failed {
            (p.danger, p.danger)
        } else {
            (p.accent, p.accent)
        };
        let bar = state.fraction().map(|f| {
            div()
                .relative()
                .w(px(48.))
                .h(px(3.))
                .rounded_full()
                .bg(p.border)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .rounded_full()
                        .bg(p.accent)
                        .w(px(48. * f.clamp(0., 1.))),
                )
        });
        tid(
            "job-pill",
            help_id(
                "job-pill",
                div()
                    .id("job-pill")
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .h(px(24.))
                    .px_2p5()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .bg(p.accent_soft)
                    .text_color(fg)
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .child(state.text())
                    .children(bar)
                    .when(self.mode() != Mode::Scan, |d| {
                        let tip = t!("job-pill-tooltip");
                        d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::Scan, cx))),
            ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Pill, pill};

    #[test]
    fn idle_has_no_pill() {
        assert_eq!(pill(false, None, None, 0), None);
    }

    #[test]
    fn a_batch_wins_over_a_preview_and_failures() {
        assert_eq!(
            pill(true, Some((3, 6, 0.4)), Some(0.4), 1),
            Some(Pill::Scanning {
                index: 3,
                total: 6,
                fraction: 0.4
            })
        );
    }

    #[test]
    fn busy_without_a_batch_is_a_preview() {
        assert_eq!(
            pill(true, None, Some(0.5), 0),
            Some(Pill::Previewing(Some(0.5)))
        );
    }

    #[test]
    fn failed_jobs_show_when_idle() {
        assert_eq!(pill(false, None, None, 2), Some(Pill::Failed(2)));
    }
}
