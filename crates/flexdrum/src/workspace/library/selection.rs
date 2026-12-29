//! The scans selected in the Library grid (issues 759 and 592): Shift-click takes a range,
//! Cmd/Ctrl-click adds or removes one, and a plain click selects one scan again. The arrow keys,
//! Home and End move the current scan, with Shift for a range, and Select All takes every scan
//! that matches the filter. The rating and flag keys act on all of them, and the survey shows
//! them side by side.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::*;

use super::super::Workspace;
use super::LibraryUi;

/// The selection after a click on `scan` with Shift (`range`) or Cmd/Ctrl: the selected scans
/// and the current one. `order` is what the grid shows, `current` the scan selected so far.
fn extend(
    order: &[i64],
    picked: &HashSet<i64>,
    current: Option<i64>,
    scan: i64,
    range: bool,
) -> (HashSet<i64>, i64) {
    let mut out = picked.clone();
    out.extend(current);
    let at = |s: i64| order.iter().position(|&o| o == s);
    if range {
        if let (Some(a), Some(b)) = (at(current.unwrap_or(scan)), at(scan)) {
            out.extend(&order[a.min(b)..=a.max(b)]);
        }
        out.insert(scan);
        return (out, scan);
    }
    if out.len() > 1 && out.remove(&scan) {
        let next = current.filter(|c| *c != scan && out.contains(c));
        let next = next.or_else(|| order.iter().copied().find(|s| out.contains(s)));
        let next = next.or_else(|| out.iter().copied().min()).unwrap_or(scan);
        return (out, next);
    }
    out.insert(scan);
    (out, scan)
}

/// The cell an arrow key moves to from cell `at` of `count` in rows of `columns`: the next one
/// to the left or right, also across the end of a row, or the one above or below. From the row
/// above a short last row, down goes to the last cell.
fn step(at: usize, count: usize, columns: usize, dx: f32, dy: f32) -> usize {
    let last = count.saturating_sub(1);
    if dx != 0. {
        return if dx < 0. {
            at.saturating_sub(1)
        } else {
            (at + 1).min(last)
        };
    }
    if dy < 0. {
        return at.checked_sub(columns).unwrap_or(at);
    }
    if at / columns < last / columns {
        (at + columns).min(last)
    } else {
        at
    }
}

/// Where a key moves the current scan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::workspace) enum Move {
    /// By an arrow key: `x` to the right or `y` down.
    By(f32, f32),
    First,
    Last,
}

impl LibraryUi {
    pub(in crate::workspace) fn selected(&self) -> Option<i64> {
        self.selected
    }

    /// How many scans are selected.
    pub(in crate::workspace) fn selected_count(&self) -> usize {
        if self.picked.len() < 2 {
            usize::from(self.selected.is_some())
        } else {
            self.picked.len()
        }
    }

    /// Makes `scan` the current one and keeps the others selected.
    pub(in crate::workspace) fn keep_selected(&mut self, scan: i64) {
        if let Some(lib) = &self.lib {
            self.snapshots
                .insert(scan, lib.snapshots(scan).unwrap_or_default());
        }
        self.selected = Some(scan);
    }

    /// After the results changed: a stack whose scan left them closes, and of several selected
    /// scans only those that still show stay, one of them the current one, so the keys never
    /// act on a scan that is not in sight.
    pub(super) fn keep_shown(&mut self) {
        if (self.stack.open).is_some_and(|m| !self.results.iter().any(|r| r.id == m)) {
            self.stack.open = None;
            self.stack.reveal = None;
        }
        if self.picked.is_empty() {
            return;
        }
        let order = self.shown_scans();
        let shown: HashSet<i64> = order.iter().copied().collect();
        self.picked.retain(|s| shown.contains(s));
        if self.selected.is_none_or(|s| !self.picked.contains(&s)) {
            self.selected = order.into_iter().find(|s| self.picked.contains(s));
        }
    }

    /// Whether `scan` shows as selected in the grid.
    pub(super) fn is_selected(&self, scan: i64) -> bool {
        self.selected == Some(scan) || self.picked.contains(&scan)
    }

    pub(in crate::workspace) fn thumb(&self, scan: i64) -> Option<Arc<RenderImage>> {
        self.thumbs.get(scan).cloned()
    }

    /// The scans that show as cells, in their order: those of the open stack, or of the grid.
    pub(super) fn shown_scans(&self) -> Vec<i64> {
        if let Some(master) = self.stack.open {
            let members = self.stack_members(master).into_iter();
            return members.map(|k| self.results[k].id).collect();
        }
        (self.cells.iter())
            .map(|c| self.results[c.row()].id)
            .collect()
    }
}

impl Workspace {
    /// The scans selected in the Library, in the order the grid shows them.
    pub(in crate::workspace) fn library_selection(&self) -> Vec<i64> {
        let ui = &self.library;
        if ui.picked.len() < 2 {
            return ui.selected.into_iter().collect();
        }
        (ui.results.iter())
            .map(|r| r.id)
            .filter(|id| ui.picked.contains(id))
            .collect()
    }

