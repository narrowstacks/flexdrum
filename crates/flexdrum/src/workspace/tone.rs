//! Tone tools in the Develop tab: the classic engine's Levels section (Shadow and Highlight per
//! channel, Auto %, cast removal and the black, gray and white point pickers) and the Curves
//! section (FlexColor's seven gradation curves, for every engine, with a picker that marks a
//! tone of the picture on the curve). Auto Adjust re-fits the selected crop. The math and the
//! FlexColor keys are `flexdrum_imaging::tone`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use flexdrum_imaging::develop::{self, Adjustments, FitHints};
use flexdrum_imaging::knobs::{KnobId, knob};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tone::{self, LEVEL_MAX, MAX_POINTS, Pick};
use flexdrum_imaging::workflow::EngineKind;
use flexdrum_imaging::{color, curves};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::prefs::NeutralPreset;
use super::testid::tid;
use crate::doc::Step;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{
    ButtonKind, ButtonSize, ToggleOn, button, checkbox, segment, segmented, tool_button,
};

/// A tool that takes the next click in the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ToneTool {
    /// FlexColor's shadow point picker: the clicked tone becomes black.
    Shadow,
    /// FlexColor's highlight point picker: the clicked tone becomes white.
    Highlight,
    /// FlexColor's gradation point picker: marks the clicked tone on the shown curve. Stays out
    /// until put away, so several tones can be found.
    Curve,
    /// FlexColor's dominant color picker: the clicked color picks the hue region selective color
    /// edits, and shows how the correction changes it.
    Hue,
}

/// The curves the Curves section switches between: FlexColor's `eColorType` 0..6.
const CURVE_TABS: [(&str, &str); 7] = [
    ("curve-rgb", "RGB"),
    ("curve-r", "R"),
    ("curve-g", "G"),
    ("curve-b", "B"),
    ("curve-c", "C"),
    ("curve-m", "M"),
    ("curve-y", "Y"),
];

/// Pointer distance (points) that grabs a curve point.
const GRAB: f32 = 8.0;
/// A curve's points and the plot sampled from them.
type CurveSamples = (Vec<(i64, i64)>, Rc<Vec<f32>>);

/// Height of the curve editor.
const CURVE_H: f32 = 196.0;
/// Room around the curve's square so its end points show whole.
const PAD: f32 = 6.0;

/// The curve's plot inside the editor's bounds: left, top, width, height.
fn plot(b: Bounds<Pixels>) -> (f32, f32, f32, f32) {
    (
        f32::from(b.origin.x) + PAD,
        f32::from(b.origin.y) + PAD,
        (f32::from(b.size.width) - 2.0 * PAD).max(1.0),
        (f32::from(b.size.height) - 2.0 * PAD).max(1.0),
    )
}

/// A curve point being dragged: the curve's other points, and where the dragged one sits among
/// them.
#[derive(Clone, Debug)]
struct CurveDrag {
    others: Vec<(i64, i64)>,
    rank: usize,
}

#[derive(Default)]
pub(super) struct ToneUi {
    /// Levels shown: 0 all channels, 1..3 R, G, B.
    pub levels_channel: usize,
    /// Curve shown (see `CURVE_TABS`).
    pub curve: usize,
    pub tool: Option<ToneTool>,
    /// The tone the gradation picker found (0..255 on the shown curve's input).
    pub marker: Option<i64>,
    /// The hue region selective color edits (index into `color::HUES`).
    pub hue: usize,
    /// The color the dominant color picker read: 14-bit, after the tone curves.
    pub hue_sample: Option<[u16; 3]>,
    curve_bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<CurveDrag>,
    /// The shown curve sampled at 0..255, for the points it was drawn from.
    samples: RefCell<Option<CurveSamples>>,
}

impl Workspace {
    /// The area Auto fits: the selected crop of a preview, else the whole image.
    pub(super) fn auto_region(&self, i: usize) -> Option<(f32, f32, f32, f32)> {
        let d = &self.docs[i];
        if !d.is_preview() {
            return None;
        }
        let c = d.crops().get(self.crop_sel?)?;
        Some((c.x, c.y, c.w, c.h))
    }

