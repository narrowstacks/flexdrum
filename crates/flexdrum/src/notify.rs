//! Job notifications: what to tell the user about an unattended batch, and when.
//!
//! Everything here is pure: the [`Tracker`] is fed what the queue does (a batch started, a job
//! finished, progress, a timer tick, the scanner went away) and returns the [`Notification`]s to
//! show. It decides the dedupe (one failure note per job, one summary per batch, one stall note
//! per stall) and applies the user's [`Prefs`]. Showing them is the platform module's job, and
//! the workspace feeds the tracker (`workspace/notifications.rs`).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// What a notification is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    BatchDone,
    JobFailed,
    Stalled,
    Disconnected,
    HolderChanged,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::BatchDone => "done",
            Kind::JobFailed => "failed",
            Kind::Stalled => "stalled",
            Kind::Disconnected => "disconnected",
            Kind::HolderChanged => "holder",
        }
    }
}

/// One notification to show. Text only: no image, no file path, no serial number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub kind: Kind,
    pub title: String,
    pub body: String,
    /// The job to open when it is clicked; None opens the queue.
    pub job: Option<u64>,
}

/// Which notifications the user wants, from Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub done: bool,
    pub failed: bool,
    pub stalled: bool,
    pub disconnected: bool,
    pub holder: bool,
    /// Stay quiet while Flexdrum is the frontmost app.
    pub background_only: bool,
    /// A running batch with no progress for this long is stalled.
    pub stall_after: Duration,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            done: true,
            failed: true,
            stalled: true,
            disconnected: true,
            holder: true,
            background_only: false,
            stall_after: Duration::from_secs(5 * 60),
        }
    }
}

impl Prefs {
    fn wants(&self, kind: Kind) -> bool {
        match kind {
            Kind::BatchDone => self.done,
            Kind::JobFailed => self.failed,
            Kind::Stalled => self.stalled,
            Kind::Disconnected => self.disconnected,
            Kind::HolderChanged => self.holder,
        }
    }
}

/// How a job ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved,
    Failed(String),
    /// The user stopped it.
    Canceled,
    /// The user took it out of the queue before it started.
    Removed,
}

/// The settings and the window at the moment of an event.
#[derive(Clone, Copy, Debug)]
pub struct Env<'a> {
    pub prefs: &'a Prefs,
    /// Flexdrum is the frontmost app.
    pub active: bool,
}

/// Failure notes sent for one batch; further failures only count in the summary, so a batch
/// that fails all the way through does not bury the Mac in banners.
pub const MAX_FAILURE_NOTES: usize = 3;

struct Run {
    started: Instant,
    /// Every job of the batch with its name, until it ends.
    pending: BTreeMap<u64, String>,
    /// How each job that has ended ended (removed jobs leave the batch and are not kept).
    ended: BTreeMap<u64, Outcome>,
    /// The job the scanner is on, for the stall text.
    current: Option<(u64, String)>,
    last_progress: Instant,
    stalled: bool,
    failure_notes: usize,
    disconnect_noted: bool,
    holder_noted: bool,
    done_noted: bool,
}

impl Run {
    fn count(&self, f: impl Fn(&Outcome) -> bool) -> usize {
        self.ended.values().filter(|o| f(o)).count()
    }
}

/// Follows the running batch and says what to notify.
#[derive(Default)]
pub struct Tracker {
    run: Option<Run>,
}

impl Tracker {
    /// A batch starts: its jobs (id and name) in order.
    pub fn start(&mut self, jobs: &[(u64, String)], now: Instant) {
        self.run = Some(Run {
            started: now,
            pending: jobs.iter().cloned().collect(),
            ended: BTreeMap::new(),
            current: None,
            last_progress: now,
            stalled: false,
            failure_notes: 0,
            disconnect_noted: false,
            holder_noted: false,
            done_noted: false,
        });
    }