    /// A click on `scan` in the grid with `m` held; false for a plain click.
    pub(super) fn extend_library_selection(
        &mut self,
        scan: i64,
        m: Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        let toggle = if crate::platform::MAC {
            m.platform
        } else {
            m.control
        };
        if !m.shift && !toggle {
            return false;
        }
        let ui = &mut self.library;
        let order = ui.shown_scans();
        let (picked, current) = extend(&order, &ui.picked, ui.selected, scan, m.shift);
        ui.anchor = if m.shift {
            ui.anchor.or(ui.selected).or(Some(scan))
        } else {
            Some(current)
        };
        ui.picked = picked;
        ui.keep_selected(current);
        self.refresh_menus(cx);
        cx.notify();
        true
    }

    /// The arrow keys, Home and End in the Library: moves the current scan of the grid or of
    /// the open stack and scrolls to it. `extend` (Shift) selects the range from where the
    /// selection started. False when the Library's grid does not show.
    pub(in crate::workspace) fn move_library_selection(
        &mut self,
        to: Move,
        extend: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.in_library() {
            return false;
        }
        let offered = self.survey_offered();
        let sheet = self.sheet.is_some();
        let ui = &mut self.library;
        let order = ui.shown_scans();
        if sheet || ui.report.open || order.is_empty() {
            return true;
        }
        let place = if ui.stack.open.is_some() {
            &ui.stack_grid
        } else {
            &ui.grid
        };
        let find = |scan: Option<i64>| order.iter().position(|&o| Some(o) == scan);
        // A copy that was just made is selected and shows as its stack.
        let stacked = || {
            let k = ui.cell_of(ui.selected?)?;
            find(Some(ui.results[ui.cells[k].row()].id))
        };
        let at = find(ui.selected).or_else(stacked);
        let next = match (to, at) {
            (Move::First, _) => 0,
            (Move::Last, _) => order.len() - 1,
            (Move::By(dx, dy), Some(at)) => step(at, order.len(), place.columns(), dx, dy),
            // Nothing is selected: start at what shows.
            (Move::By(..), None) => place.drawn().start.min(order.len() - 1),
        };
        place.reveal(next);
        let scan = order[next];
        if extend {
            let from = find(ui.anchor).or(at).unwrap_or(next);
            ui.anchor = Some(order[from]);
            let range = &order[from.min(next)..=from.max(next)];
            ui.picked = range.iter().copied().collect();
        } else {
            ui.anchor = Some(scan);
            ui.picked.clear();
        }
        ui.keep_selected(scan);
        if offered != self.survey_offered() {
            self.refresh_menus(cx);
        }
        cx.notify();
        true
    }

    /// Select All in the Library: every scan that shows in the grid, or in the open stack.
    pub(in crate::workspace) fn select_all_scans(&mut self, cx: &mut Context<Self>) {
        if self.sheet.is_some() {
            return;
        }
        let ui = &mut self.library;
        let order = ui.shown_scans();
        let Some(&first) = order.first().filter(|_| !ui.report.open) else {
            return;
        };
        let current = ui.selected.filter(|s| order.contains(s)).unwrap_or(first);
        ui.picked = order.into_iter().collect();
        ui.anchor = Some(current);
        ui.keep_selected(current);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Enter in the Library: opens the current scan in Edit, or the stack it has in the grid.
    pub(in crate::workspace) fn open_library_selection(&mut self, cx: &mut Context<Self>) {
        if self.sheet.is_some() {
            return;
        }
        let ui = &self.library;
        let scan = match &ui.survey {
            Some(s) => s.outlined(),
            None => ui.selected.filter(|_| self.in_library() && !ui.report.open),
        };
        let Some(scan) = scan else { return };
        let stacked = |c: &super::stack::Cell| c.copies() > 0 && ui.results[c.row()].id == scan;
        if ui.survey.is_none() && ui.stack.open.is_none() && ui.cells.iter().any(stacked) {
            self.open_stack(scan, cx);
        } else {
            self.library_open(scan, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{extend, step};
    use std::collections::HashSet;

    fn set(ids: &[i64]) -> HashSet<i64> {
        ids.iter().copied().collect()
    }

    #[test]
    fn shift_takes_the_range_from_the_current_scan() {
        let order = [5, 6, 7, 8];
        let got = extend(&order, &set(&[]), Some(7), 5, true);
        assert_eq!(got, (set(&[5, 6, 7]), 5));
        // Nothing selected: only the clicked one.
        assert_eq!(extend(&order, &set(&[]), None, 6, true), (set(&[6]), 6));
    }

    #[test]
    fn arrow_keys_move_by_cells_and_rows() {
        // Ten cells in rows of four: the last row has two.
        let go = |at, dx, dy| step(at, 10, 4, dx, dy);
        assert_eq!((go(3, 1., 0.), go(4, -1., 0.)), (4, 3));
        assert_eq!((go(0, -1., 0.), go(9, 10., 0.)), (0, 9));
        assert_eq!((go(1, 0., 1.), go(5, 0., -10.)), (5, 1));
        assert_eq!((go(1, 0., -1.), go(8, 0., 1.)), (1, 8));
        // Down from above a short last row.
        assert_eq!(go(7, 0., 1.), 9);
    }

    #[test]
    fn a_modified_click_adds_and_removes_one() {
        let order = [5, 6, 7, 8];
        let got = extend(&order, &set(&[]), Some(5), 8, false);
        assert_eq!(got, (set(&[5, 8]), 8));
        // Removing the current one makes the first that is left current.
        assert_eq!(extend(&order, &got.0, Some(8), 8, false), (set(&[5]), 5));
        // The last one stays.
        assert_eq!(
            extend(&order, &set(&[5]), Some(5), 5, false),
            (set(&[5]), 5)
        );
    }
}