    fn auto_corrected(&self, i: usize, s: &ImageSetting) -> ImageSetting {
        let sample = (develop::engine(s) != EngineKind::Classic).then(|| self.film_sample(i));
        let hints = FitHints {
            sample: sample.as_deref(),
            ..FitHints::default()
        };
        develop::auto_correct(s, self.docs[i].view(), self.auto_region(i), hints)
    }

    /// FlexColor's Auto Corrections: fits levels (classic) or film base and ranges (Print and
    /// Flat) to the selected crop, or the whole image, keeping every other adjustment.
    pub(super) fn auto_adjust(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let s = self.auto_corrected(i, &self.docs[i].setting());
        let what = match (self.auto_region(i), self.crop_sel) {
            (Some(_), Some(n)) => format!("crop {}", n + 1),
            _ => "the whole image".into(),
        };
        let changed = self.edit_selected(Step::New, cx, |cur| {
            *cur = s;
            true
        });
        self.status = if changed {
            format!("Auto corrected on {what}.")
        } else {
            format!("Auto on {what}: nothing to change.")
        };
        self.pending_slider_sync = true;
        cx.notify();
    }

    /// "Auto on new crop": a crop was just drawn. A frame that follows its roll's fit keeps it.
    pub(super) fn auto_after_new_crop(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if !self.settings.auto_on_new_crop {
            return;
        }
        let on_roll = develop::negative_params(&self.docs[i].setting())
            .is_some_and(|p| p.roll.is_some_and(|r| r.follow));
        if !on_roll {
            self.auto_adjust(cx);
        }
    }

    fn toggle_auto_on_crop(&mut self, cx: &mut Context<Self>) {
        self.settings.auto_on_new_crop = !self.settings.auto_on_new_crop;
        self.save_settings(cx);
        cx.notify();
    }

    /// An Auto % knob, a cast choice or the faded-dye restoration changed: the levels (or the
    /// slide's white balance) are fitted again with it, in the same undo step.
    pub(super) fn apply_auto_knob(&mut self, id: KnobId, step: Step, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let v = self.sliders[&id].read(cx).value().start();
        let mut s = self.docs[i].setting();
        if !knob(id).set(&mut s, v) {
            return;
        }
        let s = self.auto_corrected(i, &s);
        self.edit_selected(step, cx, |cur| {
            *cur = s;
            true
        });
        self.pending_slider_sync = true;
    }

    fn set_remove_cast(&mut self, highlight: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let mut s = self.docs[i].setting();
        let c = &mut s.correction;
        let flag = if highlight {
            &mut c.remove_cast_highlight
        } else {
            &mut c.remove_cast_shadow
        };
        *flag = Some(!flag.unwrap_or(false));
        let s = self.auto_corrected(i, &s);
        self.edit_selected(Step::New, cx, |cur| {
            *cur = s;
            true
        });
        self.pending_slider_sync = true;
        cx.notify();
    }

    /// FlexColor's Enhanced shadow detail (the EnhancedShadow key): on positives it neutralises
    /// noise near black, on negatives it lifts the inverted shadows.
    fn toggle_enhanced_shadow(&mut self, cx: &mut Context<Self>) {
        self.edit_selected(Step::New, cx, |s| {
            let c = &mut s.correction;
            c.enhanced_shadow = Some(!c.enhanced_shadow.unwrap_or(false));
            true
        });
        cx.notify();
    }

    pub(super) fn toggle_tone_tool(&mut self, t: ToneTool, cx: &mut Context<Self>) {
        self.tone.tool = (self.tone.tool != Some(t)).then_some(t);
        if self.tone.tool.is_some() {
            self.dens.on = false;
            self.neg_ui.picking = false;
            self.status = match t {
                ToneTool::Shadow => "Click the darkest point that should be black.",
                ToneTool::Highlight => "Click the lightest point that should be white.",
                ToneTool::Curve => "Click the picture to mark its tone on the curve.",
                ToneTool::Hue => "Click a color in the picture to correct its hue.",
            }
            .into();
        } else {
            self.tone.marker = None;
        }
        cx.notify();
    }

    /// Whether a click in the viewer goes to a tone picker.
    pub(super) fn tone_picking(&self) -> bool {
        self.tone.tool.is_some()
    }

