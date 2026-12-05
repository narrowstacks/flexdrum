//! The image in the middle: zoom and pan, crops (draw, select, move, resize, aspect, keyboard),
//! before/after, the histogram, and the empty state.

use flextight::optics::Calibration;
use flextight::scanner::{ScanRequest, plan_scan};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Selectable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Aspect, Crop, Doc, Gesture, Resolution, Workspace};
use crate::icons::IconName;
use crate::render::{BINS, Histogram};
use crate::session::{Command, Source};
use crate::theme::{icon, palette, tool_button};

/// Margin around the fitted image, points.
const MARGIN: f32 = 16.0;
/// How close (points) the pointer must be to a crop edge to grab it.
const GRAB: f32 = 7.0;
const MAX_ZOOM: f32 = 16.0;
/// Smallest crop, cm: anything smaller is a slip of the mouse.
const MIN_CROP_CM: f32 = 0.4;

/// Width and height of the document as shown (quarter turns swap them).
fn display_size(d: &Doc) -> (f32, f32) {
    let turns = d
        .setting()
        .description
        .and_then(|x| x.rotation)
        .unwrap_or(0);
    let (w, h) = (d.view.width as f32, d.view.height as f32);
    if turns % 2 == 1 { (h, w) } else { (w, h) }
}

impl Workspace {
    // ---- geometry ----------------------------------------------------------------------

