//! The densitometer: per-channel density readings on the linear scan. A viewer tool samples under
//! the pointer (with a loupe), pins points that stay on the film as documents change, and
//! measures dragged areas; the Densitometer section lists the readings with the frame's (or the
//! selected crop's) film base, Dmin, Dmax and range. The math is `flexdrum_imaging::density`.
//! Points and the loupe also show FlexColor's Color Info: the output values there, as an export
//! of the document would hold them (`flexdrum_imaging::color::output_sample`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use flexdrum_imaging::color;
use flexdrum_imaging::density::{AreaStats, Bound, Densitometer, PixelRect, Reading, WHITE_TARGET};
use flexdrum_imaging::develop::{self, Adjustments};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::helpers::Rounding8;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::pipeline::Engine;
use flexdrum_imaging::settings::ImageSetting;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{Doc, Workspace};
use crate::doc::Kind;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::ToggleOn;
use crate::widgets::{
    ButtonKind, ButtonSize, Unavailable, button, checkbox, segment, segmented, tool_button,
};
use flexdrum_imaging::ScanDocumentExt;

/// Pinned points at most.
pub(super) const MAX_PINS: usize = 8;
/// Sample sizes: radius in scan pixels, and the label. FlexColor's Color Info has 1x1 to 5x5.
const SIZES: [(usize, &str); 5] = [
    (0, "1 px"),
    (1, "3x3"),
    (2, "5x5"),
    (5, "11x11"),
    (15, "31x31"),
];
/// Pixels an area statistic looks at, at most (larger areas are strided).
const MAX_SAMPLES: usize = 400_000;
/// Loupe side and magnification over the viewer's scale, points.
const LOUPE: f32 = 132.0;
const LOUPE_ZOOM: f32 = 6.0;

/// A document's id, its setting, and the per-pixel look of that setting.
type Look = (u64, ImageSetting, Arc<dyn Engine>);

/// The densitometer's state in the window. Points and areas are in film space (0..1 of the
/// document in film orientation), so they stay on the same film when the view turns.
pub(super) struct Densi {
    /// The viewer tool is active: clicks pin points, drags measure areas.
    pub on: bool,
    /// Under the pointer: the film point and the viewer-local position.
    pub hover: Option<((f32, f32), (f32, f32))>,
    pub pins: Vec<(f32, f32)>,
    /// x, y, w, h in film space.
    pub area: Option<(f32, f32, f32, f32)>,
    /// Film base per channel set from an area; None estimates it from the frame.
    pub base: Option<[Reading; 3]>,
    /// Index into `SIZES`.
    pub size: usize,
    /// Show densities over film base (net) instead of gross.
    pub relative: bool,
    /// Pinned points are not drawn over the image (FlexColor's "Hide sample points").
    pub hide_points: bool,
    cache: RefCell<HashMap<(u64, PixelRect), AreaStats>>,
    /// The per-pixel look Color Info renders with, for a document and its setting.
    look: RefCell<Option<Look>>,
}

impl Default for Densi {
    fn default() -> Self {
        Densi {
            on: false,
            hover: None,
            pins: Vec::new(),
            area: None,
            base: None,
            size: 2,
            relative: false,
            hide_points: false,
            cache: RefCell::default(),
            look: RefCell::default(),
        }
    }
}

impl Densi {
    pub fn radius(&self) -> usize {
        SIZES[self.size.min(SIZES.len() - 1)].0
    }

    /// Statistics over a film-space rect of `d`, cached per document and pixel rect.
    pub(super) fn stats(&self, d: &Doc, rect: (f32, f32, f32, f32)) -> AreaStats {
        let img = &d.doc().image;
        let r = PixelRect::from_fractions(rect, img.width, img.height);
        let mut cache = self.cache.borrow_mut();
        if cache.len() > 32 {
            cache.clear();
        }
        *cache
            .entry((d.id, r))
            .or_insert_with(|| meter(d.doc()).area(img, r, MAX_SAMPLES))
    }
}

