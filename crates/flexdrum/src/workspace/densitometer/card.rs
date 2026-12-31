//! The densitometer's card over the viewer: what each point and the measured area read, in words
//! and numbers, and what to do with the selected one (make it neutral, set the black or white
//! point there, find it on the curve, take the film base from it). It shows in every mode while
//! the tool is on, because the points mean nothing without their readings.

use std::cell::RefCell;
use std::rc::Rc;

use flexdrum_imaging::cube_look::{self, Presence};
use flexdrum_imaging::density::{Bound, PixelRect, Reading};
use flexdrum_imaging::develop;
use flexdrum_imaging::helpers::Rounding8;
use flexdrum_imaging::icc::ColorOptions;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tone::Pick;
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{MAX_SAMPLES, Output, Rect, SIZES, channel_colors, meter, pixel_at};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::dock::INSET;
use crate::widgets::{
    ButtonKind, ButtonSize, ToggleOn, Unavailable, button, checkbox, info_button, segment,
    segmented, tool_button,
};
use crate::workspace::help_panel::help_id;
use crate::workspace::testid::tid;
use crate::workspace::tools::Tool;
use crate::workspace::{Doc, Mode, Workspace};

pub(in crate::workspace) const WIDTH: f32 = 304.0;
/// Column widths of the output values and the density.
const CODE_W: f32 = 31.0;
const D_W: f32 = 44.0;
/// The viewer's height the rows leave free: the card's other parts, and the bar at the bottom.
const ROWS_CLEAR: f32 = 330.0;
/// Pointer distance (points) that grabs a point.
const GRAB: f32 = 10.0;
/// Pixels an area's output values look at, at most.
const OUT_SAMPLES: usize = 4096;
/// Output codes this close to each other read as neutral.
const NEUTRAL_SPREAD: u8 = 5;

/// What the card's actions work on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Spot {
    Point(usize),
    Area,
}

/// What a spot reads: its gross densities, and its output values when the export conversion works.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SpotRead {
    pub d: [Reading; 3],
    pub out: Option<Output>,
}

/// Everything the readings are made from.
#[derive(Clone, PartialEq)]
struct ReadsKey {
    doc: u64,
    /// Width and height of the pixels read: a small copy stands in until the file is loaded.
    pixels: (usize, usize),
    setting: ImageSetting,
    lut: Presence,
    color: ColorOptions,
    rounding: Rounding8,
    size: usize,
    pins: Vec<(f32, f32)>,
    area: Option<Rect>,
}

/// The readings of a picture's spots, in the card's order.
type Reads = Rc<Vec<(Spot, SpotRead)>>;

/// The readings last shown, so a hover that draws the viewer again does not compute them again.
#[derive(Default)]
pub(super) struct ReadsCache(RefCell<Option<(ReadsKey, Reads)>>);

/// How light an output value is, for the card's words. The ids name Fluent variants.
fn tone_id(code: [u8; 3]) -> &'static str {
    let luma = (u32::from(code[0]) + 2 * u32::from(code[1]) + u32::from(code[2])) / 4;
    if code.iter().all(|&c| c >= 254) {
        "white"
    } else if code.iter().all(|&c| c <= 1) {
        "black"
    } else if luma < 64 {
        "shadow"
    } else if luma < 192 {
        "midtone"
    } else {
        "highlight"
    }
}

/// The color an output value leans to: a primary when one channel stands out above the others,
/// its complement when one falls below them. `none` for gray output and for plain black or white.
fn tint_id(out: &Output) -> &'static str {
    let [r, g, b] = out.code;
    if out.gray || matches!(tone_id(out.code), "white" | "black") {
        return "none";
    }
    let (min, max) = (r.min(g).min(b), r.max(g).max(b));
    if max - min <= NEUTRAL_SPREAD {
        return "neutral";
    }
    let mid = u16::from(r) + u16::from(g) + u16::from(b) - u16::from(min) - u16::from(max);
    let at = |v: u8| out.code.iter().position(|&c| c == v).unwrap_or(0);
    if mid * 2 <= u16::from(min) + u16::from(max) {
        ["red", "green", "blue"][at(max)]
    } else {
        ["cyan", "magenta", "yellow"][at(min)]
    }
}

