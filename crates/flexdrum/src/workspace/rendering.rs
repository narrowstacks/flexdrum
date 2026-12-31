//! Rendering glue: what the viewer shows, renders of the shown document, its before/after
//! original and clipping overlays.

use std::sync::Arc;

use gpui_kit::*;

use flexdrum_imaging::image::Image;
use flexdrum_imaging::{cube_look, develop, tone};

use super::viewer::display_size;
use super::{BeforeOf, Doc, HistKey, Workspace, view_scale};
use crate::doc::BeforeKind;
use crate::render::{self, Draft, HistSource, Histogram};

/// A picture without its gradation curves, or without its levels too: what the histogram behind the
/// curve editor, or the one over the levels, counts, so that it stays put while they change.
pub(super) struct CurveRef {
    /// The [`render::view_key`] of the setting without curves, or the [`render::setting_key`] of the
    /// one without levels.
    key: u64,
    /// The working copy it rendered, by address.
    view: usize,
    /// From a drag's draft, which a full-size render replaces.
    draft: bool,
    /// The render's subsample in the output space (`render::Rendered::output`).
    pub output: Arc<Image>,
    pub gray: bool,
}

impl CurveRef {
    fn is(&self, key: u64, view: &Arc<Image>) -> bool {
        self.key == key && self.view == Arc::as_ptr(view) as usize
    }
}

impl Workspace {
    /// Shows or hides the histogram (the toolbar and viewer toggles, the View menu, Alt Cmd/Ctrl H).
    pub(super) fn toggle_histogram(&mut self, cx: &mut Context<Self>) {
        self.settings.show_histogram = !self.settings.show_histogram;
        self.save_settings(cx);
    }

    /// How the viewer shows images now: the export's color options and format, and the display
    /// profile unless color management of the display is off.
    pub(crate) fn view_color(&self) -> render::ViewColor {
        render::ViewColor {
            color: flexdrum_imaging::icc::ColorOptions {
                rgb: self.settings.output_space,
                gray: self.settings.gray_output,
                input: Some(self.input_profile.clone()),
            },
            format: self.settings.export.format,
            display: self.settings.manage_display.then(|| self.display.clone()),
            accuracy: self.settings.view_accuracy,
        }
    }

    /// Looks up the display profile again (the window moved, or the chosen file changed).
    pub(crate) fn refresh_display(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.native_fps = crate::display::refresh_rate(window);
        // Only the screen's profile changes with the window; a chosen one stays.
        match &self.display_origin {
            crate::display::DisplayOrigin::Env => return,
            crate::display::DisplayOrigin::File(p)
                if self.settings.display_profile.as_deref() == Some(p.as_path()) =>
            {
                return;
            }
            _ => {}
        }
        let (display, origin) =
            crate::display::resolve(window, self.settings.display_profile.as_deref());
        if display.id() != self.display.id() || origin != self.display_origin {
            self.display = display;
            self.display_origin = origin;
            self.view_color_changed(cx);
            cx.notify();
        }
    }

    /// Re-renders what is on screen when the output space, the scanner profile or the display
    /// changed. Other documents re-render when shown (their render key no longer matches).
    pub(crate) fn view_color_changed(&mut self, cx: &mut Context<Self>) {
        let key = self.view_color().key();
        if key == self.view_color_key {
            return;
        }
        self.view_color_key = key;
        for d in &mut self.docs {
            d.before = None;
        }
        self.survey_color_changed(cx);
        if let Some(i) = self.selected {
            self.ensure_render(i, cx);
            if self.compare.is_some() {
                self.ensure_before(i, cx);
            }
        }
    }

