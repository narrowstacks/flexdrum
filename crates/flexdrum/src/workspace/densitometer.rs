//! The densitometer: per-channel density readings on the linear scan. A viewer tool samples under
//! the pointer (with a loupe), pins points and measures dragged areas, which belong to the
//! picture they were placed on (`marks`). A card over the viewer lists their readings and what to
//! do with them (`card`); the Densitometer section in Info has the frame's (or the selected
//! crop's) film base, Dmin, Dmax and range. The math is `flexdrum_imaging::density`. Points and
//! the loupe also show FlexColor's Color Info: the output values there, as an export of the
//! document would hold them (`flexdrum_imaging::color::output_sample`).

mod card;
mod marks;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use flexdrum_imaging::color;
use flexdrum_imaging::cube_look::{self, Presence};
use flexdrum_imaging::density::{AreaStats, Bound, Densitometer, PixelRect, Reading, WHITE_TARGET};
use flexdrum_imaging::develop;
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::helpers::Rounding8;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::pipeline::Engine;
use flexdrum_imaging::settings::ImageSetting;
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::viewer::display_size;
use super::{Doc, Workspace};
use crate::doc::Kind;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};
use flexdrum_imaging::ScanDocumentExt;

pub(super) use card::{Spot, WIDTH as CARD_WIDTH};
use marks::Marks;

/// x, y, w, h in fractions of an image.
type Rect = (f32, f32, f32, f32);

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
/// The sample size at first: 5x5.
const DEFAULT_SIZE: usize = 2;
/// Pixels an area statistic looks at, at most (larger areas are strided).
const MAX_SAMPLES: usize = 400_000;
/// Loupe side and magnification over the viewer's scale, points.
const LOUPE: f32 = 132.0;
const LOUPE_ZOOM: f32 = 6.0;

/// A document's id, its setting, whether its LUT is at hand, and the per-pixel look of these.
type Look = (u64, ImageSetting, Presence, Arc<dyn Engine>);

/// The densitometer's state in the window.
pub(super) struct Densi {
    /// The viewer tool is active: clicks pin points, drags measure areas, and the card and the
    /// points show.
    pub on: bool,
    /// Under the pointer: the film point and the viewer-local position.
    pub hover: Option<((f32, f32), (f32, f32))>,
    /// The points, area and film base of each picture, and the sample size.
    store: marks::Store,
    /// The document and the spot of it that the card's actions work on.
    sel: Option<(u64, Spot)>,
    /// Show densities over film base (net) instead of gross.
    pub relative: bool,
    /// Pinned points are not drawn over the image (FlexColor's "Hide sample points").
    pub hide_points: bool,
    /// The card shows its options.
    options: bool,
    /// The card is in front of the tools' cards: the last one that the user opened or pressed is.
    pub front: bool,
    /// The card's height when it was last drawn, points: the crops' labels keep clear of it.
    card_h: Rc<Cell<f32>>,
    cache: RefCell<HashMap<(u64, PixelRect), AreaStats>>,
    /// The per-pixel look Color Info renders with, for a document and its setting.
    look: RefCell<Option<Look>>,
    reads: card::ReadsCache,
}

impl Densi {
    /// The state at start, with the marks and the sample size of earlier sessions.
    pub fn load() -> Densi {
        Densi {
            on: false,
            hover: None,
            store: marks::Store::load(),
            sel: None,
            relative: false,
            hide_points: false,
            options: false,
            front: true,
            card_h: Rc::default(),
            cache: RefCell::default(),
            look: RefCell::default(),
            reads: card::ReadsCache::default(),
        }
    }

    fn size(&self) -> usize {
        self.store.size()
    }

    pub fn radius(&self) -> usize {
        SIZES[self.size()].0
    }

    /// The points, area and film base placed on `d`.
    fn marks(&self, d: &Doc) -> &Marks {
        self.store.get(d)
    }

    /// The selected spot of `d`.
    fn selected(&self, d: &Doc) -> Option<Spot> {
        let (_, spot) = self.sel.filter(|(id, _)| *id == d.id)?;
        let m = self.marks(d);
        let there = match spot {
            Spot::Point(n) => n < m.points.len(),
            Spot::Area => m.area.is_some(),
        };
        there.then_some(spot)
    }