/// The one density of a spot: the mean of its channels, a bound when any of them is.
fn mean_density(d: [Reading; 3]) -> Reading {
    let has = |b| d.iter().any(|r| r.bound == b);
    Reading {
        d: d.iter().map(|r| r.d).sum::<f32>() / 3.0,
        bound: if has(Bound::AtLeast) {
            Bound::AtLeast
        } else if has(Bound::AtMost) {
            Bound::AtMost
        } else {
            Bound::Exact
        },
    }
}

/// The density between the thinnest and the densest of `reads`; None for fewer than two.
fn spread(reads: &[(Spot, SpotRead)]) -> Option<Reading> {
    let d: Vec<Reading> = reads.iter().map(|(_, r)| mean_density(r.d)).collect();
    let thin = d.iter().min_by(|a, b| a.d.total_cmp(&b.d))?;
    let dense = d.iter().max_by(|a, b| a.d.total_cmp(&b.d))?;
    let exact = thin.bound == Bound::Exact && dense.bound == Bound::Exact;
    (d.len() > 1).then_some(Reading {
        d: dense.d - thin.d,
        bound: if exact { Bound::Exact } else { Bound::AtLeast },
    })
}

/// The point left selected when point `gone` of `n` is removed: the next one, else the last.
fn after_removal(gone: usize, n: usize) -> Option<Spot> {
    (n > 1).then(|| Spot::Point(gone.min(n - 2)))
}

impl Workspace {
    /// The film-space rect a spot covers: a point's sample box, or the area.
    fn spot_rect(&self, d: &Doc, spot: Spot) -> Option<Rect> {
        match spot {
            Spot::Area => self.dens.marks(d).area,
            Spot::Point(n) => {
                let p = *self.dens.marks(d).points.get(n)?;
                let img = d.pixels();
                let (x, y) = pixel_at(img, p);
                let r = PixelRect::around(x, y, self.dens.radius(), img.width, img.height);
                let (w, h) = (img.width as f32, img.height as f32);
                Some((
                    r.x0 as f32 / w,
                    r.y0 as f32 / h,
                    (r.x1 - r.x0) as f32 / w,
                    (r.y1 - r.y0) as f32 / h,
                ))
            }
        }
    }

    /// What the points and the area of `d` read, in the card's order.
    pub(super) fn spot_reads(&self, d: &Doc) -> Reads {
        let key = ReadsKey {
            doc: d.id,
            pixels: (d.pixels().width, d.pixels().height),
            lut: cube_look::presence(&d.setting()),
            setting: d.setting(),
            color: self.export_color(),
            rounding: self.settings.export_rounding,
            size: self.dens.size(),
            pins: self.dens.marks(d).points.clone(),
            area: self.dens.marks(d).area,
        };
        let mut cache = self.dens.reads.0.borrow_mut();
        if let Some((k, reads)) = &*cache
            && *k == key
        {
            return reads.clone();
        }
        let m = meter(d.doc());
        let mut reads: Vec<(Spot, SpotRead)> = key
            .pins
            .iter()
            .enumerate()
            .map(|(n, &p)| {
                let read = SpotRead {
                    d: super::point(&m, d.pixels(), p, self.dens.radius()),
                    out: self.output_at(d, p),
                };
                (Spot::Point(n), read)
            })
            .collect();
        if let Some(a) = key.area {
            let img = d.pixels();
            let patch = PixelRect::from_fractions(a, img.width, img.height)
                .pixels_at_most(img, OUT_SAMPLES);
            let read = SpotRead {
                d: self.dens.stats(d, a).channels.map(|c| c.mean),
                out: self.output_of(d, &patch),
            };
            reads.push((Spot::Area, read));
        }
        let reads = Rc::new(reads);
        *cache = Some((key, reads.clone()));
        reads
    }

