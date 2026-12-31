//! Open documents: selection, filmstrip clicks, closing and opening files.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use flexdrum_imaging::develop;
use flexdrum_imaging::image::Image;
use gpui_kit::*;

use super::pick::{PickKind, pick_paths};
use super::{Doc, SaveState, Sheet, Workspace};
use crate::doc::Kind;
use crate::scan_cache;
use crate::t;
use crate::widgets::BusySpinner;

/// How long a stored preview shows before it gets a spinner.
const SPIN_AFTER: Duration = Duration::from_millis(300);

/// Gives a scan's pixels back to the system on a worker: hundreds of MB take the system long enough
/// to skip frames.
fn free(image: Arc<Image>, cx: &App) {
    cx.background_executor()
        .spawn(async move { drop(image) })
        .detach();
}

impl Workspace {
    pub(super) fn alloc_doc(&mut self) -> u64 {
        self.next_doc += 1;
        self.next_doc
    }

    // ---- selection, rendering ------------------------------------------------------------

    pub(super) fn select(&mut self, i: Option<usize>, cx: &mut Context<Self>) {
        // In the Library the survey stays: a preview that ends there selects itself for Scan.
        if self.mode() == super::Mode::Edit {
            self.close_survey(cx);
        }
        self.selected = i.filter(|i| *i < self.docs.len());
        self.marked.clear();
        self.focus_doc(cx);
    }

