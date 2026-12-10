//! Job notifications in the window: feeds the queue's events to `notify::Tracker`, shows what it
//! returns through the platform module (or only records it, for the UI test harness), follows
//! clicks to the queue, and keeps the Dock badge.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::{JobState, Workspace};
use crate::notify::{Env, Kind, Notification, Outcome, Tracker};
use crate::platform::{self, Delivery, NotificationEvent};

/// How often a running batch is checked for a stall.
const TICK: Duration = Duration::from_secs(10);

/// Notifications kept for Settings and the state dump.
const KEEP: usize = 20;

/// What a job's state change means to the tracker.
pub(super) enum QueueEvent {
    Started(u64),
    Ended(u64, Outcome),
    /// Saving: the scanner is done but the batch is still moving.
    Moving,
}

impl QueueEvent {
    /// The queue event for job `job` entering `state`, if the tracker cares.
    pub(super) fn of(job: u64, state: &JobState) -> Option<QueueEvent> {
        Some(match state {
            JobState::Scanning => QueueEvent::Started(job),
            JobState::Saving => QueueEvent::Moving,
            JobState::Done(_) => QueueEvent::Ended(job, Outcome::Saved),
            JobState::Failed(e) => QueueEvent::Ended(job, Outcome::Failed(e.to_string())),
            JobState::Canceled => QueueEvent::Ended(job, Outcome::Canceled),
            JobState::Removed => QueueEvent::Ended(job, Outcome::Removed),
            JobState::Waiting => return None,
        })
    }
}

/// A notification asked for, and how it went.
struct Posted {
    note: Notification,
    outcome: String,
}

#[derive(Default)]
pub(super) struct NotifyState {
    tracker: Tracker,
    /// Queue events since the last drain.
    pending: Vec<QueueEvent>,
    log: Vec<Posted>,
    /// The harness: record notifications, never post one.
    record_only: bool,
    /// What the OS said about delivery (permission off, no bundle), shown in Settings.
    pub(super) problem: Option<String>,
    /// The job a notification opened, highlighted in the queue.
    pub(super) focus_job: Option<u64>,
    badge: u32,
    /// Batch-finished sounds played (or, in the harness, asked for).
    sounds: u32,
    ticker: Option<Task<()>>,
    _listener: Option<Task<()>>,
}

impl NotifyState {
    pub(super) fn push(&mut self, e: QueueEvent) {
        self.pending.push(e);
    }
}

impl Workspace {
    /// The UI test harness: record notifications instead of posting them.
    pub fn record_notifications(&mut self) {
        self.notify.record_only = true;
    }

    /// Listens for clicks on our notifications and for the OS refusing them.
    pub(super) fn listen_notifications(cx: &mut Context<Self>) -> Option<Task<()>> {
        let events = platform::notification_events()?;
        Some(cx.spawn(async move |this, cx| {
            while let Ok(ev) = events.recv().await {
                let _ = this.update(cx, |w, cx| match ev {
                    NotificationEvent::Clicked(job) => w.open_job(job, cx),
                    NotificationEvent::Problem(text) => {
                        w.notify.problem = Some(text);
                        cx.notify();
                    }
                });
            }
        }))
    }

    pub(super) fn set_notify_listener(&mut self, task: Option<Task<()>>) {
        self.notify._listener = task;
    }