/// The density scale of a scan: its white target when the scan recorded one (else FlexColor's),
/// and its dark noise.
pub(super) fn meter(doc: &ScanDocument) -> Densitometer {
    let target = doc
        .provenance()
        .and_then(|p| p.white_target)
        .map_or(WHITE_TARGET, |t| t as f32);
    Densitometer::new(target, doc.dark_std_dev())
}

/// The pixel of a linear image at a film point.
fn pixel_at(img: &Image, (fx, fy): (f32, f32)) -> (usize, usize) {
    (
        (fx.clamp(0.0, 1.0) * img.width as f32) as usize,
        (fy.clamp(0.0, 1.0) * img.height as f32) as usize,
    )
}

/// Reading at a film point of a linear image.
fn point(m: &Densitometer, img: &Image, film: (f32, f32), radius: usize) -> [Reading; 3] {
    let (x, y) = pixel_at(img, film);
    m.point(img, x, y, radius)
}

/// Color Info's output values as shown: 8-bit codes rounded as exports round them, or for gray
/// output the gray code and its dot percentage (FlexColor's K).
fn out_cells(v: [u16; 3], gray: bool, rounding: Rounding8) -> [String; 3] {
    // A dither is a pattern, not a value: show the nearest code.
    let r = if rounding == Rounding8::Dither {
        Rounding8::Round
    } else {
        rounding
    };
    let c = v.map(|v| r.to8(v, 0, 0));
    if gray {
        let k = (255 - u32::from(c[0])) * 100 / 255;
        [c[0].to_string(), String::new(), format!("K {k}%")]
    } else {
        c.map(|c| c.to_string())
    }
}

/// What a frame summary covers: the selected crop of a preview, or the whole document.
struct Region {
    label: String,
    rect: (f32, f32, f32, f32),
}

/// Film base, Dmin, Dmax and range of a region.
struct Summary {
    base: [Reading; 3],
    base_set: bool,
    dmin: [Reading; 3],
    dmax: [Reading; 3],
    range: [Reading; 3],
}

impl Workspace {
    fn region(&self, d: &Doc) -> Region {
        if let (Kind::Preview { crops, .. }, Some(n)) = (d.kind(), self.crop_sel)
            && let Some(c) = crops.get(n)
        {
            return Region {
                label: format!("Crop {}", n + 1),
                rect: (c.x, c.y, c.w, c.h),
            };
        }
        Region {
            label: "Frame".into(),
            rect: (0.0, 0.0, 1.0, 1.0),
        }
    }

    fn summary(&self, d: &Doc, region: &Region) -> Summary {
        let s = self.dens.stats(d, region.rect);
        // The estimate looks at the whole document: the rebate is outside a crop.
        let whole = self.dens.stats(d, (0.0, 0.0, 1.0, 1.0));
        let (base, base_set) = match self.dens.base {
            Some(b) => (b, true),
            None => (
                std::array::from_fn(|c| {
                    whole.channels[c].clearest.unwrap_or(whole.channels[c].min)
                }),
                false,
            ),
        };
        Summary {
            base,
            base_set,
            dmin: s.channels.map(|c| c.min),
            dmax: s.channels.map(|c| c.max),
            range: s.channels.map(|c| c.range()),
        }
    }

    /// The film base in use for the selected document.
    fn base_now(&self, d: &Doc) -> [Reading; 3] {
        self.summary(d, &self.region(d)).base
    }

