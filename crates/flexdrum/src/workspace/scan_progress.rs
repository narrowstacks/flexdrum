//! How far a batch scan has got: the Scan button's "Scanning 42%" and the caption under it
//! ("1/2 · 3 min left"), the progress rings on the filmstrip cards the batch is scanning, and
//! per-job progress for the queue popover.
//!
//! The scanner thread reports one fraction for the whole run (each job an equal share), so a
//! job's own fraction and the time left both come from it.
//!
//! That report is [`ScannerProgress`], an entity of its own: a `Progress` event, one per band,
//! notifies it and not `Workspace`, so only the readouts observing it draw again (see
//! `regions.rs`), not the panels around them.

use std::cell::Cell;
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui_kit::component::Sizable;
use gpui_kit::component::plot::shape::{Arc, ArcData};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{JobState, Workspace};
use crate::batch::Crop;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, effects, icon, palette};

/// The scanner's latest report: how far (0..1) and what it is doing. The one copy every readout
/// draws from.
#[derive(Default)]
pub(super) struct ScannerProgress(Option<(f32, String)>);

/// A batch as it was started: the ids of its jobs (allocated in a row), and when its progress
/// started moving.
pub(super) struct ScanRun {
    /// When the run's progress first moved, and from where: the time left is measured from
    /// there, so calibration, the lamp warm-up and the first autofocus (which report no
    /// progress) do not count as scanning slowly.
    moving: Cell<Option<(Instant, f32)>>,
    jobs: Range<u64>,
    /// The jobs in the order the scanner takes them (the drag-reordered one), for each job's
    /// share of the run's progress.
    order: Vec<u64>,
}

impl ScanRun {
    pub(super) fn new(jobs: Range<u64>) -> Self {
        Self {
            moving: Cell::new(None),
            order: jobs.clone().collect(),
            jobs,
        }
    }

    /// Job `job` now runs where `onto` does: before it when it came from below, after it when it
    /// came from above.
    pub(super) fn move_job(&mut self, job: u64, onto: u64) {
        let (Some(from), Some(to)) = (
            self.order.iter().position(|j| *j == job),
            self.order.iter().position(|j| *j == onto),
        ) else {
            return;
        };
        self.order.remove(from);
        let at = self
            .order
            .iter()
            .position(|j| *j == onto)
            .map_or(self.order.len(), |p| p + usize::from(from < to));
        self.order.insert(at, job);
    }

    /// The run as a whole, from the queue's jobs (id and state) and the scanner's report of
    /// the run (`fraction`, 0..1) at `now`; None once none of its jobs waits or scans.
    pub(super) fn progress<'a>(
        &self,
        queue: impl IntoIterator<Item = (u64, &'a JobState)>,
        fraction: f32,
        now: Instant,
    ) -> Option<BatchProgress> {
        let jobs: Vec<&JobState> = queue
            .into_iter()
            .filter(|(id, s)| self.jobs.contains(id) && !matches!(s, JobState::Removed))
            .map(|(_, s)| s)
            .collect();
        let open = |s: &&JobState| matches!(s, JobState::Waiting | JobState::Scanning);
        let index = jobs.iter().position(open)? + 1;
        let fraction = fraction.clamp(0.0, 1.0);
        if self.moving.get().is_none() && fraction > 0.0 {
            self.moving.set(Some((now, fraction)));
        }
        let left = self.moving.get().and_then(|(since, from)| {
            estimate_left(
                now.saturating_duration_since(since),
                fraction - from,
                1.0 - fraction,
            )
        });
        Some(BatchProgress {
            index,
            total: jobs.len(),
            fraction,
            left,
        })
    }
}

/// Where one job of a batch is, for its filmstrip ring and a queue row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum JobPhase {
    Queued,
    /// Scanning, with the job's own progress (0..1).
    Scanning(f32),
    Saving,
    Done,
    Failed,
    Canceled,
}

/// The running batch as a whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BatchProgress {
    /// The job scanning now, from 1.
    pub index: usize,
    pub total: usize,
    /// The whole batch, 0..1.
    pub fraction: f32,
    pub left: Option<Duration>,
}

impl BatchProgress {
    /// The Scan button while the batch runs: "Scanning 42%", short enough for the footer.
    pub(super) fn button_label(&self) -> String {
        let percent = crate::i18n::decimal(f64::from(self.fraction * 100.0), 0);
        t!("progress-scanning", percent = percent)
    }