    fn notify_env<'a>(prefs: &'a crate::notify::Prefs, cx: &App) -> Env<'a> {
        Env {
            prefs,
            active: cx.active_window().is_some(),
        }
    }

    /// A batch started with these jobs: asks the OS for permission the first time, and watches
    /// for a stall.
    pub(super) fn notify_batch_started(&mut self, first: u64, cx: &mut Context<Self>) {
        let jobs: Vec<(u64, String)> = self
            .queue
            .iter()
            .filter(|q| q.id >= first)
            .map(|q| (q.id, q.name.clone()))
            .collect();
        self.notify.tracker.start(&jobs, Instant::now());
        if !self.notify.record_only {
            platform::prepare_notifications();
        }
        self.notify.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let more = this
                    .update(cx, |w, cx| w.notify_tick(Instant::now(), cx))
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        }));
    }

    /// The scanner moved: rows or progress arrived.
    pub(super) fn notify_progress(&mut self) {
        self.notify.tracker.progress(Instant::now());
    }

    /// Checks the running batch for a stall as of `now`; true while a batch is still running.
    pub fn notify_tick(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        let prefs = self.settings.notify.prefs();
        let notes = self.notify.tracker.tick(now, Self::notify_env(&prefs, cx));
        self.deliver(notes, cx);
        self.notify.tracker.running()
    }

    /// The scanner went away.
    pub(super) fn notify_disconnected(&mut self, cx: &mut Context<Self>) {
        let prefs = self.settings.notify.prefs();
        let notes = self
            .notify
            .tracker
            .disconnected(Self::notify_env(&prefs, cx));
        self.deliver(notes, cx);
    }

    /// The holder in the scanner is not the one the next job was queued for.
    pub(super) fn notify_holder_changed(&mut self, left: usize, cx: &mut Context<Self>) {
        let prefs = self.settings.notify.prefs();
        let notes = self
            .notify
            .tracker
            .holder_changed(left, Self::notify_env(&prefs, cx));
        self.deliver(notes, cx);
    }

    /// Hands the queue's state changes since the last call to the tracker and shows what it asks
    /// for.
    pub(super) fn drain_notifications(&mut self, cx: &mut Context<Self>) {
        self.finish_batch_roll(cx);
        let events = std::mem::take(&mut self.notify.pending);
        if events.is_empty() {
            return;
        }
        let prefs = self.settings.notify.prefs();
        let now = Instant::now();
        let mut notes = Vec::new();
        let was_running = self.notify.tracker.running();
        let mut ended_work = false;
        for e in events {
            match e {
                QueueEvent::Started(job) => self.notify.tracker.job_started(job, now),
                QueueEvent::Moving => self.notify.tracker.progress(now),
                QueueEvent::Ended(job, outcome) => {
                    ended_work |= matches!(outcome, Outcome::Saved | Outcome::Failed(_));
                    let env = Self::notify_env(&prefs, cx);
                    notes.extend(self.notify.tracker.job_ended(job, outcome, now, env));
                }
            }
        }
        self.deliver(notes, cx);
        self.refresh_badge();
        if was_running && ended_work && !self.notify.tracker.running() {
            self.finish_sound(cx);
        }
    }

    /// The batch ended: plays the finish sound when Settings ask for it (and, like the
    /// notifications, only in the background when they say so).
    fn finish_sound(&mut self, cx: &App) {
        let n = &self.settings.notify;
        if !n.finish_sound || (n.background_only && cx.active_window().is_some()) {
            return;
        }
        self.notify.sounds += 1;
        if !self.notify.record_only {
            platform::play_done_sound();
        }
    }

    fn deliver(&mut self, notes: Vec<Notification>, cx: &mut Context<Self>) {
        for note in notes {
            let outcome = if self.notify.record_only {
                "recorded".to_string()
            } else {
                // The finish sound stands in for the notification's own on a batch's end.
                let n = &self.settings.notify;
                let sound = n.sound && !(n.finish_sound && note.kind == Kind::BatchDone);
                match platform::post_notification(&note, sound) {
                    Delivery::Posted => "posted".to_string(),
                    Delivery::Fallback(why) => {
                        self.notify.problem = Some(why.clone());
                        format!("fallback: {why}")
                    }
                    Delivery::Unavailable(why) => {
                        // The status line is the only place the user can still read it.
                        self.status = format!("{}: {}", note.title, note.body);
                        self.notify.problem = Some(why.clone());
                        format!("unavailable: {why}")
                    }
                }
            };
            log::info!(
                "notification ({}): {} - {}",
                note.kind.label(),
                note.title,
                note.body
            );
            self.notify.log.push(Posted { note, outcome });
            if self.notify.log.len() > KEEP {
                self.notify.log.remove(0);
            }
        }
        cx.notify();
    }

    /// The Dock badge: how many jobs in the queue failed.
    pub(super) fn refresh_badge(&mut self) {
        let failed = if self.settings.notify.badge {
            self.queue
                .iter()
                .filter(|q| matches!(q.state, JobState::Failed(_)))
                .count() as u32
        } else {
            0
        };
        if failed != self.notify.badge {
            self.notify.badge = failed;
            if !self.notify.record_only {
                platform::set_badge(failed);
            }
        }
    }

    /// A notification was clicked: show the queue with its job highlighted, and the scan's
    /// document when the job saved one.
    pub fn open_job(&mut self, job: Option<u64>, cx: &mut Context<Self>) {
        self.drawer_open = true;
        self.drawer_auto = false;
        self.notify.focus_job = job;
        let saved = job.and_then(|j| match self.queue.iter().find(|q| q.id == j)?.state {
            JobState::Done(ref p) => Some(p.clone()),
            _ => None,
        });
        if let Some(path) = saved
            && let Some(i) = self.docs.iter().position(
                |d| matches!(d.kind(), crate::doc::Kind::Scan { path: Some(p) } if *p == path),
            )
        {
            self.select(Some(i), cx);
        }
        if !self.notify.record_only {
            cx.activate(true);
        }
        cx.notify();
    }

    /// Harness: click the `n`th (from 1) notification recorded so far.
    pub fn click_notification(&mut self, n: usize, cx: &mut Context<Self>) -> Result<(), String> {
        let job = self
            .notify
            .log
            .get(n.wrapping_sub(1))
            .map(|p| p.note.job)
            .ok_or_else(|| format!("no notification {n}"))?;
        self.open_job(job, cx);
        Ok(())
    }

    /// Harness: the `n`th job of the next batch fails when the scanner reaches it.
    pub fn inject_job_failure(&mut self, n: u64) {
        self.session.fail_job(self.next_job + n.saturating_sub(1));
    }

    /// What the OS last said about showing notifications (permission off, no app bundle).
    pub(super) fn notification_problem(&self) -> Option<String> {
        self.notify.problem.clone()
    }

    /// The part of the state dump about notifications.
    pub(super) fn notify_state(&self) -> String {
        let mut out = format!(
            "notifications: {} badge={} finish_sounds={}{}\n",
            self.notify.log.len(),
            self.notify.badge,
            self.notify.sounds,
            self.notify
                .problem
                .as_ref()
                .map_or(String::new(), |p| format!(" problem={p}")),
        );
        let n = &self.settings.notify;
        out += &format!(
            "notify settings: done={} failed={} stalled={} disconnected={} holder={} background_only={} sound={} badge={} stall_min={} finish_sound={}\n",
            n.done,
            n.failed,
            n.stalled,
            n.disconnected,
            n.holder,
            n.background_only,
            n.sound,
            n.badge,
            n.stall_minutes,
            n.finish_sound,
        );
        if let Some(j) = self.notify.focus_job {
            out += &format!("notification focus: job {j}\n");
        }
        for (i, p) in self.notify.log.iter().enumerate() {
            let n = &p.note;
            out += &format!(
                "notify {}: {} | {} | {} | job={:?} | {}\n",
                i + 1,
                n.kind.label(),
                n.title,
                n.body,
                n.job,
                p.outcome,
            );
        }
        out
    }
}
