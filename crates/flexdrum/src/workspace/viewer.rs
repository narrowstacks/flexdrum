//! The image in the middle: zoom and pan, crops (draw, select, move, resize, aspect, keyboard),
//! before/after, the histogram, and the empty state.

use std::time::Instant;

use flexdrum_imaging::crop::{ScanSize, clear_crop};
use flexdrum_imaging::develop;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::library::Move;
use super::testid::tid;
use super::{Aspect, Doc, Gesture, Workspace, scan_crop, shortcuts};
use crate::batch::{self, Crop, Orient};
use crate::doc::{self, BeforeKind, Kind, MIN_CROP_CM, Step};
use crate::icons::IconName;
use crate::render::{BINS, HistSource, Histogram};
use crate::session::LiveTarget;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::status::Status;
use crate::widgets::{BusySpinner, ToggleOn};
use crate::widgets::{ButtonKind, ButtonSize, button, docked_bar, segment, segmented, tool_button};

/// Margin around the fitted image, points.
const MARGIN: f32 = 16.0;
/// How close (points) the pointer must be to a crop edge to grab it. On screen, so the same at
/// any zoom; smaller crops get less so their middle still moves them.
const GRAB: f32 = 7.0;
/// Side of a drawn crop handle, points.
const HANDLE: f32 = 9.0;
/// Most magnification over fitting the image, unless [`MAX_PERCENT`] allows more.
const MAX_ZOOM: f32 = 16.0;
/// Zooming in always reaches this magnification of the scan's own pixels.
const MAX_PERCENT: f32 = 400.0;

/// A press and a release this close together (points of travel) are a click, not a drag.
fn is_click((dx, dy): (f32, f32)) -> bool {
    dx.abs() < 4.0 && dy.abs() < 4.0
}

/// The smallest crop of a saved scan, as a part of its side: less is a slip of the mouse. The scan
/// is made already, so the scanner's smallest crop does not apply.
const MIN_SCAN_CROP: f32 = 0.02;

/// Width and height of the document as shown (quarter turns swap them).
pub(super) fn display_size(d: &Doc) -> (f32, f32) {
    let (w, h) = (d.view().width, d.view().height);
    if d.is_preview() {
        d.orientation().size((w as f32, h as f32))
    } else {
        // A scan shows as developed: cropped, straightened by its skew, then turned.
        let (s, scan) = (d.render_setting(), d.doc().scan_size());
        let (w, h) = scan.crop_resized(&s, w, h).map_or((w, h), |c| (c.2, c.3));
        // Only its size is left to turn.
        let part = ScanSize::new(w, h, 0.0);
        let mut turned = s;
        clear_crop(&mut turned);
        let (w, h) = develop::oriented_size(part, &turned);
        (w as f32, h as f32)
    }
}

/// Dims what crop `c` (as shown) leaves out of the picture at `rect`.
fn dim_outside(mut v: Stateful<Div>, c: Crop, (x, y, w, h): Rect) -> Stateful<Div> {
    let (r, b) = (c.x + c.w, c.y + c.h);
    for (l, t, dw, dh) in [
        (0.0, 0.0, 1.0, c.y),
        (0.0, b, 1.0, 1.0 - b),
        (0.0, c.y, c.x, c.h),
        (r, c.y, 1.0 - r, c.h),
    ] {
        v = v.child(
            div()
                .absolute()
                .left(px(x + l * w))
                .top(px(y + t * h))
                .w(px(dw.max(0.0) * w))
                .h(px(dh.max(0.0) * h))
                .bg(gpui_kit::black().opacity(0.55)),
        );
    }
    v
}

impl Workspace {
    // ---- geometry ----------------------------------------------------------------------

    /// The size of the area that the picture is fitted to.
    fn viewer_size(&self) -> (f32, f32) {
        let b = self.viewer_bounds.get();
        (
            f32::from(b.size.width) - 2.0 * MARGIN - self.target_inset(),
            f32::from(b.size.height) - 2.0 * MARGIN,
        )
    }

    /// Scale that fits the image in the viewer, points per view pixel.
    fn fit_scale(&self, iw: f32, ih: f32) -> f32 {
        let (bw, bh) = self.viewer_size();
        if bw <= 0.0 || bh <= 0.0 || iw <= 0.0 || ih <= 0.0 {
            return 0.0;
        }
        (bw / iw).min(bh / ih)
    }

    /// Where the image sits inside the viewer (relative to its origin): x, y, w, h. Zoomed in,
    /// the origin is on a device pixel (the viewer's is), so a pan moves the picture and its
    /// tiles by whole device pixels: their snapped edges keep their sizes instead of each
    /// stretching a pixel back and forth as the pan's fraction changes. Fitted (no pan) it is
    /// left where it falls, which crops drawn on the fitted picture are measured against.
    pub(super) fn image_rect(&self, iw: f32, ih: f32) -> (f32, f32, f32, f32) {
        let s = self.fit_scale(iw, ih) * self.view_zoom;
        if s <= 0.0 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let (bw, bh) = self.viewer_size();
        let (w, h) = (iw * s, ih * s);
        let snap = |v: f32| {
            if self.view_zoom > 1.0 {
                crate::tiles::snap(v, self.screen_scale)
            } else {
                v
            }
        };
        (
            snap(MARGIN + self.target_inset() + (bw - w) / 2.0 + self.pan.0),
            snap(MARGIN + (bh - h) / 2.0 + self.pan.1),
            w,
            h,
        )
    }