    /// Color Info's output values at a film point of `d`: the sample box rendered with the
    /// document's look and converted like its export, 8-bit cells (see [`out_cells`]). None when
    /// the export conversion cannot be built.
    fn output_at(&self, d: &Doc, film: (f32, f32)) -> Option<[String; 3]> {
        let s = d.setting();
        let gray = develop::is_gray(&s);
        let conv = self
            .export_color()
            .conversion(develop::color_source(&s), gray)
            .ok()?;
        let img = &d.doc().image;
        let (x, y) = pixel_at(img, film);
        let patch = PixelRect::around(x, y, self.dens.radius(), img.width, img.height).pixels(img);
        let mut look = self.dens.look.borrow_mut();
        let engine = match &*look {
            Some((id, cached, e)) if *id == d.id && *cached == s => e.clone(),
            _ => {
                let e: Arc<dyn Engine> =
                    Arc::from(develop::look_engine(&s, d.doc().dark_std_dev()));
                *look = Some((d.id, s, e.clone()));
                e
            }
        };
        let v = color::output_sample(engine.as_ref(), &conv, &patch);
        Some(out_cells(v, gray, self.settings.export_rounding))
    }

    /// `r` as shown: net of the base when the section asks for it.
    fn shown(&self, r: [Reading; 3], base: &[Reading; 3]) -> [Reading; 3] {
        if self.dens.relative {
            std::array::from_fn(|c| r[c].minus(base[c]))
        } else {
            r
        }
    }

    pub(super) fn toggle_densitometer(&mut self, cx: &mut Context<Self>) {
        self.dens.on = !self.dens.on;
        self.dens.hover = None;
        if self.dens.on {
            self.collapsed.remove("Densitometer");
        }
        cx.notify();
    }

    /// Film point under a window position, when it is over the selected image.
    pub(super) fn film_point(&self, view: (f32, f32)) -> Option<(f32, f32)> {
        if !(0.0..=1.0).contains(&view.0) || !(0.0..=1.0).contains(&view.1) {
            return None;
        }
        Some(self.display().inverse().point(view))
    }

    pub(super) fn dens_hover(&mut self, view: Option<(f32, f32)>, local: (f32, f32)) {
        self.dens.hover = view.and_then(|v| self.film_point(v)).map(|f| (f, local));
    }

    /// A click (`to` close to `anchor`) pins a point; a drag measures the area. View coords.
    pub(super) fn dens_sample(&mut self, anchor: (f32, f32), to: (f32, f32), click: bool) {
        let o = self.display().inverse();
        let a = o.point((anchor.0.clamp(0.0, 1.0), anchor.1.clamp(0.0, 1.0)));
        if click {
            if self.dens.pins.len() >= MAX_PINS {
                self.status = format!("At most {MAX_PINS} points; remove one first.");
            } else {
                self.dens.pins.push(a);
            }
            return;
        }
        let b = o.point((to.0.clamp(0.0, 1.0), to.1.clamp(0.0, 1.0)));
        let (x, y) = (a.0.min(b.0), a.1.min(b.1));
        self.dens.area = Some((x, y, (a.0 - b.0).abs(), (a.1 - b.1).abs()));
    }

