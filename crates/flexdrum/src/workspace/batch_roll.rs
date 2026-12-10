//! A batch's roll fit (#319): the frames of one batch that start from the preview's Print or
//! Flat look land one at a time, each with its own fit; once the batch is over (finished,
//! canceled or failed part way) the frames that were saved share one roll fit over their own
//! scans (`finish::batch_roll`), as Fit roll over marked scans does, and are saved again.
//! "Fit each scan on its own" in Settings > Scanning leaves each frame with its own fit.

use flexdrum_acquisition::finish::{BatchFrame, batch_roll};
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

impl Workspace {
    /// A batch starts: its jobs (added to a batch still running) and the look its frames share.
    pub(super) fn begin_batch_roll(&mut self, jobs: impl IntoIterator<Item = u64>) {
        let look = self
            .batch_setting
            .clone()
            .filter(|s| develop::negative_params(s).is_some());
        let open = !self.batch_roll.jobs.is_empty();
        if !open {
            self.batch_roll = BatchRoll {
                look,
                ..BatchRoll::default()
            };
        }
        self.batch_roll.jobs.extend(jobs);
    }

    /// A scan of the batch landed (saved and opened) from the preview's look.
    pub(super) fn batch_scan_landed(&mut self, job: u64, doc: u64) {
        if self.batch_roll.jobs.contains(&job) {
            self.batch_roll.landed.push((job, doc));
        }
    }

    /// Once the batch is over: the roll fit over its saved frames, one undo step each, and
    /// those frames saved again.
    pub(super) fn finish_batch_roll(&mut self, cx: &mut Context<Self>) {
        let b = &self.batch_roll;
        if b.jobs.is_empty() {
            return;
        }
        let state = |job: u64| self.queue.iter().find(|q| q.id == job).map(|q| &q.state);
        if !b.jobs.iter().all(|&j| job_over(state(j))) {
            return;
        }
        let BatchRoll { look, landed, .. } = std::mem::take(&mut self.batch_roll);
        let Some(look) = look else { return };
        let members: Vec<usize> = landed
            .iter()
            .filter(|(job, _)| matches!(state(*job), Some(JobState::Done(_))))
            .filter_map(|(_, doc)| self.docs.iter().position(|d| d.id == *doc))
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
        let members: Vec<usize> = members
            .into_iter()
            .filter(|&i| develop::negative_params(&self.docs[i].setting()).is_some())
            .collect();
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
    use super::{JobState, job_over};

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
