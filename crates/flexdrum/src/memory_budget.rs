//! The one place that turns installed memory into byte budgets (#345, #374): the full pixels
//! the window keeps (open scans, held partial rows and the scan in flight), the partial rows held
//! before the next goes to a spill file, and what a batch may need before the Scan inspector
//! warns.
//!
//! A saved scan's full pixels can leave memory and be read back exactly from its 3F
//! (`ScanPixels::unload`, `ScanPixels::load`); the view, render and settings stay. Open scans
//! hold full pixels up to the pixel budget, less what held partial rows and the scan in flight
//! take; past it, the scans looked at least recently go first. The selected scan stays, and so
//! does any scan whose pixels no file holds exactly (not saved yet, save failed, file changed on
//! disk).

use std::time::Instant;

use crate::performance::Level;

/// Shares of installed memory, one set per level of the performance profile's scan memory.
#[derive(Clone, Copy, Debug)]
struct Shares {
    /// Full pixels the window keeps: open scans, held partial rows and the scan in flight. An
    /// eighth of 16 GB (2 GB) holds two or three 700 MB scans; of 8 GB, one besides the
    /// selected scan.
    pixels: f64,
    /// Partial rows held in memory before the next partial goes to a spill file: an eighth of
    /// the pixel share (256 MB of 16 GB), which they count toward.
    held_rows: f64,
    /// What a batch may need at its peak before the warning: past half, the app and the system
    /// compete for memory.
    batch: f64,
}

impl Shares {
    fn of(level: Level) -> Shares {
        match level {
            Level::Full => Shares {
                pixels: 1.0 / 8.0,
                held_rows: 1.0 / 64.0,
                batch: 1.0 / 2.0,
            },
            // Half the pixels (one 700 MB scan besides the selected one on 16 GB, none on 8),
            // and so half the held rows; the warning still comes at half of memory.
            Level::Reduced => Shares {
                pixels: 1.0 / 16.0,
                held_rows: 1.0 / 128.0,
                batch: 1.0 / 2.0,
            },
        }
    }
}

/// Memory assumed when the platform cannot tell: the smallest Mac the app supports.
const UNKNOWN_RAM: u64 = 8 << 30;

/// This machine's byte budgets, all shares of one installed memory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Budget {
    ram: u64,
    shares: Shares,
}

impl Budget {
    /// The budgets of `ram` bytes of installed memory (`platform::Machine::ram`) at the
    /// performance profile's scan memory `level`.
    pub(crate) fn new(ram: Option<u64>, level: Level) -> Budget {
        Budget {
            ram: ram.unwrap_or(UNKNOWN_RAM),
            shares: Shares::of(level),
        }
    }

    fn share(self, share: f64) -> u64 {
        (self.ram as f64 * share) as u64
    }

    /// Bytes of full pixels the window keeps.
    fn pixels(self) -> u64 {
        self.share(self.shares.pixels)
    }

    /// Bytes of partial rows held in memory before the next partial goes to a spill file
    /// (`Spill::new`'s bound).
    pub(crate) fn held_rows(self) -> usize {
        self.share(self.shares.held_rows) as usize
    }

    /// Indices of `docs` whose pixels leave memory so the rest fit in the pixel budget besides
    /// `others` bytes (held partial rows in memory and the scan in flight).
    pub(crate) fn to_unload(self, docs: &[Held], others: u64) -> Vec<usize> {
        to_unload(docs, self.pixels().saturating_sub(others))
    }

