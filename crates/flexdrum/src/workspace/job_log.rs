//! The batch log and the queue's second half: the log pane, retrying failed jobs, reordering
//! waiting ones, and the time estimates measured from earlier jobs.

use std::path::PathBuf;
use std::sync::Arc;

use flexdrum_acquisition::FramePlan;
use flexdrum_imaging::catalog::Catalog;
use flexdrum_imaging::develop::{EngineKind, Film};
use flexdrum_imaging::setups::Setup;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::job_plan::JobPlan;
use super::testid::tid;
use super::{ImageSetting, JobState, QueueItem, Workspace, scan_progress};
use crate::batch::{self, Crop};
use crate::icons::IconName;
use crate::joblog::{self, Record, Status};
use crate::naming::NameFields;
use crate::notify::plain_cause;
use crate::session::ScanJob;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::popover_surface;
use crate::widgets::tone::row_muted;

/// What retrying a job needs besides its plan, kept from when its batch started (the per-job
/// tables are emptied as a job is scanned or fails).
#[derive(Clone, Default)]
pub(super) struct Again {
    crop: Option<(u64, Crop)>,
    names: Option<NameFields>,
    catalog: Option<Catalog>,
    setting: Option<ImageSetting>,
    film: Option<Film>,
    engine: Option<EngineKind>,
    /// What the scan starts from when it does not take the preview's look.
    pub(super) setup: Option<Arc<Setup>>,
    holder: Option<u16>,
    /// Its preview's only crop, so it keeps the preview's fit ([`ScanLook::of_preview`]).
    ///
    /// [`ScanLook::of_preview`]: flexdrum_acquisition::ScanLook::of_preview
    pub(super) single: bool,
}

/// The log as read from the output folder, and which tab the queue popover shows.
#[derive(Default)]
pub(super) struct LogState {
    /// The last records of the folder's log, oldest first.
    pub(super) records: Vec<Record>,
    /// The folder they were read from.
    dir: Option<PathBuf>,
    /// The popover shows the log instead of the queue.
    pub(super) show: bool,
}

impl Workspace {
    /// Reads the output folder's log when it is not the one held (first use, or another folder).
    pub(super) fn load_log(&mut self) {
        let dir = self.output_dir();
        if self.joblog.dir.as_ref() != Some(&dir) {
            self.joblog.records = joblog::read_tail(&dir, joblog::KEEP);
            self.joblog.dir = Some(dir);
        }
    }

    /// The batch defaults job `id` started with: the setting, film type and conversion its
    /// batch was started (or retried) with. A retry keeps each job's own, so a crop "As batch"
    /// never takes another batch's look (#522).
    pub(super) fn job_defaults(&self, id: u64) -> Option<super::job_plan::BatchDefaults> {
        let q = self.queue.iter().find(|q| q.id == id)?;
        Some(super::job_plan::BatchDefaults {
            setting: q.again.setting.clone(),
            film: q.again.film.unwrap_or(self.batch_film),
            engine: q.again.engine.unwrap_or(self.batch_engine),
        })
    }

    /// What Again holds for the job `id` that is about to be queued; `single` when it
    /// is its preview's only crop.
    pub(super) fn again_for(&self, id: u64, single: bool) -> Again {
        Again {
            crop: self.job_crops.get(&id).copied(),
            names: self.job_name_fields(id),
            catalog: self.job_plans.catalog(id).cloned(),
            setting: self.batch_setting.clone(),
            film: Some(self.batch_film),
            engine: Some(self.batch_engine),
            setup: self.new_job_setup(id),
            holder: self.holder_for_job(),
            single,
        }
    }

    /// The detected holder's code, when it is the one the chosen frame belongs to.
    pub(super) fn holder_for_job(&self) -> Option<u16> {
        self.detected_holder
            .filter(|(_, id)| *id == self.frame.id)
            .map(|(c, _)| c)
    }

