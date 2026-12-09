//! Which open scans keep their full pixels in memory (#345).
//!
//! A saved scan's full pixels can leave memory and be read back exactly from its 3F
//! (`ScanPixels::unload`, `ScanPixels::load`); the view, render and settings stay. Open scans
//! hold full pixels up to a budget, a share of the machine's memory; past it, the scans looked
//! at least recently go first. The selected scan stays, and so does any scan whose pixels no
//! file holds exactly (not saved yet, save failed, file changed on disk).

use std::time::Instant;

/// Share of installed memory that open scans' full pixels may hold: the one knob the
/// performance profile (#352) will turn, not a setting. An eighth of 16 GB (2 GB) holds two
/// or three 700 MB scans; of 8 GB, one besides the selected scan.
pub(crate) const PIXEL_SHARE: f64 = 1.0 / 8.0;

/// Memory assumed when the platform cannot tell: the smallest Mac the app supports.
const UNKNOWN_RAM: u64 = 8 << 30;

/// Bytes of full pixels open scans may hold with `ram` bytes installed.
pub(crate) fn pixel_budget(ram: Option<u64>) -> u64 {
    (ram.unwrap_or(UNKNOWN_RAM) as f64 * PIXEL_SHARE) as u64
}

/// One open document, as the budget sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Held {
    /// Bytes of full pixels in memory (0 when they are not).
    pub bytes: u64,
    /// The pixels may leave memory: a saved scan, not selected, that a file holds exactly.
    pub may_unload: bool,
    /// When it was last shown (or opened).
    pub seen: Instant,
}

/// Indices of `docs` whose pixels leave memory so the rest fit in `budget`, least recently
/// seen first. Docs that must stay still count, so they push the others out sooner.
pub(crate) fn to_unload(docs: &[Held], budget: u64) -> Vec<usize> {
    let mut held: u64 = docs.iter().map(|d| d.bytes).sum();
    let mut order: Vec<usize> = (0..docs.len())
        .filter(|&i| docs[i].bytes > 0 && docs[i].may_unload)
        .collect();
    order.sort_by_key(|&i| docs[i].seen);
    order
        .into_iter()
        .take_while(|&i| {
            let over = held > budget;
            held -= docs[i].bytes;
            over
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const GB: u64 = 1 << 30;

    fn held(bytes: u64, may_unload: bool, age_secs: u64) -> Held {
        Held {
            bytes,
            may_unload,
            seen: Instant::now() - Duration::from_secs(age_secs),
        }
    }

    #[test]
    fn the_budget_is_a_share_of_memory() {
        assert_eq!(pixel_budget(Some(16 * GB)), 2 * GB);
        assert_eq!(pixel_budget(None), GB);
    }

    #[test]
    fn under_budget_nothing_leaves() {
        let docs = [held(GB, true, 30), held(GB / 2, true, 20)];
        assert!(to_unload(&docs, 2 * GB).is_empty());
    }

    #[test]
    fn over_budget_the_least_recently_seen_go_until_the_rest_fit() {
        // Four 700 MB scans, oldest first; the newest is selected (must stay).
        let mb = 1 << 20;
        let docs = [
            held(700 * mb, true, 40),
            held(700 * mb, true, 30),
            held(700 * mb, true, 20),
            held(700 * mb, false, 10),
        ];
        assert_eq!(to_unload(&docs, 2 * GB), vec![0, 1]);
        // Seen order, not list order: the first scan was looked at again.
        let mut again = docs;
        again[0].seen = Instant::now();
        assert_eq!(to_unload(&again, 2 * GB), vec![1, 2]);
    }

    #[test]
    fn scans_that_must_stay_are_never_chosen_even_far_over_budget() {
        // A failed save, an unsaved scan and the selected one: nothing a file holds exactly.
        let docs = [
            held(GB, false, 30),
            held(GB, false, 20),
            held(GB, false, 10),
        ];
        assert!(to_unload(&docs, GB / 2).is_empty());
        // Unloaded docs (0 bytes) are not chosen again.
        let docs = [held(0, true, 30), held(3 * GB, false, 10)];
        assert!(to_unload(&docs, GB).is_empty());
    }
}