    pub(super) fn selected_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let d = &self.docs[self.selected?];
        let (iw, ih) = display_size(d);
        Some(self.image_rect(iw, ih))
    }

    /// A window position relative to the viewer.
    pub(super) fn local(&self, p: Point<Pixels>) -> (f32, f32) {
        let b = self.viewer_bounds.get();
        (
            f32::from(p.x) - f32::from(b.origin.x),
            f32::from(p.y) - f32::from(b.origin.y),
        )
    }

    /// A window position in image coordinates (0..1 across the image, may lie outside).
    fn to_image_coords(&self, p: Point<Pixels>) -> Option<(f32, f32)> {
        let (x, y, w, h) = self.selected_rect()?;
        if w <= 0.0 {
            return None;
        }
        let (px, py) = self.local(p);
        Some(((px - x) / w, (py - y) / h))
    }

    pub(super) fn clamp_pan(&mut self) {
        let Some(i) = self.selected else { return };
        let (iw, ih) = display_size(&self.docs[i]);
        let s = self.fit_scale(iw, ih) * self.view_zoom;
        let (bw, bh) = self.viewer_size();
        let mx = ((iw * s - bw) / 2.0).max(0.0);
        let my = ((ih * s - bh) / 2.0).max(0.0);
        self.pan = (self.pan.0.clamp(-mx, mx), self.pan.1.clamp(-my, my));
    }

    // ---- zoom ----------------------------------------------------------------------------

    /// Zooms by `factor` keeping the point under `anchor` (viewer-relative) still.
    pub(super) fn zoom_by(
        &mut self,
        factor: f32,
        anchor: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        if self.selected.is_none() {
            return;
        }
        let old = self.view_zoom;
        let new = (old * factor).clamp(1.0, self.max_zoom());
        let b = self.viewer_bounds.get();
        let center = (
            (f32::from(b.size.width) + self.target_inset()) / 2.0,
            f32::from(b.size.height) / 2.0,
        );
        let a = anchor
            .map(|(x, y)| (x - center.0, y - center.1))
            .unwrap_or((0.0, 0.0));
        let k = new / old;
        self.pan = (a.0 - (a.0 - self.pan.0) * k, a.1 - (a.1 - self.pan.1) * k);
        self.view_zoom = new;
        self.end_crop_zoom(cx);
        self.clamp_pan();
        // Only the viewer shows the zoom: a wheel or pinch draws it alone, as a pan does.
        self.ensure_tiles(cx);
        self.notify_viewer(cx);
    }

    pub(super) fn zoom_fit(&mut self, cx: &mut Context<Self>) {
        self.view_zoom = 1.0;
        self.end_crop_zoom(cx);
        self.pan = (0.0, 0.0);
        cx.notify();
    }

    /// Zooms and pans so crop `index` of the selected preview fills most of the viewer.
    pub(super) fn zoom_to_crop(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(i), Some(c)) = (self.selected, self.view_crop(index)) else {
            return;
        };
        let (iw, ih) = display_size(&self.docs[i]);
        let s = self.fit_scale(iw, ih);
        let (bw, bh) = self.viewer_size();
        if s <= 0.0 || c.w <= 0.0 || c.h <= 0.0 {
            return;
        }
        // Room around the crop to grab its edges.
        let z = (bw / (c.w * iw * s)).min(bh / (c.h * ih * s)) * 0.8;
        self.view_zoom = z.clamp(1.0, self.max_zoom());
        let (w, h) = (iw * s * self.view_zoom, ih * s * self.view_zoom);
        self.pan = (w * (0.5 - (c.x + c.w / 2.0)), h * (0.5 - (c.y + c.h / 2.0)));
        self.clamp_pan();
        if self.crop_zoom.replace(index).is_none() {
            self.refresh_menus(cx);
        }
        cx.notify();
    }

    /// The view no longer fits a crop. The menu's check mark changes only when it did.
    pub(super) fn end_crop_zoom(&mut self, cx: &mut Context<Self>) {
        if self.crop_zoom.take().is_some() {
            self.refresh_menus(cx);
        }
    }

    /// Z: fits the selected crop (or the first) to the viewer; again shows the whole image.
    pub(super) fn toggle_crop_zoom(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let len = self.docs[i].boxes().len();
        if self.crop_zoom.is_some() && self.crop_zoom == self.crop_sel {
            return self.zoom_fit(cx);
        }
        if len == 0 {
            return;
        }
        // The selected crop (kept in range if crops went away), else the first.
        let n = self.crop_sel.unwrap_or(0).min(len - 1);
        self.crop_sel = Some(n);
        self.gesture = None;
        self.zoom_to_crop(n, cx);
        self.refresh_menus(cx);
    }

    /// ] and [: selects the next or the last crop, and fits it when a crop is fitted now.
    pub(super) fn step_crop(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let Some(n) = step_index(self.crop_sel, self.docs[i].crops().len(), forward) else {
            return;
        };
        self.crop_sel = Some(n);
        self.gesture = None;
        if self.crop_zoom.is_some() {
            self.zoom_to_crop(n, cx);
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    /// The magnification (over fitting) that shows one of the scan's own pixels a point.
    fn actual_zoom(&self) -> Option<f32> {
        let d = &self.docs[self.selected?];
        let (iw, ih) = display_size(d);
        let s = self.fit_scale(iw, ih);
        let full = d.doc().image.width() as f32 / d.view().width.max(1) as f32;
        (s > 0.0).then_some(full / s)
    }

    fn max_zoom(&self) -> f32 {
        MAX_ZOOM.max(self.actual_zoom().unwrap_or(1.0) * MAX_PERCENT / 100.0)
    }

    /// One of the scan's own pixels per point (100 %), about the viewer's center.
    pub(super) fn zoom_actual(&mut self, cx: &mut Context<Self>) {
        self.zoom_actual_at(None, cx);
    }

    /// 100 % keeping the point under `anchor` (viewer-relative) still.
    fn zoom_actual_at(&mut self, anchor: Option<(f32, f32)>, cx: &mut Context<Self>) {
        if let Some(z) = self.actual_zoom() {
            let target = z.clamp(1.0, self.max_zoom());
            self.zoom_by(target / self.view_zoom, anchor, cx);
        }
    }

    /// Double-click: fit when zoomed in, else 100 % about the point clicked.
    fn toggle_zoom(&mut self, anchor: (f32, f32), cx: &mut Context<Self>) {
        if self.view_zoom > 1.0 {
            self.zoom_fit(cx);
        } else {
            self.zoom_actual_at(Some(anchor), cx);
        }
    }

    /// Magnification relative to the scan's own pixels, percent.
    pub(super) fn zoom_percent(&self) -> Option<f32> {
        let d = &self.docs[self.selected?];
        let (iw, ih) = display_size(d);
        let s = self.fit_scale(iw, ih) * self.view_zoom;
        Some(s * d.view().width as f32 / d.doc().image.width().max(1) as f32 * 100.0)
    }

    pub(super) fn toggle_compare(&mut self, cx: &mut Context<Self>) {
        if self.compare.is_some() {
            return self.close_compare(cx);
        }
        self.compare = Some(0.5);
        if let Some(i) = self.selected {
            self.ensure_before(i, cx);
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Closes before/after, and goes back to the "before" that "Compare with reference" replaced.
    pub(super) fn close_compare(&mut self, cx: &mut Context<Self>) {
        if self.compare.take().is_none() {
            return;
        }
        if let Some(kind) = self.neg_ui.before_was {
            self.set_before_kind(kind, cx);
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    // ---- crops ---------------------------------------------------------------------------

    /// Width / height in cm on screen for the chosen aspect, None when free. The aspect is
    /// the output's: a crop turned a quarter against the screen gets the inverse on screen, and
    /// the box of a crop with a fine rotation of `skew` degrees holds a picture of the aspect.
    fn aspect_ratio(&self, rel: Orient, skew: f32) -> Option<f32> {
        self.aspect
            .ratio(self.portrait, self.frame_aspect())
            .map(|r| if rel.swaps() { 1.0 / r } else { r })
            .map(|r| doc::box_ratio(r, skew))
    }

    /// The nominal picture size of the selected preview's holder frame, for the Frame preset.
    pub(super) fn frame_aspect(&self) -> Option<(f32, f32)> {
        match self.docs[self.selected?].kind() {
            Kind::Preview { frame, .. } => doc::frame_aspect(frame.name),
            Kind::Scan { .. } => None,
        }
    }

    /// The selected document's size in cm as shown.
    fn selected_cm(&self) -> (f32, f32) {
        self.selected
            .map(|i| self.docs[i].view_size_cm())
            .unwrap_or((1.0, 1.0))
    }

    /// The selected document's display orientation.
    pub(super) fn display(&self) -> Orient {
        self.selected
            .map(|i| self.docs[i].orientation())
            .unwrap_or_default()
    }

    /// The new crop spanned from `anchor` toward `to` on screen, held to the aspect ratio and the
    /// image. Its output is turned against the screen when the preview is a strip lying down.
    /// A crop of a scan has the scan's fine rotation; a new one on a preview has none.
    fn drawn(&self, anchor: (f32, f32), to: (f32, f32)) -> Crop {
        let (rel, skew) = self.selected.map_or((Orient::IDENTITY, 0.0), |i| {
            let d = &self.docs[i];
            let skew = if d.is_preview() {
                0.0
            } else {
                develop::skew(&d.setting())
            };
            (
                d.output_orientation().after(d.orientation().inverse()),
                skew,
            )
        });
        let ratio = self.aspect_ratio(rel, skew);
        doc::constrain(anchor, to, ratio, self.selected_cm())
    }

    fn min_crop(&self) -> (f32, f32) {
        if self.cropping() {
            return (MIN_SCAN_CROP, MIN_SCAN_CROP);
        }
        doc::min_crop(self.selected_cm())
    }

    /// Crop box `index` of the selected document as shown.
    pub(super) fn view_crop(&self, index: usize) -> Option<Crop> {
        let d = &self.docs[self.selected?];
        Some(d.crop_box(index)?.to_view(d.orientation()))
    }

    /// Changes crop box `index` of the selected document to a rectangle as shown.
    fn edit_crop(&mut self, index: usize, c: Crop, step: Step) {
        if let Some(i) = self.selected {
            self.docs[i].edit_view_crop(index, c, step);
        }
    }

    /// Picks an aspect preset. It takes the selected crop's orientation (a tall crop gets the
    /// portrait ratio), then fits the crop to it.
    pub(super) fn set_aspect(&mut self, a: Aspect, cx: &mut Context<Self>) {
        if a == Aspect::Frame && self.frame_aspect().is_none() {
            return;
        }
        self.aspect = a;
        if let Some(c) = self.crop_sel.and_then(|ci| self.view_crop(ci)) {
            let (vw, vh) = self.selected_cm();
            let (w, h) = c.relative_to(self.display()).size((c.w * vw, c.h * vh));
            if (w - h).abs() > 1e-3 {
                self.portrait = h > w;
            }
        }
        self.fit_selected_crop(cx);
    }

    /// Swaps the aspect between landscape and portrait (and the selected crop with it).
    pub(super) fn swap_crop_orientation(&mut self, cx: &mut Context<Self>) {
        self.status = if self.portrait {
            t!("status-crop-landscape")
        } else {
            t!("status-crop-portrait")
        };
        self.set_portrait(!self.portrait, cx);
    }

    pub(super) fn set_portrait(&mut self, portrait: bool, cx: &mut Context<Self>) {
        self.portrait = portrait;
        self.fit_selected_crop(cx);
    }

    /// Whether the crop boxes shown can change. A preview's do only in Scan (issue 720): Edit
    /// shows them as lines and selects one for the histogram, but never moves, adds or removes
    /// one. The exception is Reset Crops and Reset Everything (`reset.rs`), which name what they
    /// do. A scan's does in Edit, while its crop is being changed (issue 122).
    pub(super) fn crops_editable(&self) -> bool {
        self.mode() == super::Mode::Scan || self.cropping()
    }

    /// Reshapes the selected crop to the aspect ratio around its center.
    fn fit_selected_crop(&mut self, cx: &mut Context<Self>) {
        if !self.crops_editable() {
            return;
        }
        if let (Some(ci), Some(i)) = (self.crop_sel, self.selected)
            && let Some(c) = self.view_crop(ci)
            && let Some(r) = self.aspect_ratio(c.relative_to(self.display()), c.skew)
        {
            let n = doc::fit_to_aspect(c, r, self.docs[i].view_size_cm());
            self.edit_crop(ci, n, Step::New);
        }
        cx.notify();
    }

    pub(super) fn delete_crop(&mut self, cx: &mut Context<Self>) {
        // The Delete key takes the densitometer's selected point first.
        if self.remove_spot(cx) {
            return;
        }
        self.delete_selected_crop(cx);
    }

    fn delete_selected_crop(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(ci), true) = (self.selected, self.crop_sel, self.crops_editable())
        else {
            return;
        };
        if self.docs[i].crop_box(ci).is_none() {
            return;
        }
        self.docs[i].remove_crop(ci);
        self.crop_pick.removed(self.docs[i].id, ci);
        self.crop_sel = None;
        self.status = t!(
            "status-crop-removed",
            undo = shortcuts::shortcut_hint("Undo", cx)
        );
        self.refresh_menus(cx);
        cx.notify();
    }

    pub(super) fn remove_crop(&mut self, ci: usize, cx: &mut Context<Self>) {
        self.crop_sel = Some(ci);
        self.delete_selected_crop(cx);
    }

    pub(super) fn clear_crops(&mut self, cx: &mut Context<Self>) {
        let (Some(i), true) = (self.selected, self.crops_editable()) else {
            return;
        };
        if self.docs[i].crops().is_empty() {
            return;
        }
        self.docs[i].clear_crops();
        self.crop_sel = None;
        self.crop_pick.clear();
        cx.notify();
    }

    /// The arrow keys: moves the outline of a survey, the current scan in the Library, the
    /// selected curve point, else the selected crop, by `dx`, `dy` screen points (levels for a
    /// curve point).
    pub(super) fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        // Shift moves by 10: in the Library it selects a range.
        let shift = dx.abs().max(dy.abs()) > 1.0;
        if self.nudge_mark(dx, dy, cx)
            || self.step_survey(dx, dy, cx)
            || self.move_library_selection(Move::By(dx, dy), shift, cx)
            // While a crop is open, the keys are the crop's.
            || (!self.cropping() && self.nudge_curve_point(dx, dy, cx))
        {
            return;
        }
        let (Some(ci), Some((_, _, w, h)), true) =
            (self.crop_sel, self.selected_rect(), self.crops_editable())
        else {
            return;
        };
        let Some(c) = self.view_crop(ci) else {
            return;
        };
        if w <= 0.0 {
            return;
        }
        let least = self
            .selected
            .map_or((0.0, 0.0), |i| self.docs[i].least_move());
        let part = |d: f32, len: f32, least: f32| {
            if d == 0.0 {
                0.0
            } else {
                (d.abs() / len).max(least) * d.signum()
            }
        };
        let n = Crop {
            x: c.x + part(dx, w, least.0),
            y: c.y + part(dy, h, least.1),
            ..c
        }
        .clamped((0.0, 0.0));
        self.edit_crop(ci, n, Step::New);
        cx.notify();
    }

    /// Which edges of the selected crop the pointer is on (left, top, right, bottom): one for
    /// an edge, two for a corner. Eight handles, whatever the aspect.
    fn grab_edges(&self, p: (f32, f32)) -> Option<(usize, [bool; 4])> {
        let ci = self.crop_sel?;
        let c = self.view_crop(ci)?;
        let (x, y, w, h) = self.selected_rect()?;
        let (l, t, r, b) = (
            x + c.x * w,
            y + c.y * h,
            x + (c.x + c.w) * w,
            y + (c.y + c.h) * h,
        );
        let edges = grab_edges(p, (l, t, r, b));
        edges.iter().any(|e| *e).then_some((ci, edges))
    }

    fn crop_at(&self, p: (f32, f32)) -> Option<usize> {
        self.selected.and_then(|i| {
            self.docs[i]
                .view_crops()
                .iter()
                .rposition(|c| p.0 >= c.x && p.0 <= c.x + c.w && p.1 >= c.y && p.1 <= c.y + c.h)
        })
    }

    fn on_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.end_nudge(cx);
        // This click only closes the More menu.
        if std::mem::take(&mut self.view_more_open) {
            return;
        }
        let Some(i) = self.selected else { return };
        // The picture on screen is not laid out as the crop is yet.
        if self.docs[i].stale_view.is_some() {
            return;
        }
        let local = self.local(ev.position);
        let Some((x, _, w, _)) = self.selected_rect() else {
            return;
        };
        self.docs[i].end_step();
        // A preview's crops change only in Scan: in Edit it pans like any picture (issue 720).
        let cropping = self.cropping();
        let crops = cropping || (self.docs[i].is_preview() && self.crops_editable());
        let grab = (ev.button == MouseButton::Left && crops)
            .then(|| self.grab_edges(local))
            .flatten();
        // Alt on a handle resizes from the center; anywhere else it pans.
        let pan = ev.button == MouseButton::Middle || (ev.modifiers.alt && grab.is_none());
        if !pan
            && let Some(index) = self.mark_at(local)
            && let (Some(grab), Some(orig)) =
                (self.to_image_coords(ev.position), self.mark_in_view(index))
        {
            self.target.sel = Some(index);
            self.gesture = Some(Gesture::MoveMark { index, grab, orig });
            return cx.notify();
        }
        if !pan && self.neg_ui.picking {
            if let Some(p) = self.to_image_coords(ev.position) {
                self.wb_pick_at(p, cx);
            }
            return cx.notify();
        }
        if !pan && self.bending() {
            if let Some(p) = self.to_image_coords(ev.position)
                && self.bend_down(p, ev.position.y, cx)
            {
                self.gesture = Some(Gesture::Bend);
            }
            return cx.notify();
        }
        if !pan && self.tone_picking() {
            if let Some(p) = self.to_image_coords(ev.position) {
                self.tone_pick_at(p, ev.modifiers.alt, cx);
            }
            return cx.notify();
        }
        if !pan && self.brushing() {
            if let Some(p) = self.to_image_coords(ev.position) {
                self.brush_down(p);
                self.gesture = Some(Gesture::Brush);
            }
            return cx.notify();
        }
        // With the dust mask shown, a click on a spot rejects or restores it and a shift-drag
        // rejects the spots under it; a click off the spots pans as before.
        if !pan
            && ev.button == MouseButton::Left
            && ev.click_count < 2
            && !self.dens.on
            && !self.target_on()
            && !cropping
            && self.spotting()
            && let Some(p) = self.to_image_coords(ev.position)
        {
            if ev.modifiers.shift {
                self.reject_down(p);
                self.gesture = Some(Gesture::Brush);
                return cx.notify();
            }
            if self.spot_click(p, w, cx) {
                return cx.notify();
            }
        }
        if !pan && self.dens.on {
            // On a point: a click selects it and a drag moves it.
            if let Some(index) = self.point_at(local) {
                self.select_spot(super::densitometer::Spot::Point(index));
                if let (Some(grab), Some(orig)) =
                    (self.to_image_coords(ev.position), self.point_in_view(index))
                {
                    self.gesture = Some(Gesture::MovePoint {
                        index,
                        grab,
                        orig,
                        moved: false,
                    });
                }
                return cx.notify();
            }
            if let Some(p) = self.to_image_coords(ev.position) {
                let a = (p.0.clamp(0.0, 1.0), p.1.clamp(0.0, 1.0));
                self.gesture = Some(Gesture::Sample { anchor: a, to: a });
            }
            return cx.notify();
        }
        if !pan
            && let Some(split) = self.compare
            && (local.0 - (x + split * w)).abs() < GRAB
        {
            self.gesture = Some(Gesture::Split);
            return cx.notify();
        }
        // In Edit a click on a preview's crop selects it (the histogram and auto adjust use
        // it), and a click off the crops clears it; nothing moves.
        if !pan && !crops && self.docs[i].is_preview() && ev.button == MouseButton::Left {
            let hit = self
                .to_image_coords(ev.position)
                .and_then(|p| self.crop_at(p));
            if self.crop_sel != hit {
                self.crop_sel = hit;
                self.refresh_menus(cx);
            }
        }
        if !pan && ev.click_count >= 2 && !crops {
            return self.toggle_zoom(local, cx);
        }
        if pan || !crops {
            self.gesture = Some(Gesture::Pan {
                start: local,
                orig: self.pan,
            });
            return cx.notify();
        }
        let Some(p) = self.to_image_coords(ev.position) else {
            return;
        };
        if let Some((index, edges)) = grab
            && let Some(orig) = self.view_crop(index)
        {
            let offset = doc::grab_offset(orig, edges, p);
            self.gesture = Some(Gesture::Resize {
                index,
                edges,
                orig,
                offset,
            });
        } else if let Some(index) = self.crop_at(p)
            && let Some(orig) = self.view_crop(index)
        {
            // Shift- or Cmd/Ctrl-click: add the crop to the crops to scan, or take it away.
            if super::crop_pick::adds(&ev.modifiers) && self.pick_crop(index, cx) {
                return;
            }
            self.crop_sel = Some(index);
            if ev.click_count >= 2 {
                // Double-click: zoom onto the crop.
                self.refresh_menus(cx);
                return self.zoom_to_crop(index, cx);
            }
            self.gesture = Some(Gesture::Move {
                index,
                grab: p,
                orig,
            });
        } else if ev.click_count >= 2 {
            // Double-click off the crops: fit or 100 %.
            self.crop_sel = None;
            self.refresh_menus(cx);
            return self.toggle_zoom(local, cx);
        } else {
            self.crop_sel = None;
            let a = (p.0.clamp(0.0, 1.0), p.1.clamp(0.0, 1.0));
            self.gesture = Some(Gesture::Draw { anchor: a, to: a });
        }
        self.crop_entry.drag.end();
        self.refresh_menus(cx);
        cx.notify();
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let local = self.local(ev.position);
        // The brush ring and the densitometer's loupe show only in the viewer: a hover draws it
        // alone, not every region on each pointer move.
        if self.brushing() {
            self.dust_ui.hover = Some(local);
            if self.gesture.is_none() {
                return self.notify_viewer(cx);
            }
        }
        if self.dens.on {
            self.dens_hover(self.to_image_coords(ev.position), local);
            if self.gesture.is_none() {
                return self.notify_viewer(cx);
            }
        }
        let Some(g) = self.gesture else { return };
        if matches!(g, Gesture::Navigate) {
            return self.center_on(local, cx);
        }
        if matches!(g, Gesture::Bend) {
            return self.bend_move(ev.position.y, cx);
        }
        let Some(p) = self.to_image_coords(ev.position) else {
            return;
        };
        match g {
            // Only the viewer shows a crop being drawn.
            Gesture::Draw { anchor, .. } => {
                self.gesture = Some(Gesture::Draw { anchor, to: p });
                return self.notify_viewer(cx);
            }
            Gesture::Move { index, grab, orig } => {
                let n = Crop {
                    x: orig.x + p.0 - grab.0,
                    y: orig.y + p.1 - grab.1,
                    ..orig
                }
                .clamped((0.0, 0.0));
                self.edit_crop(index, n, Step::Continue);
                return self.notify_crop_drag(cx);
            }
            Gesture::Resize {
                index,
                edges,
                orig,
                offset,
            } => {
                // Shift keeps a free crop's own aspect; Alt resizes about the center.
                let size = self.selected_cm();
                let ratio = self
                    .aspect_ratio(orig.relative_to(self.display()), orig.skew)
                    .or_else(|| {
                        ev.modifiers
                            .shift
                            .then(|| orig.w * size.0 / (orig.h * size.1).max(1e-6))
                    });
                let min = self.min_crop();
                let p = (p.0 + offset.0, p.1 + offset.1);
                let n = doc::resize(orig, edges, p, ratio, ev.modifiers.alt, size, min);
                if n.w >= min.0 - 1e-5 && n.h >= min.1 - 1e-5 {
                    self.edit_crop(index, n, Step::Continue);
                }
                return self.notify_crop_drag(cx);
            }
            Gesture::Pan { start, orig } => {
                return self.pan_to((orig.0 + local.0 - start.0, orig.1 + local.1 - start.1), cx);
            }
            // The split, the measured area and the stroke show only in the viewer until the
            // pointer goes up: each move draws the viewer alone.
            Gesture::Split => {
                if let Some((x, _, w, _)) = self.selected_rect() {
                    self.compare = Some(((local.0 - x) / w.max(1.0)).clamp(0.0, 1.0));
                }
                // The "before" shows more or fewer tiles as the split moves.
                self.ensure_tiles(cx);
                return self.notify_viewer(cx);
            }
            Gesture::Sample { anchor, .. } => {
                self.gesture = Some(Gesture::Sample {
                    anchor,
                    to: (p.0.clamp(0.0, 1.0), p.1.clamp(0.0, 1.0)),
                });
                return self.notify_viewer(cx);
            }
            Gesture::MovePoint {
                index,
                grab,
                orig,
                moved,
            } => {
                let (dx, dy) = (p.0 - grab.0, p.1 - grab.1);
                let moved = moved
                    || self
                        .selected_rect()
                        .is_some_and(|(_, _, w, h)| !is_click((dx * w, dy * h)));
                if !moved {
                    return self.notify_viewer(cx);
                }
                self.gesture = Some(Gesture::MovePoint {
                    index,
                    grab,
                    orig,
                    moved,
                });
                self.move_point(index, (orig.0 + dx, orig.1 + dy));
                // The readings are in the densitometer's card.
                self.notify_cards(cx);
                return self.notify_viewer(cx);
            }
            Gesture::MoveMark { index, grab, orig } => {
                self.move_mark(index, (orig.0 + p.0 - grab.0, orig.1 + p.1 - grab.1));
                return self.notify_viewer(cx);
            }
            Gesture::Navigate | Gesture::Bend => {}
            Gesture::Brush => {
                if let Some((_, _, w, h)) = self.selected_rect() {
                    self.brush_move(p, w, h);
                }
                return self.notify_viewer(cx);
            }
        }
        cx.notify();
    }

    /// A crop moved or resized: the viewer draws it now; the filmstrip and the inspector follow
    /// by turns (see [`super::crop_entry::DragRefresh`]), and in full when the drag ends.
    fn notify_crop_drag(&mut self, cx: &mut Context<Self>) {
        use super::crop_entry::DragDraw;
        let due = self.crop_entry.drag.due(Instant::now());
        match (&self.regions, due) {
            (_, Some(DragDraw::All)) | (None, Some(_)) => cx.notify(),
            (Some(r), Some(DragDraw::Filmstrip)) => {
                r.notify_filmstrip(cx);
                r.notify_viewer(cx);
            }
            (Some(r), Some(DragDraw::Inspector)) => {
                r.notify_right(cx);
                r.notify_viewer(cx);
            }
            (_, None) => self.notify_viewer(cx),
        }
    }

    /// A crop is being moved or resized.
    pub(super) fn crop_dragging(&self) -> bool {
        matches!(
            self.gesture,
            Some(Gesture::Move { .. } | Gesture::Resize { .. })
        )
    }

    pub(super) fn on_up(&mut self, cx: &mut Context<Self>) {
        self.crop_entry.drag.end();
        let Some(g) = self.gesture.take() else { return };
        if let (Gesture::Brush, Some((_, _, w, _))) = (g, self.selected_rect()) {
            self.brush_up(w, cx);
        }
        if let (Gesture::Sample { anchor, to }, Some((_, _, w, h))) = (g, self.selected_rect()) {
            let click = is_click(((to.0 - anchor.0) * w, (to.1 - anchor.1) * h));
            self.dens_sample(anchor, to, click);
        }
        if let Gesture::Bend = g {
            self.bend_up();
        }
        if let Gesture::MoveMark { .. } = g {
            self.measure_target(cx);
        }
        if let Gesture::MovePoint { moved: true, .. } = g {
            self.point_moved();
        }
        if let (Gesture::Draw { anchor, to }, Some(i)) = (g, self.selected) {
            let c = self.drawn(anchor, to);
            let min = self.min_crop();
            if c.w >= min.0 && c.h >= min.1 {
                if let Some(n) = self.docs[i].add_view_crop(c) {
                    self.crop_sel = Some(n);
                    // A scan keeps the look the user gave it.
                    if self.docs[i].is_preview() {
                        self.auto_after_new_crop(cx);
                    }
                }
            } else if (c.w > 0.005 || c.h > 0.005) && self.docs[i].is_preview() {
                let (ppm, units) = self.crop_units(&self.docs[i], c);
                self.tell_here(t!(
                    "status-crop-too-small",
                    size = units.show(MIN_CROP_CM * 10.0, ppm),
                    unit = units.label()
                ));
            }
        }
        self.end_gesture(cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// A mouse wheel (line steps) or Cmd/Ctrl-scroll zooms about the pointer; a trackpad's
    /// two-finger scroll pans.
    fn on_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(20.));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let wheel = matches!(ev.delta, ScrollDelta::Lines(_));
        if wheel || ev.modifiers.platform || ev.modifiers.control {
            let anchor = self.local(ev.position);
            self.zoom_by((dy * 0.01).exp(), Some(anchor), cx);
        } else if self.view_zoom > 1.0 {
            self.pan_to((self.pan.0 + dx, self.pan.1 + dy), cx);
        }
    }

    /// Pans to `pan` (clamped). Only the viewer shows the pan, so only it draws again: the
    /// other regions are not built again on every pointer move of a drag.
    pub(super) fn pan_to(&mut self, pan: (f32, f32), cx: &mut Context<Self>) {
        self.pan = pan;
        self.end_crop_zoom(cx);
        self.clamp_pan();
        // `Workspace` asks for tiles as it draws, which it may not do for the viewer alone.
        self.ensure_tiles(cx);
        self.notify_viewer(cx);
    }

    /// Draws the viewer region again, not the others; for changes nothing else shows.
    pub(super) fn notify_viewer(&self, cx: &mut Context<Self>) {
        match &self.regions {
            Some(r) => r.notify_viewer(cx),
            None => cx.notify(),
        }
    }

    /// What the label of a crop (in film space) says: its number on a preview, and what it would
    /// scan at, in the orientation of the finished scan.
    fn crop_label_parts(
        &self,
        d: &Doc,
        c: Crop,
        n: Option<usize>,
    ) -> (Option<String>, batch::LabelParts) {
        let units = self.settings.units;
        let frame = match d.kind() {
            Kind::Preview { frame, .. } => *frame,
            Kind::Scan { .. } => return (None, scan_crop::crop_label_parts(d, c, units)),
        };
        let job = batch::plan_crop(
            frame,
            d.size_cm(),
            c,
            &self.scan_options(),
            &self.calibration(),
        );
        (n.map(|n| format!("#{}", n + 1)), job.label_parts(units))
    }

    // ---- drawing -------------------------------------------------------------------------

    /// The viewer region: the surround all across, with the picture laid out in it.
    pub(super) fn viewer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .flex()
            .size_full()
            .bg(p.surround)
            .child(match &self.library.survey {
                Some(s) => self.survey_view(s, cx),
                None => self.viewer_area(cx),
            })
    }

    fn viewer_area(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let bounds_cell = self.viewer_bounds.clone();
        let this = cx.entity().downgrade();
        let mut v = div()
            .id("viewer")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(p.surround)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        // The image and crops are laid out from these bounds, so lay out again.
                        if bounds_cell.get() != bounds {
                            bounds_cell.set(bounds);
                            let this = this.clone();
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |w, cx| {
                                    w.clamp_pan();
                                    cx.notify()
                                });
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        // In Scan, a running preview replaces the viewer's content until it is done, and so
        // does a batch job while its preview is shown: only the crop being scanned, fitted to
        // the viewer and turned as it comes out. Edit keeps showing the selected picture; the
        // job pill shows the progress.
        let selected_id = self.selected.map(|i| self.docs[i].id);
        if let Some(l) = self.live.as_ref().filter(|l| {
            self.mode() == super::Mode::Scan
                && (l.target == LiveTarget::Preview
                    || l.on_preview.is_none_or(|(doc, _)| Some(doc) == selected_id))
        }) {
            let (lw, lh) = l.view_size();
            let s = self.fit_scale(lw, lh);
            let (bw, bh) = self.viewer_size();
            let (w, h) = (lw * s, lh * s);
            let left = MARGIN + self.target_inset() + (bw - w) / 2.0;
            let area = (left, MARGIN + (bh - h) / 2.0, w, h);
            if let Some(view) = &self.live_view {
                view.update(cx, |view, cx| view.set_area(area, cx));
                v = v.child(view.clone().cached(super::live_view::LiveView::layout()));
            }
            if let LiveTarget::Job(job) = l.target {
                let name = self
                    .queue
                    .iter()
                    .find(|q| q.id == job)
                    .map(|q| q.name.clone())
                    .unwrap_or_else(|| t!("viewer-scan-job", job = job));
                v = v.child(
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
                        .child(t!("viewer-scanning", name = name)),
                );
            }
            return v;
        }
        let Some(i) = self.selected else {
            return v.child(self.empty_state(cx));
        };
        let d = &self.docs[i];
        let (iw, ih) = d.stale_view.map_or_else(|| display_size(d), |s| s.size);
        let (x, y, w, h) = self.image_rect(iw, ih);
        if let Some(img_src) = d.rendered.clone() {
            v = v.child(tid(
                "viewer-image",
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .child(img(ImageSource::Render(img_src)).size_full()),
            ));
        }
        // The crop view opened or closed, and the picture for it is on its way: the one before
        // stays as it was. The layers below are laid out for the new one.
        if let Some(stale) = d.stale_view {
            if let Some(c) = stale.crop {
                v = dim_outside(v, c, (x, y, w, h));
            }
            return self.viewer_input(v, cx);
        }
        if let Some(c) = d.clipping.clone() {
            for (on, mask) in [
                (self.settings.clip_shadows, c.shadows),
                (self.settings.clip_highlights, c.highlights),
            ] {
                if let (true, Some(mask)) = (on, mask) {
                    v = v.child(
                        div()
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .w(px(w))
                            .h(px(h))
                            .child(img(ImageSource::Render(mask)).size_full()),
                    );
                }
            }
        }
        v = self.dust_layer(v, d, (x, y, w, h));
        // Full-resolution tiles, with their own overlays, over the view's.
        v = self.tile_layer(v, (x, y, w, h));
        v = self.tile_bounds_layer(v, (x, y, w, h), cx);
        if let Some(preview) = self.setup_preview_of(d) {
            v = self.setup_preview_layer(v, preview, (x, y, w, h), cx);
        }
        v = self.focus_layer(v, d, (x, y, w, h), cx);
        let scan_mode = self.mode() == super::Mode::Scan;
        if d.is_preview() && scan_mode {
            v = self.detail_layer(v, d.id, d.orientation(), (x, y, w, h), cx);
        }
        v = self.grid_layer(v, d, (x, y, w, h));
        if let Some(split) = self.compare {
            if let Some(before) = d.before.clone() {
                v = v.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w * split))
                        .h(px(h))
                        .overflow_hidden()
                        // Where a reference does not reach, not the scan under it.
                        .when(self.before_kind_of(i) == BeforeKind::Reference, |d| {
                            d.bg(p.surround)
                        })
                        .child(
                            div()
                                .w(px(w))
                                .h(px(h))
                                .child(img(ImageSource::Render(before)).size_full()),
                        ),
                );
                v = self.before_tile_layer(v, (x, y, w, h), split);
            }
            let lx = x + w * split;
            let before_menu = self.before_menu(cx);
            let tag = |t: &str| {
                div()
                    .px_1p5()
                    .rounded(px(4.))
                    .bg(gpui_kit::black().opacity(0.6))
                    .text_role(TextRole::Caption, cx)
                    .text_color(gpui_kit::white())
                    .child(t.to_string())
            };
            v = v
                .child(
                    div()
                        .absolute()
                        .left(px(lx - 1.0))
                        .top(px(y))
                        .w(px(2.))
                        .h(px(h))
                        .bg(p.accent),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(lx - 9.0))
                        .top(px(y + h / 2.0 - 9.0))
                        .size(px(18.))
                        .rounded_full()
                        .bg(p.accent)
                        .cursor_ew_resize(),
                )
                .child({
                    // "After" is next to the line, or next to the menu where that goes over the
                    // line, and in the picture. The densitometer's card is at the left.
                    let left = (x + 8.0).max(self.dens_inset() + 8.0);
                    let room = (x + w - 8.0 - left).max(0.0);
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(y + 8.0))
                        .w(px(room))
                        .h_flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .min_w(px((lx - left).min(room - AFTER_W).max(0.0)))
                                .h_flex()
                                .child(before_menu),
                        )
                        .child(tag(&t!("viewer-after")))
                });
        }

        if d.is_preview() && !scan_mode {
            // Crops are a Scan task: Edit shows them only as thin lines, with no handles,
            // labels or tools (issue 720). The selected one, which the histogram measures, is
            // in the accent color.
            let accent = palette(cx).accent;
            for n in 0..d.crops().len() {
                if let Some(c) = self.view_crop(n) {
                    let light = if self.crop_sel == Some(n) {
                        accent
                    } else {
                        crop_ink().0
                    };
                    v = v.child(
                        div()
                            .absolute()
                            .left(px(x + c.x * w))
                            .top(px(y + c.y * h))
                            .w(px(c.w * w))
                            .h(px(c.h * h))
                            .border_1()
                            .border_color(crop_ink().1)
                            .child(div().size_full().border_1().border_color(light)),
                    );
                }
            }
            if self.view_zoom > 1.0 {
                v = v.cursor_grab();
            }
        } else if d.is_preview() || d.cropping() {
            let (light, dark) = crop_ink();
            let picked = self.picked_crops();
            let display = d.orientation();
            // A crop's label goes outside it, on one line, where it covers no other crop, handle
            // or "up" tab and stays in the viewer, so it hides nothing of the picture (issues
            // 718, 719). Where there is no room, the labels get shorter: `arrange_labels`.
            let shown = d.view_crops();
            let rect = |c: &Crop| (x + c.x * w, y + c.y * h, c.w * w, c.h * h);
            let texts: Vec<Vec<String>> = shown
                .iter()
                .enumerate()
                .map(|(n, c)| {
                    let selected = self.crop_sel == Some(n);
                    if !selected && !self.settings.show_crop_labels {
                        return Vec::new();
                    }
                    let (num, parts) = self.crop_label_parts(d, c.from_view(display), Some(n));
                    let r = rect(c);
                    label_texts(num, &parts, selected, small_on_screen(r.2, r.3))
                })
                .collect();
            let grown: Vec<Rect> = shown
                .iter()
                .map(|c| {
                    let (cx0, cy0, cw0, ch0) = rect(c);
                    let g = HANDLE / 2.0;
                    (cx0 - g, cy0 - g, cw0 + 2.0 * g, ch0 + 2.0 * g)
                })
                .collect();
            let mut fixed: Vec<Rect> = shown
                .iter()
                .map(|c| {
                    let (cx0, cy0, cw0, ch0) = rect(c);
                    let t = up_tab(c.relative_to(display).inverse().point((0.5, 0.0)), cw0, ch0);
                    (cx0 + t.0, cy0 + t.1, t.2, t.3)
                })
                .collect();
            if let Some(Gesture::Draw { anchor, to }) = self.gesture {
                let c = self.drawn(anchor, to);
                fixed.push(rect(&c));
            }
            // The selected crop's tool bar, under the crop or above it: no label there.
            let tools = d.is_preview();
            if let Some(c) = self.crop_sel.and_then(|n| shown.get(n)).filter(|_| tools) {
                let (cx0, cy0, cw0, ch0) = rect(c);
                let tx = cx0 + cw0 / 2.0 - 50.0;
                if cy0 + ch0 + 40.0 < f32::from(self.viewer_bounds.get().size.height) {
                    fixed.push((tx, cy0 + ch0 + 8.0, 100.0, 36.0));
                } else if cy0 - TOOLS_RISE >= 0.0 {
                    fixed.push((tx, cy0 - TOOLS_RISE, 100.0, 36.0));
                }
            }
            let (vw, vh) = self.viewer_size();
            let view = (0.0, 0.0, vw + 2.0 * MARGIN, vh + 2.0 * MARGIN);
            fixed.extend(self.dens_card_rect());
            let rects: Vec<Rect> = shown.iter().map(rect).collect();
            let labels = arrange_labels(&texts, self.crop_sel, &rects, &grown, &fixed, view);
            // `c` is the crop as shown, with the orientation of its scan.
            let draw = |c: Crop, idx: Option<usize>, cx: &mut Context<Self>| {
                let selected = idx.is_some() && idx == self.crop_sel;
                let pick = idx.filter(|n| picked.contains(n));
                let (cxp, cyp, cw, ch) = (x + c.x * w, y + c.y * h, c.w * w, c.h * h);
                let mut b = div()
                    .absolute()
                    .left(px(cxp))
                    .top(px(cyp))
                    .w(px(cw))
                    .h(px(ch))
                    // Two-tone line: light on the crop's edge, dark just outside it.
                    .child(
                        div()
                            .absolute()
                            .left(px(-1.))
                            .top(px(-1.))
                            .w(px(cw + 2.0))
                            .h(px(ch + 2.0))
                            .border_1()
                            .border_color(dark),
                    )
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .border_color(light)
                            .map(|b| if selected { b.border_2() } else { b.border_1() }),
                    );
                // A crop picked for Scan (issue 787) gets a check in its bottom left corner,
                // clear of the label at the top.
                if let Some(n) = pick {
                    b = b.child(tid(
                        format_args!("crop-pick-{n}"),
                        div()
                            .absolute()
                            .left(px(4.))
                            .bottom(px(4.))
                            .size(px(18.))
                            .rounded_full()
                            .bg(p.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::Check).xsmall().text_color(p.accent_fg)),
                    ));
                }
                let label_w = (cw - 30.0 - GRAB).max(18.0);
                let small = small_on_screen(cw, ch) && idx.is_some();
                let (text, side) = idx
                    .and_then(|n| labels.get(n).cloned())
                    .unwrap_or((String::new(), LabelSide::Inside));
                let label = if side != LabelSide::Inside {
                    text
                } else if small {
                    // Inside a small crop there is room for its number at most, clear of the
                    // button that removes it.
                    let num = idx.map(|n| format!("#{}", n + 1));
                    let labeled = self.settings.show_crop_labels || selected;
                    num.filter(|t| labeled && label_width(t) <= cw - 30.0 - GRAB)
                        .unwrap_or_default()
                } else if self.settings.show_crop_labels || selected || idx.is_none() {
                    // The pixel count only on the selected crop, or the one being drawn.
                    let (num, mut parts) = self.crop_label_parts(d, c.from_view(display), idx);
                    if !selected && idx.is_some() {
                        parts.pixels = None;
                    }
                    fit_label(num.as_deref(), &parts.all(), label_w)
                } else {
                    String::new()
                };
                // An "up" tab on the edge that will be the top of the scan.
                let (tx, ty, tw, th) =
                    up_tab(c.relative_to(display).inverse().point((0.5, 0.0)), cw, ch);
                b = b.child(
                    div()
                        .absolute()
                        .left(px(tx))
                        .top(px(ty))
                        .w(px(tw))
                        .h(px(th))
                        .rounded(px(2.))
                        .bg(light)
                        .border_1()
                        .border_color(dark),
                );
                if c.skew != 0.0 {
                    b = b.child(skew_outline(c.skew, selected));
                }
                let has_label = !label.is_empty();
                if has_label {
                    b = b.child(
                        div()
                            .absolute()
                            .map(|l| match side {
                                LabelSide::Above => l.top(px(-SMALL_LABEL_RISE)).left(px(-1.)),
                                LabelSide::Below => l.top(px(ch + LABEL_DROP)).left(px(-1.)),
                                LabelSide::Left => l.top(px(-1.)).right(px(cw + HANDLE)),
                                LabelSide::Right => l.top(px(-1.)).left(px(cw + HANDLE)),
                                LabelSide::Inside if small => l.top(px(3.)).left(px(3.)),
                                LabelSide::Inside => l.top(px(3.)).left(px(3.)).max_w(px(label_w)),
                            })
                            .overflow_hidden()
                            .px_1()
                            .rounded(px(3.))
                            .bg(if selected { light } else { dark })
                            .text_role(TextRole::Caption, cx)
                            .text_color(if selected { dark } else { light })
                            .whitespace_nowrap()
                            .child(label),
                    );
                }
                if let Some(n) = idx {
                    b = b.child(
                        div()
                            .id(("crop-x", n))
                            .absolute()
                            .top(px(2.))
                            // Clear of the corner handle.
                            .right(px(GRAB + 2.0))
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(16.))
                                    .rounded(px(3.))
                                    .bg(dark)
                                    .border_1()
                                    .border_color(light)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::X).xsmall().text_color(light)),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.remove_crop(n, cx);
                                }),
                            ),
                    );
                }
                // A scan turns with the tools of the viewer's bar.
                if let (true, Some(n)) = (selected && tools, idx) {
                    // Outside the crop, so it covers none of the picture (issue 719): under it,
                    // else above it (over the label when that is above), else inside its
                    // bottom edge. Other crops' labels keep clear of it.
                    let below = cyp + ch + 40.0 < f32::from(self.viewer_bounds.get().size.height);
                    let rise = TOOLS_RISE
                        + if side == LabelSide::Above && has_label {
                            SMALL_LABEL_RISE
                        } else {
                            0.0
                        };
                    let above = cyp - rise >= 0.0;
                    b = b.child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .w(px(cw))
                            .top(px(if below {
                                ch + 8.0
                            } else if above {
                                -rise
                            } else {
                                ch - 36.0
                            }))
                            .h_flex()
                            .justify_center()
                            .child(tid(
                                "crop-tools",
                                div()
                                    .id(("crop-tools", n))
                                    .h_flex()
                                    .gap_0p5()
                                    .p(px(3.))
                                    .rounded(px(8.))
                                    .bg(p.panel.opacity(0.94))
                                    .border_1()
                                    .border_color(p.border)
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .child(tid(
                                        "crop-rotate-left",
                                        tool_button(
                                            ("crop-rotate-left", n),
                                            IconName::RotateCcw,
                                            shortcuts::with_hint(
                                                &t!("viewer-crop-rotate-left"),
                                                "RotateLeft",
                                                cx,
                                            ),
                                        )
                                        .xsmall()
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.orient(-1, false, cx)
                                            }),
                                        ),
                                    ))
                                    .child(tid(
                                        "crop-rotate-right",
                                        tool_button(
                                            ("crop-rotate-right", n),
                                            IconName::RotateCw,
                                            shortcuts::with_hint(
                                                &t!("viewer-crop-rotate-right"),
                                                "RotateRight",
                                                cx,
                                            ),
                                        )
                                        .xsmall()
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.orient(1, false, cx)),
                                        ),
                                    ))
                                    .child(tid(
                                        "crop-flip",
                                        tool_button(
                                            ("crop-flip", n),
                                            IconName::FlipHorizontal2,
                                            shortcuts::with_hint(
                                                &t!("viewer-crop-flip"),
                                                "FlipHorizontal",
                                                cx,
                                            ),
                                        )
                                        .xsmall()
                                        .toggle_on(
                                            c.relative_to(display).mirror,
                                            IconName::FlipHorizontal2,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.orient(0, true, cx)),
                                        ),
                                    )),
                            )),
                    );
                }
                if selected {
                    for (name, hx, hy) in HANDLES {
                        let handle = div()
                            .absolute()
                            .left(px(hx * cw - HANDLE / 2.0))
                            .top(px(hy * ch - HANDLE / 2.0))
                            .size(px(HANDLE))
                            .bg(light)
                            .border_1()
                            .border_color(dark);
                        let handle = match name {
                            "n" | "s" => handle.cursor_ns_resize(),
                            "w" | "e" => handle.cursor_ew_resize(),
                            "nw" | "se" => handle.cursor_nwse_resize(),
                            _ => handle.cursor_nesw_resize(),
                        };
                        b = b.child(tid(format_args!("crop-handle-{name}"), handle));
                    }
                }
                b
            };
            if d.cropping() {
                // What the crop leaves out is dimmed.
                let c = match self.gesture {
                    Some(Gesture::Draw { anchor, to }) => Some(self.drawn(anchor, to)),
                    _ => shown.first().copied(),
                };
                if let Some(c) = c {
                    v = dim_outside(v, c, (x, y, w, h));
                }
            }
            let mut overlays = Vec::new();
            // A new crop takes the place of a scan's old one.
            let replacing = d.cropping() && matches!(self.gesture, Some(Gesture::Draw { .. }));
            for (n, c) in shown.into_iter().enumerate().filter(|_| !replacing) {
                overlays.push(draw(c, Some(n), cx));
            }
            if let Some(Gesture::Draw { anchor, to }) = self.gesture {
                let c = Crop {
                    orient: d.output_orientation(),
                    ..self.drawn(anchor, to)
                };
                overlays.push(draw(c, None, cx));
            }
            v = v.children(overlays).cursor_crosshair();
        } else if self.view_zoom > 1.0 {
            v = v.cursor_grab();
        }
        v = v.children(self.densitometer_overlays((x, y, w, h), cx));
        v = v.children(self.target_overlays((x, y, w, h), cx));
        if self.dens.on || self.neg_ui.picking || self.tone_picking() {
            v = v.cursor_crosshair();
        }
        // The curve moves up and down here, which is not what a picker does.
        if self.bending() {
            v = v.cursor_ns_resize();
        }
        v = v
            .children(self.preview_resolution_hint(cx))
            .children(self.navigator(cx));
        if self.stroking() {
            v = self.brush_layer(v, (x, y, w, h), cx).cursor_crosshair();
        }
        if d.rendering && d.rendered.is_none() {
            v = v.child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(self.dens_inset() + 12.))
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("viewer-rendering")),
            );
        }
        if d.slow && d.sharpens() {
            v = v.child(self.loading_badge(cx));
        }
        if let (true, super::PixelLoad::Failed(e)) = (d.quick, &d.pixels) {
            v = v.child(self.failed_badge(d.id, e, cx));
        }
        self.viewer_input(v, cx)
    }

    /// The spinner at the top left while the stored preview shows and the full picture loads.
    fn loading_badge(&self, cx: &App) -> impl IntoElement + use<> {
        let spin = match self.load_spinner.clone().filter(|_| !cx.reduce_motion()) {
            Some(s) => s.cached(BusySpinner::layout()).into_any_element(),
            None => icon(IconName::LoaderCircle)
                .small()
                .text_color(gpui_kit::white())
                .into_any_element(),
        };
        tid(
            "viewer-loading",
            div()
                .id("viewer-loading")
                .absolute()
                .top(px(12.))
                .left(px(self.dens_inset() + 12.))
                .p_1p5()
                .rounded_full()
                .bg(gpui_kit::black().opacity(0.6))
                // A cached view has no size of its own.
                .child(div().size_3p5().child(spin))
                .tooltip(|window, cx| Tooltip::new(t!("viewer-loading-full")).build(window, cx)),
        )
    }

    /// The warning in the spinner's place when the full scan cannot be read: the small preview is
    /// all there is. A click reads it again.
    fn failed_badge(
        &self,
        id: u64,
        error: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tip = SharedString::from(t!("viewer-loading-failed", error = error));
        tid(
            "viewer-loading-failed",
            div()
                .absolute()
                .top(px(12.))
                .left(px(self.dens_inset() + 12.))
                // A press is for the button, not for the tool on the picture behind it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    button(
                        "viewer-loading-failed",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .icon(icon(IconName::TriangleAlert))
                    .label(t!("viewer-loading-retry"))
                    .tooltip(tip)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.docs.iter().position(|d| d.id == id) {
                            this.retry_pixels(i, cx);
                        }
                    })),
                ),
        )
    }

    /// The viewer's pointer gestures, its bar and its histogram, over the picture's layers `v`.
    fn viewer_input(&self, mut v: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        v = v
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| this.on_down(ev, cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| this.on_down(ev, cx)),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.on_move(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.on_up(cx)),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.on_up(cx)),
            )
            // Releasing outside the viewer still finishes the gesture (a new crop is clamped).
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.on_up(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Middle,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.on_up(cx)),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.on_scroll(ev, cx)))
            // Trackpad pinch zooms about the pinch.
            .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                let anchor = this.local(ev.position);
                this.zoom_by((1.0 + ev.delta).max(0.1), Some(anchor), cx);
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered
                    && (this.dens.hover.take().is_some() || this.dust_ui.hover.take().is_some())
                {
                    cx.notify();
                }
            }));
        v.child(self.view_controls(cx)).when_some(
            // With the adjustments panel open the histogram lives at its top instead.
            self.histogram_floats()
                .then(|| self.histogram_data())
                .flatten(),
            |v, hist| {
                v.child(
                    div()
                        .absolute()
                        .right(px(12.) + self.side_reach())
                        .top(px(12.))
                        .w(px(216.))
                        .child(tid(
                            "histogram-float",
                            div().child(self.histogram_view(hist, cx)),
                        )),
                )
            },
        )
    }

    /// The histogram is over the picture, not in the closed inspector.
    pub(super) fn histogram_floats(&self) -> bool {
        self.settings.show_histogram && !self.settings.show_right
    }

    /// Fit and 100%, next to the zoom steps. 100% is off when it would be smaller than the fit,
    /// which is as far out as the viewer zooms.
    fn zoom_presets(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let has_doc = self.selected.is_some();
        let fitted = has_doc && self.view_zoom == 1.0;
        let actual = self.zoom_percent().is_some_and(|z| (z - 100.0).abs() < 0.5);
        let reachable = actual || self.actual_zoom().is_some_and(|z| z >= 1.0);
        let fit_tip = shortcuts::with_hint(&t!("viewer-zoom-fit-tip"), "ZoomFit", cx);
        let actual_tip = shortcuts::with_hint(&t!("viewer-zoom-actual-tip"), "ZoomActual", cx);
        segmented(cx)
            .ml_1()
            .child(
                segment(
                    "zoom-fit",
                    &t!("viewer-zoom-fit"),
                    None,
                    fitted,
                    !has_doc,
                    cx,
                )
                .tooltip(move |window, cx| Tooltip::new(fit_tip.clone()).build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.zoom_fit(cx))),
            )
            .child(
                segment(
                    "zoom-actual",
                    &t!("viewer-zoom-actual"),
                    None,
                    actual,
                    !reachable,
                    cx,
                )
                .tooltip(move |window, cx| Tooltip::new(actual_tip.clone()).build(window, cx))
                .when(reachable, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.zoom_actual(cx)))
                }),
            )
    }

    /// The docked bar of view tools at the bottom left of the viewer: zoom, rotate, flip,
    /// before/after and clipping. The tools used less are in its More menu ([`super::view_more`]).
    /// While a scan is cropped, the crop's tools are there instead ([`super::scan_crop`]).
    fn view_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let pct = self
            .zoom_percent()
            .map(|z| format!("{z:.0}%"))
            .unwrap_or_default();
        // A preview turns on screen only (its crops keep their own turn); a scan stores it.
        let has_doc = self.selected.is_some();
        let [left_tip, right_tip, flip_tip] = if self.is_preview_selected() {
            [
                t!("viewer-preview-rotate-left"),
                t!("viewer-preview-rotate-right"),
                t!("viewer-preview-flip"),
            ]
        } else {
            [
                t!("viewer-image-rotate-left"),
                t!("viewer-image-rotate-right"),
                t!("viewer-image-flip"),
            ]
        };
        let bar = docked_bar("view-controls", cx)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(tid(
                "zoom-out",
                tool_button(
                    "zoom-out",
                    IconName::ZoomOut,
                    shortcuts::with_hint(&t!("viewer-zoom-out"), "ZoomOut", cx),
                )
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.0 / 2f32.sqrt(), None, cx))),
            ))
            .child(
                div()
                    .w(px(44.))
                    .text_center()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .child(pct),
            )
            .child(tid(
                "zoom-in",
                tool_button(
                    "zoom-in",
                    IconName::ZoomIn,
                    t!(
                        "viewer-zoom-in",
                        key = shortcuts::shortcut_hint("ZoomIn", cx),
                        modifier = shortcuts::MOD_NAME
                    ),
                )
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(2f32.sqrt(), None, cx))),
            ))
            .child(self.zoom_presets(cx))
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(p.border));
        if self.cropping() {
            return bar.child(self.crop_tools(cx));
        }
        let crop = (self.mode() == super::Mode::Edit).then(|| self.crop_button(cx));
        bar.children(crop)
            .child(tid(
                "view-rotate-left",
                tool_button("view-rotate-left", IconName::RotateCcw, left_tip)
                    .xsmall()
                    .disabled(!has_doc)
                    .on_click(cx.listener(|this, _, _, cx| this.orient_doc(-1, false, cx))),
            ))
            .child(tid(
                "view-rotate-right",
                tool_button("view-rotate-right", IconName::RotateCw, right_tip)
                    .xsmall()
                    .disabled(!has_doc)
                    .on_click(cx.listener(|this, _, _, cx| this.orient_doc(1, false, cx))),
            ))
            .child(tid(
                "view-flip",
                tool_button("view-flip", IconName::FlipHorizontal2, flip_tip)
                    .xsmall()
                    .disabled(!has_doc)
                    .on_click(cx.listener(|this, _, _, cx| this.orient_doc(0, true, cx))),
            ))
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(p.border))
            .child(tid(
                "compare",
                tool_button("compare", IconName::Columns2, t!("viewer-compare"))
                    .xsmall()
                    .toggle_on(self.compare.is_some(), IconName::Columns2, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_compare(cx))),
            ))
            .child(tid(
                "clip-lo",
                tool_button(
                    "clip-lo",
                    IconName::ArrowDownToLine,
                    t!("viewer-clip-shadows"),
                )
                .xsmall()
                .toggle_on(self.settings.clip_shadows, IconName::ArrowDownToLine, cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_clipping(Some(false), cx))),
            ))
            .child(tid(
                "clip-hi",
                tool_button(
                    "clip-hi",
                    IconName::ArrowUpToLine,
                    t!("viewer-clip-highlights"),
                )
                .xsmall()
                .toggle_on(self.settings.clip_highlights, IconName::ArrowUpToLine, cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_clipping(Some(true), cx))),
            ))
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(p.border))
            .child(self.view_more(cx))
            .children(self.strip_switch(cx))
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.mode() == super::Mode::Edit {
            return self.edit_empty_state(cx).into_any_element();
        }
        let p = palette(cx);
        let (mark, title, hint) = match (&self.connected, self.busy, &self.detected) {
            (None, _, _) => (
                self.lost.is_some().then_some(Status::Warn),
                t!("viewer-no-scanner"),
                t!("viewer-no-scanner-hint"),
            ),
            (Some(_), true, _) => (None, t!("viewer-working"), self.status.clone()),
            (Some(_), false, Some(d)) if !d.found => (
                Some(Status::Warn),
                d.text.clone(),
                t!("viewer-no-holder-hint"),
            ),
            (Some((n, _)), false, _) => (
                Some(Status::Ok),
                t!("viewer-ready", scanner = n.clone()),
                t!("viewer-ready-hint", frame = self.frame.name),
            ),
        };
        let mut buttons = div().h_flex().gap_2().pt_2();
        if self.connected.is_none() {
            // While a lost scanner is waited for, Reconnect in the toolbar is the way on: no
            // Use simulator to click by mistake (issue 739).
            buttons = buttons
                .when(self.lost.is_none(), |b| {
                    b.child(self.simulator_button(
                        "empty-sim",
                        ButtonKind::Primary,
                        t!("toolbar-use-simulator"),
                        false,
                        cx,
                    ))
                })
                .child(tid(
                    "empty-find",
                    button("empty-find", ButtonKind::Secondary, ButtonSize::Small, cx)
                        .icon(icon(IconName::ScanSearch))
                        .label(t!("toolbar-find-scanners"))
                        .on_click(cx.listener(|this, _, _, cx| this.find_scanners(cx))),
                ));
        } else if !self.busy {
            buttons = buttons.child(tid(
                "empty-preview",
                button("empty-preview", ButtonKind::Primary, ButtonSize::Small, cx)
                    .icon(icon(IconName::Eye))
                    .label(t!("action-preview"))
                    .on_click(cx.listener(|this, _, _, cx| this.start_preview(cx))),
            ));
            if self.detects_holder() && self.detected.as_ref().is_some_and(|d| !d.found) {
                buttons = buttons.child(tid(
                    "empty-manual",
                    button("empty-manual", ButtonKind::Secondary, ButtonSize::Small, cx)
                        .label(t!(
                            "viewer-preview-without-detection",
                            frame = self.frame.name
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_auto_detect(cx);
                            this.start_preview(cx);
                        })),
                ));
            }
        }
        buttons = buttons.child(tid(
            "empty-open",
            button("empty-open", ButtonKind::Ghost, ButtonSize::Small, cx)
                .icon(icon(IconName::FolderOpen))
                .label(t!("viewer-open"))
                .on_click(cx.listener(|this, _, _, cx| this.open_files(cx))),
        ));
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .v_flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(460.))
                    .child(
                        icon(IconName::Aperture)
                            .size(px(40.))
                            .text_color(p.muted.opacity(0.6)),
                    )
                    .child(
                        div()
                            .pt_2()
                            .h_flex()
                            .gap_2()
                            .text_role(TextRole::Title, cx)
                            .text_color(p.fg)
                            .children(
                                mark.map(|m| {
                                    icon(m.icon()).flex_shrink_0().text_color(m.color(&p))
                                }),
                            )
                            .child(div().min_w_0().child(title)),
                    )
                    .child(
                        div()
                            .text_role(TextRole::Body, cx)
                            .text_center()
                            .text_color(p.muted)
                            .child(hint),
                    )
                    .child(buttons),
            )
            .into_any_element()
    }

    /// Edit with no picture open: Edit is for files, so it points to the Library and Open, not
    /// to a scanner.
    fn edit_empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let buttons = div()
            .h_flex()
            .gap_2()
            .pt_2()
            .child(tid(
                "empty-library",
                button("empty-library", ButtonKind::Primary, ButtonSize::Small, cx)
                    .icon(icon(IconName::LibraryBig))
                    .label(t!("viewer-go-to-library"))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_mode(super::Mode::Library, cx)),
                    ),
            ))
            .child(tid(
                "empty-open",
                button("empty-open", ButtonKind::Secondary, ButtonSize::Small, cx)
                    .icon(icon(IconName::FolderOpen))
                    .label(t!("viewer-open"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_files(cx))),
            ));
        tid(
            "edit-empty",
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .v_flex()
                        .items_center()
                        .gap_1()
                        .max_w(px(460.))
                        .child(
                            icon(IconName::Image)
                                .size(px(40.))
                                .text_color(p.muted.opacity(0.6)),
                        )
                        .child(
                            div()
                                .pt_2()
                                .text_role(TextRole::Title, cx)
                                .text_color(p.fg)
                                .child(t!("viewer-no-picture")),
                        )
                        .child(
                            div()
                                .text_role(TextRole::Body, cx)
                                .text_center()
                                .text_color(p.muted)
                                .child(t!("viewer-no-picture-hint")),
                        )
                        .child(buttons)
                        .children(self.recent_rows(cx)),
                ),
        )
    }
}