    fn viewer_size(&self) -> (f32, f32) {
        let b = self.viewer_bounds.get();
        (
            f32::from(b.size.width) - 2.0 * MARGIN,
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

    /// Where the image sits inside the viewer (relative to its origin): x, y, w, h.
    fn image_rect(&self, iw: f32, ih: f32) -> (f32, f32, f32, f32) {
        let s = self.fit_scale(iw, ih) * self.view_zoom;
        if s <= 0.0 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let (bw, bh) = self.viewer_size();
        let (w, h) = (iw * s, ih * s);
        (
            MARGIN + (bw - w) / 2.0 + self.pan.0,
            MARGIN + (bh - h) / 2.0 + self.pan.1,
            w,
            h,
        )
    }

    fn selected_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let d = &self.docs[self.selected?];
        let (iw, ih) = display_size(d);
        Some(self.image_rect(iw, ih))
    }

    /// A window position relative to the viewer.
    fn local(&self, p: Point<Pixels>) -> (f32, f32) {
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

    fn clamp_pan(&mut self) {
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
        let new = (old * factor).clamp(1.0, MAX_ZOOM);
        let b = self.viewer_bounds.get();
        let center = (
            f32::from(b.size.width) / 2.0,
            f32::from(b.size.height) / 2.0,
        );
        let a = anchor
            .map(|(x, y)| (x - center.0, y - center.1))
            .unwrap_or((0.0, 0.0));
        let k = new / old;
        self.pan = (a.0 - (a.0 - self.pan.0) * k, a.1 - (a.1 - self.pan.1) * k);
        self.view_zoom = new;
        self.clamp_pan();
        cx.notify();
    }

    pub(super) fn zoom_fit(&mut self, cx: &mut Context<Self>) {
        self.view_zoom = 1.0;
        self.pan = (0.0, 0.0);
        cx.notify();
    }

    /// One working-copy pixel per point.
    pub(super) fn zoom_actual(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let (iw, ih) = display_size(&self.docs[i]);
        let s = self.fit_scale(iw, ih);
        if s > 0.0 {
            let target = (1.0 / s).clamp(1.0, MAX_ZOOM);
            self.zoom_by(target / self.view_zoom, None, cx);
        }
    }

    /// Magnification relative to the scan's own pixels, percent.
    fn zoom_percent(&self) -> Option<f32> {
        let d = &self.docs[self.selected?];
        let (iw, ih) = display_size(d);
        let s = self.fit_scale(iw, ih) * self.view_zoom;
        Some(s * d.view.width as f32 / d.doc.image.width.max(1) as f32 * 100.0)
    }

    pub(super) fn toggle_compare(&mut self, cx: &mut Context<Self>) {
        self.compare = match self.compare {
            Some(_) => None,
            None => Some(0.5),
        };
        if let (Some(_), Some(i)) = (self.compare, self.selected) {
            self.ensure_before(i, cx);
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    // ---- crops ---------------------------------------------------------------------------

    /// Width / height in cm for the chosen aspect, None when free.
    fn aspect_ratio(&self) -> Option<f32> {
        match self.aspect {
            Aspect::Free => None,
            Aspect::Ratio(a, b) => Some(if self.portrait { b / a } else { a / b }),
        }
    }

    fn selected_cm(&self) -> (f32, f32) {
        self.selected
            .map(|i| self.docs[i].size_cm())
            .unwrap_or((1.0, 1.0))
    }

    /// The crop spanned from `anchor` toward `to`, held to the aspect ratio and the image.
    fn constrained(&self, anchor: (f32, f32), to: (f32, f32)) -> Crop {
        let to = (to.0.clamp(0.0, 1.0), to.1.clamp(0.0, 1.0));
        let Some(r) = self.aspect_ratio() else {
            return Crop::from_points(anchor, to);
        };
        let (wcm, hcm) = self.selected_cm();
        let (sx, sy) = ((to.0 - anchor.0).signum(), (to.1 - anchor.1).signum());
        let mut aw = (to.0 - anchor.0).abs() * wcm;
        let mut ah = (to.1 - anchor.1).abs() * hcm;
        if ah <= 0.0 || aw / ah > r {
            aw = ah * r;
        } else {
            ah = aw / r;
        }
        Crop::from_points(anchor, (anchor.0 + sx * aw / wcm, anchor.1 + sy * ah / hcm))
    }

    fn min_crop(&self) -> (f32, f32) {
        let (wcm, hcm) = self.selected_cm();
        (MIN_CROP_CM / wcm, MIN_CROP_CM / hcm)
    }

    /// Changes crop `index` of the selected preview, recording one undo step per gesture.
    fn edit_crop(&mut self, index: usize, c: Crop) {
        let Some(i) = self.selected else { return };
        if self.docs[i].crops().get(index) == Some(&c) {
            return;
        }
        if !std::mem::replace(&mut self.gesture_checkpoint, true) {
            self.docs[i].checkpoint();
        }
        if let Some(crops) = self.docs[i].crops_mut() {
            crops[index] = c;
        }
    }

    pub(super) fn set_aspect(&mut self, a: Aspect, cx: &mut Context<Self>) {
        self.aspect = a;
        self.fit_selected_crop(cx);
    }

    pub(super) fn set_portrait(&mut self, portrait: bool, cx: &mut Context<Self>) {
        self.portrait = portrait;
        self.fit_selected_crop(cx);
    }

    /// Reshapes the selected crop to the aspect ratio around its center.
    fn fit_selected_crop(&mut self, cx: &mut Context<Self>) {
        if let (Some(r), Some(ci), Some(i)) = (self.aspect_ratio(), self.crop_sel, self.selected) {
            let (wcm, hcm) = self.docs[i].size_cm();
            if let Some(&c) = self.docs[i].crops().get(ci) {
                let (cx0, cy0) = (c.x + c.w / 2.0, c.y + c.h / 2.0);
                // Keep the area about the same: geometric mean of the sides.
                let side = (c.w * wcm * c.h * hcm).sqrt();
                let (mut w, mut h) = (side * r.sqrt(), side / r.sqrt());
                let k = (wcm / w).min(hcm / h).min(1.0);
                w *= k;
                h *= k;
                let n = Crop {
                    x: cx0 - w / wcm / 2.0,
                    y: cy0 - h / hcm / 2.0,
                    w: w / wcm,
                    h: h / hcm,
                }
                .clamped((0.0, 0.0));
                self.gesture_checkpoint = false;
                self.edit_crop(ci, n);
                self.gesture_checkpoint = false;
            }
        }
        cx.notify();
    }

    pub(super) fn delete_crop(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(ci)) = (self.selected, self.crop_sel) else {
            return;
        };
        if ci >= self.docs[i].crops().len() {
            return;
        }
        self.docs[i].checkpoint();
        if let Some(crops) = self.docs[i].crops_mut() {
            crops.remove(ci);
        }
        self.crop_sel = None;
        self.status = "Crop removed (Cmd/Ctrl+Z brings it back)".into();
        self.refresh_menus(cx);
        cx.notify();
    }

    pub(super) fn remove_crop(&mut self, ci: usize, cx: &mut Context<Self>) {
        self.crop_sel = Some(ci);
        self.delete_crop(cx);
    }

    pub(super) fn clear_crops(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if self.docs[i].crops().is_empty() {
            return;
        }
        self.docs[i].checkpoint();
        if let Some(crops) = self.docs[i].crops_mut() {
            crops.clear();
        }
        self.crop_sel = None;
        cx.notify();
    }

    /// Moves the selected crop by `dx`, `dy` screen points.
    pub(super) fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let (Some(ci), Some((_, _, w, h))) = (self.crop_sel, self.selected_rect()) else {
            return;
        };
        let Some(&c) = self.selected.and_then(|i| self.docs[i].crops().get(ci)) else {
            return;
        };
        if w <= 0.0 {
            return;
        }
        let n = Crop {
            x: c.x + dx / w,
            y: c.y + dy / h,
            ..c
        }
        .clamped((0.0, 0.0));
        self.gesture_checkpoint = false;
        self.edit_crop(ci, n);
        self.gesture_checkpoint = false;
        cx.notify();
    }

    /// Which edges of the selected crop the pointer is on: left, top, right, bottom.
    fn grab_edges(&self, p: (f32, f32)) -> Option<(usize, [bool; 4])> {
        let ci = self.crop_sel?;
        let c = *self.docs[self.selected?].crops().get(ci)?;
        let (x, y, w, h) = self.selected_rect()?;
        let (l, t, r, b) = (
            x + c.x * w,
            y + c.y * h,
            x + (c.x + c.w) * w,
            y + (c.y + c.h) * h,
        );
        let in_y = p.1 > t - GRAB && p.1 < b + GRAB;
        let in_x = p.0 > l - GRAB && p.0 < r + GRAB;
        let edges = [
            (p.0 - l).abs() < GRAB && in_y,
            (p.1 - t).abs() < GRAB && in_x,
            (p.0 - r).abs() < GRAB && in_y,
            (p.1 - b).abs() < GRAB && in_x,
        ];
        let corner = (edges[0] || edges[2]) && (edges[1] || edges[3]);
        // With a fixed aspect only corners resize; an edge would break the ratio.
        if corner || (self.aspect == Aspect::Free && edges.iter().any(|e| *e)) {
            Some((ci, edges))
        } else {
            None
        }
    }

    fn crop_at(&self, p: (f32, f32)) -> Option<usize> {
        self.selected.and_then(|i| {
            self.docs[i]
                .crops()
                .iter()
                .rposition(|c| p.0 >= c.x && p.0 <= c.x + c.w && p.1 >= c.y && p.1 <= c.y + c.h)
        })
    }

    fn on_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let local = self.local(ev.position);
        let Some((x, _, w, _)) = self.selected_rect() else {
            return;
        };
        self.gesture_checkpoint = false;
        if ev.button == MouseButton::Middle || ev.modifiers.alt || !self.docs[i].is_preview() {
            self.gesture = Some(Gesture::Pan {
                start: local,
                orig: self.pan,
            });
            return cx.notify();
        }
        if let Some(split) = self.compare {
            if (local.0 - (x + split * w)).abs() < GRAB {
                self.gesture = Some(Gesture::Split);
                return cx.notify();
            }
        }
        let Some(p) = self.to_image_coords(ev.position) else {
            return;
        };
        if let Some((index, edges)) = self.grab_edges(local) {
            let orig = self.docs[i].crops()[index];
            self.gesture = Some(Gesture::Resize { index, edges, orig });
        } else if let Some(index) = self.crop_at(p) {
            self.crop_sel = Some(index);
            self.gesture = Some(Gesture::Move {
                index,
                grab: p,
                orig: self.docs[i].crops()[index],
            });
        } else {
            self.crop_sel = None;
            let a = (p.0.clamp(0.0, 1.0), p.1.clamp(0.0, 1.0));
            self.gesture = Some(Gesture::Draw { anchor: a, to: a });
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(g) = self.gesture else { return };
        let local = self.local(ev.position);
        let Some(p) = self.to_image_coords(ev.position) else {
            return;
        };
        match g {
            Gesture::Draw { anchor, .. } => self.gesture = Some(Gesture::Draw { anchor, to: p }),
            Gesture::Move { index, grab, orig } => {
                let n = Crop {
                    x: orig.x + p.0 - grab.0,
                    y: orig.y + p.1 - grab.1,
                    ..orig
                }
                .clamped((0.0, 0.0));
                self.edit_crop(index, n);
            }
            Gesture::Resize { index, edges, orig } => {
                let n = if self.aspect_ratio().is_some() {
                    // Corner drag: the opposite corner stays put.
                    let ax = if edges[0] { orig.x + orig.w } else { orig.x };
                    let ay = if edges[1] { orig.y + orig.h } else { orig.y };
                    self.constrained((ax, ay), p)
                } else {
                    let l = if edges[0] { p.0 } else { orig.x };
                    let t = if edges[1] { p.1 } else { orig.y };
                    let r = if edges[2] { p.0 } else { orig.x + orig.w };
                    let b = if edges[3] { p.1 } else { orig.y + orig.h };
                    Crop::from_points((l, t), (r, b))
                };
                let min = self.min_crop();
                if n.w >= min.0 && n.h >= min.1 {
                    self.edit_crop(index, n);
                }
            }
            Gesture::Pan { start, orig } => {
                self.pan = (orig.0 + local.0 - start.0, orig.1 + local.1 - start.1);
                self.clamp_pan();
            }
            Gesture::Split => {
                if let Some((x, _, w, _)) = self.selected_rect() {
                    self.compare = Some(((local.0 - x) / w.max(1.0)).clamp(0.0, 1.0));
                }
            }
        }
        cx.notify();
    }

    fn on_up(&mut self, cx: &mut Context<Self>) {
        let Some(g) = self.gesture.take() else { return };
        if let (Gesture::Draw { anchor, to }, Some(i)) = (g, self.selected) {
            let c = self.constrained(anchor, to);
            let min = self.min_crop();
            if c.w >= min.0 && c.h >= min.1 {
                self.docs[i].checkpoint();
                if let Some(crops) = self.docs[i].crops_mut() {
                    crops.push(c);
                    self.crop_sel = Some(crops.len() - 1);
                }
            } else if (c.w > 0.005 || c.h > 0.005) && self.docs[i].is_preview() {
                self.status = format!("Crops must be at least {MIN_CROP_CM} cm across.");
            }
        }
        self.gesture_checkpoint = false;
        self.refresh_menus(cx);
        cx.notify();
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(20.));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        if ev.modifiers.platform || ev.modifiers.control {
            let anchor = self.local(ev.position);
            self.zoom_by((dy * 0.01).exp(), Some(anchor), cx);
        } else if self.view_zoom > 1.0 {
            self.pan = (self.pan.0 + dx, self.pan.1 + dy);
            self.clamp_pan();
            cx.notify();
        }
    }

    /// The size, resolution and pixel count a crop would scan at.
    fn crop_label(&self, d: &Doc, c: Crop, n: Option<usize>) -> String {
        let frame = match &d.kind {
            super::Kind::Preview { frame, .. } => *frame,
            super::Kind::Scan { .. } => return String::new(),
        };
        let (wcm, hcm) = d.size_cm();
        let mut req = ScanRequest::whole_frame(frame);
        req.crop_left = c.x * wcm;
        req.crop_top = c.y * hcm;
        req.crop_width = (c.w * wcm).max(0.1);
        req.crop_height = (c.h * hcm).max(0.1);
        req.dpi = match self.resolution {
            Resolution::Native => None,
            Resolution::Dpi(dv) => Some(dv),
        };
        req.zoom_to_crop = self.zoom;
        let plan = plan_scan(&req, &Calibration::DEFAULT).or_else(|_| {
            req.zoom_to_crop = false;
            plan_scan(&req, &Calibration::DEFAULT)
        });
        let num = n.map(|n| format!("#{}  ", n + 1)).unwrap_or_default();
        match plan {
            Ok(p) => format!(
                "{num}{:.1} x {:.1} cm  {:.0} dpi  {} x {}",
                req.crop_width, req.crop_height, p.dpi, p.width, p.lines
            ),
            Err(e) => format!("{num}{e}"),
        }
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn viewer(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
            .bg(p.viewer)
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
        let Some(i) = self.selected else {
            return v.child(self.empty_state(cx));
        };
        let d = &self.docs[i];
        let (iw, ih) = display_size(d);
        let (x, y, w, h) = self.image_rect(iw, ih);
        if let Some(img_src) = d.rendered.clone() {
            v = v.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .child(img(ImageSource::Render(img_src)).size_full()),
            );
        }
        if let Some(c) = d.clipping.clone() {
            for (on, mask) in [
                (self.settings.clip_shadows, c.shadows),
                (self.settings.clip_highlights, c.highlights),
            ] {
                if on {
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
                        .child(
                            div()
                                .w(px(w))
                                .h(px(h))
                                .child(img(ImageSource::Render(before)).size_full()),
                        ),
                );
            }
            let lx = x + w * split;
            let tag = |t: &str| {
                div()
                    .px_1p5()
                    .rounded(px(4.))
                    .bg(gpui_kit::black().opacity(0.6))
                    .text_xs()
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
                .child(
                    div()
                        .absolute()
                        .left(px(x + 8.0))
                        .top(px(y + 8.0))
                        .child(tag("Before")),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x + w - 48.0))
                        .top(px(y + 8.0))
                        .child(tag("After")),
                );
        }

        if d.is_preview() {
            let accent = p.accent;
            let draw = |c: Crop, idx: Option<usize>, cx: &mut Context<Self>| {
                let selected = idx.is_some() && idx == self.crop_sel;
                let (cxp, cyp, cw, ch) = (x + c.x * w, y + c.y * h, c.w * w, c.h * h);
                let mut b = div()
                    .absolute()
                    .left(px(cxp))
                    .top(px(cyp))
                    .w(px(cw))
                    .h(px(ch))
                    .border_color(accent)
                    .map(|b| {
                        if selected {
                            b.border_2().bg(accent.opacity(0.08))
                        } else {
                            b.border_1()
                        }
                    });
                if self.settings.show_crop_labels || selected || idx.is_none() {
                    b = b.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(px(2.))
                            .max_w(px((cw - 30.0).max(18.0)))
                            .overflow_hidden()
                            .px_1()
                            .rounded(px(3.))
                            .bg(if selected {
                                accent
                            } else {
                                gpui_kit::black().opacity(0.65)
                            })
                            .text_xs()
                            .text_color(if selected { p.accent_fg } else { accent })
                            .whitespace_nowrap()
                            .child(self.crop_label(d, c, idx)),
                    );
                }
                if let Some(n) = idx {
                    b = b.child(
                        div()
                            .id(("crop-x", n))
                            .absolute()
                            .top(px(0.))
                            .right(px(0.))
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(16.))
                                    .rounded(px(3.))
                                    .bg(accent)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::X).xsmall().text_color(p.accent_fg)),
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
                if selected {
                    for (hx, hy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                        b = b.child(
                            div()
                                .absolute()
                                .left(px(hx * cw - 5.0))
                                .top(px(hy * ch - 5.0))
                                .size(px(9.))
                                .bg(accent)
                                .border_1()
                                .border_color(gpui_kit::black()),
                        );
                    }
                }
                b
            };
            let mut overlays = Vec::new();
            for (n, c) in d.crops().iter().enumerate() {
                overlays.push(draw(*c, Some(n), cx));
            }
            if let Some(Gesture::Draw { anchor, to }) = self.gesture {
                overlays.push(draw(self.constrained(anchor, to), None, cx));
            }
            v = v.children(overlays).cursor_crosshair();
        } else if self.view_zoom > 1.0 {
            v = v.cursor_grab();
        }
        if d.rendering && d.rendered.is_none() {
            v = v.child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(12.))
                    .text_xs()
                    .text_color(p.muted)
                    .child("Rendering..."),
            );
        }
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
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.on_scroll(ev, cx)));
        v.child(self.view_controls(cx)).when_some(
            // With the adjustments panel open the histogram lives at its top instead.
            (self.settings.show_histogram && !self.settings.show_right)
                .then(|| d.histogram.clone())
                .flatten(),
            |v, hist| {
                v.child(
                    div()
                        .absolute()
                        .right(px(12.))
                        .top(px(12.))
                        .w(px(216.))
                        .child(self.histogram_view(hist, cx)),
                )
            },
        )
    }

    /// Floating zoom / compare / histogram controls at the bottom of the viewer.
    fn view_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let pct = self
            .zoom_percent()
            .map(|z| format!("{z:.0}%"))
            .unwrap_or_default();
        div()
            .id("view-controls")
            .absolute()
            .bottom(px(10.))
            .left(px(10.))
            .h_flex()
            .gap_0p5()
            .p(px(3.))
            .rounded(px(8.))
            .bg(p.panel.opacity(0.92))
            .border_1()
            .border_color(p.border)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                tool_button("zoom-out", IconName::ZoomOut, "Zoom out (Cmd/Ctrl -)")
                    .xsmall()
                    .on_click(
                        cx.listener(|this, _, _, cx| this.zoom_by(1.0 / 2f32.sqrt(), None, cx)),
                    ),
            )
            .child(
                div()
                    .w(px(44.))
                    .text_center()
                    .text_xs()
                    .text_color(p.muted)
                    .child(pct),
            )
            .child(
                tool_button(
                    "zoom-in",
                    IconName::ZoomIn,
                    "Zoom in (Cmd/Ctrl +, or Cmd/Ctrl + scroll)",
                )
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(2f32.sqrt(), None, cx))),
            )
            .child(
                tool_button("zoom-fit", IconName::Maximize2, "Fit (Cmd/Ctrl 0)")
                    .xsmall()
                    .selected(self.view_zoom == 1.0)
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_fit(cx))),
            )
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(p.border))
            .child(
                tool_button("compare", IconName::Columns2, "Before / after (\\)")
                    .xsmall()
                    .selected(self.compare.is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_compare(cx))),
            )
            .child(
                tool_button(
                    "clip-lo",
                    IconName::ArrowDownToLine,
                    "Show clipped shadows in blue (J: both)",
                )
                .xsmall()
                .selected(self.settings.clip_shadows)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_clipping(Some(false), cx))),
            )
            .child(
                tool_button(
                    "clip-hi",
                    IconName::ArrowUpToLine,
                    "Show clipped highlights in red (J: both)",
                )
                .xsmall()
                .selected(self.settings.clip_highlights)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_clipping(Some(true), cx))),
            )
            .child(
                tool_button("histogram", IconName::ChartColumn, "Histogram")
                    .xsmall()
                    .selected(self.settings.show_histogram)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.show_histogram = !this.settings.show_histogram;
                        this.save_settings(cx);
                    })),
            )
    }

    fn empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let (title, hint): (String, String) = match (&self.connected, self.busy, &self.detected) {
            (None, _, _) => ("No scanner connected".into(), "Connect a Flextight, try the simulator, or open a 3F or TIFF file.".into()),
            (Some(_), true, _) => ("Working...".into(), self.status.clone()),
            (Some(_), false, Some(d)) if !d.starts_with("Holder:") => {
                (d.clone(), "Insert a holder and preview again, or turn off holder detection and pick a frame on the left.".into())
            }
            (Some((n, _)), false, _) => (format!("{n} ready"), format!("Preview {} to see the film, then drag crops to scan.", self.frame.name)),
        };
        let mut buttons = div().h_flex().gap_2().pt_2();
        if self.connected.is_none() {
            buttons = buttons
                .child(
                    Button::new("empty-sim")
                        .small()
                        .primary()
                        .icon(icon(IconName::Cpu))
                        .label("Use simulator")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.session.send(Command::Connect(Source::Simulator));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("empty-find")
                        .small()
                        .icon(icon(IconName::ScanSearch))
                        .label("Find scanners")
                        .on_click(cx.listener(|this, _, _, cx| this.find_scanners(cx))),
                );
        } else if !self.busy {
            buttons = buttons.child(
                Button::new("empty-preview")
                    .small()
                    .primary()
                    .icon(icon(IconName::Eye))
                    .label("Preview")
                    .on_click(cx.listener(|this, _, _, cx| this.start_preview(cx))),
            );
            if self.settings.auto_detect_holder
                && self
                    .detected
                    .as_ref()
                    .is_some_and(|d| !d.starts_with("Holder:"))
            {
                buttons = buttons.child(
                    Button::new("empty-manual")
                        .small()
                        .label(format!("Preview {} without detection", self.frame.name))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_auto_detect(cx);
                            this.start_preview(cx);
                        })),
                );
            }
        }
        buttons = buttons.child(
            Button::new("empty-open")
                .small()
                .ghost()
                .icon(icon(IconName::FolderOpen))
                .label("Open...")
                .on_click(cx.listener(|this, _, _, cx| this.open_files(cx))),
        );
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
                            .text_base()
                            .font_semibold()
                            .text_color(p.fg)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_center()
                            .text_color(p.muted)
                            .child(hint),
                    )
                    .child(buttons),
            )
    }
}