    fn base_from_area(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(a)) = (self.selected, self.dens.area) else {
            return;
        };
        let s = self.dens.stats(&self.docs[i], a);
        self.dens.base = Some(s.channels.map(|c| c.mean));
        cx.notify();
    }

    /// Balances the Print or Flat engine so the measured area (a gray card) comes out neutral.
    fn neutralize_area(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(a)) = (self.selected, self.dens.area) else {
            return;
        };
        self.neutralize(i, a, "the measured area", cx);
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn densitometer_state(&self) -> String {
        let r3 = |r: [Reading; 3]| r.iter().map(|r| r.label()).collect::<Vec<_>>().join(" ");
        let mut out = format!(
            "densitometer: on={} pins={} area={} base={} relative={} size={} hide_points={}\n",
            self.dens.on,
            self.dens.pins.len(),
            self.dens.area.is_some(),
            if self.dens.base.is_some() {
                "set"
            } else {
                "estimated"
            },
            self.dens.relative,
            SIZES[self.dens.size].1,
            self.dens.hide_points,
        );
        let Some(i) = self.selected else {
            return out;
        };
        let d = &self.docs[i];
        let m = meter(d.doc());
        let region = self.region(d);
        let s = self.summary(d, &region);
        out += &format!(
            "dens {}: base={} dmin={} dmax={} range={} noise_limit={:.2}\n",
            region.label.to_lowercase(),
            r3(s.base),
            r3(self.shown(s.dmin, &s.base)),
            r3(self.shown(s.dmax, &s.base)),
            r3(s.range),
            m.noise_limit
        );
        let o3 = |o: Option<[String; 3]>| o.map_or("-".into(), |o| o.join(" ").trim().to_string());
        for (n, p) in self.dens.pins.iter().enumerate() {
            let r = point(&m, &d.doc().image, *p, self.dens.radius());
            out += &format!(
                "dens pin {}: {} out={}\n",
                n + 1,
                r3(self.shown(r, &s.base)),
                o3(self.output_at(d, *p))
            );
        }
        if let Some(a) = self.dens.area {
            let st = self.dens.stats(d, a);
            out += &format!(
                "dens area: mean={} range={}\n",
                r3(self.shown(st.channels.map(|c| c.mean), &s.base)),
                r3(st.channels.map(|c| c.range()))
            );
        }
        if let Some((f, _)) = self.dens.hover {
            let r = point(&m, &d.doc().image, f, self.dens.radius());
            out += &format!(
                "dens hover: {} out={}\n",
                r3(self.shown(r, &s.base)),
                o3(self.output_at(d, f))
            );
        }
        out
    }

    // ---- viewer overlays -----------------------------------------------------------------

    /// Pins, the measured area, the area being dragged and the loupe, over the image at
    /// `(x, y, w, h)` in the viewer.
    pub(super) fn densitometer_overlays(
        &self,
        (x, y, w, h): (f32, f32, f32, f32),
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(i) = self.selected else {
            return Vec::new();
        };
        let p = palette(cx);
        let d = &self.docs[i];
        let display = self.display();
        let mut out = Vec::new();
        let rect_el = |(rx, ry, rw, rh): (f32, f32, f32, f32), label: Option<&str>| {
            // Film rect to view rect: both corners, then sorted.
            let a = display.point((rx, ry));
            let b = display.point((rx + rw, ry + rh));
            let (vx, vy) = (a.0.min(b.0), a.1.min(b.1));
            let (vw, vh) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
            div()
                .absolute()
                .left(px(x + vx * w))
                .top(px(y + vy * h))
                .w(px((vw * w).max(1.0)))
                .h(px((vh * h).max(1.0)))
                .border_1()
                .border_color(p.warn)
                .bg(p.warn.opacity(0.08))
                .when_some(label, |e, l| {
                    e.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(px(2.))
                            .px_1()
                            .rounded(px(3.))
                            .bg(gpui_kit::black().opacity(0.65))
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.warn)
                            .child(l.to_string()),
                    )
                })
        };
        if let Some(a) = self.dens.area {
            out.push(rect_el(a, Some("Area")).into_any_element());
        }
        if let Some(super::Gesture::Sample { anchor, to }) = self.gesture {
            let o = display.inverse();
            let a = o.point(anchor);
            let b = o.point(to);
            let r = (
                a.0.min(b.0),
                a.1.min(b.1),
                (a.0 - b.0).abs(),
                (a.1 - b.1).abs(),
            );
            out.push(rect_el(r, None).into_any_element());
        }
        let pins = if self.dens.hide_points {
            &[][..]
        } else {
            &self.dens.pins[..]
        };
        for (n, f) in pins.iter().enumerate() {
            let (vx, vy) = display.point(*f);
            out.push(
                div()
                    .absolute()
                    .left(px(x + vx * w - 8.0))
                    .top(px(y + vy * h - 8.0))
                    .size(px(16.))
                    .rounded_full()
                    .border_2()
                    .border_color(p.warn)
                    .bg(gpui_kit::black().opacity(0.55))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(gpui_kit::white())
                    .child((n + 1).to_string())
                    .into_any_element(),
            );
        }
        if self.dens.on
            && let (Some((f, local)), Some(src)) = (self.dens.hover, d.rendered.clone())
        {
            out.push(
                self.loupe(d, f, local, src, (x, y, w, h), cx)
                    .into_any_element(),
            );
        }
        out
    }

    /// A magnified view under the pointer with the sample box and its readings.
    fn loupe(
        &self,
        d: &Doc,
        film: (f32, f32),
        local: (f32, f32),
        src: std::sync::Arc<RenderImage>,
        (_, _, w, h): (f32, f32, f32, f32),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let (vx, vy) = self.display().point(film);
        // Zoom over the viewer's scale, but keep the magnified image a sane size.
        let k = LOUPE_ZOOM.min(30_000.0 / w.max(h).max(1.0)).max(1.0);
        let (mw, mh) = (w * k, h * k);
        let (sw, _) = self
            .display()
            .size((d.doc().image.width as f32, d.doc().image.height as f32));
        let box_side = ((2 * self.dens.radius() + 1) as f32 * mw / sw.max(1.0)).max(4.0);
        let m = meter(d.doc());
        let base = self.base_now(d);
        let r = self.shown(point(&m, &d.doc().image, film, self.dens.radius()), &base);
        let out = self.output_at(d, film);
        let peaks = Self::focus_overlay(d)
            .filter(|_| self.focus_ui.peaking)
            .map(|o| o.peaks.clone());
        // Beside the pointer, flipped to stay inside the viewer.
        let b = self.viewer_bounds.get();
        let total_h = LOUPE + 26.0;
        let mut lx = local.0 + 18.0;
        let mut ly = local.1 + 18.0;
        if lx + LOUPE > f32::from(b.size.width) - 4.0 {
            lx = local.0 - 18.0 - LOUPE;
        }
        if ly + total_h > f32::from(b.size.height) - 4.0 {
            ly = local.1 - 18.0 - total_h;
        }
        let c = LOUPE / 2.0;
        tid(
            "loupe",
            div()
                .absolute()
                .left(px(lx))
                .top(px(ly))
                .w(px(LOUPE))
                .v_flex()
                .rounded(px(8.))
                .overflow_hidden()
                .border_1()
                .border_color(p.border)
                .bg(p.panel.opacity(0.96))
                .shadow_lg()
                .child(
                    div()
                        .relative()
                        .w(px(LOUPE))
                        .h(px(LOUPE))
                        .overflow_hidden()
                        .bg(p.viewer)
                        .child(
                            div()
                                .absolute()
                                .left(px(c - vx * mw))
                                .top(px(c - vy * mh))
                                .w(px(mw))
                                .h(px(mh))
                                .child(img(ImageSource::Render(src)).size_full()),
                        )
                        .children(peaks.map(|peaks| {
                            div()
                                .absolute()
                                .left(px(c - vx * mw))
                                .top(px(c - vy * mh))
                                .w(px(mw))
                                .h(px(mh))
                                .child(img(ImageSource::Render(peaks)).size_full())
                        }))
                        .child(
                            div()
                                .absolute()
                                .left(px(c - box_side / 2.0))
                                .top(px(c - box_side / 2.0))
                                .size(px(box_side))
                                .border_1()
                                .border_color(p.warn),
                        )
                        .children({
                            // Crosshair ticks pointing at the sample box from each side.
                            let gap = box_side / 2.0 + 3.0;
                            let len = 14.0f32.min(c - gap);
                            [
                                (c, c - gap - len, 1.0, len),
                                (c, c + gap, 1.0, len),
                                (c - gap - len, c, len, 1.0),
                                (c + gap, c, len, 1.0),
                            ]
                            .map(|(tx, ty, tw, th)| {
                                div()
                                    .absolute()
                                    .left(px(tx))
                                    .top(px(ty))
                                    .w(px(tw))
                                    .h(px(th))
                                    .bg(p.warn.opacity(0.8))
                            })
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .justify_between()
                        .px_1p5()
                        .py_1()
                        .text_role(TextRole::Caption, cx)
                        .numeric()
                        .children(r.iter().zip(channel_colors()).map(|(r, col)| {
                            div()
                                .h_flex()
                                .gap_0p5()
                                .child(div().size(px(6.)).rounded_full().bg(col))
                                .child(
                                    div()
                                        .text_color(if r.bound == Bound::Exact {
                                            p.fg
                                        } else {
                                            p.warn
                                        })
                                        .child(r.label()),
                                )
                        })),
                )
                .children(out.map(|o| {
                    tid(
                        "loupe-out",
                        div()
                            .h_flex()
                            .justify_between()
                            .px_1p5()
                            .pb_1()
                            .text_role(TextRole::Caption, cx)
                            .numeric()
                            .text_color(p.muted)
                            .child("Out")
                            .children(
                                o.into_iter()
                                    .filter(|c| !c.is_empty())
                                    .map(|c| div().text_color(p.fg).child(c)),
                            ),
                    )
                })),
        )
    }

    // ---- panel section -------------------------------------------------------------------

    /// The Densitometer section: shown while the tool is on or holds points or an area.
    pub(super) fn densitometer_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        if !self.dens.on && self.dens.pins.is_empty() && self.dens.area.is_none() {
            return panel;
        }
        let p = palette(cx);
        let off = tid(
            "dens-off",
            tool_button(
                "dens-off",
                IconName::X,
                "Put the densitometer away (clears points and area)",
            )
            .xsmall()
            .on_click(cx.listener(|this, _, _, cx| {
                this.dens.on = false;
                this.dens.hover = None;
                this.dens.pins.clear();
                this.dens.area = None;
                cx.notify();
            })),
        );
        let (head, open) = self.header(
            "Densitometer",
            IconName::Pipette,
            Some(off.into_any_element()),
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let d = &self.docs[i];
        let m = meter(d.doc());
        let region = self.region(d);
        let s = self.summary(d, &region);

        let mut seg = segmented(cx);
        for (n, (_, label)) in SIZES.iter().enumerate() {
            seg = seg.child(
                segment(
                    format!("dens-size-{label}"),
                    label,
                    None,
                    self.dens.size == n,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dens.size = n;
                    cx.notify();
                })),
            );
        }
        panel = panel
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .pb_1p5()
                    .child(tid(
                        "dens-tool",
                        tool_button(
                            "dens-tool",
                            IconName::Pipette,
                            "Sample in the viewer: click pins a point, drag measures an area",
                        )
                        .xsmall()
                        .toggle_on(self.dens.on, IconName::Pipette, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_densitometer(cx))),
                    ))
                    .child(div().flex_1().child(seg)),
            )
            .child(
                div().py_0p5().child(tid(
                    "dens-relative",
                    checkbox("dens-relative")
                        .label("Over film base (net density)")
                        .checked(self.dens.relative)
                        .on_click(cx.listener(|this, _: &bool, _, cx| {
                            this.dens.relative = !this.dens.relative;
                            cx.notify();
                        })),
                )),
            )
            .child(
                div().py_0p5().child(tid(
                    "dens-peaking",
                    checkbox("dens-peaking")
                        .label("Focus peaking in the loupe")
                        .checked(self.focus_ui.peaking)
                        .on_click(
                            cx.listener(|this, _: &bool, _, cx| this.toggle_focus_peaking(cx)),
                        ),
                )),
            )
            .child(
                div().py_0p5().child(tid(
                    "dens-hide-points",
                    checkbox("dens-hide-points")
                        .label("Hide points on the image")
                        .checked(self.dens.hide_points)
                        .on_click(cx.listener(|this, _: &bool, _, cx| {
                            this.dens.hide_points = !this.dens.hide_points;
                            cx.notify();
                        })),
                )),
            );

        // The table.
        let head_row = |label: String| {
            div()
                .h_flex()
                .pt_2()
                .pb_0p5()
                .text_role(TextRole::Caption, cx)
                .font_semibold()
                .text_color(p.muted)
                .child(div().flex_1().min_w_0().truncate().child(label))
                .children(
                    ["R", "G", "B"]
                        .into_iter()
                        .zip(channel_colors())
                        .map(|(l, col)| {
                            div()
                                .w(px(46.))
                                .h_flex()
                                .justify_end()
                                .gap_1()
                                .child(div().size(px(6.)).rounded_full().bg(col))
                                .child(l)
                        }),
                )
        };
        let row = |id: String, label: String, r: [Reading; 3], trailing: Option<AnyElement>| {
            tid(
                &id,
                div()
                    .id(SharedString::from(id.clone()))
                    .h_flex()
                    .py(px(1.))
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(p.muted)
                            .child(label),
                    )
                    .children(r.iter().map(|r| {
                        div()
                            .w(px(46.))
                            .text_right()
                            .text_color(if r.bound == Bound::Exact {
                                p.fg
                            } else {
                                p.warn
                            })
                            .child(r.label())
                    }))
                    .child(div().w(px(20.)).h_flex().justify_end().children(trailing)),
            )
        };
        // Color Info: the output values under a point, beneath its densities.
        let out_row = |id: String, label: &'static str, o: [String; 3]| {
            tid(
                &id,
                div()
                    .id(SharedString::from(id.clone()))
                    .h_flex()
                    .pb(px(2.))
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .child(div().flex_1().min_w_0().truncate().pl_2().child(label))
                    .children(
                        o.into_iter()
                            .map(|c| div().w(px(46.)).text_right().child(c)),
                    )
                    .child(div().w(px(20.))),
            )
        };
        let base_label = if s.base_set {
            "Base (area)"
        } else {
            "Base (est.)"
        };
        panel = panel
            .child(head_row(region.label.clone()))
            .child(row("dens-base".into(), base_label.into(), s.base, None))
            .child(row(
                "dens-dmin".into(),
                "Dmin".into(),
                self.shown(s.dmin, &s.base),
                None,
            ))
            .child(row(
                "dens-dmax".into(),
                "Dmax".into(),
                self.shown(s.dmax, &s.base),
                None,
            ))
            .child(row("dens-range".into(), "Range".into(), s.range, None));

        if let Some(a) = self.dens.area {
            let st = self.dens.stats(d, a);
            let clear = tid(
                "dens-area-clear",
                tool_button("dens-area-clear", IconName::X, "Clear the area")
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dens.area = None;
                        cx.notify();
                    })),
            );
            let modern = matches!(
                develop::adjustments(&d.setting()),
                Adjustments::Negative { .. }
            ) && !develop::is_gray(&d.setting());
            panel = panel
                .child(head_row("Area".into()))
                .child(row(
                    "dens-area-mean".into(),
                    "Mean".into(),
                    self.shown(st.channels.map(|c| c.mean), &s.base),
                    Some(clear.into_any_element()),
                ))
                .child(row(
                    "dens-area-range".into(),
                    "Range".into(),
                    st.channels.map(|c| c.range()),
                    None,
                ))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_1()
                        .pt_1()
                        .child(tid(
                            "dens-set-base",
                            button(
                                "dens-set-base",
                                ButtonKind::Secondary,
                                ButtonSize::XSmall,
                                cx,
                            )
                            .label("Use as film base")
                            .on_click(cx.listener(|this, _, _, cx| this.base_from_area(cx))),
                        ))
                        .child(tid(
                            "dens-neutralize",
                            button(
                                "dens-neutralize",
                                ButtonKind::Secondary,
                                ButtonSize::XSmall,
                                cx,
                            )
                            .label("Neutral gray")
                            .tooltip(
                                "Balance the Print or Flat engine so this area comes out neutral",
                            )
                            .unavailable(!modern)
                            .on_click(cx.listener(|this, _, _, cx| this.neutralize_area(cx))),
                        )),
                );
        }
        if s.base_set {
            panel = panel.child(
                div().pt_1().child(tid(
                    "dens-auto-base",
                    button("dens-auto-base", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::RefreshCw))
                        .label("Estimate film base again")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dens.base = None;
                            cx.notify();
                        })),
                )),
            );
        }

        if !self.dens.pins.is_empty() {
            panel = panel.child(head_row("Points".into()));
            for (n, f) in self.dens.pins.iter().enumerate() {
                let r = self.shown(point(&m, &d.doc().image, *f, self.dens.radius()), &s.base);
                let remove = tid(
                    format!("dens-pin-x-{}", n + 1),
                    tool_button(("dens-pin-x", n), IconName::X, "Remove this point")
                        .xsmall()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if n < this.dens.pins.len() {
                                this.dens.pins.remove(n);
                            }
                            cx.notify();
                        })),
                );
                panel = panel.child(row(
                    format!("dens-pin-{}", n + 1),
                    format!("{}", n + 1),
                    r,
                    Some(remove.into_any_element()),
                ));
                if let Some(o) = self.output_at(d, *f) {
                    panel = panel.child(out_row(format!("dens-pin-out-{}", n + 1), "output", o));
                }
            }
        }
        if self.dens.pins.is_empty() && self.dens.area.is_none() {
            panel = panel.child(div().text_role(TextRole::Caption, cx).text_color(p.muted).pt_2().child(
                "Click the image to pin a point (up to 8), drag to measure an area. Alt-drag pans.",
            ));
        }
        panel.child(
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .pt_2()
                .child(format!(
                    "Scanner RGB density, not Status M. ≤: clipped, the density is at most this. \
                 >: past the noise limit, D {:.2}. Dmin and Dmax are the 1st and 99th percentiles. \
                 Output: the 8-bit values an export holds there.",
                    m.noise_limit
                )),
        )
    }
}