impl Workspace {
    /// The "Before" label of before/after with the choice of what it shows.
    fn before_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let shown = self.selected.map(|i| self.before_kind_of(i));
        let mut kinds = vec![
            ("before-saved", t!("viewer-before-saved"), BeforeKind::Saved),
            (
                "before-defaults",
                t!("viewer-before-defaults"),
                BeforeKind::Defaults,
            ),
        ];
        if (self.selected).is_some_and(|i| self.docs[i].reference.is_some()) {
            kinds.push((
                "before-reference",
                t!("viewer-before-reference"),
                BeforeKind::Reference,
            ));
        }
        let mut seg = segmented(cx).w(px(75. * kinds.len() as f32));
        for (id, label, kind) in kinds {
            seg = seg.child(
                segment(id, &label, None, shown == Some(kind), false, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_before_kind(kind, cx))),
            );
        }
        div()
            .h_flex()
            .gap_1p5()
            .items_center()
            .p_1()
            .rounded(px(8.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .child(t!("viewer-before")),
            )
            .child(seg)
    }

    /// Under the histogram: the two corner buttons that warn of clipping and toggle each overlay,
    /// as in Lightroom, or what the raw data is.
    fn clipping_row(&self, hist: &Histogram, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let raw = self.hist_source == HistSource::Raw;
        let corner = |id: &'static str,
                      label: String,
                      clipped: bool,
                      on: bool,
                      highlights: bool,
                      cx: &mut Context<Self>| {
            tid(
                id,
                div()
                    .id(id)
                    .h_flex()
                    .gap_1()
                    .px_1()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_color(if clipped { p.warn } else { p.muted })
                    .when(on, |d| {
                        d.bg(if highlights {
                            rgba(0xff30304d)
                        } else {
                            rgba(0x2070ff4d)
                        })
                        .text_color(p.fg)
                    })
                    .hover(|d| d.bg(p.hover))
                    // On a narrow card the row wraps, and Highlights stays at the right.
                    .when(highlights, |d| d.ml_auto())
                    // The triangle only when that end clips, so it means something (issue 745).
                    .when(clipped, |d| d.child(icon(IconName::TriangleAlert).xsmall()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_clipping(Some(highlights), cx)
                    })),
            )
        };
        let (lo, hi) = hist.clipped();
        let (share_lo, share_hi) = (clip_share(&lo), clip_share(&hi));
        let (clip_lo, clip_hi) = (share_lo.is_some(), share_hi.is_some());
        div()
            .h_flex()
            .flex_wrap()
            .gap_x_2()
            .gap_y_0p5()
            .justify_between()
            .text_role(TextRole::Caption, cx)
            .numeric()
            .when(raw, |d| {
                d.child(tid(
                    "hist-raw-note",
                    div()
                        .text_color(if clip_hi { p.warn } else { p.muted })
                        .child(if clip_hi {
                            t!("viewer-hist-linear-saturated")
                        } else {
                            t!("viewer-hist-linear")
                        }),
                ))
            })
            .when(!raw, |d| {
                d.child(corner(
                    "hist-lo",
                    if let Some(share) = share_lo {
                        t!("viewer-hist-shadows-clipped", percent = clip_percent(share))
                    } else {
                        t!("viewer-hist-shadows")
                    },
                    clip_lo,
                    self.settings.clip_shadows,
                    false,
                    cx,
                ))
                .child(corner(
                    "hist-hi",
                    if let Some(share) = share_hi {
                        t!(
                            "viewer-hist-highlights-clipped",
                            percent = clip_percent(share)
                        )
                    } else {
                        t!("viewer-hist-highlights")
                    },
                    clip_hi,
                    self.settings.clip_highlights,
                    true,
                    cx,
                ))
            })
    }

    /// The histogram as a strip in Edit: the bars and the clipping values. A click on the bars
    /// opens the full one.
    pub(super) fn histogram_slim(
        &self,
        (hist, _): &(std::sync::Arc<Histogram>, String),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let bars = tid(
            "histogram-slim",
            div()
                .id("histogram-slim")
                .role(Role::Button)
                .aria_label(t!("section-histogram"))
                .aria_description(t!("viewer-hist-open"))
                .tab_index(0)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .w_full()
                .h(px(26.))
                .rounded(px(3.))
                .overflow_hidden()
                .border_1()
                .border_color(transparent_black())
                .focus_visible(|s| s.border_color(palette(cx).fg))
                .cursor_pointer()
                .hover(|d| d.bg(palette(cx).hover))
                .child(histogram_plot(hist.clone(), cx).size_full())
                .tooltip(|window, cx| Tooltip::new(t!("viewer-hist-open")).build(window, cx))
                .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                    this.clicked_elsewhere(e, window, cx);
                    this.toggle_section("Histogram", cx)
                })),
        );
        div()
            .v_flex()
            .h(px(HISTOGRAM_SLIM_H))
            .justify_between()
            .child(bars)
            .child(self.clipping_row(hist, cx))
    }

    /// The full RGB histogram, with the choice of the output or the raw data.
    pub(super) fn histogram_view(
        &self,
        (hist, scope): (std::sync::Arc<Histogram>, String),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let clipping = self.clipping_row(&hist, cx);
        let mut source_chips = segmented(cx).w(px(112.));
        for (id, label, source) in [
            ("hist-output", t!("viewer-hist-output"), HistSource::Output),
            ("hist-raw", t!("viewer-hist-raw"), HistSource::Raw),
        ] {
            source_chips = source_chips.child(
                segment(id, &label, None, self.hist_source == source, false, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_hist_source(source, cx))),
            );
        }
        div()
            .id("histogram")
            .v_flex()
            .gap_1()
            .p_1p5()
            .rounded(px(8.))
            .bg(p.panel.opacity(0.9))
            .border_1()
            .border_color(p.border)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(scope),
                    )
                    .child(source_chips),
            )
            .child(histogram_plot(hist, cx).w_full().h(px(72.)))
            .child(clipping)
    }
}

