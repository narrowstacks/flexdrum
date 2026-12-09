//! The history of one open scan as the library has it, kept in step with the document's edits.
//!
//! An open document says what happened to its setting ([`HistoryEvent`]); [`ScanHistory`]
//! writes each event to the library and keeps a copy of the steps for the History panel. The
//! document's undo stack and the library's steps are one list: an undo moves the current step
//! back, a redo forward, and an edit after an undo drops the undone steps.

use flexdrum_imaging::settings::ImageSetting;

use crate::{History, HistoryStep, Library, describe};

/// What happened to an open document, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryEvent {
    /// A finished edit (one undo step) left the document with `setting`. `label` names the step
    /// when the edit has a name of its own (a setup, a restore); otherwise the change is
    /// described.
    Committed {
        setting: Box<ImageSetting>,
        label: Option<String>,
    },
    /// One step back.
    Undone,
    /// One step forward.
    Redone,
    /// The scan's roll or frame number changed.
    CatalogChanged {
        roll: Option<String>,
        frame_no: Option<String>,
    },
}

/// A linked scan's steps, which one is current, and its roll and frame number, as last written
/// to the library.
#[derive(Clone, Debug)]
pub struct ScanHistory {
    scan: i64,
    history: History,
    roll: (Option<String>, Option<String>),
}

impl ScanHistory {
    /// The history of `scan` as read from the library, on roll `roll` with frame number
    /// `frame_no`.
    pub fn new(
        scan: i64,
        history: History,
        roll: Option<String>,
        frame_no: Option<String>,
    ) -> ScanHistory {
        ScanHistory {
            scan,
            history,
            roll: (roll, frame_no),
        }
    }

    pub fn scan(&self) -> i64 {
        self.scan
    }

    pub fn steps(&self) -> &[HistoryStep] {
        &self.history.steps
    }

    /// Index of the current step in [`ScanHistory::steps`].
    pub fn current(&self) -> usize {
        self.history.current
    }

    pub fn current_step(&self) -> Option<&HistoryStep> {
        self.history.current_step()
    }

    /// Writes `events` to the library in order; `now` dates new steps. True when the current
    /// setting changed (the thumbnail is out of date).
    pub fn apply(
        &mut self,
        lib: &Library,
        events: impl IntoIterator<Item = HistoryEvent>,
        now: i64,
    ) -> bool {
        let before = self.current_setting();
        for e in events {
            match e {
                HistoryEvent::Committed { setting, label } => {
                    self.commit(lib, *setting, label, now);
                }
                HistoryEvent::Undone => self.step_by(lib, -1),
                HistoryEvent::Redone => self.step_by(lib, 1),
                HistoryEvent::CatalogChanged { roll, frame_no } => {
                    self.set_roll(lib, roll, frame_no)
                }
            }
        }
        self.current_setting() != before
    }

    /// Makes `setting` the step after the current one (dropping the undone steps), named
    /// `label` or by what changed. Nothing happens when it is the current setting already.
    pub fn commit(
        &mut self,
        lib: &Library,
        setting: ImageSetting,
        label: Option<String>,
        now: i64,
    ) {
        let cur = self.current_step().map(|s| &s.setting);
        if cur == Some(&setting) {
            return;
        }
        let label = label.unwrap_or_else(|| describe(cur, &setting));
        match lib.commit(self.scan, &setting, &label) {
            Ok(seq) => {
                let h = &mut self.history;
                h.steps.truncate(h.current + 1);
                h.steps.push(HistoryStep {
                    seq,
                    label,
                    created: now,
                    setting,
                });
                h.current = h.steps.len() - 1;
            }
            Err(e) => self.write_failed(lib, &e),
        }
    }

    /// Moves the current step by `delta`; nothing happens past either end.
    fn step_by(&mut self, lib: &Library, delta: isize) {
        let Some(k) = self
            .history
            .current
            .checked_add_signed(delta)
            .filter(|&k| k < self.history.steps.len())
        else {
            return;
        };
        self.set_current_step(lib, k);
    }