    /// Makes `selected` the document shown, keeping the filmstrip marks, and scrolls the
    /// filmstrip to it.
    pub(super) fn focus_doc(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            let previews = self.docs.iter().map(|d| d.is_preview());
            if let Some(child) = super::filmstrip::strip_child(previews, i) {
                self.filmstrip_scroll.scroll_to_item(child);
            }
        }
        self.show_doc(cx);
    }

    /// [`Self::focus_doc`] with the filmstrip left where it is.
    pub(super) fn show_doc(&mut self, cx: &mut Context<Self>) {
        // A scan asked for before this one, and still being read, does not take its place.
        self.library.next = None;
        self.gesture = None;
        self.crop_sel = None;
        self.match_amount_left(cx);
        let shown = self.selected.map(|i| self.docs[i].id);
        self.show_all_tools(|d| Some(d.id) != shown, cx);
        for d in &mut self.docs {
            d.set_cropping(false);
        }
        self.view_zoom = 1.0;
        self.end_crop_zoom(cx);
        self.pan = (0.0, 0.0);
        if let Some(i) = self.selected {
            self.docs[i].seen = std::time::Instant::now();
            if self.docs[i].sharpens() {
                self.spin_when_slow(self.docs[i].id, cx);
            }
            self.trim_pixels(cx);
            self.marked.insert(self.docs[i].id);
            let s = self.docs[i].setting();
            self.engine = develop::engine(&s);
            self.film = develop::film(&s);
            self.remember_engine();
            if let Kind::Preview { frame, .. } = self.docs[i].kind() {
                self.frame = *frame;
            }
            self.pending_slider_sync = true;
            self.docs[i].end_step();
            self.ensure_render(i, cx);
            if self.compare.is_some() {
                self.ensure_before(i, cx);
            }
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    // ---- filmstrip -------------------------------------------------------------------------

    /// A click on filmstrip cell `i`: plain selects, Cmd/Ctrl toggles, Shift extends.
    pub(super) fn click_doc(&mut self, i: usize, m: Modifiers, cx: &mut Context<Self>) {
        self.close_survey(cx);
        let id = self.docs[i].id;
        if m.shift {
            let from = self.selected.unwrap_or(i);
            let (a, b) = (from.min(i), from.max(i));
            for d in &self.docs[a..=b] {
                self.marked.insert(d.id);
            }
            self.selected = Some(i);
            self.focus_doc(cx);
        } else if if crate::platform::MAC {
            m.platform
        } else {
            m.control
        } {
            if self.marked.contains(&id) && self.marked.len() > 1 {
                self.marked.remove(&id);
                if self.selected == Some(i) {
                    self.selected = self.docs.iter().position(|d| self.marked.contains(&d.id));
                    self.focus_doc(cx);
                }
            } else {
                self.selected = Some(i);
                self.focus_doc(cx);
            }
        } else {
            self.select(Some(i), cx);
        }
        cx.notify();
    }

    /// A click on the filmstrip cell of crop `n` of preview `i`: shows that preview zoomed onto
    /// the crop, with the crop selected for editing.
    pub(super) fn click_crop(&mut self, i: usize, n: usize, cx: &mut Context<Self>) {
        if self.selected != Some(i) {
            self.select(Some(i), cx);
        }
        if n >= self.docs[i].crops().len() {
            return;
        }
        self.gesture = None;
        self.crop_sel = Some(n);
        self.zoom_to_crop(n, cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    pub(super) fn select_all_docs(&mut self, cx: &mut Context<Self>) {
        self.marked = self.docs.iter().map(|d| d.id).collect();
        if self.selected.is_none() && !self.docs.is_empty() {
            self.selected = Some(0);
            self.focus_doc(cx);
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Closes documents. When some have unsaved changes, one sheet asks about all of them.
    pub(super) fn close_docs(
        &mut self,
        ids: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unsaved = self.unsaved_among(&ids);
        if unsaved > 0 {
            self.close_pending = ids;
            self.open_sheet(Sheet::CloseUnsaved, window, cx);
            return;
        }
        self.discard_docs(ids, cx);
    }

    /// How many of `ids` hold changes that closing would lose.
    pub(super) fn unsaved_among(&self, ids: &[u64]) -> usize {
        self.docs
            .iter()
            .filter(|d| ids.contains(&d.id))
            .filter(|d| d.is_dirty() || d.unwritten() || d.save == SaveState::Saving)
            // The library keeps a linked scan's edits, but not its pixels.
            .filter(|d| {
                d.save == SaveState::Saving || d.unwritten() || !self.library.is_linked(d.id)
            })
            .count()
    }

    /// Removes the documents from the window without asking.
    pub(super) fn discard_docs(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        if self.mode() == super::Mode::Edit {
            self.close_survey(cx);
        }
        // A strength drag under way needs its document to find the roll.
        self.match_amount_to_roll(cx);
        let current = self.selected.map(|i| self.docs[i].id);
        self.docs.retain(|d| !ids.contains(&d.id));
        for id in &ids {
            self.marked.remove(id);
        }
        let next = current
            .and_then(|c| self.docs.iter().position(|d| d.id == c))
            .or(if self.docs.is_empty() { None } else { Some(0) });
        self.selected = next;
        // A scan on its way from the Library still shows when it is there.
        let coming = self.library.next;
        self.status = t!("docs-closed", count = ids.len());
        if self.selected.is_some() {
            self.focus_doc(cx);
        } else {
            self.refresh_menus(cx);
        }
        self.library.next = coming;
        cx.notify();
    }

    pub(super) fn close_marked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.marked.iter().copied().collect();
        if !ids.is_empty() {
            self.close_docs(ids, window, cx);
        }
    }

    // ---- full pixels -----------------------------------------------------------------------

    /// Reads full pixels from their file in the background when they are not in memory: the
    /// selected document's, once (a scan opened from the cache or with its stored preview); they
    /// stay when they arrive. Tiles, focus, dust and the pickers wait for them; the view shows
    /// meanwhile. Then, one after another, those of the other documents that still show their
    /// stored preview, for their view alone. Two files are read at once at most, so that the
    /// selected one need not wait for one that was passed over, and many scans opened together do
    /// not fill the memory. Called on every render, so the next one starts when one lands.
    pub(super) fn ensure_pixels(&mut self, cx: &mut Context<Self>) {
        let idle =
            |d: &Doc| d.doc().image.resident().is_none() && d.pixels == super::PixelLoad::Idle;
        let loading = (self.docs.iter())
            .filter(|d| d.pixels == super::PixelLoad::Loading)
            .count();
        if let Some(i) = self.selected.filter(|&i| idle(&self.docs[i])) {
            if loading < 2 {
                self.load_pixels(i, cx);
            }
            return;
        }
        if loading == 0
            && let Some(i) = self.docs.iter().position(|d| d.quick && idle(d))
        {
            self.load_pixels(i, cx);
        }
    }

    fn load_pixels(&mut self, i: usize, cx: &mut Context<Self>) {
        let side = self.settings.performance.working_side();
        let d = &mut self.docs[i];
        d.pixels = super::PixelLoad::Loading;
        let (id, pixels, quick) = (d.id, d.doc().image.clone(), d.quick);
        // Its pixels count from now on.
        self.trim_pixels(cx);
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn(async move {
                    let image = pixels.load()?;
                    let view = quick.then(|| Arc::new(image.downscale(side)));
                    Ok::<_, flexdrum_imaging::Error>((image, view))
                })
                .await;
            #[cfg(feature = "ui-test")]
            super::render_hold::LOADS.released().await;
            let _ = this.update(cx, |w, cx| {
                let selected = w.selected;
                let Some(i) = w.docs.iter().position(|d| d.id == id) else {
                    return;
                };
                let d = &mut w.docs[i];
                match got {
                    Ok((image, view)) => {
                        d.pixels = super::PixelLoad::Idle;
                        if view.is_none() || selected == Some(i) {
                            d.pixels_mut().keep(image);
                        } else {
                            free(image, cx);
                        }
                        if let Some(view) = view {
                            w.sharpen(i, view, cx);
                        }
                        w.trim_pixels(cx);
                        w.ensure_full_dust(i, cx);
                        w.ensure_ai_dust(cx);
                    }
                    Err(e) => {
                        w.status = t!(
                            "docs-read-failed",
                            name = d.name.as_str(),
                            error = e.to_string()
                        );
                        d.pixels = super::PixelLoad::Failed(e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the working copy `view` in place of the stored preview document `i` opened with, renders
    /// what shows from it, and keeps it in the cache folder for the next time.
    fn sharpen(&mut self, i: usize, view: Arc<Image>, cx: &mut Context<Self>) {
        let d = &mut self.docs[i];
        d.set_view(view);
        d.quick = false;
        // A render on its way sees that the view changed when it lands. The picture there stays
        // until the new one is ready.
        d.rendered_key = 0;
        d.before_for = None;
        let id = d.id;
        self.keep_view(i, cx);
        self.setup_preview.forget_renders(id);
        // Also when it is not selected: its filmstrip cell shows it, and a survey can.
        self.ensure_render(i, cx);
        if self.selected == Some(i) && self.compare.is_some() {
            self.ensure_before(i, cx);
        }
    }

    /// Keeps the view of document `i` in the cache folder, in the background, once the library
    /// knows its file; does nothing when it is there.
    pub(super) fn keep_view(&self, i: usize, cx: &mut Context<Self>) {
        let d = &self.docs[i];
        let (Kind::Scan { path: Some(path) }, false) = (d.kind(), d.quick) else {
            return;
        };
        let Some((store, held)) = (self.library.scan_store()).zip(self.library.files().read(path))
        else {
            return;
        };
        let (path, view, focus) = (path.clone(), d.view().clone(), d.focus.clone());
        let side = self.settings.performance.working_side();
        cx.background_executor()
            .spawn(async move {
                let _held = held;
                store.keep(&path, side, &view, focus.as_deref());
            })
            .detach();
    }

    /// Shows a spinner on document `id` if it still shows its stored preview after a moment: most
    /// scans are there before that, and a spinner that only flashes says nothing.
    fn spin_when_slow(&mut self, id: u64, cx: &mut Context<Self>) {
        self.load_spinner
            .get_or_insert_with(|| cx.new(|_| BusySpinner::new(gpui_kit::white())));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SPIN_AFTER).await;
            let _ = this.update(cx, |w, cx| {
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == id && d.quick) {
                    d.slow = true;
                    w.notify_viewer(cx);
                }
            });
        })
        .detach();
    }

    /// Reads the full pixels of document `i` again after that failed.
    pub(super) fn retry_pixels(&mut self, i: usize, cx: &mut Context<Self>) {
        let d = &mut self.docs[i];
        d.pixels = super::PixelLoad::Idle;
        d.slow = false;
        let id = d.id;
        self.spin_when_slow(id, cx);
        cx.notify();
    }

    /// Lets the full pixels of saved scans not looked at lately leave memory while open scans,
    /// scans being read, held partial rows and the scan in flight hold more than the memory budget
    /// (`memory_budget`); they read back from the 3F when selected.
    pub(super) fn trim_pixels(&mut self, cx: &App) {
        let held: Vec<_> = (self.docs.iter().enumerate())
            .map(|(i, d)| d.held(self.selected == Some(i)))
            .collect();
        let in_flight: u64 = (self.queue.iter())
            .filter(|q| matches!(q.state, super::JobState::Scanning))
            .filter_map(|q| q.job.scan_bytes())
            .sum();
        // As 16-bit RGB; a gray scan takes less.
        let reading: u64 = (self.docs.iter())
            .filter(|d| d.pixels == super::PixelLoad::Loading)
            .map(|d| (d.doc().image.width() * d.doc().image.height()) as u64 * 6)
            .sum();
        let others = self.partials.in_memory() + in_flight + reading;
        for i in self.budget.to_unload(&held, others) {
            let d = &mut self.docs[i];
            let image = d.doc().image.resident().cloned();
            if d.pixels_mut().unload() {
                log::info!(
                    "{}: full pixels left memory; they read back from the file",
                    d.name
                );
                if let Some(image) = image {
                    free(image, cx);
                }
            }
        }
    }

    // ---- files ---------------------------------------------------------------------------

    pub(super) fn open_files(&mut self, cx: &mut Context<Self>) {
        pick_paths(cx, PickKind::Files, &t!("docs-open"), |w, paths, cx| {
            w.open_paths(paths, cx)
        });
    }

    /// Opens 3F files, or TIFFs that hold FlexColor data (a 3F re-saved by another program). An
    /// export Flexdrum wrote opens the scan it was made from instead.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let side = self.settings.performance.working_side();
        cx.spawn(async move |this, cx| {
            for path in paths {
                let Ok(held) = this.update(cx, |w, cx| w.read_file(&path, cx)) else {
                    return;
                };
                // Held until the document is there.
                let Some(_held) = held else {
                    continue;
                };
                let p = path.clone();
                // An export Flexdrum wrote opens its source scan ("Edit in Flexdrum").
                let origin = cx
                    .background_executor()
                    .spawn(async move { flexdrum_imaging::roundtrip::read_origin(&p) })
                    .await;
                if let Some(origin) = origin {
                    let path = path.clone();
                    let _ = this.update(cx, |w, cx| w.open_export(path, origin, cx));
                    continue;
                }
                let p = path.clone();
                let Ok(store) = this.update(cx, |w, _| w.library.scan_store()) else {
                    return;
                };
                let loaded = cx
                    .background_executor()
                    .spawn(async move { scan_cache::open_quick(&p, store.as_ref(), side) })
                    .await;
                let _ = this.update(cx, |w, cx| {
                    match loaded {
                        Ok(shown) => {
                            let name = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let id = w.alloc_doc();
                            let mut d = Doc::scan(id, name, Some(path.clone()), shown);
                            d.opened = true;
                            w.docs.push(d);
                            let i = w.docs.len() - 1;
                            w.set_mode(super::mode::OPENED, cx);
                            w.select(Some(i), cx);
                            w.library_attach(id, path.clone(), crate::clock::now(), None, cx);
                            w.remember_recent(path.clone(), cx);
                        }
                        Err(e) => {
                            w.status = t!(
                                "docs-open-failed",
                                path = path.display().to_string(),
                                error = e.to_string()
                            )
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