    /// A batch is running and not all of its jobs have ended.
    pub fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|r| !r.pending.is_empty())
    }

    /// The scanner moved on (a new row, a progress step, a job started): a stall ends here, and
    /// a later one is a new stall.
    pub fn progress(&mut self, now: Instant) {
        if let Some(r) = self.run.as_mut() {
            r.last_progress = now;
            r.stalled = false;
        }
    }

    /// The scanner started job `job`.
    pub fn job_started(&mut self, job: u64, now: Instant) {
        self.progress(now);
        if let Some(r) = self.run.as_mut()
            && let Some(name) = r.pending.get(&job)
        {
            r.current = Some((job, name.clone()));
        }
    }

    /// Job `job` ended. Repeats for a job that already ended are ignored.
    pub fn job_ended(
        &mut self,
        job: u64,
        outcome: Outcome,
        now: Instant,
        env: Env,
    ) -> Vec<Notification> {
        let Some(r) = self.run.as_mut() else {
            return Vec::new();
        };
        let Some(name) = r.pending.remove(&job) else {
            return Vec::new();
        };
        r.last_progress = now;
        r.stalled = false;
        if r.current.as_ref().is_some_and(|(j, _)| *j == job) {
            r.current = None;
        }
        let mut out = Vec::new();
        match &outcome {
            Outcome::Removed => {}
            Outcome::Failed(cause) => {
                // Jobs a disconnect or a holder change left unscanned are already in its note.
                if r.failure_notes < MAX_FAILURE_NOTES && !r.disconnect_noted && !r.holder_noted {
                    r.failure_notes += 1;
                    out.push(Notification {
                        kind: Kind::JobFailed,
                        title: "Scan failed".into(),
                        body: format!("{name}: {}", plain_cause(cause)),
                        job: Some(job),
                    });
                }
                r.ended.insert(job, outcome);
            }
            _ => {
                r.ended.insert(job, outcome);
            }
        }
        if r.pending.is_empty() && !r.done_noted {
            r.done_noted = true;
            let saved = r.count(|o| *o == Outcome::Saved);
            let failed = r.count(|o| matches!(o, Outcome::Failed(_)));
            let canceled = r.count(|o| *o == Outcome::Canceled);
            // A canceled batch is the user's own doing. A single failed job already has its
            // failure note; anything bigger gets the summary.
            if canceled == 0 && (saved > 0 || r.ended.len() > 1) {
                out.push(Notification {
                    kind: Kind::BatchDone,
                    title: "Scan batch finished".into(),
                    body: summary(saved, failed, now.saturating_duration_since(r.started)),
                    job: None,
                });
            }
        }
        filter(out, env)
    }

    /// A timer tick: a running batch with no progress for the stall time is stalled, once.
    pub fn tick(&mut self, now: Instant, env: Env) -> Vec<Notification> {
        let Some(r) = self.run.as_mut() else {
            return Vec::new();
        };
        let quiet = now.saturating_duration_since(r.last_progress);
        if r.pending.is_empty() || r.stalled || quiet < env.prefs.stall_after {
            return Vec::new();
        }
        let (job, what) = match &r.current {
            Some((j, n)) => (Some(*j), format!("on {n}")),
            None => (None, "waiting to start the next frame".into()),
        };
        let out = filter(
            vec![Notification {
                kind: Kind::Stalled,
                title: "Scanner stalled".into(),
                body: format!("No progress {what} for {}.", duration_words(quiet)),
                job,
            }],
            env,
        );
        // A stall nobody was told about (the app was frontmost, or the kind is off) stays open
        // for the next tick.
        r.stalled = !out.is_empty();
        out
    }

    /// The scanner went away. Only news while a batch is unfinished, and once per batch.
    pub fn disconnected(&mut self, env: Env) -> Vec<Notification> {
        let Some(r) = self.run.as_mut() else {
            return Vec::new();
        };
        if r.pending.is_empty() || r.disconnect_noted {
            return Vec::new();
        }
        r.disconnect_noted = true;
        let left = r.pending.len();
        filter(
            vec![Notification {
                kind: Kind::Disconnected,
                title: "Scanner disconnected".into(),
                body: format!(
                    "{left} {} not scanned.",
                    if left == 1 {
                        "frame was"
                    } else {
                        "frames were"
                    }
                ),
                job: None,
            }],
            env,
        )
    }

    /// The holder is not the one the queued jobs need. Only news while a batch is unfinished,
    /// and once per batch. `left` is how many frames it kept from being scanned (the queue
    /// has not heard yet that the job before them was saved).
    pub fn holder_changed(&mut self, left: usize, env: Env) -> Vec<Notification> {
        let Some(r) = self.run.as_mut() else {
            return Vec::new();
        };
        if r.pending.is_empty() || r.holder_noted {
            return Vec::new();
        }
        r.holder_noted = true;
        filter(
            vec![Notification {
                kind: Kind::HolderChanged,
                title: "Holder changed".into(),
                body: format!(
                    "{left} {} not scanned. Put the right holder back and retry.",
                    if left == 1 {
                        "frame was"
                    } else {
                        "frames were"
                    }
                ),
                job: None,
            }],
            env,
        )
    }
}

