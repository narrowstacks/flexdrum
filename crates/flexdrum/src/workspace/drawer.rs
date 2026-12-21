//! The batch and the scan queue: one list in a popover over the status bar's queue chip.

use std::time::Duration;

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::batch_export::ExportState;
use super::job_log::{DragGhost, DragJob};
use super::panels::{GAP, HISTORY_W, SCAN_FLOAT_INSET, SCAN_FLOAT_W, inspector_reach};
use super::scan_progress::JobPhase;
use super::testid::tid;
use super::{JobState, QueueItem, Workspace};
use crate::batch::{self, OutputFormat, PlannedJob};
use crate::icons::IconName;
use crate::joblog;
use crate::notify::plain_cause;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::tone::row_muted;
use crate::widgets::{
    ButtonKind, ButtonSize, SelectionExt, Unavailable, button, float, popover_surface, tool_button,
};

/// Width of the queue popover.
const POPOVER_W: Pixels = px(420.);
/// Height of the status bar (the filmstrip card's is `regions::strip_height`), and the gutter.
const STATUS_H: Pixels = px(24.);
/// Width of the right column (inspector and scan footer).
/// How long the popover stays open on its own when a scan starts.
const AUTO_OPEN: Duration = Duration::from_secs(4);

/// "3200 dpi · 5518 x 5304 px · 176 MB · 3 min", or why the job can't be planned. `time`
/// replaces the model's estimate (a measured one, or how long the job took).
pub(in crate::workspace) fn job_line(
    job: &PlannedJob,
    out: OutputFormat,
    time: Option<String>,
) -> String {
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
            time.unwrap_or_else(|| batch::format_duration(e.job_s))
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
    fn phase(&self, q: &QueueItem, cx: &App) -> Phase {
        match self.job_phase(q.id, cx) {
            Some(JobPhase::Queued) => Phase::Queued,
            Some(JobPhase::Scanning(_) | JobPhase::Saving) => Phase::Running,
            _ => Phase::Done,
        }
    }

    /// One running job's own progress, 0..1: full while it saves.
    fn job_fraction_shown(&self, q: &QueueItem, cx: &App) -> Option<f32> {
        match self.job_phase(q.id, cx)? {
            JobPhase::Scanning(f) => Some(f),
            JobPhase::Saving => Some(1.0),
            _ => None,
        }
    }

    /// A saved job's line: the plan, with how long the job really took in place of the model's
    /// estimate.
    pub(super) fn done_line(&self, q: &QueueItem) -> String {
        let took = q.took.map(|s| batch::format_duration(s as f32));
        job_line(&q.job, self.output_format(), took)
    }

    /// The crops Scan would scan that are not scanned yet with these settings: the popover's
    /// Ready group and its count. A crop that a finished job already made is under Done, not
    /// here, so a batch with one failed crop shows that one crop as ready (issue 736).
    pub(super) fn ready_jobs(&self) -> Vec<PlannedJob> {
        if !self.is_preview_selected() || self.busy {
            return Vec::new();
        }
        // When every crop is already scanned, none is ready: they are under Done, and Scan
        // says "again".
        let jobs = self.jobs();
        if self.scan_is_again(&jobs) {
            return Vec::new();
        }
        self.to_scan(jobs).into_iter().map(|(_, j)| j).collect()
    }

    /// Queued, running and unfinished jobs.
    fn active_jobs(&self, cx: &App) -> usize {
        self.queue
            .iter()
            .filter(|q| self.phase(q, cx) != Phase::Done)
            .count()
    }

    /// The popover: running, queued, ready-to-scan and finished jobs, one line each.
    pub(in crate::workspace) fn drawer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let tnum = crate::theme::type_scale::tabular_figures();
        let ready = self.ready_jobs();
        let finished = self.queue.iter().any(|q| self.phase(q, cx) == Phase::Done)
            || self.bx.items.len() > self.exports_active();
        let failed = self.failed_jobs().len();
        let show_tasks = self.tasks.show;
        let show_log = self.joblog.show && !show_tasks;
        let tab = |id: &'static str, label: &str, on: bool, log: bool| {
            tid(
                id,
                button(
                    id,
                    if on {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Ghost
                    },
                    ButtonSize::XSmall,
                    cx,
                )
                .label(label.to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tasks.show = false;
                    this.show_log(log, cx)
                })),
            )
        };
        let tasks_tab = tid(
            "drawer-tab-tasks",
            button(
                "drawer-tab-tasks",
                if show_tasks {
                    ButtonKind::Secondary
                } else {
                    ButtonKind::Ghost
                },
                ButtonSize::XSmall,
                cx,
            )
            .label(t!("drawer-tasks"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.tasks.show = true;
                cx.notify();
            })),
        );
        let tabs = div()
            .h_flex()
            .gap_1()
            .child(tab(
                "drawer-tab-queue",
                &t!("drawer-queue"),
                !show_log && !show_tasks,
                false,
            ))
            .child(tab("drawer-tab-log", &t!("drawer-log"), show_log, true))
            .child(tasks_tab);
        // The Queue tab's own buttons.
        let queue_tab = !show_log && !show_tasks;
        // What the tab holds, on its own line under the tabs, so it is not cut off (issue 736).
        let summary: String = {
            if show_tasks {
                self.tasks_summary(cx)
            } else if show_log {
                t!("drawer-jobs", count = self.joblog.records.len())
            } else {
                let n = |ph| {
                    self.queue
                        .iter()
                        .filter(|q| self.phase(q, cx) == ph)
                        .count()
                };
                // Done and failed apart, so a mixed batch says "1 done · 1 failed" (issue
                // 736); a canceled or removed job is in neither.
                let ended = |want: JobPhase| {
                    self.queue
                        .iter()
                        .filter(|q| self.job_phase(q.id, cx) == Some(want))
                        .count()
                };
                let exports = self.exports_active();
                let parts: Vec<String> = [
                    (n(Phase::Running), "running"),
                    (n(Phase::Queued), "queued"),
                    (ready.len(), "ready"),
                    (ended(JobPhase::Done), "done"),
                    (ended(JobPhase::Failed), "failed"),
                    (exports, "exporting"),
                ]
                .into_iter()
                .filter(|(c, _)| *c > 0)
                .map(|(c, w)| t!("drawer-count", count = c, what = w))
                .collect();
                parts.join(" \u{b7} ")
            }
        };
        let tab_row = div()
            .h_flex()
            .gap_2()
            .px_3()
            .pt_2()
            .pb_1()
            .text_role(TextRole::Caption, cx)
            .numeric()
            .child(tabs)
            .child(div().flex_1())
            .when(queue_tab && failed > 0, |d| {
                d.child(tid(
                    "queue-retry-failed",
                    button(
                        "queue-retry-failed",
                        ButtonKind::Ghost,
                        ButtonSize::XSmall,
                        cx,
                    )
                    .label(t!("drawer-retry-failed", count = failed))
                    .unavailable(!self.can_retry())
                    .on_click(cx.listener(|this, _, _, cx| this.retry_failed(cx))),
                ))
            })
            .when(show_log, |d| {
                d.child(tid(
                    "log-reveal",
                    button("log-reveal", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .label(t!("drawer-show-file"))
                        .unavailable(!joblog::path(&self.output_dir()).exists())
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.reveal_path(&joblog::path(&this.output_dir()))
                        })),
                ))
            })
            .when(queue_tab && finished, |d| {
                d.child(tid(
                    "queue-clear",
                    button("queue-clear", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .label(t!("drawer-clear-finished"))
                        .on_click(cx.listener(|this, _, _, cx| this.clear_finished_jobs(cx))),
                ))
            });
        let header = div()
            .v_flex()
            .child(tab_row)
            .when(!summary.is_empty(), |d| {
                d.child(
                    div()
                        .px_3()
                        .pb_2()
                        .text_role(TextRole::Caption, cx)
                        .numeric()
                        .font_semibold()
                        .child(summary),
                )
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
        for (ph, title) in [
            (Phase::Running, t!("drawer-running")),
            (Phase::Queued, t!("drawer-queued")),
        ] {
            let items: Vec<&QueueItem> = self
                .queue
                .iter()
                .filter(|q| self.phase(q, cx) == ph)
                .collect();
            if items.is_empty() {
                continue;
            }
            list = list.child(group(&title));
            for q in items {
                let id = q.id;
                let key: SharedString = format!("job-{id}").into();
                let (ic, color) = match ph {
                    Phase::Running => (IconName::LoaderCircle, p.accent),
                    _ => (IconName::Clock, p.muted),
                };
                let time = (ph == Phase::Queued)
                    .then(|| self.measured_time(&q.job))
                    .flatten();
                let line = job_line(&q.job, self.output_format(), time);
                let mut r = row(key.clone(), ic, color, q.name.clone(), line);
                if ph == Phase::Running
                    && let Some(f) = self.job_fraction_shown(q, cx)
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
                    let name = q.name.clone();
                    r =
                        r.cursor_grab()
                            .on_drag(DragJob { id, name }, |d, _, _, cx| {
                                cx.new(|_| DragGhost(d.name.clone()))
                            })
                            .drag_over::<DragJob>(move |s, _, _, _| s.bg(p.hover))
                            .on_drop(cx.listener(move |this, d: &DragJob, _, cx| {
                                this.move_job(d.id, id, cx)
                            }));
                    r = r.child(
                        div()
                            .opacity(0.)
                            .group_hover(key, |s| s.opacity(1.))
                            .child(tid(
                                format_args!("job-remove-{id}"),
                                tool_button(
                                    ("job-remove", id as usize),
                                    IconName::X,
                                    t!("drawer-remove-job"),
                                )
                                .xsmall()
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.remove_job(id, cx)),
                                ),
                            )),
                    );
                }
                list = list.child(tid(format_args!("job-row-{id}"), r));
            }
        }
        if !self.bx.items.is_empty() {
            list = list.child(group(&t!("drawer-exports")));
            for e in &self.bx.items {
                let id = e.id;
                let key: SharedString = format!("export-{id}").into();
                let file = e
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let fmt = e.spec.format.label();
                let (ic, color, line) = match &e.state {
                    ExportState::Waiting => (
                        IconName::Clock,
                        p.muted,
                        t!("drawer-export-waiting", format = fmt),
                    ),
                    ExportState::Running => (
                        IconName::LoaderCircle,
                        p.accent,
                        t!("drawer-export-running", format = fmt),
                    ),
                    ExportState::Done => {
                        let mut l = t!("drawer-export-checked", file = file);
                        if let Some(n) = &e.source_note {
                            l += &format!(" \u{b7} {n}");
                        }
                        (IconName::CircleCheck, p.ok, l)
                    }
                    ExportState::Failed(err) => (IconName::CircleX, p.danger, err.clone()),
                };
                let mut r = row(key.clone(), ic, color, e.name.clone(), line);
                if e.state == ExportState::Done {
                    let path = e.path.clone();
                    r = r.child(
                        div()
                            .opacity(0.)
                            .group_hover(key, |s| s.opacity(1.))
                            .child(tid(
                                format_args!("export-reveal-{id}"),
                                tool_button(
                                    ("export-reveal", id as usize),
                                    IconName::FolderOpen,
                                    t!("drawer-show-file"),
                                )
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                            )),
                    );
                }
                list = list.child(tid(format_args!("export-row-{id}"), r));
            }
        }
        if !ready.is_empty() {
            list = list.child(group(&t!("drawer-ready")));
            let out = self.output_format();
            for (n, job) in ready.iter().enumerate() {
                let warn = job.plan.is_err() || job.note.is_some();
                list = list.child(row(
                    format!("ready-{n}").into(),
                    IconName::ScanLine,
                    if warn { p.warn } else { p.muted },
                    job.name.clone(),
                    job_line(job, out, self.measured_time(job)),
                ));
            }
        }
        let done: Vec<&QueueItem> = self
            .queue
            .iter()
            .filter(|q| self.phase(q, cx) == Phase::Done)
            .collect();
        if !done.is_empty() {
            list = list.child(group(&t!("drawer-done")));
            for q in done.into_iter().rev() {
                let id = q.id;
                let key: SharedString = format!("job-{id}").into();
                let (ic, color, line) = match &q.state {
                    JobState::Done(_) => {
                        let line = self.done_line(q);
                        match &q.focus_warning {
                            Some(w) => (IconName::TriangleAlert, p.warn, format!("{w} · {line}")),
                            None => (IconName::CircleCheck, p.ok, line),
                        }
                    }
                    JobState::Failed(e) => {
                        let mut line = super::job_failure::sentence(&plain_cause(&e.to_string()));
                        if let Some(part) = self.partials.get(id) {
                            line = format!("{} \u{b7} {line}", part.line());
                        }
                        (IconName::CircleX, p.danger, line)
                    }
                    JobState::Canceled => (IconName::CircleX, p.muted, t!("drawer-job-canceled")),
                    _ => (IconName::CircleX, p.muted, t!("drawer-job-removed")),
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
                                    t!("drawer-show-file"),
                                )
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                            )),
                    );
                }
                if self.partials.get(id).is_some_and(|p| p.can_save()) {
                    r = r.child(tid(
                        format_args!("job-save-partial-{id}"),
                        tool_button(
                            ("job-save-partial", id as usize),
                            IconName::Save,
                            t!("drawer-save-partial"),
                        )
                        .xsmall()
                        .on_click(cx.listener(move |this, _, _, cx| this.save_partial(id, cx))),
                    ));
                }
                if matches!(q.state, JobState::Failed(_)) {
                    // The whole message, which the row cuts short (issue 755).
                    r = r.child(tid(
                        format_args!("job-details-{id}"),
                        tool_button(
                            ("job-details", id as usize),
                            IconName::Info,
                            t!("details-open"),
                        )
                        .xsmall()
                        .on_click(cx.listener(move |this, _, _, cx| this.open_job_details(id, cx))),
                    ));
                    r = r.child(tid(
                        format_args!("job-retry-{id}"),
                        tool_button(
                            ("job-retry", id as usize),
                            IconName::RotateCcw,
                            t!("drawer-retry"),
                        )
                        .xsmall()
                        .unavailable(!self.can_retry())
                        .on_click(cx.listener(move |this, _, _, cx| this.retry_jobs(&[id], cx))),
                    ));
                }
                list = list.child(r);
            }
        }
        let list = if show_tasks {
            self.tasks_list(cx)
        } else if show_log {
            self.log_list(cx).into_any_element()
        } else {
            list.into_any_element()
        };
        let empty =
            queue_tab && self.queue.is_empty() && ready.is_empty() && self.bx.items.is_empty();
        let bottom = STATUS_H
            + GAP * 2.
            + if self.settings.show_filmstrip {
                super::regions::strip_height(self.strip_is_empty()) + GAP
            } else {
                px(0.)
            };
        let right = popover_right(
            self.mode().shows_viewer() && self.editor.is_none() && self.settings.show_right,
            self.mode().shows_viewer()
                && self.editor.is_none()
                && self.settings.show_history
                && self.mode().shows_history(),
            self.help_docked(),
            super::panels::scan_buttons(
                self.mode().shows_viewer() && self.editor.is_none(),
                self.settings.show_right,
                self.mode().shows_scan_footer(),
            ) == super::panels::ScanButtons::Floating,
            window.viewport_size().width,
        );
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
                        d.child(header).child(
                            div()
                                .px_3()
                                .pb_3()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .child(t!("drawer-empty")),
                        )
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

    /// "Queue · 1 to go" in the status bar; opens and closes the popover.
    pub(in crate::workspace) fn drawer_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let active = self.active_jobs(cx) + self.exports_active();
        let run = self.batch_progress(cx);
        // While a batch runs the chip says which job, not what the next batch would be; the
        // percentage is on the Scan button.
        let label = match run {
            Some(b) if b.total > 1 => {
                t!("drawer-chip-scanning-of", index = b.index, total = b.total)
            }
            Some(_) => t!("drawer-chip-scanning"),
            None if active > 0 => t!("drawer-chip-to-go", active = active),
            None => match self.ready_jobs().len() {
                0 => t!("drawer-chip"),
                ready => t!("drawer-chip-ready", ready = ready),
            },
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

/// How far from the window's right edge the popover sits: left of the inspector (when it
/// shows), of the floating Preview and Scan card (`scan_float`), so it never covers Cancel, of the History panel when it is open, and of docked Help (issue 737), so it
/// covers only the picture. In a window too narrow for that, it moves right, over the panels,
/// rather than past the window's left edge.
fn popover_right(
    inspector: bool,
    history: bool,
    help: bool,
    scan_float: bool,
    window_w: Pixels,
) -> Pixels {
    let mut right = if inspector {
        inspector_reach() + GAP
    } else {
        GAP * 2.
    };
    // The History panel shows with the viewer, also when the inspector is hidden.
    if history {
        right += HISTORY_W + GAP;
    }
    if help {
        right += super::help_panel::HELP_W + GAP;
    }
    if scan_float {
        right += SCAN_FLOAT_W + SCAN_FLOAT_INSET;
    }
    right.min(window_w - POPOVER_W - GAP * 2.).max(GAP * 2.)
}

#[cfg(test)]
mod place_tests {
    // Not `super::*`: GPUI's `test` attribute would come with it.
    use super::super::help_panel::HELP_W;
    use super::{GAP, HISTORY_W, POPOVER_W, SCAN_FLOAT_INSET, SCAN_FLOAT_W, popover_right};
    use gpui_kit::px;

    #[test]
    fn the_popover_stays_left_of_every_docked_panel() {
        let wide = px(3000.);
        let base = popover_right(true, false, false, false, wide);
        assert_eq!(
            popover_right(true, true, false, false, wide),
            base + HISTORY_W + GAP
        );
        assert_eq!(
            popover_right(true, true, true, false, wide),
            base + HISTORY_W + HELP_W + GAP * 2.
        );
        // The editor: no inspector, but Help still docks.
        assert_eq!(
            popover_right(false, false, true, false, wide),
            GAP * 3. + HELP_W
        );
        // Inspector hidden in Edit with History open: still left of History.
        assert_eq!(
            popover_right(false, true, false, false, wide),
            GAP * 3. + HISTORY_W
        );
        // A narrow window keeps the popover inside it.
        let narrow = px(1280.);
        let r = popover_right(true, true, true, false, narrow);
        assert!(r + POPOVER_W <= narrow - GAP * 2.);
        // With the inspector hidden in Scan, it stays left of the floating Preview and Scan.
        assert_eq!(
            popover_right(false, false, false, true, wide),
            GAP * 2. + SCAN_FLOAT_W + SCAN_FLOAT_INSET
        );
    }
}