    /// The point drawn within reach of a viewer-local position, for a click to select or drag.
    pub(in crate::workspace) fn point_at(&self, local: (f32, f32)) -> Option<usize> {
        if self.dens.hide_points {
            return None;
        }
        let (x, y, w, h) = self.selected_rect()?;
        let d = &self.docs[self.selected?];
        self.dens
            .marks(d)
            .points
            .iter()
            .enumerate()
            .map(|(n, &p)| (n, d.view_at(p)))
            // A cropped scan can leave a point out: it is not drawn.
            .filter(|(_, (vx, vy))| (0.0..=1.0).contains(vx) && (0.0..=1.0).contains(vy))
            .map(|(n, (vx, vy))| (n, (x + vx * w - local.0).hypot(y + vy * h - local.1)))
            .filter(|&(_, far)| far <= GRAB)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(n, _)| n)
    }

    pub(in crate::workspace) fn select_spot(&mut self, spot: Spot) {
        self.dens.sel = self.selected.map(|i| (self.docs[i].id, spot));
    }

    /// The densitometer has a point or the area selected.
    pub(in crate::workspace) fn spot_selected(&self) -> bool {
        self.dens.on
            && self.mode().shows_viewer()
            && self
                .selected
                .is_some_and(|i| self.dens.selected(&self.docs[i]).is_some())
    }

    /// Where point `n` of the selected picture shows (0..1 of the shown image).
    pub(in crate::workspace) fn point_in_view(&self, n: usize) -> Option<(f32, f32)> {
        let d = &self.docs[self.selected?];
        Some(d.view_at(*self.dens.marks(d).points.get(n)?))
    }

    /// Moves point `n` to a view point (0..1 of the shown image).
    pub(in crate::workspace) fn move_point(&mut self, n: usize, to: (f32, f32)) {
        let Some(d) = self.selected.map(|i| &self.docs[i]) else {
            return;
        };
        let p = d.film_at((to.0.clamp(0.0, 1.0), to.1.clamp(0.0, 1.0)));
        if let Some(point) = self.dens.store.get_mut(d).points.get_mut(n) {
            *point = p;
        }
    }

    /// The drag of a point ended: keep its new place.
    pub(in crate::workspace) fn point_moved(&mut self) {
        self.edit_marks(|_| {});
    }

    /// Removes the selected point or the area. False when the viewer does not show, or the
    /// densitometer is off or has none selected, so the Delete key goes to the crop.
    pub(in crate::workspace) fn remove_spot(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(d) = self
            .selected
            .filter(|_| self.dens.on && self.mode().shows_viewer())
            .map(|i| &self.docs[i])
        else {
            return false;
        };
        let Some(spot) = self.dens.selected(d) else {
            return false;
        };
        let (id, points) = (d.id, self.dens.marks(d).points.len());
        self.edit_marks(|m| match spot {
            Spot::Area => m.area = None,
            Spot::Point(n) => {
                m.points.remove(n);
            }
        });
        self.dens.sel = match spot {
            Spot::Area => None,
            Spot::Point(n) => after_removal(n, points).map(|s| (id, s)),
        };
        cx.notify();
        true
    }

    /// The selected document and the film-space rect of the selected spot.
    fn chosen(&self) -> Option<(usize, Rect)> {
        let i = self.selected?;
        let d = &self.docs[i];
        Some((i, self.spot_rect(d, self.dens.selected(d)?)?))
    }

    fn spot_neutral(&mut self, cx: &mut Context<Self>) {
        let Some((i, rect)) = self.chosen() else {
            return;
        };
        if develop::engine(&self.docs[i].setting()) == EngineKind::Classic {
            self.neutral_pick(i, rect, cx);
        } else {
            let what = match self.dens.selected(&self.docs[i]) {
                Some(Spot::Area) => "measured",
                _ => "point",
            };
            self.neutralize(i, rect, what, cx);
        }
    }

    fn spot_level(&mut self, which: Pick, cx: &mut Context<Self>) {
        if let Some((i, rect)) = self.chosen() {
            self.level_pick(i, rect, which, false, cx);
        }
    }

    /// Shows Curves with the spot's tone marked on the curve.
    fn spot_on_curve(&mut self, cx: &mut Context<Self>) {
        let Some((i, rect)) = self.chosen() else {
            return;
        };
        self.show_tool(Tool::Curves, cx);
        self.mark_on_curve(i, rect);
        cx.notify();
    }

    fn spot_base(&mut self, cx: &mut Context<Self>) {
        let Some((i, rect)) = self.chosen() else {
            return;
        };
        let s = self.dens.stats(&self.docs[i], rect);
        self.edit_marks(|m| m.base = Some(s.channels.map(|c| c.mean)));
        // The base only matters to net densities: show them.
        self.dens.relative = true;
        cx.notify();
    }

    /// Lines for the UI test harness's `state`: each spot's densities, output values and the ids
    /// of its words.
    pub(super) fn spots_state(&self, d: &Doc, base: &[Reading; 3]) -> String {
        let r3 = |r: [Reading; 3]| r.map(Reading::label).join(" ");
        let mut out = String::new();
        for (spot, r) in self.spot_reads(d).iter() {
            let name = match spot {
                Spot::Point(n) => format!("pin {}", n + 1),
                Spot::Area => "area".into(),
            };
            let words = r.out.as_ref().map_or_else(
                || "-".into(),
                |o| format!("{} reads={} {}", o.label(), tone_id(o.code), tint_id(o)),
            );
            out += &format!("dens {name}: {} out={words}\n", r3(self.shown(r.d, base)));
        }
        out
    }

    /// The width the card of the densitometer or of the target takes at the left of the viewer:
    /// the notes in that corner move by it.
    pub(in crate::workspace) fn dens_inset(&self) -> f32 {
        if self.dens.on || self.target_on() {
            f32::from(INSET) + WIDTH
        } else {
            0.0
        }
    }

    /// The part of the viewer that the densitometer's card covers.
    pub(in crate::workspace) fn dens_card_rect(&self) -> Option<Rect> {
        let inset = f32::from(INSET);
        self.dens
            .on
            .then(|| (inset, inset, WIDTH, self.dens.card_h.get()))
    }

    /// Keeps the card's height, and draws the crops' labels again when it changes.
    fn card_measure(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let height = self.dens.card_h.clone();
        let ws = cx.weak_entity();
        canvas(
            move |b, window, cx| {
                let h = f32::from(b.size.height);
                if height.replace(h) != h {
                    window.defer(cx, move |_, cx| {
                        // The workspace is gone only when its window is.
                        let _ = ws.update(cx, |ws, cx| ws.notify_viewer(cx));
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// The card, while the densitometer is on.
    pub(in crate::workspace) fn densitometer_card(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let d = &self.docs[self.selected?];
        if !self.dens.on {
            return None;
        }
        let p = palette(cx);
        let reads = self.spot_reads(d);
        let mut card = div()
            .id("dens-card")
            .absolute()
            .top(INSET)
            .left(INSET)
            .w(px(WIDTH))
            .v_flex()
            .p_2()
            .rounded(px(p.radius.control + 2.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .text_role(TextRole::Caption, cx)
            // The picture under the card takes no clicks, and the loupe goes away over it.
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if !std::mem::replace(&mut this.dens.front, true) {
                    this.notify_cards(cx);
                }
            }))
            .child(self.card_measure(cx))
            .child(self.card_head(d, cx));
        if self.dens.options {
            card = card.child(self.card_options(cx));
        }
        if reads.is_empty() {
            return Some(
                tid(
                    "dens-card",
                    help_id(
                        "dens-card",
                        card.child(
                            div()
                                .px_1()
                                .pt_1()
                                .text_color(p.muted)
                                .child(t!("dens-empty", max = super::MAX_PINS)),
                        ),
                    ),
                )
                .into_any_element(),
            );
        }
        let gray = reads
            .iter()
            .any(|(_, r)| r.out.as_ref().is_some_and(|o| o.gray));
        let room = f32::from(self.viewer_bounds.get().size.height) - ROWS_CLEAR;
        card = card.child(columns(gray, cx)).child(
            div()
                .id("dens-rows")
                .v_flex()
                .max_h(px(room.max(66.0)))
                .overflow_y_scroll()
                .children(
                    reads
                        .iter()
                        .map(|(spot, r)| self.spot_row(d, *spot, r, gray, cx)),
                ),
        );
        if let Some(r) = spread(&reads) {
            card = card.child(tid(
                "dens-spread",
                div()
                    .id("dens-spread")
                    .h_flex()
                    .px_1()
                    .pt_1()
                    .numeric()
                    .tooltip(|window, cx| {
                        component::tooltip::Tooltip::new(t!("dens-spread-tip")).build(window, cx)
                    })
                    .child(div().flex_1().text_color(p.muted).child(t!("dens-spread")))
                    .child(density_cell(r, cx)),
            ));
        }
        let chosen = reads
            .iter()
            .find(|(s, _)| Some(*s) == self.dens.selected(d));
        card = match chosen {
            Some((_, r)) => card.child(self.spot_actions(d, r, cx)),
            None => card.child(
                div()
                    .px_1()
                    .pt_1p5()
                    .text_color(p.muted)
                    .child(t!("dens-select-hint")),
            ),
        };
        Some(tid("dens-card", help_id("dens-card", card)).into_any_element())
    }

    fn card_head(&self, d: &Doc, cx: &mut Context<Self>) -> Div {
        let limit = crate::i18n::decimal(f64::from(meter(d.doc()).noise_limit), 2);
        let marks = self.dens.marks(d);
        div()
            .h_flex()
            .gap_0p5()
            .child(
                div()
                    .flex_1()
                    .px_1()
                    .font_semibold()
                    .child(t!("viewer-densitometer")),
            )
            .child(tid(
                "dens-card-help",
                div().child(info_button(
                    "dens-card-help",
                    &t!("viewer-densitometer"),
                    t!("dens-note", limit = limit),
                    crate::help::for_element("dens-card").map(|t| t.id),
                    cx,
                )),
            ))
            .child(tid(
                "dens-options",
                tool_button(
                    "dens-options",
                    IconName::SlidersHorizontal,
                    t!("dens-options"),
                )
                .xsmall()
                .toggle_on(self.dens.options, IconName::SlidersHorizontal, cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dens.options = !this.dens.options;
                    cx.notify();
                })),
            ))
            .child(tid(
                "dens-clear",
                tool_button("dens-clear", IconName::Trash, t!("dens-clear"))
                    .xsmall()
                    .unavailable(marks.points.is_empty() && marks.area.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.edit_marks(|m| {
                            m.points.clear();
                            m.area = None;
                        });
                        cx.notify();
                    })),
            ))
            .child(tid(
                "dens-off",
                tool_button("dens-off", IconName::X, t!("dens-off-tip"))
                    .xsmall()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_densitometer(cx))),
            ))
    }

    /// The sample size and what the readings and the loupe show.
    fn card_options(&self, cx: &mut Context<Self>) -> Div {
        let mut seg = segmented(cx);
        for (n, (_, label)) in SIZES.iter().enumerate() {
            seg = seg.child(
                segment(
                    format!("dens-size-{label}"),
                    // The ids keep the plain letter.
                    &label.replace('x', "×"),
                    None,
                    self.dens.size() == n,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dens.store.set_size(n);
                    cx.notify();
                })),
            );
        }
        let check =
            |id: &'static str, label: String, on: bool| (id, checkbox(id).label(label).checked(on));
        let row = |(id, c)| div().py_0p5().child(tid(id, c));
        let (rel, rel_box) = check("dens-relative", t!("dens-relative"), self.dens.relative);
        let (peak, peak_box) = check("dens-peaking", t!("dens-peaking"), self.focus_ui.peaking);
        let (hide, hide_box) = check(
            "dens-hide-points",
            t!("dens-hide-points"),
            self.dens.hide_points,
        );
        div()
            .v_flex()
            .px_1()
            .py_1()
            .child(div().pb_1().child(seg))
            .child(row((
                rel,
                rel_box.on_click(cx.listener(|this, _: &bool, _, cx| {
                    this.dens.relative = !this.dens.relative;
                    cx.notify();
                })),
            )))
            .child(row((
                peak,
                peak_box
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_focus_peaking(cx))),
            )))
            .child(row((
                hide,
                hide_box.on_click(cx.listener(|this, _: &bool, _, cx| {
                    this.dens.hide_points = !this.dens.hide_points;
                    cx.notify();
                })),
            )))
    }

    /// One spot: its number, what it reads in words, its output values and its density.
    fn spot_row(
        &self,
        d: &Doc,
        spot: Spot,
        r: &SpotRead,
        gray: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let on = self.dens.selected(d) == Some(spot);
        let (id, name) = match spot {
            Spot::Point(n) => (format!("dens-pin-{}", n + 1), (n + 1).to_string()),
            Spot::Area => ("dens-area-row".into(), String::new()),
        };
        let words = r.out.as_ref().map_or_else(String::new, |o| {
            t!("dens-reading", tone = tone_id(o.code), tint = tint_id(o))
        });
        let words = match spot {
            Spot::Area => t!("dens-area-reading", reading = words),
            Spot::Point(_) => words,
        };
        let cells: Vec<String> = match &r.out {
            Some(o) => o.cells(),
            None => vec!["-".into(); if gray { 2 } else { 3 }],
        };
        let density = mean_density(self.shown(r.d, &self.base_now(d)));
        tid(
            &id,
            div()
                .id(SharedString::from(id.clone()))
                .h_flex()
                .flex_shrink_0()
                .h(px(22.))
                .px_1()
                .rounded(px(4.))
                .cursor_pointer()
                .numeric()
                .when(on, |e| e.bg(p.accent_soft))
                .when(!on, |e| e.hover(|e| e.bg(p.raised)))
                .children(
                    (!name.is_empty())
                        .then(|| div().w(px(16.)).font_semibold().child(name.clone())),
                )
                .child(div().flex_1().min_w_0().truncate().child(words))
                .children(
                    cells
                        .into_iter()
                        .map(|c| div().w(px(code_width(gray))).text_right().child(c)),
                )
                .child(density_cell(density, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_spot(spot);
                    cx.notify();
                })),
        )
        .into_any_element()
    }

    /// The selected spot's density by channel, and what to do with it.
    fn spot_actions(&self, d: &Doc, r: &SpotRead, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let setting = d.setting();
        let gray = develop::is_gray(&setting);
        let has_levels = develop::levels(&setting).is_some();
        let shown = self.shown(r.d, &self.base_now(d));
        // Why a reading has a bound, in words: no edit brings back what the scan does not have.
        let bound = |b| r.d.iter().any(|r| r.bound == b);
        let limit = if bound(Bound::AtMost) {
            Some(t!("dens-clipped"))
        } else if bound(Bound::AtLeast) {
            Some(t!("dens-too-dense"))
        } else {
            None
        };
        let act = |id: &'static str, label: String, tip: String, off: bool| {
            button(id, ButtonKind::Secondary, ButtonSize::XSmall, cx)
                .label(label)
                .tooltip(tip)
                .unavailable(off)
        };
        let level_tip = |tip: String| {
            if has_levels {
                tip
            } else {
                t!("dens-level-off")
            }
        };
        let neutral_tip = if gray {
            t!("dens-neutral-off")
        } else {
            t!("dens-neutral-tip")
        };
        let neutral = act("dens-neutralize", t!("dens-neutralize"), neutral_tip, gray);
        let black = act(
            "dens-black",
            t!("dens-black"),
            level_tip(t!("dens-black-tip")),
            !has_levels,
        );
        let white = act(
            "dens-white",
            t!("dens-white"),
            level_tip(t!("dens-white-tip")),
            !has_levels,
        );
        let base = act(
            "dens-set-base",
            t!("dens-set-base"),
            t!("dens-set-base-tip"),
            false,
        );
        // Curves are in Edit: from Scan the button would leave the preview.
        let curve = (self.mode() == Mode::Edit).then(|| {
            tid(
                "dens-curve",
                act("dens-curve", t!("dens-curve"), t!("dens-curve-tip"), false)
                    .on_click(cx.listener(|this, _, _, cx| this.spot_on_curve(cx))),
            )
        });
        div()
            .v_flex()
            .gap_1p5()
            .mt_1p5()
            .pt_1p5()
            .px_1()
            .border_t_1()
            .border_color(p.border)
            .child(
                div()
                    .h_flex()
                    .numeric()
                    .child(
                        div()
                            .flex_1()
                            .text_color(p.muted)
                            .child(t!("dens-by-channel")),
                    )
                    .children(shown.iter().zip(channel_colors()).map(|(r, col)| {
                        div()
                            .w(px(52.))
                            .h_flex()
                            .justify_end()
                            .gap_1()
                            .child(div().size(px(6.)).rounded_full().bg(col))
                            .child(density_text(*r, cx))
                    }))
                    .child(tid(
                        "dens-remove",
                        tool_button("dens-remove", IconName::X, t!("dens-remove"))
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.remove_spot(cx);
                            })),
                    )),
            )
            .children(limit.map(|l| div().text_color(p.warn).child(l)))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_1()
                    .child(tid(
                        "dens-neutralize",
                        neutral.on_click(cx.listener(|this, _, _, cx| this.spot_neutral(cx))),
                    ))
                    .child(tid(
                        "dens-black",
                        black.on_click(
                            cx.listener(|this, _, _, cx| this.spot_level(Pick::Shadow, cx)),
                        ),
                    ))
                    .child(tid(
                        "dens-white",
                        white.on_click(
                            cx.listener(|this, _, _, cx| this.spot_level(Pick::Highlight, cx)),
                        ),
                    ))
                    .children(curve)
                    .child(tid(
                        "dens-set-base",
                        base.on_click(cx.listener(|this, _, _, cx| this.spot_base(cx))),
                    )),
            )
    }
}

