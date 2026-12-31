//! The Dust section of the adjustments panel: FlexColor's dust and scratch repair (`ApplyDust`,
//! `DustLevel`), the choice of detector and of fill, a viewer overlay of what the repair marked, and a brush that adds marks or clears them on top of what the detector
//! found (one undo step per stroke, stored with the setting in scan pixels). With the overlay
//! shown and the brush away, a click on a detected spot rejects it whole (another click restores
//! it) and a shift-drag rejects every spot under the stroke.

use flexdrum_imaging::crop::ScanSize;
use flexdrum_imaging::develop::{self, Dust, DustDetector};
use flexdrum_imaging::dust_edits::{self, DustEdits, Mode, Stroke};
use flexdrum_imaging::knobs::KnobId;
use flexdrum_imaging::repair::{self, Fill};
use flexdrum_imaging::settings::ImageSetting;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::tools::Tool;
use super::{Doc, Workspace};
use crate::doc::Step;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::info::info_button;
use crate::widgets::{ButtonKind, ButtonSize, button, checkbox, segment, segmented, switch};

/// What a drag in the viewer does to the dust mask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Brush {
    #[default]
    Off,
    Add,
    Remove,
}

/// How far from a click, in screen points, a spot is found.
const SPOT_REACH: f32 = 6.0;

/// Brush diameters offered, in screen points: finer marks need a closer zoom.
const BRUSH_SIZES: [(&str, f32); 3] = [
    ("dust-size-s", 8.0),
    ("dust-size-m", 20.0),
    ("dust-size-l", 48.0),
];

pub(super) struct DustUi {
    /// The viewer shows the dust mask over the picture.
    pub show: bool,
    pub brush: Brush,
    /// Brush diameter in screen points.
    pub size: f32,
    /// The stroke being drawn, in view coordinates (0..1 of the shown image).
    pub stroke: Vec<(f32, f32)>,
    /// The pointer over the viewer (viewer-relative points), for the brush outline.
    pub hover: Option<(f32, f32)>,
    /// The stroke being drawn rejects spots (a shift-drag over the shown mask).
    pub rejecting: bool,
}

impl Default for DustUi {
    fn default() -> Self {
        DustUi {
            show: false,
            brush: Brush::Off,
            size: BRUSH_SIZES[1].1,
            stroke: Vec::new(),
            hover: None,
            rejecting: false,
        }
    }
}

impl Workspace {
    pub(super) fn set_dust(
        &mut self,
        f: impl FnOnce(&mut Dust),
        step: Step,
        cx: &mut Context<Self>,
    ) {
        self.edit_selected(step, cx, |s| {
            let old = develop::dust(s);
            let mut d = old;
            f(&mut d);
            if d == old {
                return false;
            }
            develop::set_dust(s, &d);
            true
        });
    }

    pub(super) fn dust_state(&self) -> String {
        let Some(i) = self.selected else {
            return String::new();
        };
        let setting = self.docs[i].setting();
        let d = develop::dust(&setting);
        let strokes = develop::dust_edits(&setting).map_or(0, |e| e.strokes.len());
        let spots = self.docs[i].dust.as_ref().map_or((0, 0), |o| o.spots);
        format!(
            "dust: on={} level={} grain={} detector={:?} show={} marked={} spots={} rejected={} \
             strokes={} brush={:?} size={} fill={:?} fit={}\n",
            d.on,
            d.level,
            d.grain,
            d.detector,
            self.dust_ui.show,
            self.docs[i].dust.as_ref().map_or(0, |o| o.marked),
            spots.0,
            spots.1,
            strokes,
            self.dust_ui.brush,
            self.dust_ui.size,
            d.fill(),
            self.fit_repair(i),
        )
    }

    /// Whether a drag in the viewer paints the dust mask: the brush is out and the selected
    /// document is a scan that removes dust.
    pub(super) fn brushing(&self) -> bool {
        self.dust_ui.brush != Brush::Off
            && self.selected.is_some_and(|i| {
                let d = &self.docs[i];
                !d.is_preview() && develop::dust(&d.setting()).on
            })
    }