    pub(super) fn ensure_render(&mut self, i: usize, cx: &mut Context<Self>) {
        // A detail over the preview follows its setting.
        self.ensure_detail_render(cx);
        self.docs[i].note_edit_of_hidden_tool();
        // A render in flight calls this again when it lands, so the key (a serialization of the
        // whole setting) is only worked out once per render, not for every slider event.
        if self.docs[i].rendering {
            return;
        }
        let color = self.view_color();
        let clip = self.clip_overlays();
        let draft_side = self.settings.performance.draft_side();
        let d = &mut self.docs[i];
        let setting = d.render_setting();
        // A slider drag renders a smaller draft; the full-size render follows on release.
        let draft = (d.in_gesture() && render::drafts(d.view(), draft_side)).then(|| Draft {
            side: draft_side,
            repair: d.gesture_changes_dust(),
        });
        let key = render::view_key(&setting, &color, draft.is_some());
        if d.rendered.is_some() && d.rendered_key == key {
            d.stale_view = None;
            d.note_current_render();
            if !d.in_gesture() {
                self.ensure_full_dust(i, cx);
                self.ensure_ai_dust(cx);
                self.ensure_curve_ref(i, cx);
                self.ensure_levels_input(i, cx);
            }
            return;
        }
        d.rendering = true;
        // With no curve and no LUT the render is the curve editor's reference too.
        let ref_key = (!tone::differs_from_curve_input(&setting))
            .then(|| render::view_key(&tone::without_curves(&setting), &color, false));
        let mask_key = develop::mask_key(&setting, d.doc().dpi);
        let view = d.view().clone();
        let input = render::RenderInput::new(d.doc(), setting, color, view_scale(&view, d.doc()));
        let (doc_id, cropping, size) = (d.id, d.cropping(), display_size(d));
        let shown = view.clone();
        let (cache, repairs) = (d.view_cache.clone(), d.repairs.clone());
        cx.spawn(async move |this, cx| {
            let (r, cache) = cx
                .background_executor()
                .spawn(async move {
                    let (r, cache) = cache.render(&view, draft, &input, clip, &repairs);
                    let thumb = render::box_thumbnail(&r.image, super::tile_view::NAV_THUMB_SIDE);
                    ((r, thumb), cache)
                })
                .await;
            #[cfg(feature = "ui-test")]
            super::render_hold::RENDERS.released().await;
            let (r, thumb) = r;
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    let d = &mut w.docs[i];
                    d.rendering = false;
                    // The crop view opened or closed meanwhile: this picture has the shape of
                    // neither the view on screen nor, maybe, the one it waits for.
                    if d.cropping() != cropping {
                        d.full_dust.rendered(&mut d.rendered_key);
                        w.ensure_render(i, cx);
                        return cx.notify();
                    }
                    d.stale_view = None;
                    d.rendered_size = Some(size);
                    if let Some(key) = ref_key
                        && !d
                            .curve_ref
                            .as_ref()
                            .is_some_and(|c| c.is(key, &shown) && (draft.is_some() || !c.draft))
                    {
                        d.curve_ref = Some(CurveRef {
                            key,
                            view: Arc::as_ptr(&shown) as usize,
                            draft: draft.is_some(),
                            output: r.output.clone(),
                            gray: r.histogram.gray,
                        });
                    }
                    d.rendered = Some(r.image);
                    d.nav_thumb = thumb;
                    d.histogram = Some(r.histogram);
                    d.output = Some(r.output);
                    d.clipping = Some(r.clipping);
                    // A draft that skipped the repair says nothing of the dust: the mask and its
                    // counts stay as the last repair found them, while they fit the setting.
                    if draft.is_none_or(|draft| draft.repair) {
                        d.dust = r.dust;
                        d.dust_for = Some(mask_key);
                    } else if d.dust_for.as_ref() != Some(&mask_key) {
                        d.dust = None;
                        d.dust_for = None;
                    }
                    d.view_cache = cache;
                    // The full picture's view came meanwhile: this one is of the stored preview.
                    d.rendered_key = if Arc::ptr_eq(&shown, d.view()) {
                        key
                    } else {
                        0
                    };
                    d.full_dust.rendered(&mut d.rendered_key);
                    // Settings may have moved on while this rendered, or the drag ended.
                    w.ensure_render(i, cx);
                    w.ensure_full_dust(i, cx);
                    w.ensure_ai_dust(cx);
                    // A film type change moves the defaults a "before" shows.
                    if w.compare.is_some() && w.selected == Some(i) {
                        w.ensure_before(i, cx);
                    }
                    // The setup under the pointer goes on the picture as it is now.
                    if w.selected == Some(i) {
                        w.ensure_setup_preview(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Renders document `i` without its curves in the background, when it has curves and the
    /// reference behind the curve editor is not of its other settings. The one there stays until
    /// the new one lands.
    fn ensure_curve_ref(&mut self, i: usize, cx: &mut Context<Self>) {
        let color = self.view_color();
        let d = &mut self.docs[i];
        let setting = d.render_setting();
        if d.rendering_curve_ref || !tone::differs_from_curve_input(&setting) {
            return;
        }
        let setting = tone::without_curves(&setting);
        let key = render::view_key(&setting, &color, false);
        let view = d.view().clone();
        if let Some(c) = &d.curve_ref
            && c.is(key, &view)
            && !c.draft
        {
            return;
        }
        d.rendering_curve_ref = true;
        let (doc_id, repairs) = (d.id, d.repairs.clone());
        let input = render::RenderInput::new(d.doc(), setting, color, view_scale(&view, d.doc()));
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    let r = render::render_view(&view, &input, (false, false), &repairs);
                    CurveRef {
                        key,
                        view: Arc::as_ptr(&view) as usize,
                        draft: false,
                        output: r.output,
                        gray: r.histogram.gray,
                    }
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    let color = w.view_color();
                    let d = &mut w.docs[i];
                    d.rendering_curve_ref = false;
                    // A render that landed meanwhile may have left the current one.
                    let plain = tone::without_curves(&d.render_setting());
                    let now = render::view_key(&plain, &color, false);
                    if !d.curve_ref.as_ref().is_some_and(|c| c.is(now, d.view())) || made.key == now
                    {
                        d.curve_ref = Some(made);
                    }
                    // The settings may have moved on while this rendered.
                    if !w.docs[i].in_gesture() && !w.docs[i].rendering {
                        w.ensure_curve_ref(i, cx);
                    }
                }
                w.notify_right(cx);
            });
        })
        .detach();
    }