    /// A job ended: one line in the log, and in the list the estimates and the log pane read.
    pub(super) fn log_job_end(&mut self, job: u64, state: &JobState, now: crate::clock::Now) {
        let status = match state {
            JobState::Done(_) => Status::Saved,
            JobState::Failed(_) => Status::Failed,
            JobState::Canceled => Status::Canceled,
            JobState::Removed => Status::Removed,
            _ => return,
        };
        let Some(q) = self.queue.iter_mut().find(|q| q.id == job) else {
            return;
        };
        let took = q.started.map(|t| t.elapsed().as_secs_f64());
        q.took = took;
        q.ended = Some(now);
        let ended = q.clone();
        let record = Record {
            time: joblog::stamp(now),
            job,
            retry_of: q.retry_of,
            name: q.name.clone(),
            frame: q.frame.clone(),
            dpi: q.job.plan.as_ref().ok().map(|p| p.dpi),
            status,
            file: match state {
                JobState::Done(p) => Some(p.display().to_string()),
                _ => None,
            },
            duration_s: took,
            warnings: q.warnings.clone(),
            error: match state {
                JobState::Failed(e) => Some(plain_cause(&e.to_string())),
                _ => None,
            },
        };
        let film = ended.again.film.map(|f| format!("{f:?}"));
        let stock = ended
            .again
            .catalog
            .as_ref()
            .and_then(|c| c.roll.stock.clone());
        self.stats_job_end(&ended, state, film, stock, now);
        self.append_log(record);
    }

    /// Adds `record` to the output folder's batch log and the log pane.
    pub(super) fn append_log(&mut self, record: Record) {
        let dir = self.output_dir();
        if let Err(e) = joblog::append(&dir, &record) {
            log::warn!("batch log {}: {e}", joblog::path(&dir).display());
        }
        self.load_log();
        let records = &mut self.joblog.records;
        records.push(record);
        if records.len() > joblog::KEEP {
            records.remove(0);
        }
    }

    /// How long a job at `dpi` takes by the earlier jobs in the log: seconds and how many.
    pub(super) fn measured_for(&self, dpi: f32) -> Option<(f64, usize)> {
        joblog::measured_seconds(&self.joblog.records, dpi)
    }

    /// The `~3 min` a queue line shows for `job` when earlier jobs at its dpi say how long it
    /// takes; otherwise the line keeps the model's estimate.
    pub(super) fn measured_time(&self, job: &batch::PlannedJob) -> Option<String> {
        let dpi = job.plan.as_ref().ok()?.dpi;
        let (secs, _) = self.measured_for(dpi)?;
        Some(format!("~{}", batch::format_duration(secs as f32)))
    }

    /// The batch total for `jobs`: the model's, with the jobs that earlier jobs at the same dpi
    /// have measured counted at the measured time.
    pub(super) fn batch_estimate(
        &self,
        jobs: &[batch::PlannedJob],
        out: batch::OutputFormat,
    ) -> batch::BatchEstimate {
        batch::estimate_batch_measured(jobs, out, |dpi| {
            self.measured_for(dpi).map(|(s, _)| s as f32)
        })
    }

    // ---- retry ---------------------------------------------------------------------------

    pub(super) fn failed_jobs(&self) -> Vec<u64> {
        self.queue
            .iter()
            .filter(|q| matches!(q.state, JobState::Failed(_)))
            .map(|q| q.id)
            .collect()
    }