    /// The memory a batch of scans of `scans` bytes in all, the largest `largest`, needs at its
    /// peak, when it is more than the batch share; and the installed memory, to say so. Saved
    /// scans past the pixel budget leave memory, so finished scans hold at most the budget (or
    /// the largest, if more), and the largest is held once more while it is received and saved.
    pub(crate) fn batch_over(self, scans: u64, largest: u64) -> Option<(u64, u64)> {
        let need = scans.min(self.pixels().max(largest)) + largest;
        (need > self.share(self.shares.batch)).then_some((need, self.ram))
    }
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
fn to_unload(docs: &[Held], budget: u64) -> Vec<usize> {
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
    use crate::session::spill::{self, Spill};
    use flexdrum_imaging::image::Image;
    use std::time::Duration;

    const GB: u64 = 1 << 30;

    fn held(bytes: u64, may_unload: bool, age_secs: u64) -> Held {
        Held {
            bytes,
            may_unload,
            seen: Instant::now() - Duration::from_secs(age_secs),
        }
    }

    const MB: u64 = 1 << 20;

    #[test]
    fn the_budget_is_a_share_of_memory() {
        let b = Budget::new(Some(16 * GB), Level::Full);
        assert_eq!((b.pixels(), b.held_rows()), (2 * GB, 256 << 20));
        assert_eq!(Budget::new(None, Level::Full).pixels(), GB);
        // The Reduced profile keeps half as much, and warns at the same point.
        let r = Budget::new(Some(16 * GB), Level::Reduced);
        assert_eq!((r.pixels(), r.held_rows()), (GB, 128 << 20));
        assert_eq!(r.shares.batch, b.shares.batch);
    }

    #[test]
    fn on_a_small_machine_the_partial_rows_and_open_scans_shrink_together() {
        let (big, small) = (
            Budget::new(Some(16 * GB), Level::Full),
            Budget::new(Some(4 * GB), Level::Full),
        );
        assert_eq!(small.pixels(), big.pixels() / 4);
        assert_eq!(small.held_rows(), big.held_rows() / 4);
        // Partial rows held to the bound fit in the pixel budget, with room for scans.
        for b in [big, small] {
            assert_eq!(b.held_rows() as u64 * 8, b.pixels());
        }
    }

    /// An image of `mb` MB of 16-bit RGB.
    fn rows(mb: usize) -> Image {
        Image::new(1024, mb * (1 << 20) / (1024 * 6))
    }

    #[test]
    fn a_held_partial_in_memory_unloads_an_open_scan_sooner() {
        let dir = std::env::temp_dir().join(format!("flexdrum-budget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // 1 GB installed: 128 MB of pixels, partial rows in memory up to 16 MB.
        let budget = Budget::new(Some(GB), Level::Full);
        let spill = Spill::new(dir.clone(), budget.held_rows());
        // Two open scans of 60 MB fit; the newer is selected.
        let docs = [held(60 * MB, true, 20), held(60 * MB, false, 10)];
        assert!(budget.to_unload(&docs, 0).is_empty());
        // A 12 MB partial held in memory counts too: the older scan leaves memory.
        let first = spill.hold(rows(12), []);
        assert_eq!(first.file(), None);
        let partials = spill::in_memory([&first]) as u64;
        assert_eq!(budget.to_unload(&docs, partials), vec![0]);
        // A second would pass the rows' bound: it waits in a file and takes no pixel budget.
        let second = spill.hold(rows(12), [&first]);
        assert!(second.file().is_some());
        assert_eq!(spill::in_memory([&first, &second]) as u64, partials);
        drop((first, second));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_scan_in_flight_counts_toward_the_pixel_budget() {
        // Three saved 689 MB scans fit 16 GB's 2 GB; with a fourth arriving the oldest goes.
        let budget = Budget::new(Some(16 * GB), Level::Full);
        let scan = 689_000_000;
        let docs = [
            held(scan, true, 30),
            held(scan, true, 20),
            held(scan, false, 10),
        ];
        assert!(budget.to_unload(&docs, 0).is_empty());
        assert_eq!(budget.to_unload(&docs, scan), vec![0]);
        // More than the budget besides: every scan that may go goes.
        assert_eq!(budget.to_unload(&docs, 3 * GB), vec![0, 1]);
    }

    #[test]
    fn a_batch_warns_past_half_of_memory_counting_scans_that_leave() {
        // Four 2.6 GB scans: the largest twice at the peak, since saved ones leave memory.
        let scan = 2_600_000_000;
        let batch = |n: u64, largest: u64| crate::batch::BatchEstimate {
            jobs: n as usize,
            bytes_3f: 0,
            bytes_tiff: 0,
            seconds: 0.0,
            warnings: Vec::new(),
            scan_bytes: n * largest,
            largest_scan: largest,
        };
        let four = batch(4, scan);
        assert_eq!(
            four.memory_warning(Budget::new(Some(16 * GB), Level::Full)),
            None
        );
        let w = four
            .memory_warning(Budget::new(Some(8 * GB), Level::Full))
            .unwrap();
        assert!(w.contains("5.2 GB") && w.contains("8.6 GB"), "{w}");
        // Forty 300 MB scans need the pixel budget and the largest once more, not all forty:
        // fine on 4 GB, too much on 1 GB.
        assert_eq!(
            batch(40, 300_000_000).memory_warning(Budget::new(Some(4 * GB), Level::Full)),
            None
        );
        assert!(
            batch(40, 300_000_000)
                .memory_warning(Budget::new(Some(GB), Level::Full))
                .is_some()
        );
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