    /// Document `doc` is the Library's virtual copy `scan`.
    pub fn is_copy(&mut self, doc: u64, scan: i64) {
        self.store.is_copy(doc, scan);
    }

    /// `d` was saved at `path`, which may not be the file it came from: keep its marks with it.
    pub fn saved(&mut self, d: &Doc, path: &Path) {
        self.store.keep_at(d, path);
    }

    /// Statistics over a film-space rect of `d`, cached per document and pixel rect.
    pub(super) fn stats(&self, d: &Doc, rect: Rect) -> AreaStats {
        let img = d.pixels();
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

/// Color Info's output values: 8-bit codes rounded as exports round them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Output {
    code: [u8; 3],
    /// Gray output: the codes are equal.
    gray: bool,
}

impl Output {
    fn new(v: [u16; 3], gray: bool, rounding: Rounding8) -> Output {
        // A dither is a pattern, not a value: show the nearest code.
        let r = if rounding == Rounding8::Dither {
            Rounding8::Round
        } else {
            rounding
        };
        Output {
            code: v.map(|v| r.to8(v, 0, 0)),
            gray,
        }
    }

    /// The values as shown: the codes, or for gray output the code and its dot percentage
    /// (FlexColor's K).
    fn cells(&self) -> Vec<String> {
        if self.gray {
            let k = (255 - u32::from(self.code[0])) * 100 / 255;
            vec![self.code[0].to_string(), format!("{k}%")]
        } else {
            self.code.iter().map(u8::to_string).collect()
        }
    }

