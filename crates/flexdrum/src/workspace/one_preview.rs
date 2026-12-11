//! One preview at a time: a new preview replaces the one before (whole-holder previews of
//! earlier holders are not kept). Scans made from it stay; crops it had that no scan job was
//! started from are lost, and the status line says how many.

use crate::batch::Crop;

/// How many of `crops` (document id, crop) of the previews being replaced no scan job was
/// started from: `scanned` holds each job's (document, crop) as it was sent. A crop edited
/// since its scan counts as unscanned.
pub(super) fn unscanned_crops<'a>(
    crops: &[(u64, Crop)],
    scanned: impl IntoIterator<Item = &'a (u64, Crop)> + Clone,
) -> usize {
    crops
        .iter()
        .filter(|c| !scanned.clone().into_iter().any(|s| s == *c))
        .count()
}

/// The status line's note on what replacing lost, if anything.
pub(super) fn lost_note(unscanned: usize) -> Option<String> {
    match unscanned {
        0 => None,
        1 => Some("A crop of the previous preview was never scanned and is gone.".into()),
        n => Some(format!(
            "{n} crops of the previous preview were never scanned and are gone."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop(x: f32) -> Crop {
        Crop { x, ..Crop::WHOLE }
    }

    #[test]
    fn only_crops_no_job_was_started_from_count() {
        let scanned = [(1, crop(0.1)), (2, crop(0.5))];
        let crops = [
            (1, crop(0.1)), // scanned
            (1, crop(0.3)), // drawn after the scan
            (2, crop(0.1)), // same place, another preview: not scanned
        ];
        assert_eq!(unscanned_crops(&crops, &scanned), 2);
        assert_eq!(unscanned_crops(&crops[..1], &scanned), 0);
        assert_eq!(lost_note(0), None);
        assert!(lost_note(1).unwrap().starts_with("A crop"));
        assert!(lost_note(2).unwrap().starts_with("2 crops"));
    }
}