    fn set_brush(&mut self, b: Brush, cx: &mut Context<Self>) {
        self.dust_ui.brush = if self.dust_ui.brush == b {
            Brush::Off
        } else {
            b
        };
        // The marks are what the brush edits: show them while it is out.
        if self.dust_ui.brush != Brush::Off {
            self.dust_ui.show = true;
            self.end_bend(cx);
        }
        cx.notify();
    }

    pub(super) fn put_brush_away(&mut self) {
        self.dust_ui.brush = Brush::Off;
        self.dust_ui.rejecting = false;
        self.dust_ui.stroke.clear();
    }

    /// A stroke starts at `view` (0..1 of the shown image).
    pub(super) fn brush_down(&mut self, view: (f32, f32)) {
        self.dust_ui.stroke = vec![view];
    }

    /// The stroke goes on to `view`. Points closer than a quarter of the brush to the last one
    /// add nothing: the stroke between them is filled anyway.
    pub(super) fn brush_move(&mut self, view: (f32, f32), rect_w: f32, rect_h: f32) {
        let Some(&last) = self.dust_ui.stroke.last() else {
            return;
        };
        let (dx, dy) = ((view.0 - last.0) * rect_w, (view.1 - last.1) * rect_h);
        if dx.hypot(dy) >= self.dust_ui.size / 4.0 {
            self.dust_ui.stroke.push(view);
        }
    }

    /// Whether a click in the viewer finds a spot to reject or restore: the mask shows, the
    /// brush is away and the selected document is a scan that removes dust.
    pub(super) fn spotting(&self) -> bool {
        self.dust_ui.show
            && self.dust_ui.brush == Brush::Off
            && self.selected.is_some_and(|i| {
                let d = &self.docs[i];
                d.dust.is_some() && !d.is_preview() && develop::dust(&d.setting()).on
            })
    }

    /// Whether a stroke is being drawn or the brush is out: the viewer draws [`Self::brush_layer`].
    pub(super) fn stroking(&self) -> bool {
        self.brushing() || self.dust_ui.rejecting
    }

    /// A shift-drag over the shown mask starts at `view`: its stroke rejects every spot under it.
    pub(super) fn reject_down(&mut self, view: (f32, f32)) {
        self.dust_ui.rejecting = true;
        self.brush_down(view);
    }

    /// Ends the stroke: it joins the setting's dust edits as one undo step. `rect_w` is the
    /// width of the shown image in points, which sizes the brush in scan pixels.
    pub(super) fn brush_up(&mut self, rect_w: f32, cx: &mut Context<Self>) {
        let points = std::mem::take(&mut self.dust_ui.stroke);
        let rejecting = std::mem::take(&mut self.dust_ui.rejecting);
        let mode = match self.dust_ui.brush {
            _ if rejecting => Mode::Reject,
            Brush::Off => return,
            b => Mode::brush(b == Brush::Add),
        };
        if points.is_empty() || rect_w <= 0.0 {
            return;
        }
        let size = self.dust_ui.size;
        self.push_dust_stroke(cx, |s, scan| {
            let (shown_w, _) = develop::oriented_size(scan, s);
            Stroke {
                mode,
                radius: size / 2.0 * shown_w as f32 / rect_w,
                points: points
                    .iter()
                    .map(|&v| develop::scan_point(scan, s, v))
                    .collect(),
            }
        });
    }