    /// Makes the picture before the levels of document `i` in the background, for the histogram over
    /// them, when it has levels and the one there is not of its other settings.
    fn ensure_levels_input(&mut self, i: usize, cx: &mut Context<Self>) {
        let d = &mut self.docs[i];
        let setting = d.render_setting();
        if d.making_levels_input || develop::levels(&setting).is_none() {
            return;
        }
        let setting = tone::without_levels(&setting);
        let key = render::setting_key(&setting);
        let view = d.view().clone();
        if d.levels_input.as_ref().is_some_and(|c| c.is(key, &view)) {
            return;
        }
        d.making_levels_input = true;
        let (doc_id, dark) = (d.id, d.doc().dark_std_dev());
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move {
                    let output = tone::levels_input(&setting, dark, &render::subsample(&view));
                    CurveRef {
                        key,
                        view: Arc::as_ptr(&view) as usize,
                        draft: false,
                        output: Arc::new(output),
                        gray: develop::is_gray(&setting),
                    }
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    w.docs[i].levels_input = Some(made);
                    w.docs[i].making_levels_input = false;
                    // The settings may have moved on while this was made.
                    if !w.docs[i].in_gesture() && !w.docs[i].rendering {
                        w.ensure_levels_input(i, cx);
                    }
                }
                w.notify_right(cx);
            });
        })
        .detach();
    }

    /// Ends a drag (a slider's, a crop's) on the shown document: the next edit opens a new undo
    /// step, and a draft gives way to a full-size render.
    pub(super) fn end_gesture(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            self.docs[i].end_step();
            self.ensure_render(i, cx);
        }
        self.match_amount_to_roll(cx);
    }

    /// Which clipping overlays are switched on: (shadows, highlights).
    pub(super) fn clip_overlays(&self) -> (bool, bool) {
        (self.settings.clip_shadows, self.settings.clip_highlights)
    }

    /// Makes, in the background, a clipping overlay that was switched on after the shown
    /// document rendered (renders make only the overlays that are on).
    pub(crate) fn ensure_clip_overlays(&mut self, cx: &mut Context<Self>) {
        let want = self.clip_overlays();
        let Some(i) = self.selected else { return };
        let d = &self.docs[i];
        let Some(c) = &d.clipping else { return };
        if self.making_clip_overlays || !c.missing(want) {
            return;
        }
        // Its pixels went while another document was shown: render it again, which makes the
        // overlays switched on.
        if c.map.forgotten() {
            let d = &mut self.docs[i];
            d.clipping = None;
            d.rendered_key = 0;
            self.ensure_render(i, cx);
            return;
        }
        self.making_clip_overlays = true;
        let (map, doc_id) = (c.map.clone(), d.id);
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn({
                    let map = map.clone();
                    async move { render::Clipping::new(map, want) }
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.making_clip_overlays = false;
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == doc_id)
                    && let Some(c) = &mut d.clipping
                    // A newer render may have replaced the map meanwhile.
                    && Arc::ptr_eq(&c.map, &map)
                {
                    c.shadows = c.shadows.take().or(made.shadows);
                    c.highlights = c.highlights.take().or(made.highlights);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Renders the document's "before" (per `before_kind`) once, for before/after. It renders
    /// again when the display, the "before" choice, the crop or (for defaults) the film type
    /// changed.
    pub(super) fn ensure_before(&mut self, i: usize, cx: &mut Context<Self>) {
        let color = self.view_color();
        let color_key = color.key();
        let kind = self.before_kind_of(i);
        let d = &mut self.docs[i];
        let before_of = move |d: &Doc| BeforeOf {
            kind,
            reference: (d.reference.as_ref())
                .filter(|_| kind == BeforeKind::Reference)
                .map(|r| Arc::as_ptr(r) as usize),
            film: develop::film(&d.setting()),
            crop: d.shown_crop(),
            lut_missing: cube_look::missing(&d.render_before(kind)).is_some(),
        };
        let want = before_of(d);
        if (d.before.is_some() && d.before_for == Some(want)) || d.rendering_before {
            return;
        }
        d.rendering_before = true;
        let (view, setting, doc_id) = (d.view().clone(), d.render_before(kind), d.id);
        let (cache, repairs) = (d.view_cache.clone(), d.repairs.clone());
        let scan = d.doc().scan_size();
        let reference = d
            .reference
            .clone()
            .filter(|_| kind == BeforeKind::Reference);
        // A reference has no more pixels than it shows, so no tiles.
        let shown = view.clone();
        let tiles_of = reference.is_none().then(|| {
            (
                render::view_key(&setting, &color, false),
                setting.clone(),
                develop::oriented_size(scan, &setting),
            )
        });
        let scale = view_scale(&view, d.doc());
        let input = render::RenderInput::new(d.doc(), setting.clone(), color.clone(), scale);
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_executor()
                .spawn(async move {
                    if let Some(r) = reference {
                        let laid = r.0.lay(&r.1, view.width, view.height);
                        return color.reference(&laid, &setting, scan);
                    }
                    let clip = (false, false);
                    cache.render(&view, None, &input, clip, &repairs).0.image
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    let current = w.view_color().key() == color_key && w.before_kind_of(i) == kind;
                    let d = &mut w.docs[i];
                    d.rendering_before = false;
                    let current = current && Arc::ptr_eq(&shown, d.view());
                    if current && before_of(d) == want {
                        d.before = Some(image);
                        d.before_for = Some(want);
                        d.before_setting = tiles_of;
                    } else if w.compare.is_some() && w.selected == Some(i) {
                        // The display, output space or choice changed while this rendered.
                        w.ensure_before(i, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The document was written to `path`: its setting is the new "saved" a before/after compares with.
    pub(super) fn mark_saved(&mut self, id: u64, path: &std::path::Path, cx: &mut Context<Self>) {
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        self.docs[i].mark_saved();
        self.dens.saved(&self.docs[i], path);
        self.docs[i].before = None;
        if self.compare.is_some() && self.selected == Some(i) {
            self.ensure_before(i, cx);
        }
    }

    /// What the "before" half of before/after shows for document `i`: the choice, or the saved
    /// setting when that is a reference and the document has none.
    pub(super) fn before_kind_of(&self, i: usize) -> BeforeKind {
        match self.before_kind {
            BeforeKind::Reference if self.docs[i].reference.is_none() => BeforeKind::Saved,
            kind => kind,
        }
    }

    /// Chooses what the "before" half of before/after shows.
    pub(super) fn set_before_kind(&mut self, kind: BeforeKind, cx: &mut Context<Self>) {
        if self.before_kind == kind {
            return;
        }
        self.before_kind = kind;
        self.neg_ui.before_was = None;
        for d in &mut self.docs {
            d.before = None;
        }
        if let (Some(i), Some(_)) = (self.selected, self.compare) {
            self.ensure_before(i, cx);
        }
        cx.notify();
    }

    /// The histogram of the selected document as the viewer shows it, with what it counts: the
    /// selected crop alone when there is one, else the whole frame; the rendered picture or the
    /// raw scan data per `hist_source`.
    pub(super) fn histogram_data(&self) -> Option<(Arc<Histogram>, String)> {
        let d = &self.docs[self.selected?];
        // A cropped scan shows only its crop: that is its frame.
        let crop = (self.crop_sel).and_then(|n| Some((n, d.crop_box(n)?)));
        let scope = match crop {
            Some(_) if d.cropping() => "Crop".to_string(),
            Some((n, _)) => format!("Crop {}", n + 1),
            None => "Frame".to_string(),
        };
        let whole = (0.0, 0.0, 1.0, 1.0);
        let (key, rect) = match (self.hist_source, crop) {
            // The whole rendered picture was counted with the render.
            (HistSource::Output, None) => return Some((d.histogram.clone()?, scope)),
            // The picture is not the one the crop's place is in yet.
            (HistSource::Output, Some(_)) if d.stale_view.is_some() => {
                return Some((d.histogram.clone()?, scope));
            }
            (HistSource::Output, Some((_, c))) => {
                let c = c.to_view(d.orientation());
                (d.rendered_key, (c.x, c.y, c.w, c.h))
            }
            // The scan data keeps the film's orientation, as crops do.
            (HistSource::Raw, c) => {
                let c = c.map(|(_, c)| c).or_else(|| d.scan_crop());
                (0, c.map_or(whole, |c| (c.x, c.y, c.w, c.h)))
            }
        };
        let key = HistKey {
            source: self.hist_source,
            render: key,
            rect: [rect.0, rect.1, rect.2, rect.3].map(f32::to_bits),
            view: Arc::as_ptr(d.view()) as usize,
        };
        if let Some((k, h)) = &*d.hist_cache.borrow()
            && *k == key
        {
            return Some((h.clone(), scope));
        }
        let hist = match self.hist_source {
            HistSource::Output => {
                Histogram::of_region(d.output.as_ref()?, d.histogram.as_ref()?.gray, rect)
            }
            HistSource::Raw => Histogram::of_region(d.view(), false, rect),
        };
        let hist = Arc::new(hist);
        *d.hist_cache.borrow_mut() = Some((key, hist.clone()));
        Some((hist, scope))
    }

    pub(super) fn set_hist_source(&mut self, source: HistSource, cx: &mut Context<Self>) {
        self.hist_source = source;
        cx.notify();
    }
}