    /// A tone picker's click at a view point (0..1 of the shown image). `per_channel`
    /// (Option/Alt, as in FlexColor) sets each channel from its own value even when the cast is
    /// kept.
    pub(super) fn tone_pick_at(
        &mut self,
        view: (f32, f32),
        per_channel: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tone.tool else { return };
        let Some((i, rect)) = self.pick_area(view) else {
            return cx.notify();
        };
        let patch = tone::patch(&self.docs[i].doc().image, rect);
        match t {
            ToneTool::Curve => {
                let s = self.docs[i].setting();
                let k = if develop::is_gray(&s) {
                    0
                } else {
                    self.tone.curve
                };
                let dark = self.docs[i].doc().dark_std_dev();
                let v = tone::curve_input(&s, dark, &patch, k);
                self.tone.marker = Some(v);
                self.status = format!("Tone {v} of 255 marked on the curve.");
            }
            ToneTool::Hue => {
                self.tone.tool = None;
                let s = self.docs[i].setting();
                let sample = tone::color_sample(&s.correction, &patch);
                self.tone.hue = color::dominant_color(sample);
                self.tone.hue_sample = Some(sample);
                self.status = format!(
                    "{} picked: its sliders correct this color.",
                    color::HUES[self.tone.hue]
                );
            }
            ToneTool::Shadow | ToneTool::Highlight => {
                self.tone.tool = None;
                let which = if t == ToneTool::Shadow {
                    Pick::Shadow
                } else {
                    Pick::Highlight
                };
                let changed = self.edit_selected(Step::New, cx, |s| {
                    develop::engine(s) == EngineKind::Classic
                        && tone::pick(&mut s.correction, which, &patch, per_channel)
                });
                self.status = match (changed, which) {
                    (true, Pick::Shadow) => "Shadow set from the picked point.",
                    (true, _) => "Highlight set from the picked point.",
                    (false, _) => "The picked point leaves the levels as they are.",
                }
                .into();
                self.pending_slider_sync = true;
            }
        }
        cx.notify();
    }

    /// The gray picker on the classic engine: the picked color becomes the neutral point.
    pub(super) fn neutral_pick(
        &mut self,
        i: usize,
        rect: (f32, f32, f32, f32),
        cx: &mut Context<Self>,
    ) {
        let patch = tone::patch(&self.docs[i].doc().image, rect);
        let changed = self.edit_docs(&[i], Step::New, cx, |s| {
            tone::pick(&mut s.correction, Pick::Neutral, &patch, false)
        });
        self.status = if changed {
            "Neutral point set on the picked area.".into()
        } else {
            "The picked area is the neutral point already.".into()
        };
        cx.notify();
    }

    fn reset_neutral(&mut self, cx: &mut Context<Self>) {
        self.edit_selected(Step::New, cx, |s| {
            tone::set_neutral(&mut s.correction, [128; 3])
        });
        cx.notify();
    }

    fn set_levels_channel(&mut self, ch: usize, cx: &mut Context<Self>) {
        self.tone.levels_channel = ch;
        cx.notify();
    }

    fn set_curve_tab(&mut self, k: usize, cx: &mut Context<Self>) {
        self.tone.curve = k;
        self.tone.marker = None;
        cx.notify();
    }

    fn reset_curve(&mut self, cx: &mut Context<Self>) {
        let k = self.tone.curve;
        self.edit_selected(Step::New, cx, |s| {
            tone::set_curve(&mut s.correction, k, &[])
        });
        cx.notify();
    }