/// Applies the user's choices: kinds they turned off, and the frontmost-app rule.
fn filter(notes: Vec<Notification>, env: Env) -> Vec<Notification> {
    if env.prefs.background_only && env.active {
        return Vec::new();
    }
    notes
        .into_iter()
        .filter(|n| env.prefs.wants(n.kind))
        .collect()
}

/// "3 frames saved in 12 min" or "2 saved, 1 failed in 12 min".
fn summary(saved: usize, failed: usize, took: Duration) -> String {
    let frames = |n: usize| if n == 1 { "frame" } else { "frames" };
    let took = duration_words(took);
    if failed == 0 {
        format!("{saved} {} saved in {took}.", frames(saved))
    } else {
        format!("{saved} saved, {failed} failed in {took}.")
    }
}

/// An error as one short plain line: the first line, without a closing period, at most 120
/// characters.
pub fn plain_cause(error: &str) -> String {
    let line = error.lines().next().unwrap_or("").trim();
    let line = line.trim_end_matches('.');
    if line.is_empty() {
        return "the scanner reported an error".into();
    }
    let mut chars = line.chars();
    let short: String = chars.by_ref().take(120).collect();
    if chars.next().is_some() {
        format!("{}...", short.trim_end())
    } else {
        short
    }
}

/// "45 s", "12 min", "2 h 5 min": minutes rounded to the nearest, never "0 min".
pub fn duration_words(d: Duration) -> String {
    let secs = d.as_secs();
    if secs < 60 {
        return format!("{secs} s");
    }
    let mins = (secs + 30) / 60;
    if mins < 60 {
        format!("{mins} min")
    } else if mins.is_multiple_of(60) {
        format!("{} h", mins / 60)
    } else {
        format!("{} h {} min", mins / 60, mins % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn jobs(n: u64) -> Vec<(u64, String)> {
        (1..=n).map(|i| (i, format!("Frame {i}"))).collect()
    }

    fn env(prefs: &Prefs) -> Env<'_> {
        Env {
            prefs,
            active: false,
        }
    }

    fn kinds(n: &[Notification]) -> Vec<Kind> {
        n.iter().map(|n| n.kind).collect()
    }

    #[test]
    fn three_jobs_with_one_failure_give_one_failure_and_one_done() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(3), t0);
        assert!(
            t.job_ended(1, Outcome::Saved, t0 + secs(60), env(&p))
                .is_empty()
        );
        let n = t.job_ended(
            2,
            Outcome::Failed("scanner did not respond.".into()),
            t0 + secs(90),
            env(&p),
        );
        assert_eq!(kinds(&n), [Kind::JobFailed]);
        assert_eq!(n[0].body, "Frame 2: scanner did not respond");
        assert_eq!(n[0].job, Some(2));
        let n = t.job_ended(3, Outcome::Saved, t0 + secs(180), env(&p));
        assert_eq!(kinds(&n), [Kind::BatchDone]);
        assert_eq!(n[0].body, "2 saved, 1 failed in 3 min.");
        assert_eq!(n[0].job, None);
    }

    #[test]
    fn a_clean_batch_gives_one_done() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(2), t0);
        t.job_ended(1, Outcome::Saved, t0, env(&p));
        let n = t.job_ended(2, Outcome::Saved, t0 + secs(7500), env(&p));
        assert_eq!(n[0].body, "2 frames saved in 2 h 5 min.");
        // Nothing more once the batch is over.
        assert!(t.job_ended(2, Outcome::Saved, t0, env(&p)).is_empty());
        assert!(!t.running());
    }

    #[test]
    fn one_job_that_fails_is_only_a_failure() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(1), t0);
        let n = t.job_ended(1, Outcome::Failed("no film".into()), t0, env(&p));
        assert_eq!(kinds(&n), [Kind::JobFailed]);
    }

    #[test]
    fn one_saved_frame_says_frame() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(1), t0);
        let n = t.job_ended(1, Outcome::Saved, t0 + secs(45), env(&p));
        assert_eq!(n[0].body, "1 frame saved in 45 s.");
    }

    #[test]
    fn a_failure_is_noted_once_per_job() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(2), t0);
        let f = || Outcome::Failed("x".into());
        assert_eq!(t.job_ended(1, f(), t0, env(&p)).len(), 1);
        assert!(t.job_ended(1, f(), t0, env(&p)).is_empty());
    }

    #[test]
    fn failures_past_the_cap_only_count_in_the_summary() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(5), t0);
        let mut notes = Vec::new();
        for j in 1..=5 {
            notes.extend(t.job_ended(j, Outcome::Failed("bad".into()), t0, env(&p)));
        }
        assert_eq!(
            kinds(&notes),
            [
                Kind::JobFailed,
                Kind::JobFailed,
                Kind::JobFailed,
                Kind::BatchDone
            ]
        );
        assert_eq!(notes[3].body, "0 saved, 5 failed in 0 s.");
    }

    #[test]
    fn a_canceled_batch_is_not_done() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(3), t0);
        t.job_ended(1, Outcome::Saved, t0, env(&p));
        t.job_ended(2, Outcome::Canceled, t0, env(&p));
        assert!(t.job_ended(3, Outcome::Canceled, t0, env(&p)).is_empty());
    }

    #[test]
    fn removing_the_last_waiting_job_finishes_the_batch() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(2), t0);
        t.job_ended(1, Outcome::Saved, t0, env(&p));
        let n = t.job_ended(2, Outcome::Removed, t0 + secs(30), env(&p));
        assert_eq!(kinds(&n), [Kind::BatchDone]);
        assert_eq!(n[0].body, "1 frame saved in 30 s.");
        // A batch whose only job was removed says nothing.
        t.start(&jobs(1), t0);
        assert!(t.job_ended(1, Outcome::Removed, t0, env(&p)).is_empty());
    }

    #[test]
    fn stalls_after_the_set_time_once_until_progress_resumes() {
        let p = Prefs {
            stall_after: secs(300),
            ..Prefs::default()
        };
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(2), t0);
        t.job_started(1, t0);
        assert!(t.tick(t0 + secs(299), env(&p)).is_empty());
        let n = t.tick(t0 + secs(300), env(&p));
        assert_eq!(kinds(&n), [Kind::Stalled]);
        assert_eq!(n[0].body, "No progress on Frame 1 for 5 min.");
        assert_eq!(n[0].job, Some(1));
        // Still stalled: no second note.
        assert!(t.tick(t0 + secs(900), env(&p)).is_empty());
        // It moves again, then stops again: a new stall.
        t.progress(t0 + secs(1000));
        assert!(t.tick(t0 + secs(1200), env(&p)).is_empty());
        assert_eq!(t.tick(t0 + secs(1300), env(&p)).len(), 1);
    }

    #[test]
    fn stall_time_follows_the_setting_at_several_speeds() {
        // A slow scan with steady progress never stalls; the same scan going quiet does, after
        // exactly the configured time, whatever the time between progress steps.
        for (step, stall) in [(2, 30), (20, 60), (90, 300), (400, 600)] {
            let p = Prefs {
                stall_after: secs(stall),
                ..Prefs::default()
            };
            let t0 = Instant::now();
            let mut t = Tracker::default();
            t.start(&jobs(1), t0);
            let mut now = t0;
            for _ in 0..50 {
                now += secs(step);
                t.progress(now);
                assert!(t.tick(now + secs(step), env(&p)).is_empty());
            }
            assert!(t.tick(now + secs(stall - 1), env(&p)).is_empty());
            assert_eq!(t.tick(now + secs(stall), env(&p)).len(), 1, "step {step}");
        }
    }

    #[test]
    fn no_stall_without_a_running_batch() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        assert!(t.tick(t0 + secs(9999), env(&p)).is_empty());
        t.start(&jobs(1), t0);
        t.job_ended(1, Outcome::Saved, t0, env(&p));
        assert!(t.tick(t0 + secs(9999), env(&p)).is_empty());
    }

    #[test]
    fn a_stall_between_jobs_has_no_job_to_open() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(2), t0);
        t.job_started(1, t0);
        t.job_ended(1, Outcome::Saved, t0, env(&p));
        let n = t.tick(t0 + secs(600), env(&p));
        assert_eq!(n[0].job, None);
        assert!(n[0].body.contains("waiting to start the next frame"));
    }

    #[test]
    fn disconnect_mid_batch_is_noted_once() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        assert!(t.disconnected(env(&p)).is_empty());
        t.start(&jobs(3), t0);
        t.job_ended(1, Outcome::Saved, t0, env(&p));
        let n = t.disconnected(env(&p));
        assert_eq!(kinds(&n), [Kind::Disconnected]);
        assert_eq!(n[0].body, "2 frames were not scanned.");
        assert!(t.disconnected(env(&p)).is_empty());
        // The frames it left fail without a note each; the batch summary still comes.
        let fail = || Outcome::Failed("not scanned".into());
        assert!(t.job_ended(2, fail(), t0, env(&p)).is_empty());
        assert_eq!(
            kinds(&t.job_ended(3, fail(), t0, env(&p))),
            [Kind::BatchDone]
        );
    }

    #[test]
    fn holder_change_mid_batch_is_noted_once_and_leaves_no_per_job_notes() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        assert!(t.holder_changed(2, env(&p)).is_empty());
        t.start(&jobs(3), t0);
        t.job_ended(1, Outcome::Saved, t0, env(&p));
        let n = t.holder_changed(2, env(&p));
        assert_eq!(kinds(&n), [Kind::HolderChanged]);
        assert_eq!(
            n[0].body,
            "2 frames were not scanned. Put the right holder back and retry."
        );
        assert!(t.holder_changed(2, env(&p)).is_empty());
        let fail = || Outcome::Failed("not scanned: the holder changed".into());
        assert!(t.job_ended(2, fail(), t0, env(&p)).is_empty());
        assert_eq!(
            kinds(&t.job_ended(3, fail(), t0, env(&p))),
            [Kind::BatchDone]
        );
        // Turned off in Settings: nothing is sent.
        let off = Prefs {
            holder: false,
            ..Prefs::default()
        };
        let mut t = Tracker::default();
        t.start(&jobs(2), t0);
        assert!(t.holder_changed(2, env(&off)).is_empty());
    }

    #[test]
    fn disconnect_after_the_batch_is_not_news() {
        let p = Prefs::default();
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(1), t0);
        t.job_ended(1, Outcome::Saved, t0, env(&p));
        assert!(t.disconnected(env(&p)).is_empty());
    }

    #[test]
    fn kinds_the_user_turned_off_are_not_sent() {
        let p = Prefs {
            done: false,
            failed: false,
            ..Prefs::default()
        };
        let t0 = Instant::now();
        let mut t = Tracker::default();
        t.start(&jobs(2), t0);
        assert!(
            t.job_ended(1, Outcome::Failed("x".into()), t0, env(&p))
                .is_empty()
        );
        assert!(t.job_ended(2, Outcome::Saved, t0, env(&p)).is_empty());
        // Stalls are still on.
        t.start(&jobs(1), t0);
        assert_eq!(t.tick(t0 + secs(600), env(&p)).len(), 1);
    }

    #[test]
    fn background_only_is_quiet_while_frontmost() {
        let p = Prefs {
            background_only: true,
            ..Prefs::default()
        };
        let t0 = Instant::now();
        let front = Env {
            prefs: &p,
            active: true,
        };
        let mut t = Tracker::default();
        t.start(&jobs(1), t0);
        assert!(t.tick(t0 + secs(600), front).is_empty());
        // Left in the background, the same stall is told on the next tick.
        assert_eq!(t.tick(t0 + secs(660), env(&p)).len(), 1);
        assert!(t.job_ended(1, Outcome::Saved, t0, front).is_empty());
    }

    #[test]
    fn plain_cause_is_short_and_one_line() {
        assert_eq!(plain_cause("  timed out.\nmore detail"), "timed out");
        assert_eq!(plain_cause(""), "the scanner reported an error");
        let long = "x".repeat(300);
        let c = plain_cause(&long);
        assert!(c.ends_with("...") && c.chars().count() == 123);
    }

    #[test]
    fn durations_read_as_words() {
        assert_eq!(duration_words(secs(0)), "0 s");
        assert_eq!(duration_words(secs(59)), "59 s");
        assert_eq!(duration_words(secs(60)), "1 min");
        assert_eq!(duration_words(secs(3600)), "1 h");
        assert_eq!(duration_words(secs(3600 + 20 * 60)), "1 h 20 min");
    }
}
