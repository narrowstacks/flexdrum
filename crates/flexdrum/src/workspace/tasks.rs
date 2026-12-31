//! Background tasks: the work that goes on besides the window (the scanner, the batch, saves,
//! exports, imports), listed in the queue popover's Tasks tab, and the quit guard that asks
//! before abandoning them (FlexColor's Tasks window and its "There are still active background
//! tasks" confirmation).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{Doc, JobState, SaveState, Sheet, Workspace};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::status::{Status, status_line};
use crate::widgets::tone::row_muted;
use crate::widgets::{ButtonKind, ButtonSize, button};

/// A task kind's shown name. Kinds stay English ids (the harness reads them).
fn task_kind_name(kind: &str) -> String {
    match kind {
        "Batch scan" => t!("task-kind-batch-scan"),
        "Scanner" => t!("task-kind-scanner"),
        "Saving scans" => t!("task-kind-saving-scans"),
        "Saving" => t!("task-kind-saving"),
        "Importing firmware" => t!("task-kind-importing-firmware"),
        "Library" => t!("task-kind-library"),
        "Reconnecting" => t!("task-kind-reconnecting"),
        "Exporting" => t!("task-kind-exporting"),
        "Opening" => t!("task-kind-opening"),
        "Scanner profile" => t!("task-kind-scanner-profile"),
        "Matching" => t!("task-kind-matching"),
        other => other.to_string(),
    }
}

/// How long Quit Anyway waits for a canceled scan to stop the scanner, a restore to stop and the
/// library to note a saved scan.
const QUIT_GRACE: Duration = Duration::from_secs(10);

/// Whether Quit Anyway may quit, `waited` after the last save. Saves have no time limit: the pixels of a scan
/// that is not saved yet are nowhere else, and a large one takes longer than [`QUIT_GRACE`].
fn may_quit(saving: bool, stopping: bool, waited: Duration) -> bool {
    !saving && (!stopping || waited > QUIT_GRACE)
}

#[derive(Default)]
pub(super) struct TasksUi {
    /// The queue popover shows the Tasks tab.
    pub show: bool,
    /// Work started with [`Workspace::begin_task`] or [`Workspace::run_task`] that has not ended.
    running: Vec<(u64, String, String)>,
    next: u64,
    /// Quit Anyway was chosen: the app quits once the scanner stopped and the scans are saved.
    quitting: bool,
    /// The scans that could not be saved when Quit Anyway was chosen: the user gave them up.
    given_up: Vec<u64>,
    /// The wait after Quit Anyway ended (the harness reads it: quitting does not end it).
    quit: bool,
    hold: TaskHold,
}

/// A background job for [`Workspace::run_task`]: its Tasks-tab row and the status line shown
/// while it runs.
pub(super) struct Task {
    what: &'static str,
    detail: String,
    status: Option<String>,
}

impl Task {
    /// A job listed in the Tasks tab as `what` (`Exporting`) with `detail` (the file name).
    pub(super) fn new(what: &'static str, detail: impl Into<String>) -> Self {
        Self {
            what,
            detail: detail.into(),
            status: None,
        }
    }

    /// The status line while the job runs.
    pub(super) fn status(mut self, s: impl Into<String>) -> Self {
        self.status = Some(s.into());
        self
    }
}

/// Test hook: while held, jobs started with [`Workspace::run_task`] finish their work but wait
/// before reporting back, so the harness can see them in the Tasks tab. Releasing drops the
/// sender, which wakes the waiting jobs.
#[derive(Default)]
struct TaskHold(Mutex<Option<(async_channel::Sender<()>, async_channel::Receiver<()>)>>);

/// One background task as listed.
pub(super) struct BgTask {
    pub what: String,
    pub detail: String,
    pub fraction: Option<f32>,
    /// Quitting would lose or cut short this work.
    pub guards_quit: bool,
}

/// The Quit action: asks the workspace first, which asks the user while tasks run.
pub fn request_quit(cx: &mut App) {
    match super::main_window::workspace(cx) {
        Some(ws) => ws.update(cx, |w, cx| w.request_quit(cx)),
        None => quit_now(cx),
    }
}

/// The quit guard has let the app quit: a waiting update installs and relaunches it, else it
/// quits.
fn quit_now(cx: &mut App) {
    if !crate::platform::updater_install_now() {
        cx.quit();
    }
}

