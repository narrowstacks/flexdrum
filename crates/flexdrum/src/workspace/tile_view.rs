//! Zoom past the view: full-resolution tiles over the scaled view, the navigator that shows
//! where the viewer is in the whole picture, and the hint when a preview has no more detail.

use std::sync::Arc;

use flexdrum_imaging::develop;
use gpui_kit::*;

use super::testid::tid;
use super::viewer::display_size;
use super::{Gesture, Workspace};
use crate::render::{self, RenderInput};
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::tiles::{self, Overlays, TileId};
use crate::widgets::dock::INSET;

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
        let d = &self.docs[self.selected?];
        let full = develop::oriented_size(d.doc().scan_size(), &d.render_setting());
        self.plan_for(full, 1.0)
    }

    /// [`Self::tile_plan`] for the "before" left of the before/after split; None when it is
    /// not shown or not rendered yet.
    fn before_plan(&self) -> Option<((usize, usize), Vec<TileId>)> {
        let split = self.compare?;
        let d = &self.docs[self.selected?];
        d.before.as_ref()?;
        let (_, _, full) = d.before_setting.as_ref()?;
        self.plan_for(*full, split)
    }

    /// The tiles of a full render `full` pixels shown in the image's part left of `right`
    /// (0..1 across it).
    fn plan_for(&self, full: (usize, usize), right: f32) -> Option<((usize, usize), Vec<TileId>)> {
        let part = self.tiled_part(full, right)?;
        Some((full, tiles::visible_tiles(full, part)))
    }

    /// The part of the image (x0, y0, x1, y1 in 0..1) left of `right` that the viewer shows
    /// in tiles of a full render `full` pixels; None when the scaled view is enough.
    fn tiled_part(&self, full: (usize, usize), right: f32) -> Option<(f32, f32, f32, f32)> {
        if self.view_zoom <= 1.0 || self.live.is_some() {
            return None;
        }
        let d = &self.docs[self.selected?];
        let (iw, ih) = display_size(d);
        let rect = self.image_rect(iw, ih);
        if !tiles::wants_tiles(rect.2, iw as usize, full.0, self.screen_scale) {
            return None;
        }
        let b = self.viewer_bounds.get().size;
        let mut part = tiles::visible_part((f32::from(b.width), f32::from(b.height)), rect)?;
        part.2 = part.2.min(right);
        Some(part)
    }

    /// The tiles [`Self::tile_plan`] wants, then (unless the tile cache is Reduced) the ring of
    /// tiles just past them, rendered ahead so a pan finds them ready (and kept while in it).
    fn tiles_with_ring(&self, full: (usize, usize), shown: Vec<TileId>) -> Vec<TileId> {
        let part = self.tiled_part(full, 1.0);
        let Some(part) = part.filter(|_| self.settings.performance.prefetch_tiles()) else {
            return shown;
        };
        let mut all = shown;
        all.extend(tiles::ring_tiles(full, part));
        all
    }

    /// The overlays switched on that tiles carry.
    fn tile_overlays(&self) -> Overlays {
        Overlays {
            shadows: self.settings.clip_shadows,
            highlights: self.settings.clip_highlights,
            dust: self.dust_ui.show,
        }
    }

    /// Renders, on a worker, the tiles in view the selected document lacks (or the overlays
    /// they lack), a batch at a time, then those of the "before" in a before/after; each batch
    /// landing asks for the next. Other documents let go of theirs.
    pub(super) fn ensure_tiles(&mut self, cx: &mut Context<Self>) {
        // The viewer's size changes with each step of the drag: the picture waits for the last.
        if self.resizing_inspector() {
            return;
        }
        let Some(i) = self.selected else { return };
        for (j, d) in self.docs.iter_mut().enumerate() {
            if j != i && !d.tiles.busy && !d.before_tiles.busy {
                d.tiles.reset(0, (0, 0));
                d.before_tiles.reset(0, (0, 0));
            }
            if j != i {
                d.full_dust.forget();
            }
            // The view's developed pixels wait for a clipping overlay, a working copy's size
            // (26 MB at 2400 px); another document's go, and it renders again if shown with an
            // overlay its map was not made for (#124).
            if j != i
                && let Some(c) = &d.clipping
            {
                c.map.forget();
            }
        }
        let d = &self.docs[i];
        // Tiles follow a finished render of the current setting, not a draft or one on the way.
        if d.tiles.busy || d.before_tiles.busy || d.rendering || d.in_gesture() {
            return;
        }
        let color = self.view_color();
        let want = self.tile_overlays();
        // Tiles are cut from the full scan, once it is in memory (`ensure_pixels`).
        let Some(linear) = d.doc().image.resident().cloned() else {
            return;
        };
        if let (Some((full, shown)), true) = (self.tile_plan(), d.rendered.is_some()) {
            let wanted = self.tiles_with_ring(full, shown.clone());
            let d = &mut self.docs[i];
            // The key without the dust edits: tiles outlive an edit, but where it reaches.
            let base = (d.tiles.key() != d.rendered_key).then(|| {
                let mut s = d.render_setting();
                develop::set_dust_edits(&mut s, None);
                render::view_key(&s, &color, false)
            });
            d.tiles
                .reset_keeping(d.rendered_key, full, || base.unwrap_or_default());
            let missing = d.tiles.missing(&wanted, want);
            if !missing.is_empty() {
                let late = missing.iter().filter(|t| shown.contains(t)).count();
                crate::perf::add(crate::perf::Work::TileLate, late as u64);
                d.tiles.busy = true;
                let n = missing.len();
                let input = RenderInput::new(d.doc(), d.render_setting(), color, 1.0);
                let job = d.tiles.job(linear, input, missing, want, &d.repairs);
                // Only the ring around the view: prefetch, in the background.
                self.run_tiles(job, false, late == 0, n, cx);
                return;
            }
        }
        let d = &self.docs[i];
        if d.rendering_before {
            return;
        }
        let Some((full, wanted)) = self.before_plan() else {
            return;
        };
        let d = &mut self.docs[i];
        let Some((key, setting, _)) = d.before_setting.clone() else {
            return;
        };
        // An unedited "before" is the picture: its tiles are the picture's.
        if key == d.rendered_key {
            return;
        }
        d.before_tiles.reset(key, full);
        // The "before" is drawn without overlays.
        let none = Overlays::default();
        let missing = d.before_tiles.missing(&wanted, none);
        if missing.is_empty() {
            return;
        }
        d.before_tiles.busy = true;
        let n = missing.len();
        let input = RenderInput::new(d.doc(), setting, color, 1.0);
        let job = d.before_tiles.job(linear, input, missing, none, &d.repairs);
        self.run_tiles(job, true, false, n, cx);
    }

    /// Runs a job of the selected document's `n` tiles (its "before" tiles with `before`) on a
    /// worker, at background priority when it is all `prefetch`, and lands it.
    fn run_tiles(
        &mut self,
        job: tiles::TileJob,
        before: bool,
        prefetch: bool,
        n: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(doc_id) = self.selected.map(|i| self.docs[i].id) else {
            return;
        };
        crate::perf::count(crate::perf::Work::TileJob);
        crate::perf::tiles_queued(n as i64);
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    if prefetch {
                        flexdrum_pool::background(|| job.run())
                    } else {
                        job.run()
                    }
                })
                .await;
            crate::perf::tiles_queued(-(n as i64));
            crate::perf::add(crate::perf::Work::TileRendered, n as u64);
            let _ = this.update(cx, |w, cx| {
                let keep = if before {
                    w.before_plan().map(|p| p.1)
                } else {
                    w.tile_plan()
                        .map(|(full, shown)| w.tiles_with_ring(full, shown))
                }
                .unwrap_or_default();
                let most = w.settings.performance.tiles_kept();
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == doc_id) {
                    let tiles = if before {
                        &mut d.before_tiles
                    } else {
                        &mut d.tiles
                    };
                    tiles.land(done, &keep, most);
                }
                w.ensure_tiles(cx);
                w.notify_viewer(cx);
            });
        })
        .detach();
    }

    /// The selected document's tiles that are ready and in view, at their place over the
    /// image drawn at `rect`, each with the overlays switched on.
    pub(super) fn tile_layer(&self, v: Stateful<Div>, rect: (f32, f32, f32, f32)) -> Stateful<Div> {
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
        let want = self.tile_overlays();
        let mut draws = Vec::new();
        for id in wanted {
            let Some(t) = d.tiles.get(id) else { continue };
            let layers = [
                Some(&t.image),
                t.shadows.as_ref().filter(|_| want.shadows),
                t.highlights.as_ref().filter(|_| want.highlights),
                t.dust.as_ref().filter(|_| want.dust),
            ];
            for layer in layers.into_iter().flatten() {
                draws.push((id, layer.clone()));
            }
        }
        self.paint_tiles(v, full, rect, draws, None)
    }

    /// The "before" tiles that are ready and in view, over the "before" drawn left of
    /// `split` (0..1 across the image at `rect`).
    pub(super) fn before_tile_layer(
        &self,
        v: Stateful<Div>,
        rect: (f32, f32, f32, f32),
        split: f32,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else { return v };
        let d = &self.docs[i];
        let Some(tiles) = d.before_tiles() else {
            return v;
        };
        if tiles.is_empty() {
            return v;
        }
        let Some((full, wanted)) = self.before_plan() else {
            return v;
        };
        if full != tiles.size() {
            return v;
        }
        let draws = wanted
            .into_iter()
            .filter_map(|id| Some((id, tiles.get(id)?.image.clone())))
            .collect();
        let part = (rect.0, rect.1, rect.2 * split, rect.3);
        self.paint_tiles(v, full, rect, draws, Some(part))
    }

    /// Paints tile pictures (`draws`, each tile's picture first, then its overlays) of a full
    /// render `full` pixels over the image drawn at `rect`, only inside `clip` when given.
    /// Painted rather than laid out: layout rounds each tile's origin and size to device
    /// pixels on its own, which leaves gaps and overlaps between tiles, and the tile pictures'
    /// [`tiles::place`] boxes reach past their cells.
    fn paint_tiles(
        &self,
        v: Stateful<Div>,
        full: (usize, usize),
        rect: (f32, f32, f32, f32),
        draws: Vec<(TileId, Arc<RenderImage>)>,
        clip: Option<(f32, f32, f32, f32)>,
    ) -> Stateful<Div> {
        let scale = self.screen_scale;
        let placed: Vec<_> = draws
            .into_iter()
            .filter_map(|(id, image)| {
                let at = tiles::place(full, tiles::tile_rect(full, id), rect, scale)?;
                Some((id, at, image))
            })
            .collect();
        let mut v = v;
        // Where each tile's cell is, for the UI tests (`expect-seamless-tiles`).
        if cfg!(feature = "ui-test") && clip.is_none() {
            let mut seen = Vec::new();
            for &(id, (cell, _), _) in &placed {
                if !seen.contains(&id) {
                    seen.push(id);
                    v = v.child(tid(
                        format!("tile-{}-{}", id.0, id.1),
                        div()
                            .absolute()
                            .left(px(cell.0))
                            .top(px(cell.1))
                            .w(px(cell.2))
                            .h(px(cell.3)),
                    ));
                }
            }
        }
        let area = |o: Point<Pixels>, (x, y, w, h): (f32, f32, f32, f32)| {
            Bounds::new(o + point(px(x), px(y)), size(px(w), px(h)))
        };
        v.child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let o = bounds.origin;
                    let mask = clip.map(|c| ContentMask { bounds: area(o, c) });
                    window.with_content_mask(mask, |window| {
                        for (_, (cell, pic), image) in placed {
                            let (cell, pic) = (area(o, cell), area(o, pic));
                            if let Err(e) =
                                window.paint_image(cell, pic, Corners::default(), image, 0, false)
                            {
                                log::warn!("painting a tile: {e}");
                            }
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    /// Settings > Developer: an outline around each tile in view, white when it is ready and
    /// red while it is still missing, with its column and row.
    pub(super) fn tile_bounds_layer(
        &self,
        mut v: Stateful<Div>,
        rect: (f32, f32, f32, f32),
        cx: &App,
    ) -> Stateful<Div> {
        if !self.settings.dev.tile_bounds {
            return v;
        }
        let (Some(i), Some((full, wanted))) = (self.selected, self.tile_plan()) else {
            return v;
        };
        let d = &self.docs[i];
        let current = d.tiles.key() == d.rendered_key && d.tiles.size() == full;
        for id in wanted {
            let Some((cell, _)) =
                tiles::place(full, tiles::tile_rect(full, id), rect, self.screen_scale)
            else {
                continue;
            };
            let ready = current && d.tiles.get(id).is_some();
            let ink = if ready {
                gpui_kit::white().opacity(0.85)
            } else {
                hsla(0.0, 0.85, 0.55, 0.95)
            };
            v = v.child(tid(
                format!("tile-bound-{}-{}", id.0, id.1),
                div()
                    .absolute()
                    .left(px(cell.0))
                    .top(px(cell.1))
                    .w(px(cell.2))
                    .h(px(cell.3))
                    .border_1()
                    .border_color(ink)
                    .child(
                        div()
                            .absolute()
                            .left(px(2.))
                            .top(px(2.))
                            .px_1()
                            .rounded(px(3.))
                            .bg(gpui_kit::black().opacity(0.6))
                            .text_role(TextRole::Caption, cx)
                            .text_color(ink)
                            .child(format!("{},{}", id.0, id.1)),
                    ),
            ));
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

    /// "Before" tiles in view that are ready, and how many are in view; None when none are
    /// wanted.
    pub(super) fn before_tile_counts(&self) -> Option<(usize, usize)> {
        let d = &self.docs[self.selected?];
        let (_, wanted) = self.before_plan()?;
        let ready = d.before_tiles().map_or(0, |tiles| {
            wanted.iter().filter(|&&id| tiles.get(id).is_some()).count()
        });
        Some((ready, wanted.len()))
    }

    /// Of the ready tiles in view, how many show each overlay: shadows, highlights, dust.
    pub(super) fn tile_overlay_counts(&self) -> (usize, usize, usize) {
        let (Some(i), Some((_, wanted))) = (self.selected, self.tile_plan()) else {
            return (0, 0, 0);
        };
        let d = &self.docs[i];
        let tiles: Vec<_> = wanted.iter().filter_map(|&id| d.tiles.get(id)).collect();
        let count = |f: fn(&tiles::Tile) -> bool| tiles.iter().filter(|t| f(t)).count();
        (
            count(|t| t.shadows.is_some()),
            count(|t| t.highlights.is_some()),
            count(|t| t.dust.is_some()),
        )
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
        self.pan_to((w * (0.5 - f.0), h * (0.5 - f.1)), cx);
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
                // The crops, the selected one in the accent, so ] and [ show which crop is on
                // screen (issue 750).
                .children((0..d.crops().len()).filter_map(|n| {
                    let c = self.view_crop(n)?;
                    let on = self.crop_sel == Some(n);
                    let r = div()
                        .absolute()
                        .left(px(c.x * w))
                        .top(px(c.y * h))
                        .w(px((c.w * w).max(2.0)))
                        .h(px((c.h * h).max(2.0)))
                        .border_1()
                        .border_color(if on { p.accent } else { dark.opacity(0.7) });
                    Some(if on {
                        tid("navigator-crop-selected", r).into_any_element()
                    } else {
                        r.into_any_element()
                    })
                }))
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
                .left(px(self.dens_inset() + 10.))
                .px_2()
                .py_0p5()
                .rounded(px(5.))
                .bg(gpui_kit::black().opacity(0.6))
                .text_role(TextRole::Caption, cx)
                .text_color(gpui_kit::white())
                .child(crate::t!("tile-preview-resolution")),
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
