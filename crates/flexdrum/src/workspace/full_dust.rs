//! The fit view's dust repair made from the whole scan's (#218, #116).
//!
//! The working copy first repairs dust on its own pixels, which is quick, but a repair at
//! 2400 px finds more than one at full resolution, so the fit view and an export could differ.
//! Once that render lands, the whole scan's repair is made in the background (the one the
//! tiles share, so zooming in no longer waits for it) and box-downscaled to the working copy
//! (`SharedRepair::view_repair`); the view renders again with it. Only for the selected
//! document, and under the Reduced tile cache only with the AI detector
//! (`Performance::prepare_full_dust`).

use std::sync::Arc;

use gpui_kit::*;

use flexdrum_imaging::develop::{self, RepairKey, Repaired};
use flexdrum_imaging::tile::SharedRepair;

use super::{Workspace, view_scale};

/// Where the selected document's full-resolution repair of its working copy stands.
#[derive(Default)]
pub(super) struct FullDust {
    /// The working copy's repair key the kept repair was made for.
    made: Option<RepairKey>,
    busy: bool,
    /// One landed while a render of the view was running, which used the working copy's own.
    rerender: bool,
    /// The last one made and the whole scan's repair it came from: the next is made from it,
    /// only where an edit changed the scan's repair.
    last: Option<(Arc<SharedRepair>, Arc<Repaired>)>,
}

impl FullDust {
    pub(super) fn busy(&self) -> bool {
        self.busy
    }

    /// Lets go of the last repair (a working copy's size, and the whole scan's marks) when the
    /// document is not shown; the next is then made whole.
    pub(super) fn forget(&mut self) {
        self.last = None;
    }

    /// A render of the view landed with `key`: forgets the key when a repair made from the whole
    /// scan landed while it ran, so the view renders again with it.
    pub(super) fn rendered(&mut self, key: &mut u64) {
        if std::mem::take(&mut self.rerender) {
            *key = 0;
        }
    }
}

impl Workspace {
    /// The working copy's repair key of document `i` under its setting now; None when it
    /// repairs nothing.
    fn view_repair_key(&self, i: usize) -> Option<RepairKey> {
        let d = &self.docs[i];
        let scale = f64::from(view_scale(d.view(), d.doc()));
        develop::repair_key(&d.render_setting(), d.doc().dpi * scale)
    }

    /// Whether the working copy of document `i` renders with the whole scan's repair under
    /// `key` (made for it, and still kept).
    fn shows_full_dust(&self, i: usize, key: &RepairKey) -> bool {
        let d = &self.docs[i];
        d.full_dust.made.as_ref() == Some(key)
            && d.repairs.get::<develop::Repaired>(d.view(), key).is_some()
    }

    /// Which dust repair the fit view of document `i` shows, for the UI tests: `off`, `own`
    /// (the working copy's) or `full` (the whole scan's, downscaled).
    pub(super) fn fit_repair(&self, i: usize) -> &'static str {
        match self.view_repair_key(i) {
            None => "off",
            Some(k) if self.shows_full_dust(i, &k) => "full",
            Some(_) => "own",
        }
    }

    /// Whether document `i` renders with the AI detector's marks.
    fn shows_ai_dust(&self, i: usize) -> bool {
        develop::ai_dust(&self.docs[i].render_setting())
    }

    /// Whether Auto stands in for the AI detector in the fit view of document `i` until the
    /// whole scan's repair is made.
    pub(super) fn auto_stands_in(&self, i: usize) -> bool {
        let (view, scan) = (self.docs[i].view(), self.docs[i].doc().scan_size());
        self.shows_ai_dust(i)
            && (view.width, view.height) != (scan.width, scan.height)
            && self.fit_repair(i) == "own"
    }

    /// Makes the whole scan's dust repair of document `i` in the background, when it is shown
    /// with dust removal on and its repair of the working copy is its own, then renders the
    /// view again with that repair downscaled.
    pub(super) fn ensure_full_dust(&mut self, i: usize, cx: &mut Context<Self>) {
        // The AI detector's marks are of the whole scan: the working copy cannot make its own.
        let wanted = self.settings.performance.prepare_full_dust() || self.shows_ai_dust(i);
        if self.selected != Some(i) || !wanted {
            return;
        }
        let d = &mut self.docs[i];
        if d.full_dust.busy || d.rendering || d.in_gesture() || d.rendered.is_none() {
            return;
        }
        let Some(linear) = d.doc().image.resident().cloned() else {
            return;
        };
        let view = d.view().clone();
        // A working copy the size of the scan repairs at full resolution already.
        if (view.width, view.height) == (linear.width, linear.height) {
            return;
        }
        let Some(view_key) = self.view_repair_key(i) else {
            return;
        };
        if self.shows_full_dust(i, &view_key) {
            return;
        }
        let d = &mut self.docs[i];
        let setting = d.render_setting();
        let dpi = d.doc().dpi;
        d.full_dust.busy = true;
        let (repairs, id) = (d.repairs.clone(), d.id);
        let made_for = view_key.clone();
        let last = d.full_dust.last.clone();
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    let shared = repairs.scan_repair(&linear, &setting, dpi)?;
                    let size = (view.width, view.height);
                    let before = last.as_ref().map(|(s, v)| (&**s, &**v));
                    let r = shared.view_repair_since(&linear, size, view_key.clone(), before);
                    repairs.put(&view, &view_key, r);
                    let r = repairs.get::<Repaired>(&view, &view_key)?;
                    Some((shared, r))
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                let Some(i) = w.docs.iter().position(|d| d.id == id) else {
                    return;
                };
                let d = &mut w.docs[i];
                d.full_dust.busy = false;
                if let Some(made) = made {
                    d.full_dust.last = Some(made);
                    d.full_dust.made = Some(made_for);
                    // Render the view again: its key is the setting's, which did not change.
                    if d.rendering {
                        d.full_dust.rerender = true;
                    } else {
                        d.rendered_key = 0;
                    }
                    w.ensure_render(i, cx);
                }
                // The setting may have moved on while this ran.
                w.ensure_full_dust(i, cx);
                cx.notify();
            });
        })
        .detach();
    }
}