    /// Makes step `k` (an index into [`ScanHistory::steps`]) current without adding one.
    pub fn set_current_step(&mut self, lib: &Library, k: usize) {
        let Some(seq) = self.history.steps.get(k).map(|s| s.seq) else {
            return;
        };
        match lib.set_current_step(self.scan, seq) {
            Ok(true) => self.history.current = k,
            Ok(false) => self.write_failed(lib, &format!("no step {seq}")),
            Err(e) => self.write_failed(lib, &e),
        }
    }

    /// Puts the scan on `roll` with frame number `frame_no` in the library, when that changes
    /// anything.
    pub fn set_roll(&mut self, lib: &Library, roll: Option<String>, frame_no: Option<String>) {
        let new = (roll, frame_no);
        if new == self.roll {
            return;
        }
        if let Err(e) = lib.set_roll(self.scan, new.0.as_deref(), new.1.as_deref()) {
            log::warn!("library roll: {e}");
        }
        // Kept even when the write failed, so it is not tried again on every change.
        self.roll = new;
    }

    /// The document shows `setting`: when the current step is not that (an edit made before
    /// the document was linked), it becomes a new step. True when the current setting changed.
    pub fn match_setting(&mut self, lib: &Library, setting: &ImageSetting, now: i64) -> bool {
        if self.current_step().map(|s| &s.setting) == Some(setting) {
            return false;
        }
        self.commit(lib, setting.clone(), None, now);
        self.current_step().map(|s| &s.setting) == Some(setting)
    }

    fn current_setting(&self) -> Option<ImageSetting> {
        self.current_step().map(|s| s.setting.clone())
    }

