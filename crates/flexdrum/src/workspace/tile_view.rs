//! Zoom past the view: full-resolution tiles over the scaled view, the navigator that shows
//! where the viewer is in the whole picture, and the hint when a preview has no more detail.

use gpui_kit::*;

use super::testid::tid;
use super::viewer::display_size;
use super::{Gesture, Workspace};
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::tiles::{self, TileId};
use crate::widgets::dock::INSET;
use flexdrum_imaging::tile;

/// Longest side of the navigator, points.
const NAV_SIDE: f32 = 150.0;
/// Longest side of the navigator's picture, pixels: enough for a 2x screen.
pub(super) const NAV_THUMB_SIDE: u32 = 300;
/// Room under the navigator for the view controls docked at the viewer's bottom left, points.
const NAV_BOTTOM: f32 = 52.0;

/// Where the navigator sits in a viewer `size` points for an image `iw` x `ih`: x, y, w, h. It
/// stands on the view controls at the bottom left, clear of the histogram (top right) and the
/// batch drawer (bottom right).
pub(super) fn navigator_rect(size: (f32, f32), (iw, ih): (f32, f32)) -> (f32, f32, f32, f32) {
    let k = NAV_SIDE / iw.max(ih).max(1.0);
    let (w, h) = (iw * k, ih * k);
    (f32::from(INSET), size.1 - NAV_BOTTOM - h, w, h)
}

impl Workspace {
    /// The full render's size, and the tiles the viewer shows of the selected document now;
    /// None when the scaled view is enough.
    fn tile_plan(&self) -> Option<((usize, usize), Vec<TileId>)> {
        if self.view_zoom <= 1.0 || self.live.is_some() {
            return None;
        }
        let d = &self.docs[self.selected?];
        let (iw, ih) = display_size(d);
        let rect = self.image_rect(iw, ih);
        let full = tile::output_size(&d.doc().image, &d.render_setting());
        if !tiles::wants_tiles(rect.2, iw as usize, full.0, self.screen_scale) {
            return None;
        }
        let b = self.viewer_bounds.get().size;
        let part = tiles::visible_part((f32::from(b.width), f32::from(b.height)), rect)?;
        Some((full, tiles::visible_tiles(full, part)))
    }