/// Width of an output value's column: a gray output has two values, its code and its K %.
fn code_width(gray: bool) -> f32 {
    if gray { CODE_W * 1.5 } else { CODE_W }
}

/// The names over the output values and the density.
fn columns(gray: bool, cx: &App) -> Div {
    let p = palette(cx);
    let names: &[&str] = if gray { &["", "K"] } else { &["R", "G", "B"] };
    div()
        .h_flex()
        .px_1()
        .pt_1()
        .pb_0p5()
        .text_color(p.muted)
        .child(div().flex_1())
        .children(
            names
                .iter()
                .map(|&n| div().w(px(code_width(gray))).text_right().child(n)),
        )
        .child(div().w(px(D_W)).text_right().child("D"))
}

fn density_text(r: Reading, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .text_color(if r.bound == Bound::Exact {
            p.fg
        } else {
            p.warn
        })
        .child(r.label())
}

fn density_cell(r: Reading, cx: &App) -> Div {
    density_text(r, cx).w(px(D_W)).text_right()
}

const _: () = assert!(OUT_SAMPLES < MAX_SAMPLES);

#[cfg(test)]
mod tests {
    use flexdrum_imaging::density::{Bound, Reading};

    use super::{Output, Spot, SpotRead, after_removal, spread, tint_id, tone_id};