/// The histogram's bars alone, at the size the caller gives it: the card and the one-line strip
/// of the folded section (issue 712) both draw it.
pub(super) fn histogram_plot(hist: std::sync::Arc<Histogram>, cx: &App) -> Canvas<()> {
    // Gray documents have one luminance channel, drawn in the theme's text color so it
    // shows on light and dark cards (issue 746).
    let gray_fill: Hsla = palette(cx).fg.opacity(0.55);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let colors: &[Hsla] = if hist.gray {
                &[gray_fill]
            } else {
                &[
                    rgba(0xff5a5a8c).into(),
                    rgba(0x5adc6e8c).into(),
                    rgba(0x5a8cff8c).into(),
                ]
            };
            // Scale by the interior so a spike at either end doesn't flatten the rest.
            let peak = hist
                .channels
                .iter()
                .flat_map(|c| c[1..BINS - 1].iter())
                .copied()
                .max()
                .unwrap_or(1)
                .max(1) as f32;
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let bw = w / BINS as f32;
            for (bins, color) in hist.channels.iter().zip(colors) {
                for (b, &n) in bins.iter().enumerate() {
                    let bh = (n as f32 / peak).min(1.0).sqrt() * h;
                    if bh < 0.5 {
                        continue;
                    }
                    let origin = point(
                        bounds.origin.x + px(b as f32 * bw),
                        bounds.origin.y + px(h - bh),
                    );
                    window.paint_quad(fill(
                        Bounds::new(origin, size(px(bw.max(1.0)), px(bh))),
                        *color,
                    ));
                }
            }
        },
    )
}

