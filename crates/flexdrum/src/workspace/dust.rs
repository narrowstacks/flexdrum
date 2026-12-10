//! The Dust section of the adjustments panel: FlexColor's dust and scratch repair (`ApplyDust`,
//! `DustLevel`), its grain filter, the choice of detector and of fill, a viewer overlay of what
//! the repair marked, and a brush that adds marks or clears them on top of what the detector
//! found (one undo step per stroke, stored with the setting in scan pixels).

use flexdrum_imaging::develop::{self, Dust, DustDetector};
use flexdrum_imaging::dust_edits::{DustEdits, Stroke};
use flexdrum_imaging::knobs::KnobId;
use flexdrum_imaging::repair::Fill;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::testid::tid;
use super::{Doc, Workspace};
use crate::doc::Step;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, checkbox, segment, segmented, switch};

/// What a drag in the viewer does to the dust mask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Brush {
    #[default]
    Off,
    Add,
    Remove,
}

/// Brush diameters offered, in screen points: finer marks need a closer zoom.
const BRUSH_SIZES: [(&str, &str, f32); 3] = [
    ("dust-size-s", "Small", 8.0),
    ("dust-size-m", "Medium", 20.0),
    ("dust-size-l", "Large", 48.0),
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
}

impl Default for DustUi {
    fn default() -> Self {
        DustUi {
            show: false,
            brush: Brush::Off,
            size: BRUSH_SIZES[1].2,
            stroke: Vec::new(),
            hover: None,
        }
    }
}

