//! Work that measures a picture waits until its full view is there. A scan that opened with the
//! small preview stored in its file (`Doc::quick`) would else get a fit that differs from the one
//! the same click makes a moment later.

use gpui_kit::*;

use super::Workspace;
use crate::t;

type Act = Box<dyn FnOnce(&mut Workspace, &mut Context<Workspace>)>;

/// One action that waits for the views it measures.
pub(super) struct Waiting {
    /// A later action of the same kind takes its place.
    key: &'static str,
    /// The documents it measures.
    docs: Vec<u64>,
    /// What was selected: the action works on the selection.
    selected: Option<u64>,
    marked: std::collections::HashSet<u64>,
    act: Act,
}

impl Workspace {
    /// Whether `act`, which measures documents `docs`, has to wait: one of them still shows its
    /// stored preview. It then runs when all their full views are there, and the caller returns.
    pub(super) fn waits_for_view(
        &mut self,
        key: &'static str,
        docs: &[usize],
        act: impl FnOnce(&mut Workspace, &mut Context<Workspace>) + 'static,
    ) -> bool {
        if !docs.iter().any(|&i| self.docs[i].sharpens()) {
            return false;
        }
        self.waiting.retain(|w| w.key != key);
        self.waiting.push(Waiting {
            key,
            docs: docs.iter().map(|&i| self.docs[i].id).collect(),
            selected: self.selected.map(|i| self.docs[i].id),
            marked: self.marked.iter().copied().collect(),
            act: Box::new(act),
        });
        true
    }

    /// Runs what waited for views that are all there now. An action whose selection changed
    /// meanwhile would change another picture: it is dropped, and the status line says so. So is
    /// one whose scan closed or cannot be read, which says so itself.
    pub(super) fn run_waiting(&mut self, cx: &mut Context<Self>) {
        for w in std::mem::take(&mut self.waiting) {
            let docs = || self.docs.iter().filter(|d| w.docs.contains(&d.id));
            if docs().any(|d| d.sharpens()) {
                self.waiting.push(w);
                continue;
            }
            if docs().count() < w.docs.len() || docs().any(|d| d.quick) {
                continue;
            }
            let selected = self.selected.map(|i| self.docs[i].id);
            let same = w.selected == selected
                && w.marked.len() == self.marked.len()
                && w.marked.iter().all(|id| self.marked.contains(id));
            if same {
                (w.act)(self, cx);
            } else {
                self.status = t!("status-fit-dropped");
            }
        }
    }
}
