//! What measures a picture needs its full view. A scan that opened with the small preview stored in
//! its file (`Doc::quick`) would get a fit that differs from the one the same click makes a moment
//! later, so these actions do nothing until the full view is there, and say why.

use gpui_kit::*;

use super::Workspace;
use crate::t;

impl Workspace {
    /// Whether an action that measures documents `docs` cannot run yet, because one of them shows
    /// its stored preview. The status line then says so, and the sliders go back to the setting.
    pub(super) fn lacks_full_view(&mut self, docs: &[usize], cx: &mut Context<Self>) -> bool {
        let Some(&i) = docs.iter().find(|&&i| self.docs[i].quick) else {
            return false;
        };
        let name = self.docs[i].name.clone();
        self.tell_warning(t!("status-not-loaded", name = name));
        self.pending_slider_sync = true;
        cx.notify();
        true
    }

    /// [`Self::lacks_full_view`] of the selected document.
    pub(super) fn selection_lacks_full_view(&mut self, cx: &mut Context<Self>) -> bool {
        self.selected
            .is_some_and(|i| self.lacks_full_view(&[i], cx))
    }
}
