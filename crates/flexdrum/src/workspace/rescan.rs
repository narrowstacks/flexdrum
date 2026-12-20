//! Scanning the same crops again (issue 717): after a batch, the crops stay on the preview, so
//! one more click on Scan would scan them again. A crop counts as scanned when a job made from
//! it finished and the scan it would make now is the same request (same place, dpi, zoom).
//!
//! The rule is a plain function so it tests without GPUI.

use flextight::scanner::ScanRequest;

use super::{JobState, Workspace};
use crate::batch::Crop;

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
            let now = serde_json::to_value(req).ok();
            done.clone()
                .any(|(d, dc, r)| d == doc && dc == *c && serde_json::to_value(r).ok() == now)
        })
        .collect()
}

impl Workspace {
    /// Which of the crops Scan works from are already scanned with these settings, in the
    /// order of [`Workspace::jobs`].
    pub(super) fn crops_already_scanned(&self) -> Vec<bool> {
        let Some((doc, crops)) = self.batch_crops() else {
            return Vec::new();
        };
        let planned: Vec<ScanRequest> = self.jobs().into_iter().map(|j| j.request).collect();
        let done = self.queue.iter().filter_map(|q| {
            let (d, c) = self.job_crops.get(&q.id)?;
            matches!(q.state, JobState::Done(_)).then_some((*d, *c, &q.job.request))
        });
        already_scanned(doc, &crops, &planned, done)
    }

    /// Every crop Scan would scan is already scanned with these settings: Scan says "again".
    pub(super) fn scan_is_again(&self) -> bool {
        let scanned = self.crops_already_scanned();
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
        // Another preview's crop at the same place does not count.
        assert_eq!(
            already_scanned(8, &crops, &[req(3200.0), req(3200.0)], done.iter().copied()),
            [false, false]
        );
    }
}
