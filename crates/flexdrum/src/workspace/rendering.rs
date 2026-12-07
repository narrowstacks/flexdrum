//! Rendering glue: what the viewer shows, renders of the shown document, its before/after
//! original and clipping overlays.

use std::sync::Arc;

use gpui_kit::*;

use super::{Workspace, view_scale};
use crate::render;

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
        if let Some(i) = self.selected {
            self.ensure_render(i, cx);
            if self.compare.is_some() {
                self.ensure_before(i, cx);
            }
        }
    }

    pub(super) fn ensure_render(&mut self, i: usize, cx: &mut Context<Self>) {
        // A render in flight calls this again when it lands, so the key (a serialization of the
        // whole setting) is only worked out once per render, not for every slider event.
        if self.docs[i].rendering {
            return;
        }
        let color = self.view_color();
        let clip = self.clip_overlays();
        let d = &mut self.docs[i];
        let setting = d.render_setting();
        let key = render::setting_key(&setting) ^ color.key();
        if d.rendered.is_some() && d.rendered_key == key {
            return;
        }
        d.rendering = true;
        let view = d.view().clone();
        let (dark, dpi) = (d.doc().dark_std_dev(), d.doc().dpi);
        let scale = view_scale(&view, d.doc());
        let doc_id = d.id;
        let dust = d.dust_cache.clone();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let dust = dust.as_ref();
                    render::render_view(&view, &setting, dark, dpi, scale, &color, clip, dust)
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    let d = &mut w.docs[i];
                    d.rendering = false;
                    d.rendered = Some(r.image);
                    d.histogram = Some(r.histogram);
                    d.clipping = Some(r.clipping);
                    d.dust = r.dust;
                    d.dust_cache = r.dust_cache;
                    d.rendered_key = key;
                    // Settings may have moved on while this rendered.
                    w.ensure_render(i, cx);
                }
                cx.notify();
            });
        })
        .detach();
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

    /// Renders the document's original setting once, for before/after.
    pub(super) fn ensure_before(&mut self, i: usize, cx: &mut Context<Self>) {
        let color = self.view_color();
        let key = color.key();
        let d = &mut self.docs[i];
        if d.before.is_some() || d.rendering_before {
            return;
        }
        d.rendering_before = true;
        let (view, setting, doc_id) = (d.view().clone(), d.render_original(), d.id);
        let (dark, dpi) = (d.doc().dark_std_dev(), d.doc().dpi);
        let scale = view_scale(&view, d.doc());
        let dust = d.dust_cache.clone();
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_executor()
                .spawn(async move {
                    let (dust, clip) = (dust.as_ref(), (false, false));
                    render::render_view(&view, &setting, dark, dpi, scale, &color, clip, dust)
                })
                .await
                .image;
            let _ = this.update(cx, |w, cx| {
                let current = w.view_color().key() == key;
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    let d = &mut w.docs[i];
                    d.rendering_before = false;
                    if current {
                        d.before = Some(image);
                    } else if w.compare.is_some() && w.selected == Some(i) {
                        // The display or output space changed while this rendered.
                        w.ensure_before(i, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