    /// The caption under the button: "1/2 · 3 min left". A single job leaves out "1/1", and
    /// before there is an estimate the time is left out.
    pub(super) fn caption(&self) -> String {
        let mut parts = Vec::new();
        if self.total > 1 {
            parts.push(format!("{}/{}", self.index, self.total));
        }
        match self.left {
            Some(left) => parts.push(time_left(left)),
            None => parts.push(t!("progress-estimating")),
        }
        parts.join(" \u{b7} ")
    }
}

/// Time left at the rate `done` (a share of the run) took `elapsed`, for the share `left`; once
/// there is enough to go on: at least 2% and 3 seconds of it.
pub(super) fn estimate_left(elapsed: Duration, done: f32, left: f32) -> Option<Duration> {
    if done < 0.02 || left <= 0.0 || elapsed < Duration::from_secs(3) {
        return None;
    }
    Some(elapsed.mul_f32(left / done))
}

/// "less than 1 min left", "3 min left" (rounded up), "1 h 5 min left".
pub(super) fn time_left(d: Duration) -> String {
    let secs = d.as_secs();
    if secs < 60 {
        return t!("progress-under-minute");
    }
    let mins = secs.div_ceil(60);
    let (h, m) = (mins / 60, mins % 60);
    if mins < 60 {
        t!("progress-minutes-left", m = mins)
    } else {
        t!("progress-hours-left", h = h, m = m)
    }
}

/// A progress ring filling `value` (0..1) of the way round from the top. Drawn as it stands,
/// with no easing: the filmstrip is a cached view, which an animation frame does not redraw.
fn ring(value: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let stroke = 3.5;
            let r = bounds.size.width.min(bounds.size.height).as_f32() / 2.0;
            let arc = Arc::new().inner_radius(r - stroke).outer_radius(r);
            let tau = std::f32::consts::TAU;
            arc.paint(
                &ArcData::new(&(), 0, 1.0, 0.0, tau),
                color.opacity(0.25),
                &bounds,
                window,
            );
            if value > 0.0 {
                arc.paint(
                    &ArcData::new(&(), 1, value, 0.0, value.min(1.0) * tau),
                    color,
                    &bounds,
                    window,
                );
            }
        },
    )
    .absolute()
    .size_full()
}

