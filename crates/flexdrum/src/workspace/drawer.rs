//! The batch (what Scan would scan) and the scan queue.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{JobState, Workspace};
use crate::icons::IconName;
use crate::theme::{badge, icon, palette, tool_button};

impl Workspace {
    /// What the Scan button would scan, job by job.
    pub(in crate::workspace) fn batch_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        if self.is_preview_selected() {
            let jobs = self.jobs();
            let title = "Batch";
            let (head, open) = self.header(
                title,
                IconName::ListOrdered,
                Some(
                    badge(format!("{}", jobs.len()), p.raised, p.muted)
                        .mb_1p5()
                        .into_any_element(),
                ),
                cx,
            );
            panel = panel.child(head);
            if open {
                let out = self.output_format();
                for job in jobs {
                    let line = job.detail();
                    let est = job.estimate(out);
                    let name = job.name;
                    panel = panel.child(
                        div()
                            .v_flex()
                            .py_0p5()
                            .child(div().text_xs().child(name))
                            .child(div().text_xs().text_color(p.muted).child(line))
                            .when_some(est, |d, e| {
                                d.child(div().text_xs().text_color(p.muted).child(e.size_line(out)))
                                    .child(div().text_xs().text_color(p.muted).child(e.time_line()))
                                    .children(e.warnings.iter().map(|w| {
                                        div().text_xs().text_color(p.warn).child(w.text())
                                    }))
                            }),
                    );
                }
            }
        }
        panel
    }

    /// Scans queued, running and done.
    pub(in crate::workspace) fn queue_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        if !self.queue.is_empty() {
            let active = self
                .queue
                .iter()
                .filter(|q| {
                    matches!(
                        q.state,
                        JobState::Waiting | JobState::Scanning | JobState::Saving
                    )
                })
                .count();
            let clear = Button::new("queue-clear")
                .xsmall()
                .ghost()
                .label("Clear finished")
                .on_click(cx.listener(|this, _, _, cx| this.clear_finished_jobs(cx)));
            let (head, open) = self.header(
                "Queue",
                IconName::Clock,
                Some(tid("queue-clear", clear).into_any_element()),
                cx,
            );
            panel = panel.child(head);
            if open {
                if active > 0 {
                    panel = panel.child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .pb_1()
                            .child(format!("{active} to go")),
                    );
                }
                for q in &self.queue {
                    let (ic, color, state) = match &q.state {
                        JobState::Waiting => (IconName::Clock, p.muted, "waiting".to_string()),
                        JobState::Scanning => (
                            IconName::LoaderCircle,
                            p.accent,
                            self.progress
                                .as_ref()
                                .map(|(f, m)| format!("{m} ({:.0}% of batch)", f * 100.0))
                                .unwrap_or("scanning".into()),
                        ),
                        JobState::Saving => (IconName::Save, p.accent, "saving".into()),
                        JobState::Done(_) => (IconName::CircleCheck, p.ok, "saved".into()),
                        JobState::Failed(e) => (IconName::CircleX, p.danger, e.clone()),
                        JobState::Canceled => (IconName::CircleX, p.muted, "canceled".into()),
                        JobState::Removed => (IconName::CircleX, p.muted, "removed".into()),
                    };
                    let id = q.id;
                    let action: Option<AnyElement> = match &q.state {
                        JobState::Waiting => Some(
                            tool_button(
                                ("job-remove", id as usize),
                                IconName::X,
                                "Remove from queue",
                            )
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_job(id, cx)))
                            .into_any_element(),
                        ),
                        JobState::Done(path) => {
                            let path = path.clone();
                            Some(
                                tool_button(
                                    ("job-reveal", id as usize),
                                    IconName::FolderOpen,
                                    "Show file",
                                )
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path)))
                                .into_any_element(),
                            )
                        }
                        _ => None,
                    };
                    panel = panel.child(
                        div()
                            .h_flex()
                            .gap_1p5()
                            .py_0p5()
                            .child(icon(ic).xsmall().text_color(color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .child(format!("{}. {}", q.id, q.name)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(p.muted)
                                            .child(format!("{}  {}", state, q.detail)),
                                    ),
                            )
                            .children(action),
                    );
                }
            }
        }
        panel
    }
}