/// The share of pixels clipped at one end, the largest of the channels, when it is enough to warn
/// about: more than 0.5 %.
fn clip_share(per_channel: &[f32]) -> Option<f32> {
    let most = per_channel.iter().copied().fold(0.0_f32, f32::max);
    (most > 0.005).then_some(most)
}

/// A clipped share as a percent with one decimal, for the histogram corner.
fn clip_percent(share: f32) -> String {
    crate::i18n::decimal(f64::from(share) * 100.0, 1)
}

/// The room for the "After" tag at the picture's right edge, points.
const AFTER_W: f32 = 48.;

/// The height of the histogram strip in Edit: the bars and the line under them.
const HISTOGRAM_SLIM_H: f32 = 44.;

/// Average advance of the small label font, in points, measured at about 5.1 and kept generous so a chosen
/// label never clips.
const LABEL_CHAR_W: f32 = 5.6;
/// A crop narrower or lower than this on screen, points, is small: its label is only its number,
/// outside it.
const SMALL_CROP: (f32, f32) = (120.0, 60.0);
/// How far a small crop's label sits above its top edge, points: its height and a gap past the
/// handles.
const SMALL_LABEL_RISE: f32 = 22.0;
/// How far under a crop's bottom edge a label sits, points: past the handles.
const LABEL_DROP: f32 = HANDLE / 2.0 + 2.0;
/// How far above a crop's top edge the selected crop's tool bar sits when there is no room
/// under it, points: its height and a gap.
const TOOLS_RISE: f32 = 44.0;