    /// Renders, on a worker, the tiles in view the selected document lacks, a batch at a
    /// time; each batch landing asks for the next. Other documents let go of theirs.
    pub(super) fn ensure_tiles(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        for (j, d) in self.docs.iter_mut().enumerate() {
            if j != i && !d.tiles.busy {
                d.tiles.reset(0, (0, 0));
            }
        }
        let d = &self.docs[i];
        // Tiles follow a finished render of the current setting, not a draft or one on the way.
        if d.tiles.busy || d.rendering || d.in_gesture() || d.rendered.is_none() {
            return;
        }
        let Some((full, wanted)) = self.tile_plan() else {
            return;
        };
        let color = self.view_color();
        let d = &mut self.docs[i];
        d.tiles.reset(d.rendered_key, full);
        let missing = d.tiles.missing(&wanted);
        if missing.is_empty() {
            return;
        }
        d.tiles.busy = true;
        let job = d
            .tiles
            .job(d.doc().clone(), d.render_setting(), color, missing);
        let doc_id = d.id;
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            let _ = this.update(cx, |w, cx| {
                let keep = w.tile_plan().map(|p| p.1).unwrap_or_default();
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == doc_id) {
                    d.tiles.land(done, &keep);
                }
                w.ensure_tiles(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The selected document's tiles that are ready and in view, at their place over the
    /// image drawn at `rect`.
    pub(super) fn tile_layer(
        &self,
        mut v: Stateful<Div>,
        rect: (f32, f32, f32, f32),
    ) -> Stateful<Div> {
        let Some(i) = self.selected else { return v };
        let d = &self.docs[i];
        if d.tiles.key() != d.rendered_key || d.tiles.is_empty() {
            return v;
        }
        let Some((full, wanted)) = self.tile_plan() else {
            return v;
        };
        if full != d.tiles.size() {
            return v;
        }
        let (x, y, w, h) = rect;
        let (kx, ky) = (w / full.0 as f32, h / full.1 as f32);
        for id in wanted {
            if let Some(tile) = d.tiles.get(id) {
                let (tx, ty, tw, th) = tiles::tile_rect(full, id);
                v = v.child(
                    div()
                        .absolute()
                        .left(px(x + tx as f32 * kx))
                        .top(px(y + ty as f32 * ky))
                        .w(px(tw as f32 * kx))
                        .h(px(th as f32 * ky))
                        .child(img(ImageSource::Render(tile.clone())).size_full()),
                );
            }
        }
        v
    }

    /// Tiles in view that are ready, and how many are in view; None when the view is enough.
    pub(super) fn tile_counts(&self) -> Option<(usize, usize)> {
        let d = &self.docs[self.selected?];
        let (_, wanted) = self.tile_plan()?;
        let ready = if d.tiles.key() == d.rendered_key {
            wanted
                .iter()
                .filter(|&&id| d.tiles.get(id).is_some())
                .count()
        } else {
            0
        };
        Some((ready, wanted.len()))
    }

    /// The part of the selected image the viewer shows (x0, y0, x1, y1 in 0..1) while
    /// zoomed in; None when it fits.
    pub(super) fn navigator_part(&self) -> Option<(f32, f32, f32, f32)> {
        if self.view_zoom <= 1.0 || self.live.is_some() {
            return None;
        }
        let d = &self.docs[self.selected?];
        let (iw, ih) = display_size(d);
        let b = self.viewer_bounds.get().size;
        tiles::visible_part(
            (f32::from(b.width), f32::from(b.height)),
            self.image_rect(iw, ih),
        )
    }

    /// Whether a preview is shown past its own resolution (more than one of its pixels a
    /// point), where zooming only makes its pixels bigger.
    pub(super) fn past_preview_resolution(&self) -> bool {
        self.is_preview_selected() && self.zoom_percent().is_some_and(|z| z > 100.5)
    }

    /// The navigator's rect in the viewer, while zoomed in.
    fn navigator_at(&self) -> Option<(f32, f32, f32, f32)> {
        self.navigator_part()?;
        let d = &self.docs[self.selected?];
        let b = self.viewer_bounds.get().size;
        Some(navigator_rect(
            (f32::from(b.width), f32::from(b.height)),
            display_size(d),
        ))
    }

    /// Pans so the image point under viewer point `p` on the navigator (clamped onto it) is
    /// in the viewer's center.
    pub(super) fn center_on(&mut self, p: (f32, f32), cx: &mut Context<Self>) {
        let Some((nx, ny, nw, nh)) = self.navigator_at() else {
            return;
        };
        let Some(i) = self.selected else { return };
        let f = (
            ((p.0 - nx) / nw).clamp(0.0, 1.0),
            ((p.1 - ny) / nh).clamp(0.0, 1.0),
        );
        let (iw, ih) = display_size(&self.docs[i]);
        let (_, _, w, h) = self.image_rect(iw, ih);
        self.pan = (w * (0.5 - f.0), h * (0.5 - f.1));
        self.clamp_pan();
        cx.notify();
    }

    /// The navigator: the whole picture small in the corner with the part in view outlined;
    /// a click or drag on it moves the view there.
    pub(super) fn navigator(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let part = self.navigator_part()?;
        let (x, y, w, h) = self.navigator_at()?;
        let d = &self.docs[self.selected?];
        let thumb = d.nav_thumb.clone()?;
        let p = palette(cx);
        let (light, dark) = super::viewer::crop_ink();
        let (rx, ry, rw, rh) = (
            part.0 * w,
            part.1 * h,
            (part.2 - part.0) * w,
            (part.3 - part.1) * h,
        );
        Some(tid(
            "navigator",
            div()
                .id("navigator")
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .border_1()
                .border_color(p.border)
                .bg(p.panel)
                .shadow_md()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let local = this.local(ev.position);
                        this.gesture = Some(Gesture::Navigate);
                        this.center_on(local, cx);
                    }),
                )
                .child(img(ImageSource::Render(thumb)).size_full())
                // The part in view, two-toned like a crop so it reads on any picture.
                .child(
                    div()
                        .absolute()
                        .left(px(rx - 1.0))
                        .top(px(ry - 1.0))
                        .w(px(rw + 2.0))
                        .h(px(rh + 2.0))
                        .border_1()
                        .border_color(dark),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(rx))
                        .top(px(ry))
                        .w(px(rw))
                        .h(px(rh))
                        .border_1()
                        .border_color(light),
                ),
        ))
    }

    /// The badge that says a preview has no more detail to show.
    pub(super) fn preview_resolution_hint(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.past_preview_resolution() {
            return None;
        }
        Some(tid(
            "preview-resolution",
            div()
                .absolute()
                .top(px(10.))
                .left(px(10.))
                .px_2()
                .py_0p5()
                .rounded(px(5.))
                .bg(gpui_kit::black().opacity(0.6))
                .text_role(TextRole::Caption, cx)
                .text_color(gpui_kit::white())
                .child("Preview resolution: scan a crop to see more detail"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::navigator_rect;

    #[test]
    fn navigator_keeps_the_picture_shape_above_the_controls() {
        let (x, y, w, h) = navigator_rect((1000.0, 800.0), (3000.0, 2000.0));
        assert_eq!((w, h), (150.0, 100.0));
        assert_eq!((x, y + h), (f32::from(crate::widgets::dock::INSET), 748.0));
        let (_, _, w, h) = navigator_rect((1000.0, 800.0), (500.0, 1000.0));
        assert_eq!((w, h), (75.0, 150.0));
    }
}