    /// A click at `view` (0..1 of the shown image, `rect_w` points wide) on or near a spot of
    /// the shown mask rejects it whole, or restores it when it is rejected: one undo step.
    /// False when there is no spot there.
    pub(super) fn spot_click(
        &mut self,
        view: (f32, f32),
        rect_w: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(o) = self.selected.and_then(|i| self.docs[i].dust.clone()) else {
            return false;
        };
        let m = &o.mask;
        if rect_w <= 0.0 || m.width == 0 || m.height == 0 {
            return false;
        }
        let (mw, mh) = (m.width as f32, m.height as f32);
        let reach = (SPOT_REACH * mw / rect_w).max(1.0);
        let Some(((x, y), rejected)) = dust_edits::spot_near(m, (view.0 * mw, view.1 * mh), reach)
        else {
            return false;
        };
        // The mask's pixel, as a disk just wider than it: whatever the scan's size, it touches
        // the spot the pixel shows.
        let at = ((x as f32 + 0.5) / mw, (y as f32 + 0.5) / mh);
        self.push_dust_stroke(cx, |s, scan| {
            let (shown_w, _) = develop::oriented_size(scan, s);
            Stroke {
                mode: if rejected {
                    Mode::Restore
                } else {
                    Mode::Reject
                },
                radius: 0.75 * shown_w as f32 / mw,
                points: vec![develop::scan_point(scan, s, at)],
            }
        });
        true
    }

    /// Adds the stroke `make` gives (from the setting shown and the scan's size) to the selected
    /// scan's dust edits, as one undo step.
    fn push_dust_stroke(
        &mut self,
        cx: &mut Context<Self>,
        make: impl FnOnce(&ImageSetting, ScanSize) -> Stroke,
    ) {
        let Some(i) = self.selected else { return };
        let scan = self.docs[i].doc().scan_size();
        let (w, h) = (scan.width, scan.height);
        let stroke = make(&self.docs[i].render_setting(), scan);
        self.edit_selected(Step::New, cx, |s| {
            let mut e = develop::dust_edits(s)
                .filter(|e| (e.width, e.height) == (w, h))
                .unwrap_or_else(|| DustEdits::new(w, h));
            e.strokes.push(stroke);
            develop::set_dust_edits(s, Some(&e));
            true
        });
    }

    fn clear_dust_edits(&mut self, cx: &mut Context<Self>) {
        self.edit_selected(Step::New, cx, |s| {
            develop::set_dust_edits(s, None);
            true
        });
    }

    /// The brush outline under the pointer and the stroke being drawn, over the picture at
    /// `(x, y, w, h)`.
    pub(super) fn brush_layer(
        &self,
        mut v: Stateful<Div>,
        rect: (f32, f32, f32, f32),
        cx: &App,
    ) -> Stateful<Div> {
        if !self.stroking() {
            return v;
        }
        let p = palette(cx);
        let (x, y, w, h) = rect;
        let d = self.dust_ui.size;
        let ink = if self.dust_ui.rejecting {
            Hsla::from(gpui_kit::rgb(0xa83030))
        } else if self.dust_ui.brush == Brush::Add {
            Hsla::from(gpui_kit::rgb(0xf030ff))
        } else {
            gpui_kit::white()
        };
        let dot = |cx_: f32, cy_: f32| {
            div()
                .absolute()
                .left(px(cx_ - d / 2.0))
                .top(px(cy_ - d / 2.0))
                .size(px(d))
                .rounded_full()
        };
        for &(u, t) in &self.dust_ui.stroke {
            v = v.child(dot(x + u * w, y + t * h).bg(ink.opacity(0.35)));
        }
        if let Some((hx, hy)) = self.dust_ui.hover {
            v = v.child(
                dot(hx, hy).border_1().border_color(ink).child(
                    div()
                        .size_full()
                        .rounded_full()
                        .border_1()
                        .border_color(p.surround),
                ),
            );
        }
        v
    }