/// Dot colors for the R, G and B columns.
fn channel_colors() -> [Hsla; 3] {
    [
        rgb(0xe5484d).into(),
        rgb(0x46a758).into(),
        rgb(0x3e8ef7).into(),
    ]
}

#[cfg(test)]
mod tests {
    use flexdrum_imaging::density::Densitometer;
    use flexdrum_imaging::image::Image;
    use flextight::frames::FRAMES_848;
    use flextight::scanner::{ScanRequest, Scanner};
    use flextight::sim::{Sim848, test_chart};

    /// The simulator's film has a known transmittance at every point; readings of its scan
    /// match the density of that transmittance.
    #[test]
    fn readings_match_the_simulated_film() {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut scanner = Scanner::open(Box::new(Sim848::new(test_chart))).unwrap();
        let mut req = ScanRequest::whole_frame(frame);
        req.dpi = Some(800.0);
        let a = scanner.acquire(&req, &mut ()).unwrap();
        let img = Image::from_interleaved(a.width as usize, a.data);
        let dpi = a.info.plan.dpi;
        let y0 = a.info.plan.y as usize;
        let m = Densitometer::new(a.info.white_target, 16.0);
        let mut checked = 0;
        // Cell centers of the chart's 0.25 cm grid, clear of its lines.
        for &(xc, yc) in &[
            (1.125f32, 1.125f32),
            (3.125, 2.625),
            (5.375, 4.125),
            (2.125, 5.125),
        ] {
            let (x, y) = (
                (xc * dpi / 2.54) as usize,
                ((yc * dpi / 2.54) as usize).saturating_sub(y0),
            );
            if y >= img.height || x >= img.width {
                continue;
            }
            let r = m.point(&img, x, y, 2);
            for (c, r) in r.iter().enumerate() {
                let want = -test_chart(xc, yc, c).log10();
                assert!(
                    (r.d - want).abs() < 0.01,
                    "({xc},{yc}) c{c}: read {r:?}, want {want:.3}"
                );
            }
            checked += 1;
        }
        assert!(checked >= 3, "only {checked} points inside the scan");
    }
}