    /// The values on one line, with the K of gray output named.
    fn label(&self) -> String {
        self.cells().join(if self.gray { " K " } else { " " })
    }
}

/// What a frame summary covers: the selected crop of a preview, or the whole document.
struct Region {
    label: String,
    rect: Rect,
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
                label: {
                    let crop = n + 1;
                    t!("dens-crop", crop = crop)
                },
                rect: (c.x, c.y, c.w, c.h),
            };
        }
        Region {
            label: t!("dens-frame"),
            // What the picture shows of a cropped scan.
            rect: (d.scan_crop()).map_or((0.0, 0.0, 1.0, 1.0), |c| (c.x, c.y, c.w, c.h)),
        }
    }

    fn summary(&self, d: &Doc, region: &Region) -> Summary {
        let s = self.dens.stats(d, region.rect);
        // The estimate looks at the whole document: the rebate is outside a crop.
        let whole = self.dens.stats(d, (0.0, 0.0, 1.0, 1.0));
        let (base, base_set) = match self.dens.marks(d).base {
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

    /// Color Info's output values at a film point of `d`: see [`Self::output_of`].
    fn output_at(&self, d: &Doc, film: (f32, f32)) -> Option<Output> {
        let img = d.pixels();
        let (x, y) = pixel_at(img, film);
        let patch = PixelRect::around(x, y, self.dens.radius(), img.width, img.height).pixels(img);
        self.output_of(d, &patch)
    }

    /// The output values of linear pixels of `d`: rendered with the document's look and converted
    /// like its export. None when the export conversion cannot be built, and until the render of
    /// the picture has read its LUT.
    fn output_of(&self, d: &Doc, patch: &[[u16; 3]]) -> Option<Output> {
        let s = d.setting();
        let lut = cube_look::presence(&s);
        if lut == Presence::Unread {
            return None;
        }
        let gray = develop::is_gray(&s);
        let conv = self.export_color().conversion_for(&s).ok()?;
        let mut look = self.dens.look.borrow_mut();
        let engine = match &*look {
            Some((id, cached, l, e)) if (*id, *l) == (d.id, lut) && *cached == s => e.clone(),
            _ => {
                let e: Arc<dyn Engine> =
                    Arc::from(develop::look_engine(&s, d.doc().dark_std_dev()));
                *look = Some((d.id, s, lut, e.clone()));
                e
            }
        };
        let v = color::output_sample(engine.as_ref(), &conv, patch);
        Some(Output::new(v, gray, self.settings.export_rounding))
    }

    /// `r` as shown: net of the base when the section asks for it.
    fn shown(&self, r: [Reading; 3], base: &[Reading; 3]) -> [Reading; 3] {
        if self.dens.relative {
            std::array::from_fn(|c| r[c].minus(base[c]))
        } else {
            r
        }
    }

    /// Changes the marks of the selected picture, and keeps them.
    fn edit_marks(&mut self, change: impl FnOnce(&mut Marks)) {
        if let Some(i) = self.selected {
            change(self.dens.store.get_mut(&self.docs[i]));
            self.dens.store.keep(&self.docs[i]);
        }
    }

    pub(super) fn toggle_densitometer(&mut self, cx: &mut Context<Self>) {
        self.dens.on = !self.dens.on;
        self.dens.hover = None;
        if self.dens.on {
            self.dens.front = true;
            self.collapsed.remove("Densitometer");
            // One tool takes the clicks in the viewer.
            self.end_cropping(cx);
            self.neg_ui.picking = false;
            self.close_target();
            self.tone.tool = None;
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Film point under a window position, when it is over the selected image.
    pub(super) fn film_point(&self, view: (f32, f32)) -> Option<(f32, f32)> {
        if !(0.0..=1.0).contains(&view.0) || !(0.0..=1.0).contains(&view.1) {
            return None;
        }
        Some(self.docs[self.selected?].film_at(view))
    }

    pub(super) fn dens_hover(&mut self, view: Option<(f32, f32)>, local: (f32, f32)) {
        self.dens.hover = view.and_then(|v| self.film_point(v)).map(|f| (f, local));
    }

    /// A click (`to` close to `anchor`) pins a point; a drag measures the area. Either is then
    /// the selected spot. View coords.
    pub(super) fn dens_sample(&mut self, anchor: (f32, f32), to: (f32, f32), click: bool) {
        let Some(i) = self.selected else { return };
        let d = &self.docs[i];
        let a = d.film_at((anchor.0.clamp(0.0, 1.0), anchor.1.clamp(0.0, 1.0)));
        let m = self.dens.store.get_mut(d);
        let spot = if click {
            if m.points.len() >= MAX_PINS {
                self.tell_here(t!("status-dens-pins-full", max = MAX_PINS));
                return;
            }
            m.points.push(a);
            Spot::Point(m.points.len() - 1)
        } else {
            let b = d.film_at((to.0.clamp(0.0, 1.0), to.1.clamp(0.0, 1.0)));
            let (x, y) = (a.0.min(b.0), a.1.min(b.1));
            m.area = Some((x, y, (a.0 - b.0).abs(), (a.1 - b.1).abs()));
            Spot::Area
        };
        self.dens.sel = Some((d.id, spot));
        self.dens.store.keep(d);
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn densitometer_state(&self) -> String {
        let r3 = |r: [Reading; 3]| r.map(Reading::label).join(" ");
        let none = Marks::default();
        let doc = self.selected.map(|i| &self.docs[i]);
        let marks = doc.map_or(&none, |d| self.dens.marks(d));
        let mut out = format!(
            "densitometer: on={} pins={} area={} base={} relative={} size={} hide_points={} sel={:?} at={:.3?}\n",
            self.dens.on,
            marks.points.len(),
            marks.area.is_some(),
            if marks.base.is_some() {
                "set"
            } else {
                "estimated"
            },
            self.dens.relative,
            SIZES[self.dens.size()].1,
            self.dens.hide_points,
            doc.and_then(|d| self.dens.selected(d)),
            marks.points,
        );
        let Some(d) = doc else {
            return out;
        };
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
        out += &self.spots_state(d, &s.base);
        if let Some((f, _)) = self.dens.hover {
            let r = point(&m, d.pixels(), f, self.dens.radius());
            out += &format!(
                "dens hover: {} out={}\n",
                r3(self.shown(r, &s.base)),
                self.output_at(d, f).map_or("-".into(), |o| o.label())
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
        let Some(i) = self.selected.filter(|_| self.dens.on) else {
            return Vec::new();
        };
        let p = palette(cx);
        let d = &self.docs[i];
        let marks = self.dens.marks(d);
        let sel = self.dens.selected(d);
        let mut out = Vec::new();
        let rect_el = |(rx, ry, rw, rh): (f32, f32, f32, f32), label: Option<&str>| {
            // Film rect to view rect: both corners, then sorted.
            let a = d.view_at((rx, ry));
            let b = d.view_at((rx + rw, ry + rh));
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
        if let Some(a) = marks.area {
            let area = t!("dens-area");
            out.push(rect_el(a, Some(&area)).into_any_element());
        }
        if let Some(super::Gesture::Sample { anchor, to }) = self.gesture {
            let a = d.film_at(anchor);
            let b = d.film_at(to);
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
            &marks.points[..]
        };
        for (n, f) in pins.iter().enumerate() {
            let (vx, vy) = d.view_at(*f);
            if !(0.0..=1.0).contains(&vx) || !(0.0..=1.0).contains(&vy) {
                continue;
            }
            // The selected point is larger, on a solid ground.
            let on = sel == Some(Spot::Point(n));
            let side = if on { 20.0 } else { 16.0 };
            out.push(
                div()
                    .absolute()
                    .left(px(x + vx * w - side / 2.0))
                    .top(px(y + vy * h - side / 2.0))
                    .size(px(side))
                    .rounded_full()
                    .border_2()
                    .border_color(if on { gpui_kit::white() } else { p.warn })
                    .bg(if on {
                        p.accent
                    } else {
                        gpui_kit::black().opacity(0.55)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(if on { p.accent_fg } else { gpui_kit::white() })
                    .child((n + 1).to_string())
                    .into_any_element(),
            );
        }
        if let (Some((f, local)), Some(src)) = (self.dens.hover, d.rendered.clone()) {
            out.push(
                self.loupe(d, f, local, src, (x, y, w, h), cx)
                    .into_any_element(),
            );
        }
        // With the tools' cards on the picture, it is one of them (`tool_cards`).
        if !self.cards_show() {
            out.extend(self.densitometer_card(cx));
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
        let (vx, vy) = d.view_at(film);
        // Zoom over the viewer's scale, but keep the magnified image a sane size.
        let k = LOUPE_ZOOM.min(30_000.0 / w.max(h).max(1.0)).max(1.0);
        let (mw, mh) = (w * k, h * k);
        // The picture's own pixels across.
        let sw = display_size(d).0 * d.doc().image.width() as f32 / d.view().width.max(1) as f32;
        let box_side = ((2 * self.dens.radius() + 1) as f32 * mw / sw.max(1.0)).max(4.0);
        let m = meter(d.doc());
        let base = self.base_now(d);
        let r = self.shown(point(&m, d.pixels(), film, self.dens.radius()), &base);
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
                            .child(t!("dens-out"))
                            .children(
                                o.cells()
                                    .into_iter()
                                    .map(|c| div().text_color(p.fg).child(c)),
                            ),
                    )
                })),
        )
    }

    // ---- panel section -------------------------------------------------------------------

    /// The Densitometer section, shown while the tool is on: the film base, Dmin, Dmax and range
    /// of the frame or the selected crop. The points and the area are in the viewer's card.
    pub(super) fn densitometer_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected.filter(|_| self.dens.on) else {
            return panel;
        };
        let p = palette(cx);
        // What the numbers mean goes in the section's info card (issue 721).
        let (head, open) =
            self.header_with_help("Densitometer", Some(t!("dens-frame-note").into()), None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let d = &self.docs[i];
        let region = self.region(d);
        let s = self.summary(d, &region);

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
        let row = |id: String, label: String, r: [Reading; 3]| {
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
                    })),
            )
        };
        let base_label = if s.base_set {
            t!("dens-base-area")
        } else {
            t!("dens-base-estimated")
        };
        panel = panel
            .child(head_row(region.label.clone()))
            .child(row("dens-base".into(), base_label, s.base))
            .child(row(
                "dens-dmin".into(),
                t!("dens-dmin"),
                self.shown(s.dmin, &s.base),
            ))
            .child(row(
                "dens-dmax".into(),
                t!("dens-dmax"),
                self.shown(s.dmax, &s.base),
            ))
            .child(row("dens-range".into(), t!("dens-range"), s.range));

        if s.base_set {
            panel = panel.child(
                div().pt_1().child(tid(
                    "dens-auto-base",
                    button("dens-auto-base", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::RefreshCw))
                        .label(t!("dens-auto-base"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.edit_marks(|m| m.base = None);
                            cx.notify();
                        })),
                )),
            );
        }

        panel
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