    /// The dust mask over the picture at `(x, y, w, h)`, when the overlay is on.
    pub(super) fn dust_layer(
        &self,
        v: Stateful<Div>,
        d: &Doc,
        rect: (f32, f32, f32, f32),
    ) -> Stateful<Div> {
        let Some(o) = d.dust.as_ref().filter(|_| self.dust_ui.show) else {
            return v;
        };
        let (x, y, w, h) = rect;
        let mut layer = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .child(img(ImageSource::Render(o.image.clone())).size_full());
        if cfg!(feature = "ui-test") {
            // Where the UI tests click a spot: the first detected one and the first rejected.
            let m = &o.mask;
            let first = |class: fn(u8) -> bool| m.data.iter().position(|&s| class(s));
            for (id, at) in [
                ("dust-spot", first(repair::state::detected)),
                ("dust-spot-rejected", first(repair::state::rejected)),
            ] {
                if let Some(i) = at {
                    let (sx, sy) = (w / m.width as f32, h / m.height as f32);
                    let (mx, my) = ((i % m.width) as f32, (i / m.width) as f32);
                    layer = layer.child(tid(
                        id,
                        div()
                            .absolute()
                            .left(px(mx * sx))
                            .top(px(my * sy))
                            .w(px(sx))
                            .h(px(sy)),
                    ));
                }
            }
        }
        v.child(layer)
    }