    /// Adds a point on the shown curve at the marked tone.
    fn add_marker_point(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(v)) = (self.selected, self.tone.marker) else {
            return;
        };
        let k = self.tone.curve;
        let s = self.docs[i].setting();
        let mut pts = tone::curve(&s.correction, k);
        if pts.len() >= MAX_POINTS {
            self.status = format!("A curve holds at most {MAX_POINTS} points.");
            return cx.notify();
        }
        pts.push(tone::point_on_curve(&s.correction, k, v));
        self.edit_selected(Step::New, cx, |s| {
            tone::set_curve(&mut s.correction, k, &pts)
        });
        cx.notify();
    }

    /// Curve coordinates (0..255, y up) of a window position over the editor.
    fn curve_point(&self, p: Point<Pixels>) -> (i64, i64) {
        let (x0, y0, w, h) = plot(self.tone.curve_bounds.get());
        let to = |f: f32| (f * LEVEL_MAX as f32).round().clamp(0.0, LEVEL_MAX as f32) as i64;
        (
            to((f32::from(p.x) - x0) / w),
            to(1.0 - (f32::from(p.y) - y0) / h),
        )
    }

    fn curve_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(i) = self.selected else { return };
        let k = self.tone.curve;
        let setting = self.docs[i].setting();
        let pts = tone::curve(&setting.correction, k);
        let (x, y) = self.curve_point(ev.position);
        let (x0, y0, w, h) = plot(self.tone.curve_bounds.get());
        let screen = |(px, py): (i64, i64)| {
            (
                x0 + px as f32 / LEVEL_MAX as f32 * w,
                y0 + (1.0 - py as f32 / LEVEL_MAX as f32) * h,
            )
        };
        let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
        let hit = pts
            .iter()
            .enumerate()
            .map(|(n, &q)| {
                let (sx, sy) = screen(q);
                (n, (sx - mx).hypot(sy - my))
            })
            .filter(|&(_, d)| d <= GRAB)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(n, _)| n);
        self.docs[i].end_step();
        match hit {
            Some(n) if ev.click_count >= 2 => {
                if pts.len() > 2 {
                    let mut rest = pts.clone();
                    rest.remove(n);
                    self.edit_selected(Step::New, cx, |s| {
                        tone::set_curve(&mut s.correction, k, &rest)
                    });
                }
            }
            Some(n) => {
                let mut others = pts.clone();
                others.remove(n);
                self.tone.drag = Some(CurveDrag { others, rank: n });
            }
            None => {
                if pts.len() >= MAX_POINTS {
                    self.status = format!("A curve holds at most {MAX_POINTS} points.");
                    return cx.notify();
                }
                let rank = pts.iter().position(|q| q.0 > x).unwrap_or(pts.len());
                if rank == 0 || rank == pts.len() || pts.iter().any(|q| q.0 == x) {
                    return cx.notify();
                }
                self.tone.drag = Some(CurveDrag { others: pts, rank });
                self.curve_drag_to(x, y, cx);
            }
        }
        cx.notify();
    }

    fn curve_drag_to(&mut self, x: i64, y: i64, cx: &mut Context<Self>) {
        let Some(d) = self.tone.drag.clone() else {
            return;
        };
        // Between its neighbors, so the points keep their order.
        let lo = d.rank.checked_sub(1).map_or(0, |r| d.others[r].0 + 1);
        let hi = d.others.get(d.rank).map_or(LEVEL_MAX, |q| q.0 - 1);
        if lo > hi {
            return;
        }
        let mut pts = d.others.clone();
        pts.insert(d.rank, (x.clamp(lo, hi), y));
        let k = self.tone.curve;
        self.edit_selected(Step::Continue, cx, |s| {
            tone::set_curve(&mut s.correction, k, &pts)
        });
    }

    fn curve_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.tone.drag.is_none() || ev.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (x, y) = self.curve_point(ev.position);
        self.curve_drag_to(x, y, cx);
        cx.notify();
    }

    fn curve_up(&mut self, cx: &mut Context<Self>) {
        if self.tone.drag.take().is_some() {
            self.end_gesture(cx);
            cx.notify();
        }
    }

    /// The shown curve at 0..255, from its control points (cached while they stay the same).
    fn curve_samples(&self, pts: &[(i64, i64)], s: &ImageSetting) -> Rc<Vec<f32>> {
        if let Some((key, v)) = &*self.tone.samples.borrow()
            && key == pts
        {
            return v.clone();
        }
        let t = curves::gradation(&s.correction.gradation(self.tone.curve));
        let v: Rc<Vec<f32>> = Rc::new(
            (0..=LEVEL_MAX as usize)
                .map(|x| t[(x << 6).min(curves::MAX as usize)] as f32 / curves::MAX as f32)
                .collect(),
        );
        *self.tone.samples.borrow_mut() = Some((pts.to_vec(), v.clone()));
        v
    }

    pub(super) fn pick_button(
        &self,
        id: &'static str,
        label: &'static str,
        tip: &'static str,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        button(id, ButtonKind::Ghost, ButtonSize::XSmall, cx)
            .icon(icon(IconName::Pipette))
            .label(label)
            .tooltip(tip)
            .toggle_on(on, IconName::Pipette, cx)
    }

    /// The classic engine's levels: Shadow and Highlight of all channels or one, the pickers,
    /// and what Auto does at each end.
    pub(in crate::workspace) fn levels_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        if develop::engine(&setting) != EngineKind::Classic {
            return panel;
        }
        let p = palette(cx);
        let (head, open) = self.header_with_help(
            "Levels",
            IconName::Contrast,
            Some(
                "FlexColor's Shadow and Highlight: the input levels that become black and white, \
                 in FlexColor's 0 to 255. Auto sets them from the histogram of the selected crop. \
                 Enhanced shadow detail grays out color noise near black on positives and widens \
                 the inversion of negatives."
                    .into(),
            ),
            None,
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let gray = develop::is_gray(&setting);
        let ch = if gray { 0 } else { self.tone.levels_channel };
        if !gray {
            let mut seg = segmented(cx);
            for (n, (id, label)) in [
                ("lvl-ch-rgb", "RGB"),
                ("lvl-ch-r", "Red"),
                ("lvl-ch-g", "Green"),
                ("lvl-ch-b", "Blue"),
            ]
            .into_iter()
            .enumerate()
            {
                seg =
                    seg.child(segment(id, label, None, ch == n, false, cx).on_click(
                        cx.listener(move |this, _, _, cx| this.set_levels_channel(n, cx)),
                    ));
            }
            panel = panel.child(div().pb_1().child(seg));
        }
        let (sh, hi) = [
            (KnobId::Shadow, KnobId::Highlight),
            (KnobId::ShadowRed, KnobId::HighlightRed),
            (KnobId::ShadowGreen, KnobId::HighlightGreen),
            (KnobId::ShadowBlue, KnobId::HighlightBlue),
        ][ch];
        panel = panel
            .children(self.knob_row(sh, &setting, cx))
            .children(self.knob_row(hi, &setting, cx));
        let tool = self.tone.tool;
        let mut pickers = div().h_flex().gap_1().pt_1().child(tid(
            "pick-shadow",
            self.pick_button(
                "pick-shadow",
                "Black",
                "Click the darkest point that should be black (Alt: each channel on its own)",
                tool == Some(ToneTool::Shadow),
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_tone_tool(ToneTool::Shadow, cx))),
        ));
        if !gray {
            pickers = pickers.child(tid(
                "pick-neutral",
                self.pick_button(
                    "pick-neutral",
                    "Gray",
                    "Click a gray in the picture to make it neutral",
                    self.neg_ui.picking,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_wb_pick(cx))),
            ));
        }
        pickers = pickers.child(tid(
            "pick-highlight",
            self.pick_button(
                "pick-highlight",
                "White",
                "Click the lightest point that should be white (Alt: each channel on its own)",
                tool == Some(ToneTool::Highlight),
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_tone_tool(ToneTool::Highlight, cx))),
        ));
        panel = panel.child(pickers);
        if !gray {
            panel = panel.child(self.neutral_presets_row(true, cx));
        }
        let neutral = tone::neutral(&setting.correction);
        if !gray && neutral != [128; 3] {
            panel = panel.child(
                div()
                    .h_flex()
                    .gap_1()
                    .items_center()
                    .pt_1()
                    .child(
                        div()
                            .flex_1()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .numeric()
                            .child(format!(
                                "Neutral point {} {} {}",
                                neutral[0], neutral[1], neutral[2]
                            )),
                    )
                    .child(tid(
                        "neutral-reset",
                        button("neutral-reset", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .icon(icon(IconName::RotateCcw))
                            .label("Clear")
                            .tooltip("Remove the neutral point")
                            .on_click(cx.listener(|this, _, _, cx| this.reset_neutral(cx))),
                    )),
            );
        }
        panel = panel
            .children(self.knob_row(KnobId::AutoShadow, &setting, cx))
            .children(self.knob_row(KnobId::AutoHighlight, &setting, cx));
        if !gray {
            let c = &setting.correction;
            let (rs, rh) = (
                c.remove_cast_shadow.unwrap_or(false),
                c.remove_cast_highlight.unwrap_or(false),
            );
            panel =
                panel.child(
                    div()
                        .h_flex()
                        .gap_3()
                        .pt_1()
                        .items_center()
                        .child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .child("Auto removes cast:"),
                        )
                        .child(tid(
                            "cast-shadow",
                            checkbox("cast-shadow")
                                .label("Shadow")
                                .checked(rs)
                                .on_click(cx.listener(|this, _: &bool, _, cx| {
                                    this.set_remove_cast(false, cx)
                                })),
                        ))
                        .child(tid(
                            "cast-highlight",
                            checkbox("cast-highlight")
                                .label("Highlight")
                                .checked(rh)
                                .on_click(cx.listener(|this, _: &bool, _, cx| {
                                    this.set_remove_cast(true, cx)
                                })),
                        )),
                );
        }
        panel.child(
            div().pt_1().child(tid(
                "enhanced-shadow",
                checkbox("enhanced-shadow")
                    .label("Enhanced shadow detail")
                    .checked(setting.correction.enhanced_shadow.unwrap_or(false))
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_enhanced_shadow(cx))),
            )),
        )
    }

    /// FlexColor's gradation curves for any engine: master, R, G, B and C, M, Y.
    pub(in crate::workspace) fn curves_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        let p = palette(cx);
        let (head, open) = self.header_with_help(
            "Curves",
            IconName::Spline,
            Some(
                "FlexColor's gradation curves, 0 to 255. Click the curve to add a point (up to \
                 10), drag to move it, double-click to remove it. RGB shapes all channels; C, M \
                 and Y take away from the channel opposite."
                    .into(),
            ),
            None,
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let gray = develop::is_gray(&setting);
        let k = if gray { 0 } else { self.tone.curve };
        if !gray {
            let mut seg = segmented(cx);
            for (n, (id, label)) in CURVE_TABS.into_iter().enumerate() {
                let edited = !tone::is_identity(&tone::curve(&setting.correction, n));
                let label = if edited {
                    format!("{label}*")
                } else {
                    label.to_string()
                };
                seg = seg.child(
                    segment(id, &label, None, k == n, false, cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_curve_tab(n, cx))),
                );
            }
            panel = panel.child(div().pb_1().child(seg));
        }
        let pts = tone::curve(&setting.correction, k);
        let samples = self.curve_samples(&pts, &setting);
        let color: Hsla = match k {
            1 => rgba(0xff5a5aff).into(),
            2 => rgba(0x3fbf55ff).into(),
            3 => rgba(0x5a8cffff).into(),
            4 => rgba(0x2fc4d0ff).into(),
            5 => rgba(0xd05ad0ff).into(),
            6 => rgba(0xd8b82aff).into(),
            _ => p.fg,
        };
        let (grid, faint) = (p.border, p.muted.opacity(0.5));
        let marker = self.tone.marker;
        let bounds = self.tone.curve_bounds.clone();
        let points = pts.clone();
        let editor = canvas(
            move |b, _, _| bounds.set(b),
            move |b, _, window, _| {
                let (x0, y0, w, h) = plot(b);
                let at = |u: f32, v: f32| point(px(x0 + u * w), px(y0 + (1.0 - v) * h));
                let line = |pts: &[Point<Pixels>], width: f32, c: Hsla, window: &mut Window| {
                    let mut path = PathBuilder::stroke(px(width));
                    path.move_to(pts[0]);
                    for q in &pts[1..] {
                        path.line_to(*q);
                    }
                    if let Ok(p) = path.build() {
                        window.paint_path(p, c);
                    }
                };
                for n in 1..4 {
                    let f = n as f32 / 4.0;
                    line(&[at(f, 0.0), at(f, 1.0)], 1.0, grid, window);
                    line(&[at(0.0, f), at(1.0, f)], 1.0, grid, window);
                }
                line(&[at(0.0, 0.0), at(1.0, 1.0)], 1.0, faint, window);
                if let Some(m) = marker {
                    let u = m as f32 / LEVEL_MAX as f32;
                    line(&[at(u, 0.0), at(u, 1.0)], 1.5, faint, window);
                }
                let curve: Vec<Point<Pixels>> = samples
                    .iter()
                    .enumerate()
                    .map(|(x, &y)| at(x as f32 / LEVEL_MAX as f32, y))
                    .collect();
                // FlexColor's curve is a Bezier over its points: show the polygon it follows.
                let polygon: Vec<Point<Pixels>> = points
                    .iter()
                    .map(|&(u, v)| at(u as f32 / LEVEL_MAX as f32, v as f32 / LEVEL_MAX as f32))
                    .collect();
                if points.len() > 2 && !tone::is_identity(&points) {
                    line(&polygon, 1.0, color.opacity(0.35), window);
                }
                line(&curve, 2.0, color, window);
                for &(px_, py_) in &points {
                    let c = at(px_ as f32 / LEVEL_MAX as f32, py_ as f32 / LEVEL_MAX as f32);
                    let r = px(4.0);
                    window.paint_quad(
                        fill(
                            Bounds::new(point(c.x - r, c.y - r), size(r * 2.0, r * 2.0)),
                            color,
                        )
                        .border_widths(px(1.0))
                        .border_color(black().opacity(0.5)),
                    );
                }
            },
        )
        .size_full();
        panel = panel.child(tid(
            "curve-editor",
            div()
                .id("curve-editor")
                .w_full()
                .flex_shrink_0()
                .h(px(CURVE_H))
                .rounded(px(4.))
                .border_1()
                .border_color(p.border)
                .bg(p.panel)
                .cursor_crosshair()
                .child(editor)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| this.curve_down(ev, cx)),
                )
                .on_mouse_move(
                    cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.curve_move(ev, cx)),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| this.curve_up(cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| this.curve_up(cx)),
                ),
        ));
        let edited = !tone::is_identity(&pts);
        let mut row = div().h_flex().gap_1().pt_1().child(tid(
            "pick-curve",
            self.pick_button(
                "pick-curve",
                "Find tone",
                "Click the picture to mark that tone on the curve",
                self.tone.tool == Some(ToneTool::Curve),
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_tone_tool(ToneTool::Curve, cx))),
        ));
        if marker.is_some() {
            row = row.child(tid(
                "curve-add-marker",
                button(
                    "curve-add-marker",
                    ButtonKind::Ghost,
                    ButtonSize::XSmall,
                    cx,
                )
                .icon(icon(IconName::Plus))
                .label("Add point")
                .tooltip("Add a point on the curve at the marked tone")
                .on_click(cx.listener(|this, _, _, cx| this.add_marker_point(cx))),
            ));
        }
        row = row.child(tid(
            "curve-reset",
            button("curve-reset", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::RotateCcw))
                .label("Reset")
                .tooltip("Make this curve straight again")
                .disabled(!edited)
                .on_click(cx.listener(|this, _, _, cx| this.reset_curve(cx))),
        ));
        let note = match marker {
            Some(m) => format!("{} points. Marked tone: {m}.", pts.len()),
            None => format!("{} points.", pts.len()),
        };
        panel.child(row).child(
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .pt_1()
                .child(note),
        )
    }

    /// Saves the selected picture's neutral as a preset named after it.
    fn save_neutral_preset(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let s = self.docs[i].setting();
        let (classic, values) = match develop::adjustments(&s) {
            Adjustments::Classic { .. } => (true, tone::neutral(&s.correction).map(|v| v as f32)),
            Adjustments::Negative { balance, .. } => (false, balance),
        };
        let base = format!("Neutral of {}", self.docs[i].name);
        let taken = |n: &str| self.settings.neutral_presets.iter().any(|p| p.name == n);
        let name = (1..)
            .map(|k| {
                if k == 1 {
                    base.clone()
                } else {
                    format!("{base} {k}")
                }
            })
            .find(|n| !taken(n))
            .unwrap_or(base);
        self.status = format!("Saved \"{name}\".");
        self.settings.neutral_presets.push(NeutralPreset {
            name,
            classic,
            values,
        });
        self.save_settings(cx);
        cx.notify();
    }

    fn apply_neutral_preset(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(p) = self.settings.neutral_presets.get(n).cloned() else {
            return;
        };
        let changed = self.edit_selected(Step::New, cx, |s| match develop::adjustments(s) {
            Adjustments::Classic { .. } if p.classic => {
                tone::set_neutral(&mut s.correction, p.values.map(|v| v.round() as i64))
            }
            Adjustments::Negative {
                exposure,
                print_contrast,
                balance,
            } if !p.classic && balance != p.values => {
                develop::set_adjustments(
                    s,
                    &Adjustments::Negative {
                        exposure,
                        balance: p.values,
                        print_contrast,
                    },
                );
                true
            }
            _ => false,
        });
        self.status = if changed {
            format!("Neutral from \"{}\".", p.name)
        } else {
            format!("\"{}\" changes nothing here.", p.name)
        };
        self.pending_slider_sync = true;
        cx.notify();
    }

    fn delete_neutral_preset(&mut self, n: usize, cx: &mut Context<Self>) {
        if n < self.settings.neutral_presets.len() {
            let p = self.settings.neutral_presets.remove(n);
            self.status = format!("Deleted \"{}\".", p.name);
            self.save_settings(cx);
        }
        cx.notify();
    }

    /// Neutral presets for the selected picture's engine: apply, delete, save this one's.
    pub(in crate::workspace) fn neutral_presets_row(
        &self,
        classic: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let mut chips = div().h_flex().flex_wrap().gap_1().items_center();
        for (n, preset) in self.settings.neutral_presets.iter().enumerate() {
            if preset.classic != classic {
                continue;
            }
            chips = chips.child(
                div()
                    .h_flex()
                    .items_center()
                    .child(tid(
                        format_args!("neutral-preset-{n}"),
                        segment(
                            SharedString::from(format!("neutral-preset-{n}")),
                            &preset.name,
                            None,
                            false,
                            false,
                            cx,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.apply_neutral_preset(n, cx)),
                        ),
                    ))
                    .child(tid(
                        format_args!("neutral-preset-del-{n}"),
                        tool_button(
                            SharedString::from(format!("neutral-preset-del-{n}")),
                            IconName::X,
                            "Delete this preset",
                        )
                        .xsmall()
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.delete_neutral_preset(n, cx)),
                        ),
                    )),
            );
        }
        chips = chips.child(tid(
            "neutral-save",
            button("neutral-save", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::BookmarkPlus))
                .label("Save neutral")
                .tooltip("Keep this picture's neutral as a preset for other pictures")
                .on_click(cx.listener(|this, _, _, cx| this.save_neutral_preset(cx))),
        ));
        div()
            .v_flex()
            .gap_1()
            .pt_1()
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child("Neutral presets"),
            )
            .child(chips)
    }

    /// The Auto on new crop switch, for previews.
    pub(in crate::workspace) fn auto_on_crop_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let i = self.selected?;
        if !self.docs[i].is_preview() {
            return None;
        }
        let on = self.settings.auto_on_new_crop;
        Some(
            div().pt_1().child(tid(
                "auto-on-crop",
                checkbox("auto-on-crop")
                    .label("Auto on each new crop")
                    .checked(on)
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_auto_on_crop(cx))),
            )),
        )
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn tone_state(&self) -> String {
        let head = format!(
            "tone: channel={} curve={} tool={:?} marker={:?} auto_on_crop={}\n",
            self.tone.levels_channel,
            self.tone.curve,
            self.tone.tool,
            self.tone.marker,
            self.settings.auto_on_new_crop,
        );
        let Some(i) = self.selected else {
            return head;
        };
        let s = self.docs[i].setting();
        let c = &s.correction;
        let lv = |end| -> Vec<i64> { (0..4).map(|ch| tone::level(c, ch, end)).collect() };
        let curves: Vec<String> = (0..tone::CURVES)
            .map(|k| {
                let pts = tone::curve(c, k);
                if tone::is_identity(&pts) {
                    "-".into()
                } else {
                    pts.iter()
                        .map(|(x, y)| format!("{x},{y}"))
                        .collect::<Vec<_>>()
                        .join(";")
                }
            })
            .collect();
        format!(
            "{head}levels: shadow={:?} highlight={:?} midtone={} depth={} neutral={:?} auto={},{} \
             cast={},{} enhanced={}\ncurves: {}\n",
            lv(tone::End::Shadow),
            lv(tone::End::Highlight),
            tone::midtone(c),
            c.lightness.unwrap_or(0),
            tone::neutral(c),
            c.auto_shadow.unwrap_or(0),
            c.auto_highlight.unwrap_or(0),
            c.remove_cast_shadow.unwrap_or(false),
            c.remove_cast_highlight.unwrap_or(false),
            c.enhanced_shadow.unwrap_or(false),
            curves.join(" | "),
        )
    }
}