    /// A write did not happen: the copy is read again, so later undo and redo positions match
    /// what the library has.
    fn write_failed(&mut self, lib: &Library, e: &dyn std::fmt::Display) {
        log::warn!("library history of scan {}: {e}", self.scan);
        match lib.history(self.scan) {
            Ok(h) => self.history = h,
            Err(e) => log::warn!("reading the history of scan {} again: {e}", self.scan),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;
    use crate::test_util::temp_dir;

    const NOW: i64 = 1_800_000_000;

    /// A library with one registered scan, and the scan's history as linked.
    fn linked() -> (Library, ScanHistory) {
        let files = fixtures::write_folder(&temp_dir("scan-history")).unwrap();
        let lib = Library::open_in_memory().unwrap();
        let scan = lib.register_file(&files[0], NOW).unwrap();
        let row = lib.scan(scan).unwrap().unwrap();
        let h = ScanHistory::new(scan, lib.history(scan).unwrap(), row.roll_id, row.frame_no);
        (lib, h)
    }

    fn brightness(h: &ScanHistory, v: i64) -> ImageSetting {
        let mut s = h.steps()[0].setting.clone();
        s.correction.brightness = Some(v);
        s
    }

    fn edit(s: &ImageSetting) -> HistoryEvent {
        HistoryEvent::Committed {
            setting: Box::new(s.clone()),
            label: None,
        }
    }

    /// The copy says what the library says.
    fn same_as_library(lib: &Library, h: &ScanHistory) {
        let stored = lib.history(h.scan()).unwrap();
        let labels = |s: &[HistoryStep]| s.iter().map(|s| s.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(h.steps()), labels(&stored.steps));
        assert_eq!(h.current(), stored.current);
        assert_eq!(
            lib.current_setting(h.scan()).unwrap().as_ref(),
            h.current_step().map(|s| &s.setting)
        );
    }

    fn labels(h: &ScanHistory) -> Vec<&str> {
        h.steps().iter().map(|s| s.label.as_str()).collect()
    }

    #[test]
    fn an_edit_is_a_described_step_and_undo_and_redo_move_the_current_one() {
        let (lib, mut h) = linked();
        let b3 = brightness(&h, 3);
        assert!(h.apply(&lib, [edit(&b3)], NOW));
        assert_eq!(labels(&h), ["As scanned", "Brightness +3"]);
        assert_eq!(h.current(), 1);
        same_as_library(&lib, &h);

        assert!(h.apply(&lib, [HistoryEvent::Undone], NOW));
        assert_eq!(h.current(), 0);
        same_as_library(&lib, &h);

        assert!(h.apply(&lib, [HistoryEvent::Redone], NOW));
        assert_eq!(h.current(), 1);
        same_as_library(&lib, &h);

        // Past either end nothing moves.
        assert!(!h.apply(&lib, [HistoryEvent::Redone], NOW));
        assert_eq!(h.current(), 1);
    }

    #[test]
    fn two_undos_in_one_drain_move_back_twice() {
        let (lib, mut h) = linked();
        let (b3, b6) = (brightness(&h, 3), brightness(&h, 6));
        h.apply(&lib, [edit(&b3), edit(&b6)], NOW);
        assert!(h.apply(&lib, [HistoryEvent::Undone, HistoryEvent::Undone], NOW));
        assert_eq!(h.steps().len(), 3);
        assert_eq!(h.current(), 0);
        same_as_library(&lib, &h);
    }

    #[test]
    fn an_edit_after_an_undo_drops_the_undone_steps() {
        let (lib, mut h) = linked();
        let (b3, b6, m2) = (brightness(&h, 3), brightness(&h, 6), brightness(&h, -2));
        h.apply(
            &lib,
            [edit(&b3), edit(&b6), HistoryEvent::Undone, edit(&m2)],
            NOW,
        );
        assert_eq!(labels(&h), ["As scanned", "Brightness +3", "Brightness -2"]);
        assert_eq!(h.current(), 2);
        same_as_library(&lib, &h);
    }

    #[test]
    fn a_labelled_restore_equal_to_the_next_step_is_a_new_step() {
        let (lib, mut h) = linked();
        let (b3, b6) = (brightness(&h, 3), brightness(&h, 6));
        h.apply(
            &lib,
            [
                edit(&b3),
                edit(&b6),
                HistoryEvent::Undone,
                HistoryEvent::Undone,
            ],
            NOW,
        );
        let restore = HistoryEvent::Committed {
            setting: Box::new(b3.clone()),
            label: Some("Restore: Brightness +3".into()),
        };
        assert!(h.apply(&lib, [restore], NOW));
        assert_eq!(labels(&h), ["As scanned", "Restore: Brightness +3"]);
        assert_eq!(h.current(), 1);
        assert_eq!(h.current_step().unwrap().setting, b3);
        same_as_library(&lib, &h);
    }

    #[test]
    fn a_catalog_change_moves_the_scan_to_its_roll_and_leaves_the_thumbnail() {
        let (lib, mut h) = linked();
        let ev = HistoryEvent::CatalogChanged {
            roll: Some("R0000A041".into()),
            frame_no: Some("9".into()),
        };
        assert!(!h.apply(&lib, [ev], NOW));
        let row = lib.scan(h.scan()).unwrap().unwrap();
        assert_eq!(row.roll_id.as_deref(), Some("R0000A041"));
        assert_eq!(row.frame_no.as_deref(), Some("9"));
        assert_eq!(h.steps().len(), 1);
    }

    #[test]
    fn a_failed_write_reads_the_history_again_so_undo_stays_right() {
        let (lib, mut h) = linked();
        let (b3, b6) = (brightness(&h, 3), brightness(&h, 6));
        h.apply(&lib, [edit(&b3)], NOW);
        lib.db()
            .execute_batch(
                "CREATE TEMP TRIGGER no_steps BEFORE INSERT ON history
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();
        assert!(!h.apply(&lib, [edit(&b6)], NOW));
        assert_eq!(labels(&h), ["As scanned", "Brightness +3"]);
        assert_eq!(h.current(), 1);
        same_as_library(&lib, &h);

        lib.db().execute_batch("DROP TRIGGER no_steps").unwrap();
        assert!(h.apply(&lib, [HistoryEvent::Undone], NOW));
        assert_eq!(h.current(), 0);
        same_as_library(&lib, &h);
    }

    #[test]
    fn a_setting_from_before_the_link_becomes_a_step() {
        let (lib, mut h) = linked();
        let b3 = brightness(&h, 3);
        assert!(h.match_setting(&lib, &b3, NOW));
        assert!(!h.match_setting(&lib, &b3, NOW));
        assert_eq!(labels(&h), ["As scanned", "Brightness +3"]);
        same_as_library(&lib, &h);
    }
}