    /// Queues failed jobs `ids` again, as a batch of their own. Each retry is a new job (the
    /// failed one leaves the list; its line stays in the log) with the same plan, name, roll
    /// frame and crop. Needs an idle, connected scanner.
    pub(super) fn retry_jobs(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        if !self.can_scan() {
            return;
        }
        let old: Vec<QueueItem> = self
            .queue
            .iter()
            .filter(|q| ids.contains(&q.id) && matches!(q.state, JobState::Failed(_)))
            .cloned()
            .collect();
        let Some(first_old) = old.first() else {
            return;
        };
        self.load_log();
        // The batch's own defaults (its roll) are the first job's. Each job keeps its own in
        // `again`, which `job_look` reads, so a mixed selection keeps every job's look.
        let again = first_old.again.clone();
        self.batch_setting = again.setting.clone();
        self.batch_film = again.film.unwrap_or(self.batch_film);
        self.batch_engine = again.engine.unwrap_or(self.batch_engine);
        self.queue.retain(|q| !old.iter().any(|o| o.id == q.id));
        let first = self.next_job;
        let jobs: Vec<ScanJob> = old
            .into_iter()
            .map(|o| {
                let id = self.next_job;
                self.next_job += 1;
                self.job_crops.remove(&o.id);
                self.job_plans.clear(o.id);
                if let Some(c) = o.again.crop {
                    self.job_crops.insert(id, c);
                }
                self.job_plans.insert(
                    id,
                    JobPlan {
                        frame: FramePlan {
                            orient: o.job.orient,
                            skew: o.job.skew,
                            catalog: o.again.catalog.clone(),
                        },
                        names: o.again.names.clone(),
                    },
                );
                let scan = ScanJob {
                    id,
                    name: o.job.name.clone(),
                    request: o.job.request.clone(),
                    holder: o.again.holder,
                    check_holder: false,
                };
                self.queue.push(QueueItem {
                    id,
                    state: JobState::Waiting,
                    started: None,
                    took: None,
                    ended: None,
                    warnings: Vec::new(),
                    retry_of: Some(o.id),
                    ..o
                });
                scan
            })
            .collect();
        let queue = &self.queue;
        self.partials
            .keep_only(|id| queue.iter().any(|q| q.id == id));
        self.status = t!("joblog-retrying", count = jobs.len());
        self.launch_batch(first, jobs, cx);
    }

    pub(super) fn retry_failed(&mut self, cx: &mut Context<Self>) {
        let ids = self.failed_jobs();
        self.retry_jobs(&ids, cx);
    }

    /// Whether the Retry buttons work now: a scanner that can take a scan.
    pub(super) fn can_retry(&self) -> bool {
        self.can_scan()
    }

    // ---- reorder -------------------------------------------------------------------------

    /// Moves waiting job `job` to where waiting job `onto` is: before it when dragged up, after
    /// it when dragged down, so every place in the list can be reached.
    pub(super) fn move_job(&mut self, job: u64, onto: u64, cx: &mut Context<Self>) {
        let waiting = |w: &Self, id: u64| {
            w.queue
                .iter()
                .any(|q| q.id == id && matches!(q.state, JobState::Waiting))
        };
        if job == onto || !waiting(self, job) || !waiting(self, onto) {
            return;
        }
        let pos = |w: &Self, id: u64| w.queue.iter().position(|q| q.id == id);
        let (Some(from), Some(to)) = (pos(self, job), pos(self, onto)) else {
            return;
        };
        let item = self.queue.remove(from);
        let at = pos(self, onto).map_or(self.queue.len(), |p| p + usize::from(from < to));
        self.queue.insert(at, item);
        if let Some(run) = self.scan_run.as_mut() {
            run.move_job(job, onto);
        }
        let order: Vec<u64> = self
            .queue
            .iter()
            .filter(|q| matches!(q.state, JobState::Waiting))
            .map(|q| q.id)
            .collect();
        self.session.reorder(&order);
        cx.notify();
    }

    /// Starts the batch of `jobs` (queued from `first` on) on the scanner.
    pub(super) fn launch_batch(
        &mut self,
        first: u64,
        mut jobs: Vec<ScanJob>,
        cx: &mut Context<Self>,
    ) {
        for j in &mut jobs {
            j.check_holder = self.settings.check_holder && self.model().reads_holder_code();
        }
        self.holder_note = None;
        self.scan_run = Some(scan_progress::ScanRun::new(first..self.next_job));
        self.notify_batch_started(first, cx);
        self.busy = true;
        self.collapsed.remove("Queue");
        self.load_log();
        self.peek_drawer(cx);
        self.session.send(crate::session::Command::Scan(jobs));
        self.refresh_menus(cx);
        cx.notify();
    }

    /// The popover's log tab or queue tab was picked.
    pub(super) fn show_log(&mut self, on: bool, cx: &mut Context<Self>) {
        self.joblog.show = on;
        if on {
            self.joblog.dir = None;
            self.load_log();
        }
        cx.notify();
    }