/// Where a crop's label goes: inside its top-left corner, above its top edge, under its bottom
/// edge, or beside it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LabelSide {
    Inside,
    Above,
    Below,
    Left,
    Right,
}

type Rect = (f32, f32, f32, f32);

/// A crop's outside label, for [`label_sides`]: the crop on screen, its label's width, and
/// whether the crop is small (only its number, lined up with the other small crops).
struct SmallLabel {
    crop: Rect,
    w: f32,
    small: bool,
}

/// The width of a label with this text, in points.
fn label_width(text: &str) -> f32 {
    text.chars().count() as f32 * LABEL_CHAR_W + LABEL_PAD
}

/// The texts that a crop's label can have outside the crop, from the longest to only its number.
/// The selected crop's says the pixel count too, and a small crop's is only its number until it is
/// selected.
fn label_texts(
    num: Option<String>,
    parts: &batch::LabelParts,
    selected: bool,
    small: bool,
) -> Vec<String> {
    let short = batch::LabelParts {
        pixels: None,
        ..parts.clone()
    };
    let mut lists = Vec::new();
    if selected {
        lists.push(parts.all());
    }
    if selected || !small || num.is_none() {
        lists.push(short.all());
        lists.push(vec![parts.size.clone()]);
    }
    if num.is_some() {
        lists.push(Vec::new());
    }
    let mut texts: Vec<String> = lists
        .iter()
        .map(|l| fit_label(num.as_deref(), l, f32::MAX))
        .collect();
    texts.dedup();
    texts
}