impl Workspace {
    /// Routes closing the window through the quit guard (Quit finds the workspace through
    /// [`main_window`](super::main_window)).
    pub(super) fn install_quit_guard(window: &mut Window, cx: &mut Context<Self>) {
        super::main_window::register(cx.weak_entity(), window.window_handle(), cx);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.upgrade()
                .is_none_or(|ws| ws.update(cx, |w, cx| w.may_close(cx)))
        });
    }

    /// Notes a background task (an export) for the Tasks tab and the quit guard.
    pub(super) fn begin_task(&mut self, what: &str, detail: String) -> u64 {
        let t = &mut self.tasks;
        t.next += 1;
        t.running.push((t.next, what.to_string(), detail));
        t.next
    }

    pub(super) fn end_task(&mut self, id: u64) {
        self.tasks.running.retain(|(i, ..)| *i != id);
    }

    /// Runs `work` on the background executor, listed in the Tasks tab (and guarding quit) until
    /// `done` has taken its result on the main thread. Sets the task's status line at the start
    /// and notifies after both steps.
    pub(super) fn run_task<R: Send + 'static>(
        &mut self,
        task: Task,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut Self, R, &mut Context<Self>) + 'static,
    ) {
        if let Some(s) = task.status {
            self.status = s;
        }
        let id = self.begin_task(task.what, task.detail);
        let hold = self.task_hold();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            if let Some(rx) = hold {
                let _ = rx.recv().await;
            }
            let _ = this.update(cx, |w, cx| {
                w.end_task(id);
                done(w, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// What a job waits on before it reports back while the test hook holds tasks.
    pub(super) fn task_hold(&self) -> Option<async_channel::Receiver<()>> {
        self.tasks
            .hold
            .0
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, rx)| rx.clone())
    }

    /// Test hook: holds [`Self::run_task`] jobs and received scans not opened yet in the Tasks
    /// tab (`true`) or lets them finish.
    pub fn hold_tasks(&self, on: bool) {
        *self.tasks.hold.0.lock().unwrap() = on.then(async_channel::unbounded);
    }

    /// Everything running in the background now, the scanner first.
    pub(super) fn background_tasks(&self, cx: &App) -> Vec<BgTask> {
        let mut out = Vec::new();
        let progress = self.progress(cx);
        if let Some(b) = self.batch_progress(cx) {
            out.push(BgTask {
                what: "Batch scan".into(),
                detail: t!("task-batch-detail", index = b.index, total = b.total)
                    + &progress.map_or(String::new(), |(_, m)| format!(" \u{b7} {m}")),
                fraction: Some(b.fraction),
                guards_quit: true,
            });
        } else if self.busy {
            out.push(BgTask {
                what: "Scanner".into(),
                detail: progress.map_or_else(|| t!("task-working"), |(_, m)| m.clone()),
                fraction: progress.map(|(f, _)| *f),
                guards_quit: true,
            });
        }
        let saving = self.scans_saving();
        if saving > 0 {
            out.push(BgTask {
                what: "Saving scans".into(),
                detail: t!("task-saving-detail", count = saving),
                fraction: None,
                guards_quit: true,
            });
        }
        for d in self.docs.iter().filter(|d| d.save == SaveState::Saving) {
            out.push(BgTask {
                what: "Saving".into(),
                detail: d.name.clone(),
                fraction: None,
                guards_quit: true,
            });
        }
        let exports = self.exports_active();
        if exports > 0 {
            out.push(BgTask {
                what: "Exporting".into(),
                detail: t!("task-exports-detail", count = exports),
                fraction: None,
                guards_quit: true,
            });
        }
        for (_, what, detail) in &self.tasks.running {
            out.push(BgTask {
                what: what.clone(),
                detail: detail.clone(),
                fraction: None,
                guards_quit: true,
            });
        }
        if let Some(step) = &self.fw.importing {
            out.push(BgTask {
                what: "Importing firmware".into(),
                detail: step.clone(),
                fraction: None,
                guards_quit: true,
            });
        }
        if let Some(step) = &self.library.busy {
            out.push(BgTask {
                what: "Library".into(),
                detail: step.clone(),
                fraction: None,
                guards_quit: true,
            });
        }
        if self.lost == Some(true) {
            out.push(BgTask {
                what: "Reconnecting".into(),
                detail: t!("task-reconnecting-detail"),
                fraction: None,
                guards_quit: false,
            });
        }
        out
    }

    /// Received scans, whole or partial, on their way to a 3F: from their arrival, before they
    /// have a document, until they are saved or the save failed.
    fn scans_saving(&self) -> usize {
        let jobs = self.queue.iter();
        jobs.filter(|q| matches!(q.state, JobState::Saving)).count() + self.partials.saving()
    }

    /// Whether a scan or a document is being written.
    fn saving(&self) -> bool {
        self.scans_saving() > 0 || self.docs.iter().any(|d| d.save == SaveState::Saving)
    }

    /// Tasks that quitting would cut short.
    fn guarding_tasks(&self, cx: &App) -> usize {
        self.background_tasks(cx)
            .iter()
            .filter(|t| t.guards_quit)
            .count()
    }

    /// Open scans whose save failed: quitting loses them.
    fn unwritten(&self) -> impl Iterator<Item = &Doc> {
        self.docs.iter().filter(|d| d.unwritten())
    }

    /// Whether quitting would lose a scan that the user has not given up.
    fn would_lose_scans(&self) -> bool {
        let given_up = &self.tasks.given_up;
        self.unwritten().any(|d| !given_up.contains(&d.id))
    }

    /// Quit: at once when nothing would be lost, else the quit sheet asks.
    pub(super) fn request_quit(&mut self, cx: &mut Context<Self>) {
        if self.guarding_tasks(cx) == 0 && !self.would_lose_scans() {
            quit_now(cx);
            return;
        }
        self.sheet = Some(Sheet::QuitWhileBusy);
        cx.notify();
    }

    /// Closing the window: allowed unless tasks run or a scan could not be saved, in which case
    /// the quit sheet asks. After Quit Anyway only saves and new failures hold it.
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let stopped = self.guarding_tasks(cx) == 0 || (self.tasks.quitting && !self.saving());
        if stopped && !self.would_lose_scans() {
            return true;
        }
        self.sheet = Some(Sheet::QuitWhileBusy);
        cx.notify();
        false
    }

    /// The quit sheet closed without quitting: a wait after Quit Anyway ends.
    pub(super) fn keep_running(&mut self) {
        self.tasks.quitting = false;
        self.tasks.given_up.clear();
    }

    /// Quit Anyway: cancels the scan and a restore, gives them a moment to stop, lets saves
    /// finish, then quits. When one of those saves fails, it asks again instead.
    fn quit_anyway(&mut self, cx: &mut Context<Self>) {
        self.tasks.quitting = true;
        self.tasks.given_up = self.unwritten().map(|d| d.id).collect();
        self.release_export_names();
        if self.busy {
            self.session.cancel();
        }
        self.stop_restore();
        cx.notify();
        // Since the last save ended: the library notes a scan only after that.
        let mut since = Instant::now();
        cx.spawn(async move |this, cx| {
            loop {
                let ready = this.update(cx, |w, cx| {
                    // Keep Running: stay open.
                    if !w.tasks.quitting {
                        return None;
                    }
                    let saving = w.saving();
                    if saving {
                        since = Instant::now();
                    } else if w.would_lose_scans() {
                        w.keep_running();
                        w.sheet = Some(Sheet::QuitWhileBusy);
                        cx.notify();
                        return None;
                    }
                    let stopping = w.busy || w.restoring() || w.library.linking();
                    Some(may_quit(saving, stopping, since.elapsed()))
                });
                match ready {
                    Ok(None) => return,
                    Ok(Some(false)) => {}
                    Ok(Some(true)) | Err(_) => break,
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
            let _ = this.update(cx, |w, _| w.tasks.quit = true);
            cx.update(quit_now);
        })
        .detach();
    }

    /// One task row, as the Tasks tab and the quit sheet show it.
    fn task_row(t: &BgTask, n: usize, cx: &App) -> AnyElement {
        let p = palette(cx);
        let (ic, color) = if t.guards_quit {
            (IconName::LoaderCircle, p.accent)
        } else {
            // The lost scanner that the app waits for.
            (IconName::Cable, p.warn)
        };
        tid(
            format_args!("task-{n}"),
            div()
                .h_flex()
                .gap_2()
                .px_3()
                .h(px(24.))
                .text_role(TextRole::Caption, cx)
                .numeric()
                .child(icon(ic).xsmall().text_color(color))
                .child(
                    div()
                        .w(px(120.))
                        .flex_shrink_0()
                        .truncate()
                        .child(task_kind_name(&t.what)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(row_muted(&p))
                        .child(t.detail.clone()),
                )
                .when_some(t.fraction, |d, f| {
                    d.child(
                        div()
                            .w(px(48.))
                            .h(px(4.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(p.raised)
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(p.accent)
                                    .w(px(48. * f.clamp(0.0, 1.0))),
                            ),
                    )
                }),
        )
        .into_any_element()
    }

    /// The queue popover's Tasks tab.
    pub(super) fn tasks_list(&self, cx: &App) -> AnyElement {
        let p = palette(cx);
        let tasks = self.background_tasks(cx);
        let mut list = div()
            .id("tasks-list")
            .v_flex()
            .flex_shrink(1.)
            .min_h_0()
            .py_1()
            .overflow_y_scroll();
        if tasks.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_1()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("task-none")),
            );
        }
        for (n, t) in tasks.iter().enumerate() {
            list = list.child(Self::task_row(t, n + 1, cx));
        }
        list.into_any_element()
    }

    /// The popover header's summary for the Tasks tab.
    pub(super) fn tasks_summary(&self, cx: &App) -> String {
        match self.background_tasks(cx).len() {
            0 => t!("task-nothing-running"),
            n => t!("task-count", count = n),
        }
    }

    /// Asked before quitting while tasks run.
    pub(super) fn quit_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let tasks: Vec<BgTask> = self
            .background_tasks(cx)
            .into_iter()
            .filter(|t| t.guards_quit)
            .collect();
        let unwritten: Vec<&Doc> = self.unwritten().collect();
        let text = if self.tasks.quitting {
            Some((None, t!("quit-stopping")))
        } else if !tasks.is_empty() {
            Some((Some(Status::Warn), t!("quit-tasks-running")))
        } else if unwritten.is_empty() {
            Some((Some(Status::Ok), t!("quit-all-done")))
        } else {
            None
        };
        let mut rows = div().v_flex().py_1();
        for (n, t) in tasks.iter().enumerate() {
            rows = rows.child(Self::task_row(t, n + 1, cx));
        }
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .when(!unwritten.is_empty(), |d| {
                let names = unwritten.iter().map(|d| d.name.as_str());
                let text = t!("quit-not-saved", count = unwritten.len());
                d.child(status_line(Status::Error, text, cx)).child(tid(
                    "quit-not-saved",
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.danger)
                        .child(super::names_shown(names)),
                ))
            })
            .children(text.map(|(mark, text)| match mark {
                Some(m) => status_line(m, text, cx),
                None => div().text_role(TextRole::Body, cx).child(text),
            }))
            .when(!tasks.is_empty(), |d| {
                d.child(
                    div()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.border)
                        .child(rows),
                )
            })
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "quit-keep",
                        button("quit-keep", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(t!("quit-keep"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                            ),
                    ))
                    .child(tid(
                        "quit-anyway",
                        button(
                            "quit-anyway",
                            if tasks.is_empty() && unwritten.is_empty() {
                                ButtonKind::Primary
                            } else {
                                ButtonKind::Danger
                            },
                            ButtonSize::Small,
                            cx,
                        )
                        .label(if !unwritten.is_empty() {
                            t!("quit-without-saving")
                        } else if tasks.is_empty() {
                            t!("quit-quit")
                        } else {
                            t!("quit-stop-and-quit")
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.quit_anyway(cx))),
                    )),
            )
    }

    /// The harness's lines about background tasks.
    pub(super) fn tasks_debug(&self, cx: &App) -> String {
        let tasks = self.background_tasks(cx);
        let mut out = format!(
            "tasks: {}{}\nreconnect: {}\nlost device: {}\nquit: {}\n",
            tasks.len(),
            if self.tasks.show { " (shown)" } else { "" },
            match self.lost {
                None => "none",
                Some(true) => "watching",
                Some(false) => "manual",
            },
            self.lost_device_label().as_deref().unwrap_or("none"),
            match (self.tasks.quitting, self.tasks.quit) {
                (_, true) => "done",
                (true, false) => "waiting",
                (false, false) => "no",
            },
        );
        for t in &tasks {
            out += &format!(
                "task: {} | {}{}\n",
                t.what,
                t.detail,
                if t.guards_quit {
                    ""
                } else {
                    " (no quit warning)"
                }
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{QUIT_GRACE, may_quit};
    use std::time::Duration;

    #[test]
    fn quit_anyway_waits_for_saves_without_a_limit_and_for_the_scanner_with_one() {
        let late = QUIT_GRACE + Duration::from_secs(1);
        assert!(may_quit(false, false, Duration::ZERO));
        assert!(!may_quit(false, true, Duration::ZERO));
        assert!(may_quit(false, true, late));
        assert!(!may_quit(true, false, late));
        assert!(!may_quit(true, true, late));
    }
}