impl Workspace {
    /// The scanner's latest report, while it works.
    pub(super) fn progress<'a>(&self, cx: &'a App) -> Option<&'a (f32, String)> {
        self.progress.read(cx).0.as_ref()
    }

    /// Records the scanner's report, redrawing the readouts that observe it.
    pub(super) fn set_progress(&self, report: Option<(f32, String)>, cx: &mut App) {
        self.progress.update(cx, |p, cx| {
            p.0 = report;
            cx.notify();
        });
    }

    /// The running batch, while one scans; None while idle or previewing.
    pub(super) fn batch_progress(&self, cx: &App) -> Option<BatchProgress> {
        let run = self.scan_run.as_ref().filter(|_| self.busy)?;
        run.progress(
            self.queue.iter().map(|q| (q.id, &q.state)),
            self.progress(cx).map_or(0.0, |(f, _)| *f),
            Instant::now(),
        )
    }

    /// A batch is scanning: the Scan button shows its progress instead of starting another.
    pub(super) fn scan_running(&self, cx: &App) -> bool {
        self.batch_progress(cx).is_some()
    }

    /// What the Scan button says: the scan it would start, or how far the running batch is.
    pub(super) fn scan_button_text(&self, cx: &App) -> String {
        match self.batch_progress(cx) {
            Some(b) => b.button_label(),
            None => self.footer_scan_label(),
        }
    }

    /// The label, in tabular figures. Its width is fixed by the widest text it can show (the
    /// idle label and "Scanning 100%"), so the button keeps one width for the whole scan and
    /// never cuts the label off.
    pub(super) fn scan_button_content(&self, cx: &App) -> AnyElement {
        let widest = t!(
            "progress-scanning",
            percent = crate::i18n::decimal(100.0, 0)
        );
        // Takes width, no height: sets the label's width without being seen.
        let sizer = |text: String| {
            div()
                .h_0()
                .flex_shrink_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(text)
        };
        // Worked out once: the idle label sizes the button and, while idle, is its text.
        let idle = self.footer_scan_label();
        let text = match self.batch_progress(cx) {
            Some(b) => b.button_label(),
            None => idle.clone(),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .numeric()
            .child(sizer(idle))
            .child(sizer(widest))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .child(text),
            )
            .into_any_element()
    }

    /// One job's own progress (0..1) while it scans, from the run's.
    fn job_fraction(&self, job: u64, cx: &App) -> Option<f32> {
        let run = self.scan_run.as_ref().filter(|r| r.jobs.contains(&job))?;
        let (f, _) = self.progress(cx)?;
        let n = run.order.len() as f32;
        let at = run.order.iter().position(|j| *j == job)? as f32;
        Some((f * n - at).clamp(0.0, 1.0))
    }

    /// Where job `job` is, or None when it is not in the queue (or was removed from it).
    pub(super) fn job_phase(&self, job: u64, cx: &App) -> Option<JobPhase> {
        let q = self.queue.iter().find(|q| q.id == job)?;
        Some(match &q.state {
            JobState::Waiting => JobPhase::Queued,
            JobState::Scanning => JobPhase::Scanning(self.job_fraction(job, cx).unwrap_or(0.0)),
            JobState::Saving => JobPhase::Saving,
            JobState::Done(_) => JobPhase::Done,
            JobState::Failed(_) => JobPhase::Failed,
            JobState::Canceled => JobPhase::Canceled,
            JobState::Removed => return None,
        })
    }

    /// The latest job scanning preview `doc`'s crop `crop`, or (None) its whole frame.
    fn job_for_cell(&self, doc: u64, crop: Option<Crop>, cx: &App) -> Option<u64> {
        self.job_crops
            .iter()
            // The look may change after queuing; the place on the film is what matches.
            .filter(|(_, (d, c))| {
                *d == doc
                    && crop.is_none_or(|crop| {
                        Crop {
                            look: c.look,
                            ..crop
                        } == *c
                    })
            })
            .map(|(job, _)| *job)
            .filter(|job| self.job_phase(*job, cx).is_some())
            .max()
    }

    /// The overlay a filmstrip thumbnail gets while its scan is queued or running (a ring, with
    /// the percentage), then a done or error mark until the queue is cleared.
    pub(super) fn job_ring(&self, doc: u64, crop: Option<Crop>, cx: &App) -> Option<AnyElement> {
        let p = palette(cx);
        let job = self.job_for_cell(doc, crop, cx)?;
        let phase = self.job_phase(job, cx)?;
        // The style's glow on the accent rings, over a dark disc that keeps it off the middle
        // (GPUI draws a glow under the whole element) and the percentage readable.
        let glow = effects::progress_glow(&p);
        let ring = |value: f32, color: Hsla, inner: AnyElement| {
            let lit = color == p.accent && !glow.is_empty();
            div()
                .relative()
                .size(px(34.))
                .flex()
                .items_center()
                .justify_center()
                .when(lit, |d| {
                    d.rounded_full()
                        .shadow(glow.clone())
                        .bg(gpui_kit::black().opacity(0.9))
                })
                .child(ring(value, color))
                .child(inner)
                .into_any_element()
        };
        let mark = |name: IconName, bg: Hsla, fg: Hsla| {
            div()
                .size(px(22.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(bg)
                .child(icon(name).xsmall().text_color(fg))
                .into_any_element()
        };
        let pct = |f: f32| {
            div()
                .text_role(TextRole::Caption, cx)
                .numeric()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui_kit::white())
                .child(format!("{:.0}%", f * 100.0))
                .into_any_element()
        };
        let (scrim, body) = match phase {
            JobPhase::Queued => (
                0.45,
                ring(
                    0.0,
                    gpui_kit::white().opacity(0.6),
                    icon(IconName::Clock)
                        .xsmall()
                        .text_color(gpui_kit::white().opacity(0.8))
                        .into_any_element(),
                ),
            ),
            JobPhase::Scanning(f) => (0.45, ring(f, p.accent, pct(f))),
            JobPhase::Saving => (
                0.45,
                ring(
                    1.0,
                    p.accent,
                    icon(IconName::Save)
                        .xsmall()
                        .text_color(gpui_kit::white())
                        .into_any_element(),
                ),
            ),
            JobPhase::Done => (0.0, mark(IconName::Check, p.ok, gpui_kit::black())),
            // Not an x, which the card's close button uses (issue 738): the warning triangle of
            // the preview's "1 failed" badge, and a dash for a canceled scan.
            JobPhase::Failed => (
                0.25,
                mark(IconName::TriangleAlert, p.danger, gpui_kit::white()),
            ),
            JobPhase::Canceled => (0.25, mark(IconName::Minus, p.raised, p.muted)),
        };
        let done = phase == JobPhase::Done;
        Some(
            crate::workspace::testid::tid(
                format_args!("job-ring-{job}"),
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui_kit::black().opacity(scrim))
                    // A finished scan only gets a small mark in the corner (the close button
                    // has the top right): the crop shows again.
                    .when(done, |d| d.items_end().justify_end().p(px(4.)))
                    .child(body),
            )
            .into_any_element(),
        )
    }

    /// Test state: the Scan button text, the caption under it and each queued job's phase.
    pub(super) fn scan_progress_state(&self, cx: &App) -> String {
        let p = palette(cx);
        let mut out = format!(
            "scan button: {}\nscan caption: {}\nscan glow: {:?} pulse={} reduce_motion={}\n",
            self.scan_button_text(cx),
            self.scan_footer_caption(cx),
            self.scan_glow_kind(cx),
            effects::scan_pulse(&p),
            cx.reduce_motion(),
        );
        for q in &self.queue {
            if let Some(phase) = self.job_phase(q.id, cx) {
                let phase = match phase {
                    JobPhase::Scanning(f) => format!("Scanning {:.0}%", f * 100.0),
                    other => format!("{other:?}"),
                };
                out += &format!("job phase {}: {phase}\n", q.id);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{BatchProgress, Duration, Instant, JobState, ScanRun, estimate_left, time_left};

    #[test]
    fn no_estimate_until_enough_is_done() {
        assert_eq!(estimate_left(Duration::from_secs(60), 0.01, 0.99), None);
        assert_eq!(estimate_left(Duration::from_secs(2), 0.5, 0.5), None);
        assert_eq!(estimate_left(Duration::from_secs(60), 1.0, 0.0), None);
        assert_eq!(
            estimate_left(Duration::from_secs(60), 0.25, 0.75),
            Some(Duration::from_secs(180))
        );
    }

    /// The 848's 3200 dpi scan as timed: 12 s of calibration at 0%, then 6803 lines in 176 s.
    /// At 10% the estimate is the lines' own rate, not one dragged down by the calibration.
    #[test]
    fn calibration_before_the_first_line_does_not_count_against_the_rate() {
        let run = ScanRun::new(0..1);
        let t0 = Instant::now();
        let queue = [(0, &JobState::Scanning)];
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        assert_eq!(run.progress(queue, 0.0, at(5.0)).unwrap().left, None);
        run.progress(queue, 0.001, at(12.0));
        let left = run
            .progress(queue, 0.1, at(12.0 + 17.6))
            .unwrap()
            .left
            .unwrap();
        // 158 s of lines are left; counting the calibration said about 266 s.
        assert!((left.as_secs_f32() - 158.0).abs() < 3.0, "{left:?}");
    }

    #[test]
    fn time_left_rounds_minutes_up() {
        assert_eq!(time_left(Duration::from_secs(20)), "less than 1 min left");
        assert_eq!(time_left(Duration::from_secs(61)), "2 min left");
        assert_eq!(time_left(Duration::from_secs(180)), "3 min left");
        assert_eq!(time_left(Duration::from_secs(3900)), "1 h 5 min left");
    }

    #[test]
    fn a_run_counts_its_jobs_left_in_the_queue_and_ends_when_none_is_open() {
        let run = ScanRun::new(10..14);
        let t0 = Instant::now();
        // Lines start arriving 30 s in, at 5%.
        let _ = run.progress(
            [(12, &JobState::Scanning)],
            0.05,
            t0 + Duration::from_secs(30),
        );
        let later = t0 + Duration::from_secs(90);
        let (done, removed) = (JobState::Done("a.tif".into()), JobState::Removed);
        let (scanning, waiting) = (JobState::Scanning, JobState::Waiting);
        let other = JobState::Waiting;
        // Job 11 was removed and job 99 is not this run's.
        let queue = [
            (10, &done),
            (11, &removed),
            (12, &scanning),
            (99, &other),
            (13, &waiting),
        ];
        assert_eq!(
            run.progress(queue, 0.25, later),
            Some(BatchProgress {
                index: 2,
                total: 3,
                fraction: 0.25,
                // 20% in the 60 s since lines started: 75% takes 225 s more.
                left: Some(Duration::from_secs(225)),
            })
        );
        // A report past the end reads as the whole run.
        assert_eq!(run.progress(queue, 1.5, later).unwrap().fraction, 1.0);
        let finished = [(10, &done), (12, &done)];
        assert_eq!(run.progress(finished, 1.0, later), None);
    }

    #[test]
    fn button_shows_percent_and_caption_the_rest() {
        let b = BatchProgress {
            index: 1,
            total: 2,
            fraction: 0.42,
            left: Some(Duration::from_secs(170)),
        };
        assert_eq!(b.button_label(), "Scanning 42%");
        assert_eq!(b.caption(), "1/2 \u{b7} 3 min left");
        let one = BatchProgress {
            total: 1,
            left: None,
            ..b
        };
        assert_eq!(one.button_label(), "Scanning 42%");
        assert_eq!(one.caption(), "time left not known yet");
    }
}
