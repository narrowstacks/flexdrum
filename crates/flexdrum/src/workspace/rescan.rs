//! Scanning the same crops again (issue 717): after a batch, the crops stay on the preview, so
//! one more click on Scan would scan them again. A crop counts as scanned when a job made from
//! it finished and the scan it would make now is the same request (same place, dpi, zoom).
//!
//! The rule is a plain function so it tests without GPUI.

use flextight::scanner::ScanRequest;

use super::{JobState, Workspace};
use crate::batch::{Crop, PlannedJob};

/// For each of `crops` of preview `doc`, with `planned[n]` the request Scan would send now for
/// `crops[n]`: whether a finished job in `done` (its document, crop and request) already made
/// that scan.
pub(super) fn already_scanned<'a>(
    doc: u64,
    crops: &[Crop],
    planned: &[ScanRequest],
    done: impl Iterator<Item = (u64, Crop, &'a ScanRequest)> + Clone,
) -> Vec<bool> {
    crops
        .iter()
        .zip(planned)
        .map(|(c, req)| {
            done.clone()
                .any(|(d, dc, r)| d == doc && dc == *c && same_scan(r, req))
        })
        .collect()
}

/// Two requests make the same scan: the same place on the film, dpi and zoom. The focus line
/// is left out, because autofocus on the preview can pick another line for the same crop.
fn same_scan(a: &ScanRequest, b: &ScanRequest) -> bool {
    (a.crop_left, a.crop_top, a.crop_width, a.crop_height)
        == (b.crop_left, b.crop_top, b.crop_width, b.crop_height)
        && a.dpi == b.dpi
        && a.zoom_to_crop == b.zoom_to_crop
        && a.preview == b.preview
}

impl Workspace {
    /// Which of the crops Scan works from are already scanned with these settings, for `jobs`
    /// as [`Workspace::jobs`] planned them (passed in, so callers that have them do not plan
    /// the batch again).
    pub(super) fn crops_already_scanned(&self, jobs: &[PlannedJob]) -> Vec<bool> {
        let Some((doc, crops)) = self.batch_crops() else {
            return Vec::new();
        };
        if !self.queue_has_done() {
            return vec![false; crops.len()];
        }
        let planned: Vec<ScanRequest> = jobs.iter().map(|j| j.request.clone()).collect();
        let done = self.queue.iter().filter_map(|q| {
            let (d, c) = self.job_crops.get(&q.id)?;
            matches!(q.state, JobState::Done(_)).then_some((*d, *c, &q.job.request))
        });
        already_scanned(doc, &crops, &planned, done)
    }

    /// A job in the queue finished: only then can a crop be scanned already.
    pub(super) fn queue_has_done(&self) -> bool {
        self.queue
            .iter()
            .any(|q| matches!(q.state, JobState::Done(_)))
    }

    /// Of `jobs` (Scan's crops, as [`Workspace::jobs`] planned them), the ones Scan runs, each
    /// with its index among `jobs` (its crop and name): the crops not scanned yet with these
    /// settings, so a batch with one failed crop does not scan the saved ones again (issue
    /// 736). When every crop is scanned, all of them, and Scan says "again".
    /// When some crops stay out, the others are named again, so the roll frame and the counters
    /// in their names count only the jobs that run.
    /// Crops picked with Shift-click (issue 787) win over both: Scan scans exactly those.
    pub(super) fn to_scan(&self, jobs: Vec<PlannedJob>) -> Vec<(usize, PlannedJob)> {
        let picked = self.picked_crops();
        let total = jobs.len();
        let keep: Vec<bool> = if picked.is_empty() {
            let scanned = self.crops_already_scanned(&jobs);
            let again = !scanned.is_empty() && scanned.iter().all(|&s| s);
            (0..total)
                .map(|i| again || !scanned.get(i).copied().unwrap_or(false))
                .collect()
        } else {
            (0..total).map(|i| picked.contains(&i)).collect()
        };
        let (crops, mut run): (Vec<usize>, Vec<PlannedJob>) = jobs
            .into_iter()
            .enumerate()
            .filter(|(i, _)| keep[*i])
            .unzip();
        if run.len() < total {
            self.name_jobs_of(&mut run, &crops, None, crate::clock::now());
        }
        crops.into_iter().zip(run).collect()
    }

    /// The jobs a click on Scan would queue now: [`Workspace::to_scan`] of all the crops.
    pub(super) fn scan_jobs(&self) -> Vec<PlannedJob> {
        self.to_scan(self.jobs())
            .into_iter()
            .map(|(_, j)| j)
            .collect()
    }

    /// Every crop of `jobs` is already scanned with these settings: Scan says "again".
    /// Picked crops are scanned as picked, so Scan does not say "again" then.
    pub(super) fn scan_is_again(&self, jobs: &[PlannedJob]) -> bool {
        if !self.picked_crops().is_empty() {
            return false;
        }
        let scanned = self.crops_already_scanned(jobs);
        !scanned.is_empty() && scanned.iter().all(|&s| s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop(x: f32) -> Crop {
        Crop { x, ..Crop::WHOLE }
    }

    fn req(dpi: f32) -> ScanRequest {
        ScanRequest {
            dpi: Some(dpi),
            ..ScanRequest::whole_frame(flextight::frames::FRAMES_848[0])
        }
    }

    #[test]
    fn a_crop_is_scanned_only_with_the_same_request() {
        let (a, b) = (crop(0.1), crop(0.5));
        let r3200 = req(3200.0);
        let done = [(7, a, &r3200)];
        let crops = [a, b];
        assert_eq!(
            already_scanned(7, &crops, &[req(3200.0), req(3200.0)], done.iter().copied()),
            [true, false]
        );
        // Another dpi now: a new scan, not the same one again.
        assert_eq!(
            already_scanned(7, &crops, &[req(1600.0), req(1600.0)], done.iter().copied()),
            [false, false]
        );
        // Autofocus may pick another focus line for the same crop: still the same scan.
        let refocused = ScanRequest {
            focus_line_cm: Some(1.5),
            ..req(3200.0)
        };
        assert_eq!(
            already_scanned(7, &crops[..1], &[refocused], done.iter().copied()),
            [true]
        );
        // Another preview's crop at the same place does not count.
        assert_eq!(
            already_scanned(8, &crops, &[req(3200.0), req(3200.0)], done.iter().copied()),
            [false, false]
        );
    }
}