/// Each crop's label and its side: the longest `texts` with which every label has a place outside
/// its crop, or the ones with which most have. The crops that are not selected have labels of one
/// kind, and they get shorter before the label of the `selected` one does. `rects` are the crops
/// on screen; for the rest see [`label_sides`].
fn arrange_labels(
    texts: &[Vec<String>],
    selected: Option<usize>,
    rects: &[Rect],
    crops: &[Rect],
    fixed: &[Rect],
    view: Rect,
) -> Vec<(String, LabelSide)> {
    // How many kinds of label the selected crop has, and the others.
    let kinds = |own: bool| {
        let of = texts.iter().enumerate();
        of.filter(|(n, _)| (Some(*n) == selected) == own)
            .map(|(_, t)| t.len())
            .max()
            .unwrap_or(0)
            .max(1)
    };
    let mut best: Option<(usize, Vec<(String, LabelSide)>)> = None;
    for own in 0..kinds(true) {
        for other in 0..kinds(false) {
            let chosen: Vec<String> = texts
                .iter()
                .enumerate()
                .map(|(n, t)| {
                    let kind = if Some(n) == selected { own } else { other };
                    t.get(kind).or(t.last()).cloned().unwrap_or_default()
                })
                .collect();
            let labels: Vec<Option<SmallLabel>> = chosen
                .iter()
                .zip(rects)
                .map(|(text, &crop)| {
                    (!text.is_empty()).then(|| SmallLabel {
                        crop,
                        w: label_width(text),
                        small: small_on_screen(crop.2, crop.3),
                    })
                })
                .collect();
            let sides = label_sides(&labels, crops, fixed, view);
            let inside = labels
                .iter()
                .zip(&sides)
                .filter(|(l, s)| l.is_some() && **s == LabelSide::Inside)
                .count();
            if best.as_ref().is_none_or(|(least, _)| inside < *least) {
                best = Some((inside, chosen.into_iter().zip(sides).collect()));
            }
            if inside == 0 {
                return best.map(|b| b.1).unwrap_or_default();
            }
        }
    }
    best.map(|b| b.1).unwrap_or_default()
}

/// The place a label of width `lw` takes on `side` of the crop `me`, where it draws; the crop
/// itself for Inside.
fn label_spot(me: Rect, lw: f32, side: LabelSide) -> Rect {
    let (x, y, w, h) = me;
    let lh = SMALL_LABEL_RISE;
    match side {
        LabelSide::Above => (x, y - lh, lw, lh),
        LabelSide::Below => (x, y + h + LABEL_DROP, lw, lh),
        LabelSide::Left => (x - lw - HANDLE, y, lw, lh),
        LabelSide::Right => (x + w + HANDLE, y, lw, lh),
        LabelSide::Inside => me,
    }
}

/// Where a crop's label of width `lw` goes: above the crop, else under it (when `below`), else
/// left of it, else right of it, wherever it stays in `view` and covers none of the `obstacles`;
/// inside when none does.
fn small_label_side(me: Rect, lw: f32, obstacles: &[Rect], view: Rect, below: bool) -> LabelSide {
    let fits = |spot: Rect| {
        spot.0 >= view.0
            && spot.1 >= view.1
            && spot.0 + spot.2 <= view.0 + view.2
            && spot.1 + spot.3 <= view.1 + view.3
            && obstacles.iter().all(|o| !overlaps(spot, *o))
    };
    let spot = |side| label_spot(me, lw, side);
    if fits(spot(LabelSide::Above)) {
        LabelSide::Above
    } else if below && fits(spot(LabelSide::Below)) {
        LabelSide::Below
    } else if fits(spot(LabelSide::Left)) {
        LabelSide::Left
    } else if fits(spot(LabelSide::Right)) {
        LabelSide::Right
    } else {
        LabelSide::Inside
    }
}

/// The side of each label in `labels` (None for a crop whose label stays inside). `crops` are
/// every crop on screen in the same order, each grown by its handles; `fixed` are the other
/// things a label must not cover (the "up" tabs, a crop being drawn); `view` is the viewer.
/// Small crops share one side where they can, so a strip's numbers line up: above when every
/// one fits there, else left when every one fits there, else each its own. Other crops' labels
/// may also go under the crop, and each takes its own side.
fn label_sides(
    labels: &[Option<SmallLabel>],
    crops: &[Rect],
    fixed: &[Rect],
    view: Rect,
) -> Vec<LabelSide> {
    let obstacles = |n: usize| -> Vec<Rect> {
        crops
            .iter()
            .enumerate()
            .filter(|(m, _)| *m != n)
            .map(|(_, o)| *o)
            .chain(fixed.iter().copied())
            .collect()
    };
    let own: Vec<Option<LabelSide>> = labels
        .iter()
        .enumerate()
        .map(|(n, l)| {
            l.as_ref()
                .map(|l| small_label_side(l.crop, l.w, &obstacles(n), view, !l.small))
        })
        .collect();
    let left_fits = |n: usize, l: &SmallLabel| {
        let spot = label_spot(l.crop, l.w, LabelSide::Left);
        spot.0 >= view.0 && obstacles(n).iter().all(|o| !overlaps(spot, *o))
    };
    let small = |n: usize| labels[n].as_ref().is_some_and(|l| l.small);
    let all_above = own
        .iter()
        .enumerate()
        .filter(|(n, _)| small(*n))
        .all(|(_, s)| *s == Some(LabelSide::Above));
    let all_left = labels
        .iter()
        .enumerate()
        .all(|(n, l)| l.as_ref().is_none_or(|l| !l.small || left_fits(n, l)));
    let sides: Vec<LabelSide> = own
        .into_iter()
        .enumerate()
        .map(|(n, s)| match s {
            None => LabelSide::Inside,
            Some(_) if small(n) && all_above => LabelSide::Above,
            Some(_) if small(n) && all_left => LabelSide::Left,
            Some(s) => s,
        })
        .collect();
    // Labels must not cover each other either: one that would takes another side, or goes
    // inside, clear of the labels placed before it.
    let mut placed: Vec<Rect> = Vec::new();
    sides
        .into_iter()
        .enumerate()
        .map(|(n, side)| {
            let Some(l) = labels[n].as_ref().filter(|_| side != LabelSide::Inside) else {
                return side;
            };
            let mut side = side;
            if placed
                .iter()
                .any(|p| overlaps(label_spot(l.crop, l.w, side), *p))
            {
                let mut obs = obstacles(n);
                obs.extend(placed.iter().copied());
                side = small_label_side(l.crop, l.w, &obs, view, !l.small);
            }
            if side != LabelSide::Inside {
                placed.push(label_spot(l.crop, l.w, side));
            }
            side
        })
        .collect()
}

/// The "up" tab of a crop `cw` x `ch` points whose top edge is at (`ux`, `uy`) (0..1 on the
/// crop): x, y, w, h relative to the crop. Outside the edge past the handle, centered on it.
fn up_tab((ux, uy): (f32, f32), cw: f32, ch: f32) -> Rect {
    let (tab_l, tab_s) = (18.0f32.min(cw.min(ch) * 0.5), 5.0f32);
    let (tw, th) = if ux == 0.5 {
        (tab_l, tab_s)
    } else {
        (tab_s, tab_l)
    };
    let past = |u: f32, t: f32| {
        (u - 0.5).signum()
            * if u == 0.5 {
                0.0
            } else {
                t / 2.0 + HANDLE / 2.0 + 1.0
            }
    };
    (
        ux * cw - tw / 2.0 + past(ux, tw),
        uy * ch - th / 2.0 + past(uy, th),
        tw,
        th,
    )
}

