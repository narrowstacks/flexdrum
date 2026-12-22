//! A batch's roll fit (#319): the frames of one batch that start from the preview's Print or
//! Flat look land one at a time, each with its own fit; once the batch is over (finished,
//! canceled or failed part way) the frames that were saved share one roll fit over their own
//! scans (`finish::batch_roll`), as Fit roll over marked scans does, and are saved again.
//! "Fit each scan on its own" in Settings > Scan leaves each frame with its own fit.

use flexdrum_acquisition::finish::{BatchFrame, batch_roll, shares_batch_roll};
use flexdrum_imaging::develop;
use flexdrum_imaging::settings::ImageSetting;
use gpui_kit::*;

use super::{JobState, Workspace};
use crate::doc::Step;

/// The batch the roll fit waits on.
#[derive(Default)]
pub(super) struct BatchRoll {
    /// The batch's jobs.
    jobs: Vec<u64>,
    /// The preview's look its frames start from, when it is Print or Flat.
    look: Option<ImageSetting>,
    /// Scans landed from that look: (job, document id).
    landed: Vec<(u64, u64)>,
}

/// Whether a job is over: it ended one way or another, or left the queue.
fn job_over(state: Option<&JobState>) -> bool {
    !matches!(
        state,
        Some(JobState::Waiting | JobState::Scanning | JobState::Saving)
    )
}

impl BatchRoll {
    /// A batch starts with `jobs`, its frames from the preview's `look`. Jobs added to a batch
    /// still running join it and keep its look.
    fn begin(&mut self, look: Option<ImageSetting>, jobs: impl IntoIterator<Item = u64>) {
        if self.jobs.is_empty() {
            *self = BatchRoll {
                look: look.filter(|s| develop::negative_params(s).is_some()),
                ..BatchRoll::default()
            };
        }
        self.jobs.extend(jobs);
    }

    /// A scan of `job` landed (saved and opened) as document `doc`; ignored for other jobs.
    fn landed(&mut self, job: u64, doc: u64) {
        if self.jobs.contains(&job) {
            self.landed.push((job, doc));
        }
    }

    /// Once every job of the batch is over (`state` of a job, None when it left the queue), ends
    /// the batch: its Print or Flat look and the documents its finished jobs landed, in order.
    /// None while a job runs, with no batch, or when the look was not Print or Flat.
    fn finish<'a>(
        &mut self,
        state: impl Fn(u64) -> Option<&'a JobState>,
    ) -> Option<(ImageSetting, Vec<u64>)> {
        if self.jobs.is_empty() || !self.jobs.iter().all(|&j| job_over(state(j))) {
            return None;
        }
        let BatchRoll { look, landed, .. } = std::mem::take(self);
        let docs = landed
            .into_iter()
            .filter(|&(job, _)| matches!(state(job), Some(JobState::Done(_))))
            .map(|(_, doc)| doc)
            .collect();
        Some((look?, docs))
    }
}

impl Workspace {
    /// A batch starts: its jobs (added to a batch still running) and the look its frames share.
    pub(super) fn begin_batch_roll(&mut self, jobs: impl IntoIterator<Item = u64>) {
        self.batch_roll.begin(self.batch_setting.clone(), jobs);
    }

    /// A scan of the batch landed (saved and opened) from the preview's look.
    pub(super) fn batch_scan_landed(&mut self, job: u64, doc: u64) {
        self.batch_roll.landed(job, doc);
    }

    /// Once the batch is over: the roll fit over its saved Print and Flat frames, one undo step
    /// each, and those frames saved again.
    pub(super) fn finish_batch_roll(&mut self, cx: &mut Context<Self>) {
        let queue = &self.queue;
        let Some((look, docs)) = self
            .batch_roll
            .finish(|job| queue.iter().find(|q| q.id == job).map(|q| &q.state))
        else {
            return;
        };
        let members: Vec<usize> = docs
            .iter()
            .filter_map(|doc| self.docs.iter().position(|d| d.id == *doc))
            .filter(|&i| shares_batch_roll(&look, &self.docs[i].setting()))
            .collect();
        let settings: Vec<ImageSetting> = members.iter().map(|&i| self.docs[i].setting()).collect();
        let frames: Vec<BatchFrame> = members
            .iter()
            .zip(&settings)
            .map(|(&i, s)| BatchFrame {
                setting: s,
                image: self.docs[i].view(),
                size_cm: self.docs[i].size_cm(),
            })
            .collect();
        let alone = self.settings.batch.fit_each_scan_alone;
        let Some(fit) = batch_roll(&look, &frames, alone) else {
            return;
        };
        let id = self.roll_fit_id(&members, false);
        let n = members.len() as u32;
        self.edit_docs(&members, Step::New, cx, |s| {
            develop::join_roll(s, &id, n, &fit, false)
        });
        for &i in &members {
            self.save_in_place(i, cx);
        }
        self.status = format!("Roll {id}: the batch's {n} frames share one fit.");
        self.pending_slider_sync = true;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{BatchRoll, JobState, job_over};
    use flexdrum_imaging::develop::{self, EngineKind, Film, FitHints};
    use flexdrum_imaging::image::Image;
    use flexdrum_imaging::settings::ImageSetting;
    use flexdrum_imaging::workflow::default_setting;

    /// A Print look fitted on a plain gradient.
    fn print_look() -> ImageSetting {
        let mut img = Image::new(64, 64);
        for y in 0..64 {
            let v = (2000 + y * 200) as u16;
            img.row_mut(y).iter_mut().for_each(|p| *p = v);
        }
        let base = default_setting(Film::ColorNegative);
        let s =
            develop::fit_with(base, EngineKind::Print, &img, true, FitHints::default()).unwrap();
        assert!(develop::negative_params(&s).is_some());
        s
    }

    fn done() -> JobState {
        JobState::Done("x.fff".into())
    }

    #[test]
    fn a_batch_ends_once_every_job_is_over_with_the_docs_its_finished_jobs_landed() {
        let look = print_look();
        let mut b = BatchRoll::default();
        b.begin(Some(look.clone()), [1, 2]);
        // Jobs added to the running batch join it; their look does not replace its own.
        b.begin(Some(default_setting(Film::Positive)), [3]);
        b.landed(1, 10);
        b.landed(9, 90);
        b.landed(2, 20);
        let states = [done(), JobState::Scanning, JobState::Canceled];
        assert_eq!(b.finish(|j| states.get(j as usize - 1)), None, "job 2 runs");
        let states = [done(), JobState::Canceled, done()];
        let (got, docs) = b.finish(|j| states.get(j as usize - 1)).unwrap();
        assert_eq!(got, look);
        assert_eq!(docs, [10], "a canceled job's scan and other jobs' stay out");
        assert_eq!(b.finish(|_| None), None, "the batch is over");
    }

    #[test]
    fn a_batch_from_a_classic_look_ends_with_nothing_to_share() {
        let mut b = BatchRoll::default();
        b.begin(Some(default_setting(Film::Positive)), [1]);
        b.landed(1, 10);
        assert_eq!(b.finish(|_| None), None);
        assert!(b.jobs.is_empty(), "but it ended");
    }

    #[test]
    fn a_job_is_over_once_it_ended_or_left_the_queue() {
        for open in [JobState::Waiting, JobState::Scanning, JobState::Saving] {
            assert!(!job_over(Some(&open)));
        }
        for over in [
            JobState::Done("x.fff".into()),
            JobState::Canceled,
            JobState::Removed,
        ] {
            assert!(job_over(Some(&over)));
        }
        assert!(job_over(None));
    }
}