    fn out(code: [u8; 3]) -> Output {
        Output { code, gray: false }
    }

    fn read(d: f32, bound: Bound) -> (Spot, SpotRead) {
        let d = [Reading { d, bound }; 3];
        (Spot::Point(0), SpotRead { d, out: None })
    }

    #[test]
    fn words_say_how_light_a_spot_is() {
        assert_eq!(tone_id([255, 254, 255]), "white");
        assert_eq!(tone_id([255, 255, 200]), "highlight");
        assert_eq!(tone_id([128, 128, 128]), "midtone");
        assert_eq!(tone_id([20, 25, 18]), "shadow");
        assert_eq!(tone_id([0, 1, 0]), "black");
    }

    #[test]
    fn words_say_where_the_color_leans() {
        assert_eq!(tint_id(&out([128, 131, 126])), "neutral");
        assert_eq!(tint_id(&out([120, 150, 122])), "green");
        assert_eq!(tint_id(&out([150, 120, 148])), "magenta");
        assert_eq!(tint_id(&out([200, 190, 120])), "yellow");
        assert_eq!(tint_id(&out([255, 255, 255])), "none");
        let gray = Output {
            code: [90; 3],
            gray: true,
        };
        assert_eq!(tint_id(&gray), "none");
    }

    #[test]
    fn the_spread_needs_two_spots_and_keeps_a_bound() {
        assert_eq!(spread(&[read(0.3, Bound::Exact)]), None);
        let r = spread(&[
            read(1.5, Bound::Exact),
            read(0.3, Bound::Exact),
            read(0.9, Bound::AtMost),
        ])
        .unwrap();
        assert!((r.d - 1.2).abs() < 1e-5 && r.bound == Bound::Exact);
        let r = spread(&[read(1.5, Bound::Exact), read(0.03, Bound::AtMost)]).unwrap();
        assert_eq!(r.bound, Bound::AtLeast);
    }

    #[test]
    fn removing_a_point_selects_its_neighbor() {
        assert_eq!(after_removal(0, 1), None);
        assert_eq!(after_removal(0, 3), Some(Spot::Point(0)));
        assert_eq!(after_removal(2, 3), Some(Spot::Point(1)));
    }
}
