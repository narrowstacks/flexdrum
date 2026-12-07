//! The batch and the scan queue: one list in a popover over the status bar's queue chip.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::panels::{GAP, inspector_reach};
use super::scan_progress::JobPhase;
use super::testid::tid;
use super::{JobState, QueueItem, Workspace};
use crate::batch::{self, OutputFormat, PlannedJob};
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::tone::row_muted;
use crate::widgets::{
    ButtonKind, ButtonSize, SelectionExt, button, float, popover_surface, tool_button,
};

/// Width of the queue popover.
const POPOVER_W: Pixels = px(420.);
/// Height of the status bar and of the filmstrip card (see `regions`), and the gutter.
const STATUS_H: Pixels = px(24.);
const STRIP_H: Pixels = px(128.);
/// Width of the right column (inspector and scan footer).
/// How long the popover stays open on its own when a scan starts.
const AUTO_OPEN: Duration = Duration::from_secs(4);

/// "3200 dpi · 5518 x 5304 px · 176 MB · 3 min", or why the job can't be planned.
pub(in crate::workspace) fn job_line(job: &PlannedJob, out: OutputFormat) -> String {
    let Ok(plan) = &job.plan else {
        return job.detail();
    };
    let mut line = format!("{:.0} dpi", plan.dpi);
    if let Some(e) = job.estimate(out) {
        line += &format!(
            " \u{b7} {} x {} px \u{b7} {} \u{b7} {}",
            e.output.0,
            e.output.1,
            batch::format_bytes(e.bytes_3f),
            batch::format_duration(e.job_s)
        );
    }
    line
}

/// The popover's groups.
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Running,
    Queued,
    Done,
}

impl Workspace {
    /// The popover group of a queued job, from its `job_phase` (a removed job counts as done).
    fn phase(&self, q: &QueueItem) -> Phase {
        match self.job_phase(q.id) {
            Some(JobPhase::Queued) => Phase::Queued,
            Some(JobPhase::Scanning(_) | JobPhase::Saving) => Phase::Running,
            _ => Phase::Done,
        }
    }

    /// One running job's own progress, 0..1: full while it saves.
    fn job_fraction_shown(&self, q: &QueueItem) -> Option<f32> {
        match self.job_phase(q.id)? {
            JobPhase::Scanning(f) => Some(f),
            JobPhase::Saving => Some(1.0),
            _ => None,
        }
    }

    /// Queued, running and unfinished jobs.
    fn active_jobs(&self) -> usize {
        self.queue
            .iter()
            .filter(|q| self.phase(q) != Phase::Done)
            .count()
    }