impl Workspace {
    /// RGB histogram; its corner buttons warn of clipping and toggle each overlay, as in Lightroom.
    pub(super) fn histogram_view(
        &self,
        hist: std::sync::Arc<Histogram>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let corner = |id: &'static str,
                      label: &'static str,
                      clipped: bool,
                      on: bool,
                      highlights: bool,
                      cx: &mut Context<Self>| {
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
                .child(icon(IconName::TriangleAlert).xsmall())
                .child(label)
                .on_click(
                    cx.listener(move |this, _, _, cx| this.toggle_clipping(Some(highlights), cx)),
                )
        };
        let (lo, hi) = hist.clipped();
        let warn = |v: [f32; 3]| v.iter().any(|x| *x > 0.005);
        let (clip_lo, clip_hi) = (warn(lo), warn(hi));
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
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let colors = [rgba(0xff5a5a8c), rgba(0x5adc6e8c), rgba(0x5a8cff8c)];
                        // Scale by the interior so a spike at either end doesn't flatten the rest.
                        let peak = hist
                            .rgb
                            .iter()
                            .flat_map(|c| c[1..BINS - 1].iter())
                            .copied()
                            .max()
                            .unwrap_or(1)
                            .max(1) as f32;
                        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        let bw = w / BINS as f32;
                        for (c, color) in colors.iter().enumerate() {
                            for (b, &n) in hist.rgb[c].iter().enumerate() {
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
                .w_full()
                .h(px(72.)),
            )
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .text_xs()
                    .child(corner(
                        "hist-lo",
                        if clip_lo {
                            "Shadows clipped"
                        } else {
                            "Shadows"
                        },
                        clip_lo,
                        self.settings.clip_shadows,
                        false,
                        cx,
                    ))
                    .child(corner(
                        "hist-hi",
                        if clip_hi {
                            "Highlights clipped"
                        } else {
                            "Highlights"
                        },
                        clip_hi,
                        self.settings.clip_highlights,
                        true,
                        cx,
                    )),
            )
    }
}