    /// The part of the state dump about the log.
    pub(super) fn log_state(&self) -> String {
        let mut out = format!(
            "log: {} lines in {}{}\n",
            self.joblog.records.len(),
            joblog::path(&self.output_dir()).display(),
            if self.joblog.show { " (shown)" } else { "" },
        );
        let ids = |it: Vec<u64>| it.iter().map(u64::to_string).collect::<Vec<_>>().join(" ");
        out += &format!(
            "queue order: {}\nlog order: {}\n",
            ids(self.queue.iter().map(|q| q.id).collect()),
            ids(self.joblog.records.iter().map(|r| r.job).collect()),
        );
        for q in self
            .queue
            .iter()
            .filter(|q| matches!(q.state, JobState::Done(_)))
        {
            out += &format!("done line {}: {}\n", q.id, self.done_line(q));
        }
        if let Some(dpi) = self
            .jobs()
            .first()
            .and_then(|j| j.plan.as_ref().ok())
            .map(|p| p.dpi)
        {
            out += &match self.measured_for(dpi) {
                Some((s, n)) => format!("measured at {dpi:.0} dpi: {s:.1} s from {n} jobs\n"),
                None => format!("measured at {dpi:.0} dpi: none\n"),
            };
        }
        for r in &self.joblog.records {
            out += &format!(
                "log {}: {} {}{} dpi={:?} warnings={:?} error={:?}\n",
                r.job,
                r.status.label(),
                r.name,
                r.retry_of
                    .map_or(String::new(), |j| format!(" retry_of={j}")),
                r.dpi,
                r.warnings,
                r.error,
            );
        }
        out
    }
}

/// What a queue row being dragged carries.
#[derive(Clone)]
pub(super) struct DragJob {
    pub(super) id: u64,
    pub(super) name: String,
}

/// The name under the pointer while a row is dragged.
pub(super) struct DragGhost(pub(super) String);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        popover_surface(cx)
            .px_3()
            .py_1()
            .text_role(TextRole::Caption, cx)
            .text_color(p.fg)
            .child(self.0.clone())
    }
}

impl Workspace {
    /// The log tab: one row per job that ended, newest first.
    pub(super) fn log_list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let now = chrono::Local::now();
        let mut list = div()
            .id("log-list")
            .v_flex()
            .flex_shrink(1.)
            .min_h_0()
            .pb_2()
            .overflow_y_scroll();
        if self.joblog.records.is_empty() {
            return list.child(
                div()
                    .px_3()
                    .py_2()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("joblog-empty")),
            );
        }
        for r in self.joblog.records.iter().rev() {
            let (ic, color) = match r.status {
                Status::Saved | Status::Exported => (IconName::CircleCheck, p.ok),
                Status::Failed | Status::ExportFailed => (IconName::CircleX, p.danger),
                _ => (IconName::CircleX, p.muted),
            };
            let mut parts: Vec<String> = Vec::new();
            match (&r.error, r.status) {
                (Some(e), _) => parts.push(e.clone()),
                (None, Status::Saved) => {}
                (None, s) => parts.push(s.name()),
            }
            if let Some(d) = r.dpi {
                parts.push(format!("{d:.0} dpi"));
            }
            if let Some(s) = r.duration_s {
                parts.push(batch::format_duration(s as f32));
            }
            parts.extend(r.warnings.iter().cloned());
            if r.retry_of.is_some() {
                parts.push(t!("joblog-retry"));
            }
            let line = parts.join(" \u{b7} ");
            list = list.child(tid(
                format_args!(
                    "log-{}-{}",
                    if matches!(r.status, Status::Exported | Status::ExportFailed) {
                        "export"
                    } else if r.is_partial() {
                        "partial"
                    } else {
                        "row"
                    },
                    r.job
                ),
                div()
                    .h_flex()
                    .gap_2()
                    .px_3()
                    .h(px(24.))
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .hover(|d| d.bg(p.hover))
                    .child(icon(ic).xsmall().text_color(color))
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .text_color(p.muted)
                            .child(joblog::short_time(&r.time, now)),
                    )
                    .child(
                        div()
                            .w(px(96.))
                            .flex_shrink_0()
                            .truncate()
                            .child(r.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(row_muted(&p))
                            .child(line),
                    ),
            ));
        }
        list
    }
}
