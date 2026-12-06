//! The batch (what Scan would scan) and the scan queue.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Sizable, StyledExt};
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

    /// The drawer under the viewer: the batch beside the queue.
    pub(in crate::workspace) fn drawer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let col = |id: &'static str| {
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .h_full()
                .px_3()
                .pb_2()
                .overflow_y_scroll()
        };
        let batch = self.batch_section(col("drawer-batch"), cx);
        let queue = self.queue_section(col("drawer-queue"), cx);
        let empty = !self.is_preview_selected() && self.queue.is_empty();
        tid(
            "drawer",
            div()
                .h_flex()
                .items_start()
                .h(px(180.))
                .flex_shrink_0()
                .rounded(cx.theme().radius_lg)
                .overflow_hidden()
                .bg(p.panel)
                .map(|d| {
                    if empty {
                        d.items_center().justify_center().text_xs().text_color(p.muted).child(
                            "Nothing to scan yet: preview, then the batch and the queue show here.",
                        )
                    } else {
                        d.child(batch).child(queue)
                    }
                }),
        )
        .into_any_element()
    }

    pub(in crate::workspace) fn toggle_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer_open = !self.drawer_open;
        cx.notify();
    }

    /// "Batch 2 · Queue 1 to go" in the status bar; opens and closes the drawer.
    pub(in crate::workspace) fn drawer_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let jobs = if self.is_preview_selected() {
            self.jobs().len()
        } else {
            0
        };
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
        let queue = if active > 0 {
            format!("Queue {active} to go")
        } else {
            format!("Queue {}", self.queue.len())
        };
        tid(
            "drawer-toggle",
            div()
                .id("drawer-toggle")
                .flex_shrink_0()
                .h_flex()
                .gap_1()
                .px_1p5()
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(if active > 0 { p.fg } else { p.muted })
                .hover(|d| d.bg(p.hover))
                .child(icon(IconName::ListOrdered).xsmall())
                .child(format!("Batch {jobs} \u{b7} {queue}"))
                .child(
                    icon(if self.drawer_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronUp
                    })
                    .xsmall(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_drawer(cx))),
        )
        .into_any_element()
    }
}
