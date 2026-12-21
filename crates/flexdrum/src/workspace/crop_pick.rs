//! Which crops of the preview Scan scans (issue 787). Shift-click, or Cmd-click on a Mac and
//! Ctrl-click on Windows and Linux, on a crop in the viewer or its filmstrip cell adds it to the
//! crops to scan or takes it away. With none picked, Scan works from every crop, as before.
//! Select All Crops empties the set again. The set belongs to one preview; a plain click still
//! selects one crop for editing and does not change it.
//!
//! The set is plain data, so it tests without GPUI; `Workspace::to_scan` reads it, so the Scan
//! button, the estimate and the queue all count the same crops.

use std::collections::BTreeSet;

use gpui_kit::{Context, Modifiers};

use super::Workspace;
use crate::t;

/// The crops picked for Scan, by index on preview `doc`. `None` until the first Shift-click;
/// a set that the person emptied again stays `Some`, so the next Shift-click does not bring
/// back the crop selected for editing.
#[derive(Clone, Debug, Default)]
pub(super) struct CropPick {
    doc: Option<u64>,
    crops: Option<BTreeSet<usize>>,
}

impl CropPick {
    /// The picked crops of preview `doc` that it still has (`len` crops), in order. Empty
    /// means every crop.
    pub(super) fn of(&self, doc: u64, len: usize) -> Vec<usize> {
        match &self.crops {
            Some(c) if self.doc == Some(doc) => c.iter().copied().filter(|&n| n < len).collect(),
            _ => Vec::new(),
        }
    }

    /// A Shift-click on crop `n` of `doc`, with crop `sel` selected for editing: the first one
    /// picks both the selected crop and `n`, the next ones add `n` or take it away. Returns
    /// false when that took the last picked crop away, so Scan is back to every crop.
    pub(super) fn toggle(&mut self, doc: u64, sel: Option<usize>, n: usize) -> bool {
        if self.doc != Some(doc) {
            self.doc = Some(doc);
            self.crops = None;
        }
        let set = self
            .crops
            .get_or_insert_with(|| sel.filter(|&s| s != n).into_iter().collect());
        if !set.remove(&n) {
            set.insert(n);
        }
        !set.is_empty()
    }

    /// Crop `n` of `doc` was deleted: the crops after it move down one place.
    pub(super) fn removed(&mut self, doc: u64, n: usize) {
        if self.doc != Some(doc) {
            return;
        }
        if let Some(c) = &mut self.crops {
            *c = c
                .iter()
                .filter(|&&c| c != n)
                .map(|&c| if c > n { c - 1 } else { c })
                .collect();
        }
    }

    /// No crop picked: Scan works from every crop. Also when the crops of the preview change
    /// as a whole (Remove All Crops, Detect Frames, Undo), where the indices no longer name
    /// the same crops.
    pub(super) fn clear(&mut self) {
        self.crops = None;
    }
}

/// The click adds to a selection: Shift, or Cmd on a Mac and Ctrl on Windows and Linux.
pub(super) fn adds(m: &Modifiers) -> bool {
    m.shift
        || if crate::platform::MAC {
            m.platform
        } else {
            m.control
        }
}

impl Workspace {
    /// The picked crops of the preview that Scan works from; empty means every crop.
    pub(super) fn picked_crops(&self) -> Vec<usize> {
        self.target_preview().map_or_else(Vec::new, |i| {
            let d = &self.docs[i];
            self.crop_pick.of(d.id, d.crops().len())
        })
    }

    /// Shift-click on crop `n` of the preview that Scan works from: adds it to the crops to scan
    /// or takes it away, and selects it for editing. Returns false, and does nothing, when the
    /// selected document is not that preview.
    pub(super) fn pick_crop(&mut self, n: usize, cx: &mut Context<Self>) -> bool {
        let Some(i) = self.target_preview().filter(|&i| self.selected == Some(i)) else {
            return false;
        };
        if n >= self.docs[i].crops().len() {
            return false;
        }
        if !self.crop_pick.toggle(self.docs[i].id, self.crop_sel, n) {
            self.status = t!("status-all-crops-selected");
        }
        self.crop_sel = Some(n);
        self.gesture = None;
        self.refresh_menus(cx);
        cx.notify();
        true
    }

    /// Select All Crops: Scan works from every crop again.
    pub(super) fn select_all_crops(&mut self, cx: &mut Context<Self>) {
        self.crop_pick.clear();
        self.status = t!("status-all-crops-selected");
        self.refresh_menus(cx);
        cx.notify();
    }

    /// The debug state line: the picked crops, from 1.
    pub(super) fn crop_pick_state(&self) -> String {
        let shown: Vec<usize> = self.picked_crops().iter().map(|n| n + 1).collect();
        format!("crop pick: {shown:?}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::CropPick;

    #[test]
    fn the_first_shift_click_picks_the_selected_crop_too() {
        let mut p = CropPick::default();
        assert!(p.of(1, 3).is_empty());
        assert!(p.toggle(1, Some(0), 2));
        assert_eq!(p.of(1, 3), [0, 2]);
        p.toggle(1, Some(2), 0);
        assert_eq!(p.of(1, 3), [2]);
        p.toggle(1, Some(0), 1);
        assert_eq!(p.of(1, 3), [1, 2]);
        // Taking every crop away: Scan is back to all crops, and the next Shift-click picks
        // only the crop clicked, not the one just taken away.
        p.toggle(1, Some(1), 1);
        assert!(!p.toggle(1, Some(2), 2));
        assert!(p.of(1, 3).is_empty());
        p.toggle(1, Some(2), 0);
        assert_eq!(p.of(1, 3), [0]);
        p.clear();
        // Another preview: its own set.
        assert!(p.of(2, 3).is_empty());
        p.toggle(2, None, 1);
        assert_eq!(p.of(2, 3), [1]);
        assert!(p.of(1, 3).is_empty());
    }

    #[test]
    fn deleting_a_crop_moves_the_later_ones_down() {
        let mut p = CropPick::default();
        p.toggle(1, Some(0), 2);
        p.toggle(1, None, 3);
        p.removed(1, 1);
        assert_eq!(p.of(1, 3), [0, 1, 2]);
        p.removed(1, 0);
        assert_eq!(p.of(1, 2), [0, 1]);
        // A crop that is gone is not picked.
        assert_eq!(p.of(1, 1), [0]);
        p.clear();
        assert!(p.of(1, 2).is_empty());
    }
}