/// Whether two rectangles (x, y, w, h) share any area.
fn overlaps(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// Whether a crop `w` x `h` points on screen is too small for its label inside it.
fn small_on_screen(w: f32, h: f32) -> bool {
    w < SMALL_CROP.0 || h < SMALL_CROP.1
}
/// The label's horizontal padding (`px_1` on both sides).
const LABEL_PAD: f32 = 8.0;

/// Packs `num` and `parts` onto lines no wider than `max_w` points, in order, joining pieces
/// on a line with two spaces. A piece too wide for any line is left out, so the label never
/// clips; the result is empty when not even the number fits.
fn fit_label(num: Option<&str>, parts: &[String], max_w: f32) -> String {
    let width = label_width;
    let mut lines: Vec<String> = Vec::new();
    for piece in num
        .into_iter()
        .map(str::to_string)
        .chain(parts.iter().cloned())
    {
        if width(&piece) > max_w {
            continue;
        }
        match lines.last_mut() {
            Some(line) if width(&format!("{line}  {piece}")) <= max_w => {
                line.push_str("  ");
                line.push_str(&piece);
            }
            _ => lines.push(piece),
        }
    }
    lines.join("\n")
}

/// The crops' two tones, light and dark: a near-white line on the crop's edge with a near-black
/// one just outside it, so a crop reads on bright and dark parts of any picture. The same in
/// every theme and accent, with no tint.
/// The eight crop handles: name and place on the crop (0..1 across, 0..1 down).
const HANDLES: [(&str, f32, f32); 8] = [
    ("nw", 0.0, 0.0),
    ("n", 0.5, 0.0),
    ("ne", 1.0, 0.0),
    ("w", 0.0, 0.5),
    ("e", 1.0, 0.5),
    ("sw", 0.0, 1.0),
    ("s", 0.5, 1.0),
    ("se", 1.0, 1.0),
];

/// The edges (left, top, right, bottom) a pointer at `p` holds on a crop drawn at `ltrb`
/// (points): within [`GRAB`] of an edge, less on a crop under three grabs across.
fn grab_edges(p: (f32, f32), (l, t, r, b): (f32, f32, f32, f32)) -> [bool; 4] {
    let g = GRAB.min((r - l).min(b - t) / 3.0);
    let in_y = p.1 > t - g && p.1 < b + g;
    let in_x = p.0 > l - g && p.0 < r + g;
    [
        (p.0 - l).abs() < g && in_y,
        (p.1 - t).abs() < g && in_x,
        (p.0 - r).abs() < g && in_y,
        (p.1 - b).abs() < g && in_x,
    ]
}

pub(super) fn crop_ink() -> (Hsla, Hsla) {
    (white().opacity(0.9), black().opacity(0.75))
}

/// The picture inside a skewed crop's box: the upright rectangle turned by `skew` degrees
/// (clockwise as shown), drawn over the whole box.
fn skew_outline(skew: f32, selected: bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let (w, h) = flexdrum_imaging::straighten::inner_size(bw, bh, skew);
            let (s, c) = skew.to_radians().sin_cos();
            let (cx0, cy0) = (
                f32::from(bounds.origin.x) + bw / 2.0,
                f32::from(bounds.origin.y) + bh / 2.0,
            );
            let corner = |u: f32, v: f32| {
                let (du, dv) = (u * w / 2.0, v * h / 2.0);
                point(px(cx0 + du * c - dv * s), px(cy0 + du * s + dv * c))
            };
            // Two-tone, like the crop's box: a light line over a dark one 2 px wider.
            let (light, dark) = crop_ink();
            let width = if selected { 2.0 } else { 1.5 };
            for (w, color) in [(width + 2.0, dark), (width, light)] {
                let mut path = PathBuilder::stroke(px(w));
                path.move_to(corner(-1.0, -1.0));
                path.line_to(corner(1.0, -1.0));
                path.line_to(corner(1.0, 1.0));
                path.line_to(corner(-1.0, 1.0));
                path.close();
                if let Ok(p) = path.build() {
                    window.paint_path(p, color);
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The crop after (or before) `current` of `len`, stopping at the ends. With none selected,
/// the first (or the last). None when there are no crops.
fn step_index(current: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match (current, forward) {
        (None, true) => 0,
        (None, false) => last,
        (Some(c), true) => (c + 1).min(last),
        (Some(c), false) => c.saturating_sub(1).min(last),
    })
}

#[cfg(test)]
mod crop_step_tests {
    use super::step_index;

    #[test]
    fn crops_step_and_stop_at_the_ends() {
        assert_eq!(step_index(None, 0, true), None);
        assert_eq!(step_index(None, 3, true), Some(0));
        assert_eq!(step_index(None, 3, false), Some(2));
        assert_eq!(step_index(Some(0), 3, true), Some(1));
        assert_eq!(step_index(Some(2), 3, true), Some(2));
        assert_eq!(step_index(Some(0), 3, false), Some(0));
        // A selection past the end (crops were deleted) comes back in range.
        assert_eq!(step_index(Some(7), 3, false), Some(2));
    }
}

#[cfg(test)]
mod label_tests {
    use super::fit_label;

    fn parts() -> Vec<String> {
        vec![
            "2.6 × 4.2 cm".into(),
            "3200 dpi".into(),
            "3238 × 5265".into(),
        ]
    }

    #[test]
    fn wide_crops_get_one_line() {
        assert_eq!(
            fit_label(Some("#1"), &parts(), 400.0),
            "#1  2.6 × 4.2 cm  3200 dpi  3238 × 5265"
        );
    }

    #[test]
    fn narrow_crops_wrap_instead_of_clipping() {
        assert_eq!(
            fit_label(Some("#1"), &parts(), 120.0),
            "#1  2.6 × 4.2 cm\n3200 dpi\n3238 × 5265"
        );
        assert_eq!(fit_label(Some("#1"), &parts(), 60.0), "#1\n3200 dpi");
        assert_eq!(fit_label(Some("#12"), &parts(), 16.0), "");
    }

    #[test]
    fn a_frame_of_a_35mm_strip_at_fit_is_small() {
        // About 90 x 60 pt: a frame of a six-frame strip fitted to the viewer.
        assert!(super::small_on_screen(90.0, 60.0));
        assert!(super::small_on_screen(300.0, 40.0));
        assert!(!super::small_on_screen(300.0, 200.0));
    }

    #[test]
    fn a_small_label_goes_where_it_covers_nothing_and_stays_in_view() {
        use super::{LabelSide, small_label_side};
        let view = (0.0, 0.0, 1000.0, 800.0);
        let me = (100.0, 100.0, 90.0, 60.0);
        // Alone: above.
        assert_eq!(
            small_label_side(me, 20.0, &[], view, false),
            LabelSide::Above
        );
        // Frames in a column: the frame above is in the way, so left.
        let above = (100.0, 38.0, 90.0, 60.0);
        assert_eq!(
            small_label_side(me, 20.0, &[above], view, false),
            LabelSide::Left
        );
        // A frame above and one to the left: right. One there too: inside.
        let left = (8.0, 100.0, 90.0, 60.0);
        assert_eq!(
            small_label_side(me, 20.0, &[above, left], view, false),
            LabelSide::Right
        );
        let right = (195.0, 100.0, 90.0, 60.0);
        assert_eq!(
            small_label_side(me, 20.0, &[above, left, right], view, false),
            LabelSide::Inside
        );
        // At the top-left corner of the viewer: no other outside spot is on screen.
        assert_eq!(
            small_label_side((4.0, 4.0, 90.0, 60.0), 20.0, &[], view, false),
            LabelSide::Right
        );
    }

    fn texts(n: usize, selected: bool, small: bool) -> Vec<String> {
        let parts = crate::batch::LabelParts {
            size: "24.0 × 36.0 mm".into(),
            dpi: Some("3200 dpi".into()),
            pixels: Some("3024 × 4535".into()),
            turn: None,
        };
        super::label_texts(Some(format!("#{n}")), &parts, selected, small)
    }

    #[test]
    fn a_label_gets_shorter_down_to_its_number() {
        assert_eq!(
            texts(1, true, true),
            [
                "#1  24.0 × 36.0 mm  3200 dpi  3024 × 4535",
                "#1  24.0 × 36.0 mm  3200 dpi",
                "#1  24.0 × 36.0 mm",
                "#1"
            ]
        );
        assert_eq!(texts(2, false, false)[0], "#2  24.0 × 36.0 mm  3200 dpi");
        assert_eq!(texts(2, false, true), ["#2"]);
    }

    #[test]
    fn labels_get_shorter_until_none_covers_a_crop() {
        use super::{LabelSide, arrange_labels};
        let view = (0.0, 0.0, 700.0, 400.0);
        // Three tall frames next to each other, with room above and under them.
        let crops: Vec<_> = (0..3)
            .map(|n| (60.0 + 200.0 * n as f32, 60.0, 180.0, 280.0))
            .collect();
        let all: Vec<_> = (0..3).map(|n| texts(n + 1, n == 1, false)).collect();
        let put = arrange_labels(&all, Some(1), &crops, &crops, &[], view);
        assert!(put.iter().all(|(_, side)| *side != LabelSide::Inside));
        // The selected one says all.
        assert_eq!(put[1].0, all[1][0]);
        // Room for a number only, at the left.
        let view = (30.0, 60.0, 600.0, 280.0);
        let one = &crops[..1];
        let put = arrange_labels(&all[..1], None, one, one, &crops[1..], view);
        assert_eq!(put, [("#1".to_string(), LabelSide::Left)]);
    }

    #[test]
    fn a_full_label_goes_under_its_crop_when_the_top_is_taken() {
        use super::{LabelSide, small_label_side};
        let view = (0.0, 0.0, 1000.0, 800.0);
        let me = (300.0, 100.0, 250.0, 250.0);
        // The crop's own "up" tab sits on its top edge, in the way of a long label.
        let tab = (416.0, 90.0, 18.0, 5.0);
        assert_eq!(
            small_label_side(me, 180.0, &[tab], view, true),
            LabelSide::Below
        );
        // A small crop's number does not go under: left, to line up with the strip.
        assert_eq!(
            small_label_side(me, 180.0, &[tab], view, false),
            LabelSide::Left
        );
    }

    #[test]
    fn labels_do_not_cover_each_other() {
        use super::{LabelSide, SmallLabel, label_sides};
        let view = (0.0, 0.0, 1000.0, 800.0);
        // Two crops side by side, the second a little lower: the first's long label above
        // would run into the second's.
        let crops = [(300.0, 100.0, 250.0, 250.0), (560.0, 110.0, 250.0, 250.0)];
        let labels: Vec<_> = crops
            .iter()
            .map(|&crop| {
                Some(SmallLabel {
                    crop,
                    w: 300.0,
                    small: false,
                })
            })
            .collect();
        let sides = label_sides(&labels, &crops, &[], view);
        assert_eq!(sides[0], LabelSide::Above);
        assert_ne!(sides[1], LabelSide::Above);
    }

    #[test]
    fn a_strip_puts_every_number_on_the_same_side() {
        use super::{LabelSide, SmallLabel, label_sides};
        let view = (0.0, 0.0, 1000.0, 800.0);
        // Three frames in a column: the first could go above, but all go left.
        let crops = [
            (100.0, 30.0, 90.0, 60.0),
            (100.0, 95.0, 90.0, 60.0),
            (100.0, 160.0, 90.0, 60.0),
        ];
        let labels: Vec<_> = crops
            .iter()
            .map(|&crop| {
                Some(SmallLabel {
                    crop,
                    w: 20.0,
                    small: true,
                })
            })
            .collect();
        let sides = label_sides(&labels, &crops, &[], view);
        assert_eq!(sides, [LabelSide::Left; 3]);
        // A crop with no outside label keeps it inside.
        assert_eq!(
            label_sides(&[None], &[(0.0, 0.0, 400.0, 300.0)], &[], view),
            [LabelSide::Inside]
        );
    }

    #[test]
    fn the_up_tab_sits_outside_the_top_edge() {
        // Top edge up: a flat tab above the crop, centered.
        let (x, y, w, h) = super::up_tab((0.5, 0.0), 90.0, 60.0);
        assert_eq!((w, h), (18.0, 5.0));
        assert!((x + w / 2.0 - 45.0).abs() < 1e-4 && y + h < 0.0);
    }
}

#[cfg(test)]
mod grab_tests {
    use super::{GRAB, grab_edges};

    #[test]
    fn eight_handles_on_a_crop_on_screen() {
        let r = (100.0, 100.0, 300.0, 200.0);
        let none = [false; 4];
        assert_eq!(grab_edges((100.0, 100.0), r), [true, true, false, false]);
        assert_eq!(grab_edges((200.0, 98.0), r), [false, true, false, false]);
        assert_eq!(grab_edges((303.0, 150.0), r), [false, false, true, false]);
        assert_eq!(grab_edges((299.0, 201.0), r), [false, false, true, true]);
        assert_eq!(grab_edges((200.0, 150.0), r), none);
        assert_eq!(grab_edges((100.0 - GRAB - 1.0, 150.0), r), none);
    }

    #[test]
    fn a_small_crop_on_screen_keeps_its_middle_for_moving() {
        // 12 points across: the grab shrinks to 4, so the middle moves the crop.
        let r = (100.0, 100.0, 112.0, 112.0);
        assert_eq!(grab_edges((106.0, 106.0), r), [false; 4]);
        assert_eq!(grab_edges((101.0, 106.0), r), [true, false, false, false]);
    }
}

#[cfg(test)]
mod clip_corner_tests {
    use super::{clip_percent, clip_share};

    #[test]
    fn a_corner_warns_only_above_half_a_percent_and_shows_the_largest_channel() {
        assert_eq!(clip_share(&[0.0, 0.002, 0.005]), None);
        assert_eq!(clip_share(&[0.001, 0.012, 0.006]), Some(0.012));
        assert_eq!(clip_percent(0.012), "1.2");
        assert_eq!(clip_percent(0.4), "40.0");
    }
}