    pub(super) fn dust_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let p = palette(cx);
        let (head, open) = self.header_with_help("Dust", Some(t!("dust-help").into()), None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let setting = self.docs[i].setting();
        let d = develop::dust(&setting);
        let on = d.on;
        let mut seg = segmented(cx);
        // The AI detector is an optional download for negatives.
        let slide = develop::film(&setting).is_positive();
        let ai = self.ai_dust.download.installed || d.detector == DustDetector::Ai;
        let ai = ai.then(|| ("dust-ai", t!("dust-detector-ai"), DustDetector::Ai));
        for (id, label, det) in [
            (
                "dust-classic",
                t!("dust-detector-flexcolor"),
                DustDetector::Classic,
            ),
            ("dust-auto", t!("dust-detector-auto"), DustDetector::Auto),
        ]
        .into_iter()
        .chain(ai)
        {
            let on = on && !(slide && det == DustDetector::Ai);
            seg = seg.child(
                segment(id, &label, None, d.detector == det, !on, cx).when(on, |s| {
                    s.on_click(cx.listener(move |this, _, _, cx| {
                        this.set_dust(|d| d.detector = det, Step::New, cx)
                    }))
                }),
            );
        }
        let mut fills = segmented(cx);
        for (id, label, fill) in [
            (
                "dust-fill-flexcolor",
                t!("dust-fill-flexcolor"),
                Fill::FlexColor,
            ),
            ("dust-fill-texture", t!("dust-fill-texture"), Fill::Texture),
        ] {
            fills = fills.child(segment(id, &label, None, d.fill() == fill, !on, cx).when(
                on,
                |s| {
                    s.on_click(cx.listener(move |this, _, _, cx| {
                        this.set_dust(|d| d.fill = Some(fill), Step::New, cx)
                    }))
                },
            ));
        }
        let spots = self.docs[i].dust.as_ref().map(|o| o.spots);
        let can_brush = on && !self.docs[i].is_preview();
        let strokes = develop::dust_edits(&setting).map_or(0, |e| e.strokes.len());
        let mut brush = segmented(cx);
        for (id, label, b) in [
            ("dust-brush-add", t!("dust-brush-add"), Brush::Add),
            ("dust-brush-remove", t!("dust-brush-remove"), Brush::Remove),
        ] {
            brush = brush.child(
                segment(id, &label, None, self.dust_ui.brush == b, !can_brush, cx)
                    .when(can_brush, |s| {
                        s.on_click(cx.listener(move |this, _, _, cx| this.set_brush(b, cx)))
                    }),
            );
        }
        let mut sizes = segmented(cx);
        for (n, (id, size)) in BRUSH_SIZES.into_iter().enumerate() {
            let label = [
                t!("dust-size-small"),
                t!("dust-size-medium"),
                t!("dust-size-large"),
            ][n]
                .clone();
            sizes = sizes.child(
                segment(id, &label, None, self.dust_ui.size == size, !can_brush, cx).when(
                    can_brush,
                    |s| {
                        s.on_click(cx.listener(move |this, _, _, cx| {
                            this.dust_ui.size = size;
                            cx.notify();
                        }))
                    },
                ),
            );
        }
        panel
            .child(
                div().py_1().child(tid(
                    "dust-on",
                    switch("dust-on", cx)
                        .label(t!("dust-on"))
                        .checked(on)
                        .on_click(cx.listener(move |this, _: &bool, _, cx| {
                            // The brush buttons go gray: nothing else could put it away.
                            if on {
                                this.put_brush_away();
                            }
                            this.set_dust(|d| d.on = !d.on, Step::New, cx)
                        })),
                )),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(if on { p.muted } else { p.disabled })
                    .child(t!("dust-detector")),
            )
            .child(seg)
            .children(self.ai_dust_notice(i, cx))
            .children(
                self.knob_row(KnobId::DustLevel, &setting, cx)
                    .map(|r| r.when(!on, |r| r.opacity(0.5))),
            )
            .child(
                div()
                    .pt_1()
                    .text_role(TextRole::Caption, cx)
                    .text_color(if on { p.muted } else { p.disabled })
                    .child(t!("dust-fill")),
            )
            .child(fills)
            .child(
                // What the mask colors mean and how to reject a spot go in an info card, so
                // the line under it only counts the spots (issue 721).
                div()
                    .py_1()
                    .h_flex()
                    .gap_1()
                    .child(tid(
                        "dust-show",
                        checkbox("dust-show")
                            .label(t!("dust-show"))
                            .checked(self.dust_ui.show)
                            .disabled(!on)
                            .on_click(cx.listener(|this, _: &bool, _, cx| {
                                this.dust_ui.show = !this.dust_ui.show;
                                cx.notify();
                            })),
                    ))
                    .child(info_button(
                        "dust-show-info",
                        &t!("dust-show"),
                        t!("dust-show", "info"),
                        None,
                        cx,
                    )),
            )
            .when(on, |d| {
                d.child(caption(
                    match spots {
                        // The view leaves Dust out: no marks come.
                        _ if self.tool_is_off(Tool::Dust) => t!("dust-spots-hidden"),
                        _ if self.auto_stands_in(i) => t!("ai-dust-soon"),
                        Some(n) => t!("dust-spots-note", spots = spot_count(n)),
                        None => t!("dust-spots-pending"),
                    },
                    cx,
                ))
            })
            .child(
                div()
                    .pt_2()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("dust-brush")),
            )
            .child(brush)
            .child(div().pt_1().child(sizes))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    // The words wrap, so that Clear is always whole.
                    .child(
                        caption(
                            match strokes {
                                0 if !can_brush && on => t!("dust-brush-previews"),
                                0 if !can_brush => String::new(),
                                0 => t!("dust-brush-hint"),
                                n => t!("dust-strokes", count = n),
                            },
                            cx,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        div().flex_shrink_0().child(tid(
                            "dust-clear-edits",
                            button(
                                "dust-clear-edits",
                                ButtonKind::Ghost,
                                ButtonSize::XSmall,
                                cx,
                            )
                            .label(t!("levels-neutral-clear"))
                            .tooltip(t!("dust-clear-tip"))
                            .disabled(strokes == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.clear_dust_edits(cx))),
                        )),
                    ),
            )
    }
}

/// "214 spots, 3 rejected".
fn spot_count((live, rejected): (usize, usize)) -> String {
    match rejected {
        0 => t!("dust-spots", count = live),
        r => t!("dust-spots-rejected", count = live, rejected = r),
    }
}

/// A muted caption line of the section.
fn caption(t: String, cx: &App) -> Div {
    div()
        .text_role(TextRole::Caption, cx)
        .numeric()
        .text_color(palette(cx).muted)
        .pt_1()
        .child(t)
}