    /// The popover: running, queued, ready-to-scan and finished jobs, one line each.
    pub(in crate::workspace) fn drawer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let tnum = FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
        let ready: Vec<PlannedJob> = if self.is_preview_selected() && !self.busy {
            self.jobs()
        } else {
            Vec::new()
        };
        let finished = self.queue.iter().any(|q| self.phase(q) == Phase::Done);
        let header = div()
            .h_flex()
            .gap_2()
            .px_3()
            .py_2()
            .text_role(TextRole::Caption, cx)
            .numeric()
            .child(div().flex_1().font_semibold().child({
                let n = |ph| self.queue.iter().filter(|q| self.phase(q) == ph).count();
                let parts: Vec<String> = [
                    (n(Phase::Running), "running"),
                    (n(Phase::Queued), "queued"),
                    (ready.len(), "ready"),
                    (n(Phase::Done), "done"),
                ]
                .into_iter()
                .filter(|(c, _)| *c > 0)
                .map(|(c, w)| format!("{c} {w}"))
                .collect();
                parts.join(" \u{b7} ")
            }))
            .when(finished, |d| {
                d.child(tid(
                    "queue-clear",
                    button("queue-clear", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .label("Clear finished")
                        .on_click(cx.listener(|this, _, _, cx| this.clear_finished_jobs(cx))),
                ))
            });
        let group = |title: &str| {
            div()
                .px_3()
                .pt_2()
                .pb_0p5()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(title.to_string())
        };
        // The job a notification opened.
        let focus_key: Option<SharedString> =
            self.notify.focus_job.map(|j| format!("job-{j}").into());
        let row = |key: SharedString, ic: IconName, color: Hsla, name: String, line: String| {
            let focused = focus_key.as_ref() == Some(&key);
            div()
                .when(focused, |d| d.selected_row(true, cx))
                .id(key.clone())
                .group(key)
                .h_flex()
                .gap_2()
                .px_3()
                .h(px(24.))
                .text_role(TextRole::Caption, cx)
                .numeric()
                .hover(|d| d.bg(p.hover))
                .child(icon(ic).xsmall().text_color(color))
                .child(div().w(px(96.)).flex_shrink_0().truncate().child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(row_muted(&p))
                        .font_features(tnum.clone())
                        .child(line),
                )
        };
        let mut list = div()
            .id("queue-list")
            .v_flex()
            .flex_shrink(1.)
            .min_h_0()
            .pb_2()
            .overflow_y_scroll();
        for (ph, title) in [(Phase::Running, "Running"), (Phase::Queued, "Queued")] {
            let items: Vec<&QueueItem> =
                self.queue.iter().filter(|q| self.phase(q) == ph).collect();
            if items.is_empty() {
                continue;
            }
            list = list.child(group(title));
            for q in items {
                let id = q.id;
                let key: SharedString = format!("job-{id}").into();
                let (ic, color) = match ph {
                    Phase::Running => (IconName::LoaderCircle, p.accent),
                    _ => (IconName::Clock, p.muted),
                };
                let mut r = row(key.clone(), ic, color, q.name.clone(), q.line.clone());
                if ph == Phase::Running
                    && let Some(f) = self.job_fraction_shown(q)
                {
                    r = r.child(
                        div()
                            .w(px(48.))
                            .h(px(4.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(p.raised)
                            .child(div().h_full().rounded_full().bg(p.accent).w(px(48. * f))),
                    );
                }
                if ph == Phase::Queued {
                    r = r.child(
                        div()
                            .opacity(0.)
                            .group_hover(key, |s| s.opacity(1.))
                            .child(tid(
                                format_args!("job-remove-{id}"),
                                tool_button(
                                    ("job-remove", id as usize),
                                    IconName::X,
                                    "Remove from queue",
                                )
                                .xsmall()
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.remove_job(id, cx)),
                                ),
                            )),
                    );
                }
                list = list.child(r);
            }
        }
        if !ready.is_empty() {
            list = list.child(group("Ready to scan"));
            let out = self.output_format();
            for (n, job) in ready.iter().enumerate() {
                let warn = job.plan.is_err() || job.note.is_some();
                list = list.child(row(
                    format!("ready-{n}").into(),
                    IconName::ScanLine,
                    if warn { p.warn } else { p.muted },
                    job.name.clone(),
                    job_line(job, out),
                ));
            }
        }
        let done: Vec<&QueueItem> = self
            .queue
            .iter()
            .filter(|q| self.phase(q) == Phase::Done)
            .collect();
        if !done.is_empty() {
            list = list.child(group("Done"));
            for q in done.into_iter().rev() {
                let id = q.id;
                let key: SharedString = format!("job-{id}").into();
                let (ic, color, line) = match &q.state {
                    JobState::Done(_) => match &q.focus_warning {
                        Some(w) => (IconName::TriangleAlert, p.warn, format!("{w} · {}", q.line)),
                        None => (IconName::CircleCheck, p.ok, q.line.clone()),
                    },
                    JobState::Failed(e) => (IconName::CircleX, p.danger, e.clone()),
                    JobState::Canceled => (IconName::CircleX, p.muted, "canceled".into()),
                    _ => (IconName::CircleX, p.muted, "removed".into()),
                };
                let mut r = row(key.clone(), ic, color, q.name.clone(), line);
                if let JobState::Done(path) = &q.state {
                    let path = path.clone();
                    r = r.child(
                        div()
                            .opacity(0.)
                            .group_hover(key, |s| s.opacity(1.))
                            .child(tid(
                                format_args!("job-reveal-{id}"),
                                tool_button(
                                    ("job-reveal", id as usize),
                                    IconName::FolderOpen,
                                    "Show file",
                                )
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                            )),
                    );
                }
                list = list.child(r);
            }
        }
        let empty = self.queue.is_empty() && ready.is_empty();
        let bottom = STATUS_H
            + GAP * 2.
            + if self.settings.show_filmstrip {
                STRIP_H + GAP
            } else {
                px(0.)
            };
        let right = if self.editor.is_none() {
            inspector_reach(&p) + GAP
        } else {
            GAP * 2.
        };
        // Half the window, and never above the viewer's top (under the 34 px toolbar).
        let max_h = (window.viewport_size().height * 0.5)
            .min(window.viewport_size().height - bottom - px(34.) - GAP * 2.);
        let card = tid(
            "drawer",
            popover_surface(cx)
                .v_flex()
                .w(POPOVER_W)
                .max_h(max_h)
                .occlude()
                .map(|d| {
                    if empty {
                        d.child(div().p_3().text_role(TextRole::Caption, cx).text_color(p.muted).child(
                            "Nothing to scan yet: preview, then the batch and the queue show here.",
                        ))
                    } else {
                        d.child(header).child(list)
                    }
                }),
        );
        // In the viewer's bottom right corner: clear of the scan footer and the filmstrip.
        float(div().absolute().bottom(bottom).right(right).child(card))
    }

    pub(in crate::workspace) fn toggle_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer_open = !self.drawer_open;
        self.drawer_auto = false;
        self.notify.focus_job = None;
        cx.notify();
    }

    /// Opens the popover for a moment when a scan starts, unless the user opened it.
    pub(in crate::workspace) fn peek_drawer(&mut self, cx: &mut Context<Self>) {
        if self.drawer_open {
            return;
        }
        self.drawer_open = true;
        self.drawer_auto = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTO_OPEN).await;
            let _ = this.update(cx, |this, cx| {
                if this.drawer_auto {
                    this.drawer_open = false;
                    this.drawer_auto = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// "Batch 2 · Queue 1 to go" in the status bar; opens and closes the popover.
    pub(in crate::workspace) fn drawer_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let jobs = if self.is_preview_selected() {
            self.jobs().len()
        } else {
            0
        };
        let active = self.active_jobs();
        let run = self.batch_progress();
        // While a batch runs the chip says which job, not what the next batch would be; the
        // percentage is on the Scan button.
        let label = match run {
            Some(b) if b.total > 1 => format!("Scanning {}/{}", b.index, b.total),
            Some(_) => "Scanning".to_string(),
            None if active > 0 => format!("Batch {jobs} \u{b7} Queue {active} to go"),
            None => format!("Batch {jobs} \u{b7} Queue {}", self.queue.len()),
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
                .when(self.drawer_open, |d| d.bg(p.raised))
                .hover(|d| d.bg(p.hover))
                .child(match run {
                    Some(_) => icon(IconName::LoaderCircle).xsmall().text_color(p.accent),
                    None => icon(IconName::ListOrdered).xsmall(),
                })
                .child(label)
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
