//! Several scans selected in the Library grid (issue 759): Shift-click takes a range,
//! Cmd/Ctrl-click adds or removes one, and a plain click selects one scan again. The rating and
//! flag keys act on all of them, and the survey shows them side by side.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::*;

use super::super::Workspace;
use super::{LibraryUi, stack};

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

impl LibraryUi {
    pub(in crate::workspace) fn selected(&self) -> Option<i64> {
        self.selected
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
        self.picked.retain(|s| order.contains(s));
        if self.selected.is_none_or(|s| !self.picked.contains(&s)) {
            self.selected = order.into_iter().find(|s| self.picked.contains(s));
        }
    }

    /// Whether `scan` shows as selected in the grid.
    pub(super) fn is_selected(&self, scan: i64) -> bool {
        self.selected == Some(scan) || self.picked.contains(&scan)
    }

    pub(in crate::workspace) fn thumb(&self, scan: i64) -> Option<Arc<RenderImage>> {
        self.thumbs.get(&scan).cloned()
    }

    /// The scans that show as cells, in their order: those of the open stack, or of the grid.
    fn shown_scans(&self) -> Vec<i64> {
        if let Some(master) = self.stack.open {
            return (self.results.iter())
                .filter(|r| r.id == master)
                .chain(self.results.iter().filter(|r| r.copy_of == Some(master)))
                .map(|r| r.id)
                .collect();
        }
        stack::cells(&self.results, &self.stack.unstacked)
            .iter()
            .map(|c| match c {
                stack::Cell::Scan(k) => self.results[*k].id,
                stack::Cell::Stack { master, .. } => self.results[*master].id,
            })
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
        ui.picked = picked;
        ui.keep_selected(current);
        self.refresh_menus(cx);
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::extend;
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