impl Workspace {
    fn set_dust(&mut self, f: impl FnOnce(&mut Dust), step: Step, cx: &mut Context<Self>) {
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
        format!(
            "dust: on={} level={} grain={} detector={:?} show={} marked={} strokes={} brush={:?} \
             size={} fill={:?} fit={}\n",
            d.on,
            d.level,
            d.grain,
            d.detector,
            self.dust_ui.show,
            self.docs[i].dust.as_ref().map_or(0, |o| o.marked),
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
        }
        cx.notify();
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

    /// Ends the stroke: it joins the setting's dust edits as one undo step. `rect_w` is the
    /// width of the shown image in points, which sizes the brush in scan pixels.
    pub(super) fn brush_up(&mut self, rect_w: f32, cx: &mut Context<Self>) {
        let points = std::mem::take(&mut self.dust_ui.stroke);
        let Some(i) = self.selected else { return };
        if points.is_empty() || rect_w <= 0.0 || self.dust_ui.brush == Brush::Off {
            return;
        }
        let add = self.dust_ui.brush == Brush::Add;
        let size = self.dust_ui.size;
        let img = &self.docs[i].doc().image;
        let (w, h) = (img.width(), img.height());
        self.edit_selected(Step::New, cx, |s| {
            let (shown_w, _) = develop::oriented_size(w, h, s);
            let stroke = Stroke {
                add,
                radius: size / 2.0 * shown_w as f32 / rect_w,
                points: points
                    .iter()
                    .map(|&v| develop::scan_point(w, h, s, v))
                    .collect(),
            };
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
        if !self.brushing() {
            return v;
        }
        let p = palette(cx);
        let (x, y, w, h) = rect;
        let d = self.dust_ui.size;
        let ink = if self.dust_ui.brush == Brush::Add {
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
        v.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .child(img(ImageSource::Render(o.image.clone())).size_full()),
        )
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
        let (head, open) = self.header_with_help(
            "Dust",
            IconName::ScanSearch,
            Some(
                "FlexColor finds specks against their surroundings; Auto looks for dust and \
                 scratches at every size. FlexColor's fill blends neighbors along rows or columns; \
                 Texture heals from nearby film, grain and all (Auto's default)."
                    .into(),
            ),
            None,
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let setting = self.docs[i].setting();
        let d = develop::dust(&setting);
        let on = d.on;
        let mut seg = segmented(cx);
        for (id, label, det) in [
            ("dust-classic", "FlexColor", DustDetector::Classic),
            ("dust-auto", "Auto", DustDetector::Auto),
        ] {
            seg = seg.child(
                segment(id, label, None, d.detector == det, !on, cx).on_click(cx.listener(
                    move |this, _, _, cx| this.set_dust(|d| d.detector = det, Step::New, cx),
                )),
            );
        }
        let mut fills = segmented(cx);
        for (id, label, fill) in [
            ("dust-fill-flexcolor", "FlexColor", Fill::FlexColor),
            ("dust-fill-texture", "Texture", Fill::Texture),
        ] {
            fills = fills.child(
                segment(id, label, None, d.fill() == fill, !on, cx).on_click(cx.listener(
                    move |this, _, _, cx| this.set_dust(|d| d.fill = Some(fill), Step::New, cx),
                )),
            );
        }
        let marked = self.docs[i].dust.as_ref().map(|o| o.marked);
        let can_brush = on && !self.docs[i].is_preview();
        let strokes = develop::dust_edits(&setting).map_or(0, |e| e.strokes.len());
        let mut brush = segmented(cx);
        for (id, label, b) in [
            ("dust-brush-add", "Add", Brush::Add),
            ("dust-brush-remove", "Remove", Brush::Remove),
        ] {
            brush = brush.child(
                segment(id, label, None, self.dust_ui.brush == b, !can_brush, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_brush(b, cx))),
            );
        }
        let mut sizes = segmented(cx);
        for (id, label, size) in BRUSH_SIZES {
            sizes = sizes.child(
                segment(id, label, None, self.dust_ui.size == size, !can_brush, cx).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.dust_ui.size = size;
                        cx.notify();
                    }),
                ),
            );
        }
        panel
            .child(
                div().py_1().child(tid(
                    "dust-on",
                    switch("dust-on", cx)
                        .label("Remove dust")
                        .checked(on)
                        .on_click(cx.listener(|this, _: &bool, _, cx| {
                            this.set_dust(|d| d.on = !d.on, Step::New, cx)
                        })),
                )),
            )
            .child(seg)
            .children(self.knob_row(KnobId::DustLevel, &setting, cx))
            .child(
                div()
                    .pt_1()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child("Fill"),
            )
            .child(fills)
            .child(
                div().py_1().child(tid(
                    "dust-grain",
                    checkbox("dust-grain")
                        .label("Grain filter")
                        .checked(d.grain)
                        .disabled(!on)
                        .on_click(cx.listener(|this, _: &bool, _, cx| {
                            this.set_dust(|d| d.grain = !d.grain, Step::New, cx)
                        })),
                )),
            )
            .child(
                div().py_1().child(tid(
                    "dust-show",
                    checkbox("dust-show")
                        .label("Show dust mask")
                        .checked(self.dust_ui.show)
                        .disabled(!on)
                        .on_click(cx.listener(|this, _: &bool, _, cx| {
                            this.dust_ui.show = !this.dust_ui.show;
                            cx.notify();
                        })),
                )),
            )
            .child(caption(
                match (on, marked) {
                    (false, _) => "Off.".to_string(),
                    (true, Some(n)) => format!(
                        "{n} pixels marked in this view: dust green, scratches yellow, brushed \
                     magenta."
                    ),
                    (true, None) => "Marks show once the view renders.".to_string(),
                },
                cx,
            ))
            .child(
                div()
                    .pt_2()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child("Brush"),
            )
            .child(brush)
            .child(div().pt_1().child(sizes))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .child(caption(
                        match strokes {
                            0 if !can_brush && on => "Brush scans, not previews.".to_string(),
                            0 => "Drag over the picture to mark or clear dust.".to_string(),
                            1 => "1 stroke.".to_string(),
                            n => format!("{n} strokes."),
                        },
                        cx,
                    ))
                    .child(tid(
                        "dust-clear-edits",
                        button(
                            "dust-clear-edits",
                            ButtonKind::Ghost,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .label("Clear")
                        .tooltip("Remove every brush stroke of this scan")
                        .disabled(strokes == 0)
                        .on_click(cx.listener(|this, _, _, cx| this.clear_dust_edits(cx))),
                    )),
            )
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
