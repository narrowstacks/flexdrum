//! Tone tools in Edit: the Levels section of the classic and Print engines (Shadow,
//! Midtone and Highlight per channel and the point pickers, with the classic engine's Auto % and
//! cast removal; the histogram is `levels_editor`), the classic engine's Output levels section and the Curves section (FlexColor's seven gradation curves, for every engine, with a
//! picker that marks a tone of the picture on the curve). Auto Adjust re-fits the selected crop. The math and the
//! FlexColor keys are `flexdrum_imaging::tone`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use flexdrum_imaging::develop::{self, Adjustments, FitHints};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::knobs::{KnobId, knob};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::tone::{self, End, EndPoint, LEVEL_MAX, MAX_POINTS, Pick};
use flexdrum_imaging::workflow::EngineKind;
use flexdrum_imaging::{color, curves};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::*;

mod bend;

use super::Workspace;
use super::help_panel::help_area;
use super::panels::RIGHT_W;
use super::prefs::NeutralPreset;
use super::testid::tid;
use super::tools::Tool;
use crate::doc::Step;
use crate::icons::IconName;
use crate::render::{BINS, Histogram};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{
    ButtonKind, ButtonSize, ToggleOn, button, checkbox, segment, segmented, switch, tool_button,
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
    /// A drag up or down on the picture moves the shown curve at the tone under the pointer (see
    /// [`bend`]). Stays out until put away.
    Bend,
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

/// Arrow key presses on a curve point or the color pad closer together than this are one undo step.
const NUDGE_PAUSE: std::time::Duration = std::time::Duration::from_millis(600);
/// Pointer distance (points) that grabs a curve point.
const GRAB: f32 = 8.0;
/// A curve's points and the plot sampled from them.
type CurveSamples = (Vec<(i64, i64)>, Rc<Vec<f32>>);

/// Height of the curve editor in a panel of the normal width, and in the widest.
const CURVE_H: (f32, f32) = (196.0, 280.0);

/// The curve grows with the panel, so that a wide one is not all width.
fn curve_h(panel: f32) -> f32 {
    let normal = f32::from(RIGHT_W);
    (CURVE_H.0 + (panel - normal) * 0.6).clamp(CURVE_H.0, CURVE_H.1)
}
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

/// The corner that end point `n` of a curve with `len` points starts in: black for the first,
/// white for the last. None for a point between them.
fn end_corner(n: usize, len: usize) -> Option<(i64, i64)> {
    if n == 0 {
        Some((0, 0))
    } else {
        (n + 1 == len).then_some((LEVEL_MAX, LEVEL_MAX))
    }
}

/// `points` with point `n` moved to (`x`, `y`), held between its neighbors so that the points keep
/// their order. None when there is no room for it, or no such point.
fn move_point(points: &[(i64, i64)], n: usize, (x, y): (i64, i64)) -> Option<Vec<(i64, i64)>> {
    points.get(n)?;
    let lo = n.checked_sub(1).map_or(0, |r| points[r].0 + 1);
    let hi = points.get(n + 1).map_or(LEVEL_MAX, |q| q.0 - 1);
    if lo > hi {
        return None;
    }
    let mut pts = points.to_vec();
    pts[n] = (x.clamp(lo, hi), y.clamp(0, LEVEL_MAX));
    Some(pts)
}

/// A curve point being dragged: the curve's other points, and where the dragged one sits among
/// them.
#[derive(Clone, Debug)]
struct CurveDrag {
    /// The document and the curve (see `CURVE_TABS`) it belongs to.
    doc: u64,
    curve: usize,
    others: Vec<(i64, i64)>,
    rank: usize,
}

/// An area of an image in fractions of it: left, top, width, height.
pub(super) type Region = (f32, f32, f32, f32);

#[derive(Default)]
pub(super) struct ToneUi {
    /// Levels shown: 0 all channels, 1..3 R, G, B.
    pub levels_channel: usize,
    /// Curve shown (see `CURVE_TABS`).
    pub curve: usize,
    pub tool: Option<ToneTool>,
    /// The document Auto last ran on, the area it fitted and the setting it left there (see
    /// `auto_done`).
    auto_done: Option<(u64, Option<Region>, ImageSetting)>,
    /// The tone the gradation picker found (0..255 on the shown curve's input).
    /// With the document it was read from: it does not show on another picture's curve.
    pub marker: Option<(u64, i64)>,
    /// The hue region selective color edits (index into `color::HUES`).
    pub hue: usize,
    /// The color the dominant color picker read: 14-bit, after the tone curves.
    pub hue_sample: Option<[u16; 3]>,
    curve_bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<CurveDrag>,
    bend: Option<bend::Bend>,
    /// The curve point that the arrow keys move: its document, curve and position. A point that
    /// is no longer there (a reset, an undo) is not selected.
    point: Option<(u64, usize, (i64, i64))>,
    /// Ends the undo step of a run of arrow key presses on a document after a pause.
    nudge_end: Option<(u64, Task<()>)>,
    /// The curve input (0..255) under the pointer, for the readout under the curve.
    pub hover: Option<i64>,
    /// The histogram drawn behind the curve, for what it was made from.
    hist: RefCell<Option<(CurveHistKey, Rc<Vec<f32>>)>>,
    /// The shown curve sampled at 0..255, for the points it was drawn from.
    samples: RefCell<Option<CurveSamples>>,
}

/// The colors of the channels, as RGBA: red, green, blue, then cyan, magenta and yellow. The
/// curves and the color balance sliders draw with them.
pub(in crate::workspace) const CHANNEL_INK: [u32; 6] = [
    0xff5a5aff, 0x3fbf55ff, 0x5a8cffff, 0x2fc4d0ff, 0xd05ad0ff, 0xd8b82aff,
];

impl Workspace {
    /// The area Auto fits: the selected crop of a preview, or the crop of a scan, else the whole
    /// image.
    pub(super) fn auto_region(&self, i: usize) -> Option<Region> {
        let d = &self.docs[i];
        let c = if d.is_preview() {
            *d.crops().get(self.crop_sel?)?
        } else {
            d.scan_crop()?
        };
        Some((c.x, c.y, c.w, c.h))
    }

    fn auto_corrected(&self, i: usize, s: &ImageSetting) -> ImageSetting {
        let sample = self.fit_sample(develop::engine(s), develop::film(s), i);
        let hints = FitHints {
            sample: sample.as_deref(),
            ..FitHints::default()
        };
        // A preview, or a scan of a strip, has no roll to go back to: its own fit is the roll's.
        let alone = self.docs[i].is_preview()
            || develop::negative_params(s)
                .and_then(|p| p.roll)
                .is_some_and(|r| self.own_roll(i, &r));
        let auto = if alone {
            develop::auto_correct
        } else {
            develop::auto_correct_frame
        };
        let mut out = auto(s, self.docs[i].view(), self.auto_region(i), hints);
        // Levels that were off are on again, as after any edit of them, so that the fit shows.
        if develop::engine(&out) == EngineKind::Classic && !out.correction.apply_histogram() {
            out.correction.apply_histogram = Some(true);
        }
        out
    }

    /// The selected document's setting with the noise that Dark detail needs measured; None when
    /// it already is.
    pub(super) fn with_shadow_noise(&self) -> Option<ImageSetting> {
        let i = self.selected?;
        let mut s = self.docs[i].setting();
        if !develop::needs_shadow_noise(&s) {
            return None;
        }
        let sample = self.fit_sample(develop::engine(&s), develop::film(&s), i);
        let hints = FitHints {
            sample: sample.as_deref(),
            ..FitHints::default()
        };
        develop::measure_shadow_noise(&mut s, self.docs[i].view(), hints);
        Some(s)
    }

    /// FlexColor's Auto Corrections: fits levels (classic) or film base and ranges (Print and
    /// Flat) to the selected crop, or the whole image, keeping every other adjustment.
    pub(super) fn auto_adjust(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if self.waits_for_view("auto", &[i], |w, cx| w.auto_adjust(cx)) {
            return;
        }
        let s = self.auto_corrected(i, &self.docs[i].setting());
        let what = match (self.auto_region(i), self.crop_sel) {
            (Some(_), Some(n)) if self.docs[i].is_preview() => {
                let crop = n + 1;
                t!("tone-auto-crop", crop = crop)
            }
            (Some(_), _) => t!("tone-auto-scan-crop"),
            _ => t!("tone-auto-whole"),
        };
        self.tone.auto_done = Some((self.docs[i].id, self.auto_region(i), s.clone()));
        let follows = |s: &ImageSetting| {
            develop::negative_params(s).is_some_and(|p| p.roll.is_some_and(|r| r.follow))
        };
        let left = !self.docs[i].is_preview() && follows(&self.docs[i].setting()) && !follows(&s);
        let changed = self.edit_selected(Step::New, cx, |cur| {
            *cur = s;
            true
        });
        self.status = if changed && left {
            t!("status-auto-own-fit", what = what)
        } else if changed {
            t!("status-auto-corrected", what = what)
        } else {
            t!("status-auto-unchanged", what = what)
        };
        self.pending_slider_sync = true;
        cx.notify();
    }

    /// Whether document `i` still has the setting Auto left there, for the same area. Its button then shows a check
    /// mark, because a picture that already had the automatic fit does not change.
    pub(super) fn auto_done(&self, i: usize) -> bool {
        self.tone.auto_done.as_ref().is_some_and(|(id, area, s)| {
            *id == self.docs[i].id && *area == self.auto_region(i) && *s == self.docs[i].setting()
        })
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
        if self.waits_for_view("auto knob", &[i], move |w, cx| {
            w.apply_auto_knob(id, Step::New, cx);
        }) {
            return;
        }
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
        let key = if highlight {
            "cast highlight"
        } else {
            "cast shadow"
        };
        if self.waits_for_view(key, &[i], move |w, cx| w.set_remove_cast(highlight, cx)) {
            return;
        }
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
            self.show_all_tools(|_| true, cx);
            if t == ToneTool::Bend {
                // They use a drag on the picture too.
                self.put_brush_away();
                self.end_cropping(cx);
            }
            self.dens.on = false;
            self.close_target();
            self.neg_ui.picking = false;
            // The tool stays on when another picture is selected.
            self.tell_in_mode(match t {
                ToneTool::Shadow => t!("status-pick-shadow"),
                ToneTool::Highlight => t!("status-pick-highlight"),
                ToneTool::Curve => t!("status-pick-curve"),
                ToneTool::Bend => t!("status-bend-curve"),
                ToneTool::Hue => t!("status-pick-hue"),
            });
        } else {
            self.end_picks();
        }
        cx.notify();
    }

    /// Turns the pickers off, those of the tones and of the neutral point.
    pub(super) fn end_picks(&mut self) {
        self.tone.tool = None;
        self.tone.marker = None;
        self.tone.bend = None;
        self.neg_ui.picking = false;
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
        match t {
            // A press that bends goes to `bend_down`.
            ToneTool::Curve | ToneTool::Bend => {
                self.mark_on_curve(i, rect);
            }
            ToneTool::Hue => {
                self.tone.tool = None;
                let patch = tone::patch(self.docs[i].pixels(), rect);
                let s = self.docs[i].setting();
                let sample = tone::color_sample(&s.correction, &patch);
                self.tone.hue = color::dominant_color(sample);
                self.tone.hue_sample = Some(sample);
                self.tell_here(t!(
                    "status-hue-picked",
                    hue = crate::labels::hue(self.tone.hue)
                ));
            }
            ToneTool::Shadow | ToneTool::Highlight => {
                self.tone.tool = None;
                let which = if t == ToneTool::Shadow {
                    Pick::Shadow
                } else {
                    Pick::Highlight
                };
                self.level_pick(i, rect, which, per_channel, cx);
            }
        }
        cx.notify();
    }

    /// The marked tone, when it was read from the selected picture.
    fn curve_marker(&self) -> Option<i64> {
        let id = self.docs[self.selected?].id;
        self.tone.marker.filter(|m| m.0 == id).map(|m| m.1)
    }

    /// The curve that Curves shows for document `i`. A gray picture has one curve.
    fn shown_curve(&self, i: usize) -> usize {
        if develop::is_gray(&self.docs[i].setting()) {
            0
        } else {
            self.tone.curve
        }
    }

    /// Marks the tone of a film-space area of document `i` on the shown curve, and returns it.
    pub(super) fn mark_on_curve(&mut self, i: usize, rect: Region) -> i64 {
        let s = self.docs[i].setting();
        let k = self.shown_curve(i);
        let patch = tone::patch(self.docs[i].pixels(), rect);
        let v = tone::curve_input(&s, self.docs[i].doc().dark_std_dev(), &patch, k);
        self.tone.marker = Some((self.docs[i].id, v));
        self.tell_here(t!("status-tone-marked", value = v));
        v
    }

    /// The black and white point pickers of the levels: the tone of a film-space area of
    /// document `i` becomes black or white, as one undo step.
    pub(super) fn level_pick(
        &mut self,
        i: usize,
        rect: Region,
        which: Pick,
        per_channel: bool,
        cx: &mut Context<Self>,
    ) {
        let patch = tone::patch(self.docs[i].pixels(), rect);
        let dark = self.docs[i].doc().dark_std_dev();
        let changed = self.edit_docs(&[i], Step::New, cx, |s| {
            tone::pick_level(s, dark, which, &patch, per_channel)
        });
        self.tell_here(match (changed, which) {
            (true, Pick::Shadow) => t!("status-shadow-picked"),
            (true, _) => t!("status-highlight-picked"),
            (false, _) => t!("status-pick-unchanged"),
        });
        self.pending_slider_sync = true;
        cx.notify();
    }

    /// The gray picker on the classic engine: the picked color becomes the neutral point.
    pub(super) fn neutral_pick(
        &mut self,
        i: usize,
        rect: (f32, f32, f32, f32),
        cx: &mut Context<Self>,
    ) {
        let patch = tone::patch(self.docs[i].pixels(), rect);
        let changed = self.edit_docs(&[i], Step::New, cx, |s| {
            tone::pick(&mut s.correction, Pick::Neutral, &patch, false)
        });
        self.tell_here(if changed {
            t!("status-neutral-picked")
        } else {
            t!("status-neutral-unchanged")
        });
        self.pending_slider_sync = true;
        cx.notify();
    }

    fn reset_neutral(&mut self, cx: &mut Context<Self>) {
        self.edit_levels(Step::New, cx, |c| tone::set_neutral(c, [128; 3]));
        cx.notify();
    }

    fn reset_output(&mut self, cx: &mut Context<Self>) {
        self.edit_selected(Step::New, cx, |s| tone::reset_output(&mut s.correction));
        self.pending_slider_sync = true;
        cx.notify();
    }

    fn set_end_point(&mut self, end: End, to: EndPoint, cx: &mut Context<Self>) {
        self.edit_selected(Step::New, cx, |s| {
            tone::set_end_point(&mut s.correction, end, to)
        });
    }

    /// The switch of one of FlexColor's tools, which is `on` now and which `set` turns on or off. Off, the tool keeps its values and does nothing.
    fn apply_switch(
        &self,
        id: &'static str,
        label: String,
        on: bool,
        set: fn(&mut ImageSetting, bool) -> bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div().pt_1().pb_2().child(tid(
            id,
            switch(id, cx)
                .label(label)
                .checked(on)
                .on_click(cx.listener(move |this, _: &bool, _, cx| {
                    this.edit_selected(Step::New, cx, |s| set(s, !on));
                })),
        ))
    }

    /// FlexColor's switch for its gradation sliders, under them (classic engine only).
    pub(in crate::workspace) fn apply_sliders_row(
        &self,
        setting: &ImageSetting,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        (develop::engine(setting) == EngineKind::Classic).then(|| {
            self.apply_switch(
                "sliders-on",
                t!("adjust-apply-sliders"),
                setting.correction.apply_sliders(),
                |s, on| {
                    s.correction.apply_sliders = Some(on);
                    true
                },
                cx,
            )
            .pt_3()
        })
    }

    /// The tabs that pick the channel the levels sections show.
    fn channel_tabs(&self, ids: [&'static str; 4], cx: &mut Context<Self>) -> Div {
        let mut seg = segmented(cx);
        let labels = [
            t!("levels-rgb"),
            t!("levels-red"),
            t!("levels-green"),
            t!("levels-blue"),
        ];
        for (n, (id, label)) in ids.into_iter().zip(labels).enumerate() {
            seg = seg.child(
                segment(id, &label, None, self.tone.levels_channel == n, false, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_levels_channel(n, cx))),
            );
        }
        div().pb_1().child(seg)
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
        let Some(k) = self.selected.map(|i| self.shown_curve(i)) else {
            return;
        };
        self.edit_selected(Step::New, cx, |s| {
            tone::set_curve(&mut s.correction, k, &[])
        });
        cx.notify();
    }

    /// Adds a point on the shown curve at the marked tone.
    fn add_marker_point(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(v)) = (self.selected, self.curve_marker()) else {
            return;
        };
        let k = self.shown_curve(i);
        let s = self.docs[i].setting();
        // Old files can hold a curve with no points.
        let mut pts = tone::normalize(&tone::curve(&s.correction, k));
        if pts.len() >= MAX_POINTS {
            self.status = t!("status-curve-full", max = MAX_POINTS);
            return cx.notify();
        }
        // Outside the ends it would become the black or white point.
        if v <= pts[0].0 || v >= pts[pts.len() - 1].0 {
            self.status = t!("status-curve-outside");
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
        let k = self.shown_curve(i);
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
        self.end_nudge(cx);
        self.docs[i].end_step();
        let doc = self.docs[i].id;
        self.tone.point = None;
        match hit {
            Some(n) if ev.click_count >= 2 => {
                // The ends are the black and white points: they go back to their corner.
                let mut rest = pts.clone();
                match end_corner(n, pts.len()) {
                    Some(corner) => rest[n] = corner,
                    None => {
                        rest.remove(n);
                    }
                }
                self.edit_selected(Step::New, cx, |s| {
                    tone::set_curve(&mut s.correction, k, &rest)
                });
            }
            Some(n) => {
                let mut others = pts.clone();
                others.remove(n);
                self.tone.point = Some((doc, k, pts[n]));
                self.tone.drag = Some(CurveDrag {
                    doc,
                    curve: k,
                    others,
                    rank: n,
                });
            }
            None => {
                if pts.len() >= MAX_POINTS {
                    self.status = t!("status-curve-full", max = MAX_POINTS);
                    return cx.notify();
                }
                let rank = pts.iter().position(|q| q.0 > x).unwrap_or(pts.len());
                if rank == 0 || rank == pts.len() || pts.iter().any(|q| q.0 == x) {
                    return cx.notify();
                }
                self.tone.point = Some((doc, k, (x, y)));
                self.tone.drag = Some(CurveDrag {
                    doc,
                    curve: k,
                    others: pts,
                    rank,
                });
                self.curve_drag_to(x, y, cx);
            }
        }
        cx.notify();
    }

    fn curve_drag_to(&mut self, x: i64, y: i64, cx: &mut Context<Self>) {
        let Some(d) = self.tone.drag.clone() else {
            return;
        };
        if !self.drag_curve_point(&d, (x, y), cx) {
            self.tone.drag = None;
        }
    }

    /// Takes the point of a drag to `to`, or as near as its neighbors let it. False when the
    /// picture or the curve changed in mid-drag: the points are not this one's.
    fn drag_curve_point(&mut self, d: &CurveDrag, to: (i64, i64), cx: &mut Context<Self>) -> bool {
        let shown = (self.selected).map(|i| (self.docs[i].id, self.shown_curve(i)));
        if shown != Some((d.doc, d.curve)) {
            return false;
        }
        let mut pts = d.others.clone();
        pts.insert(d.rank, to);
        if let Some(pts) = move_point(&pts, d.rank, to) {
            self.tone.point = Some((d.doc, d.curve, pts[d.rank]));
            self.edit_selected(Step::Continue, cx, |s| {
                tone::set_curve(&mut s.correction, d.curve, &pts)
            });
        }
        true
    }

    /// The curve point that the arrow keys move (its place among the shown curve's points), while
    /// the curve editor is on screen.
    fn selected_point(&self) -> Option<usize> {
        let (doc, k, at) = self.tone.point?;
        let i = self.selected?;
        let d = &self.docs[i];
        let s = d.setting();
        if d.id != doc || k != self.shown_curve(i) || !self.tool_shown(Tool::Curves) {
            return None;
        }
        let pts = tone::curve(&s.correction, k);
        pts.iter().position(|&p| p == at)
    }

    /// The arrow keys: moves the selected curve point by `dx` to the right and `dy` down. Presses
    /// (and key repeats) without a pause between them are one undo step. False when no curve
    /// point is selected.
    pub(super) fn nudge_curve_point(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) -> bool {
        let (Some(n), Some((doc, k, _)), Some(i)) =
            (self.selected_point(), self.tone.point, self.selected)
        else {
            return false;
        };
        let pts = tone::curve(&self.docs[i].setting().correction, k);
        let to = (pts[n].0 + dx as i64, pts[n].1 - dy as i64);
        if let Some(pts) = move_point(&pts, n, to) {
            // The readout shows the point, not the pointer that rests on the editor.
            self.tone.hover = None;
            self.tone.point = Some((doc, k, pts[n]));
            self.edit_selected(Step::Continue, cx, |s| {
                tone::set_curve(&mut s.correction, k, &pts)
            });
            self.end_nudge_after_pause(doc, cx);
        }
        true
    }

    /// Ends the undo step of a run of arrow key presses on document `doc`, once they pause.
    pub(super) fn end_nudge_after_pause(&mut self, doc: u64, cx: &mut Context<Self>) {
        if self.tone.nudge_end.as_ref().is_some_and(|n| n.0 != doc) {
            self.end_nudge(cx);
        }
        let end = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NUDGE_PAUSE).await;
            let _ = this.update(cx, |w, cx| w.end_nudge(cx));
        });
        self.tone.nudge_end = Some((doc, end));
    }

    /// Ends the undo step of a run of arrow key presses now: another edit begins, or the run
    /// paused.
    pub(super) fn end_nudge(&mut self, cx: &mut Context<Self>) {
        if let Some((doc, _)) = self.tone.nudge_end.take() {
            self.end_step_of(doc, cx);
        }
    }

    /// Ends the undo step under way on document `doc`, also when another picture shows now.
    pub(super) fn end_step_of(&mut self, doc: u64, cx: &mut Context<Self>) {
        if let Some(i) = self.docs.iter().position(|d| d.id == doc) {
            self.docs[i].end_step();
            self.ensure_render(i, cx);
        }
    }

    fn curve_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (x, y) = self.curve_point(ev.position);
        if self.tone.drag.is_none() || ev.pressed_button != Some(MouseButton::Left) {
            // Only the readout changes: redraw the inspector alone, and only for a new value.
            if self.tone.hover != Some(x) {
                self.tone.hover = Some(x);
                self.notify_right(cx);
            }
            return;
        }
        self.tone.hover = Some(x);
        self.curve_drag_to(x, y, cx);
        cx.notify();
    }

    fn curve_leave(&mut self, cx: &mut Context<Self>) {
        // A drag goes on outside the editor.
        if self.tone.drag.is_none() && self.tone.hover.take().is_some() {
            self.notify_right(cx);
        }
    }

    fn curve_up(&mut self, cx: &mut Context<Self>) {
        if self.tone.drag.take().is_some() {
            self.end_gesture(cx);
            cx.notify();
        }
    }

    /// The shown curve at 0..255, from its control points (cached while they stay the same).
    fn curve_samples(&self, pts: &[(i64, i64)]) -> Rc<Vec<f32>> {
        if let Some((key, v)) = &*self.tone.samples.borrow()
            && key == pts
        {
            return v.clone();
        }
        let t = curves::point_curve(pts);
        let v: Rc<Vec<f32>> = Rc::new(
            (0..=LEVEL_MAX as usize)
                .map(|x| t[(x << 6).min(curves::MAX as usize)] as f32 / curves::MAX as f32)
                .collect(),
        );
        *self.tone.samples.borrow_mut() = Some((pts.to_vec(), v.clone()));
        v
    }

    /// The histogram behind curve `k`, on the curve's input axis (cached by its key). It counts
    /// the picture before its curves (the selected crop, else the frame), so it is a fixed
    /// reference while a curve changes.
    fn curve_hist(&self, s: &ImageSetting, k: usize) -> Option<Rc<Vec<f32>>> {
        let d = &self.docs[self.selected?];
        let from = d.curve_ref.as_ref()?;
        let rect = self
            .crop_sel
            .and_then(|n| d.crops().get(n))
            .map_or((0.0, 0.0, 1.0, 1.0), |c| {
                let c = c.to_view(d.orientation());
                (c.x, c.y, c.w, c.h)
            });
        let key = CurveHistKey {
            picture: from.output.clone(),
            rect,
            curve: k,
            // Only a channel's axis depends on the master curve.
            master: if k == 0 {
                Vec::new()
            } else {
                tone::curve(&s.correction, 0)
            },
        };
        if let Some((have, v)) = &*self.tone.hist.borrow()
            && *have == key
        {
            return Some(v.clone());
        }
        let hist = Histogram::of_region(&from.output, from.gray, rect);
        let master = curves::gradation(&s.correction.gradation(0));
        let v = Rc::new(curve_histogram(&hist, k, &master));
        *self.tone.hist.borrow_mut() = Some((key, v.clone()));
        Some(v)
    }

    pub(super) fn pick_button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        tip: impl Into<SharedString>,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        button(id, ButtonKind::Ghost, ButtonSize::XSmall, cx)
            .icon(icon(IconName::Pipette))
            .label(label)
            .tooltip(tip)
            .toggle_on(on, IconName::Pipette, cx)
    }

    /// The levels of the classic and Print engines: the histogram, Shadow, Highlight and what is
    /// between them of all channels or one, and the pickers. The classic engine also has what
    /// Auto does at each end.
    pub(in crate::workspace) fn levels_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        let p = palette(cx);
        let Some(levels) = develop::levels(&setting) else {
            return panel;
        };
        let classic = develop::engine(&setting) == EngineKind::Classic;
        let (head, open) =
            self.header_with_help("Levels", Some(t!("levels-help").into()), None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        panel = panel.child(self.apply_switch(
            "levels-on",
            t!("levels-apply"),
            levels.apply_histogram(),
            |s, on| {
                develop::edit_levels(s, |c| {
                    c.apply_histogram = Some(on);
                    true
                })
            },
            cx,
        ));
        let gray = develop::is_gray(&setting);
        if !gray {
            panel = panel
                .child(self.channel_tabs(["lvl-ch-rgb", "lvl-ch-r", "lvl-ch-g", "lvl-ch-b"], cx));
        }
        panel = panel.child(self.levels_editor(&setting, cx));
        // In the order of the handles, left to right.
        let rows = [
            [KnobId::Shadow, KnobId::Midtone, KnobId::Highlight],
            [KnobId::ShadowRed, KnobId::NeutralRed, KnobId::HighlightRed],
            [
                KnobId::ShadowGreen,
                KnobId::NeutralGreen,
                KnobId::HighlightGreen,
            ],
            [
                KnobId::ShadowBlue,
                KnobId::NeutralBlue,
                KnobId::HighlightBlue,
            ],
        ][self.levels_shown(&setting)];
        for id in rows {
            panel = panel.children(self.knob_row(id, &setting, cx));
        }
        let tool = self.tone.tool;
        let mut pickers = div().h_flex().gap_1().pt_2().pb_1().child(tid(
            "pick-shadow",
            self.pick_button(
                "pick-shadow",
                t!("levels-pick-black"),
                t!("levels-pick-black-tip"),
                tool == Some(ToneTool::Shadow),
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_tone_tool(ToneTool::Shadow, cx))),
        ));
        // Print takes the gray of a picture with Sample neutral, in Color balance.
        if !gray && classic {
            pickers = pickers.child(tid(
                "pick-neutral",
                self.pick_button(
                    "pick-neutral",
                    t!("levels-pick-gray"),
                    t!("levels-pick-gray-tip"),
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
                t!("levels-pick-white"),
                t!("levels-pick-white-tip"),
                tool == Some(ToneTool::Highlight),
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_tone_tool(ToneTool::Highlight, cx))),
        ));
        pickers = pickers.child(tid(
            "levels-reset",
            tool_button("levels-reset", IconName::RotateCcw, t!("levels-reset-tip"))
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.edit_levels(Step::New, cx, tone::reset_levels);
                    cx.notify();
                })),
        ));
        panel = panel.child(pickers);
        let neutral = tone::neutral(&levels);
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
                            .child(t!(
                                "levels-neutral-point",
                                red = neutral[0],
                                green = neutral[1],
                                blue = neutral[2]
                            )),
                    )
                    .child(tid(
                        "neutral-reset",
                        button("neutral-reset", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .icon(icon(IconName::RotateCcw))
                            .label(t!("levels-neutral-clear"))
                            .tooltip(t!("levels-neutral-clear-tip"))
                            .on_click(cx.listener(|this, _, _, cx| this.reset_neutral(cx))),
                    )),
            );
        }
        if !classic {
            return panel;
        }
        panel = panel
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .pt_3()
                    .child(t!("levels-auto-percent")),
            )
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
                                .child(t!("levels-cast")),
                        )
                        .child(tid(
                            "cast-shadow",
                            checkbox("cast-shadow")
                                .label(t!("levels-cast-shadow"))
                                .checked(rs)
                                .on_click(cx.listener(|this, _: &bool, _, cx| {
                                    this.set_remove_cast(false, cx)
                                })),
                        ))
                        .child(tid(
                            "cast-highlight",
                            checkbox("cast-highlight")
                                .label(t!("levels-cast-highlight"))
                                .checked(rh)
                                .on_click(cx.listener(|this, _: &bool, _, cx| {
                                    this.set_remove_cast(true, cx)
                                })),
                        )),
                );
        }
        panel.child(
            div().pt_3().child(tid(
                "enhanced-shadow",
                checkbox("enhanced-shadow")
                    .label(t!("levels-enhanced-shadow"))
                    .checked(setting.correction.enhanced_shadow.unwrap_or(false))
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_enhanced_shadow(cx))),
            )),
        )
    }

    /// FlexColor's output limits (the Dot tab of its Setup window and the output sliders of its
    /// histogram window): what Shadow and Highlight become in the picture, and what becomes of
    /// the tones beyond them. Classic engine only.
    pub(in crate::workspace) fn output_levels_section(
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
        let (head, open) = self.header_with_help(
            "OutputLevels",
            Some(t!("output-levels-help").into()),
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
            panel = panel
                .child(self.channel_tabs(["out-ch-rgb", "out-ch-r", "out-ch-g", "out-ch-b"], cx));
        }
        let (min, max) = [
            (KnobId::OutputShadow, KnobId::OutputHighlight),
            (KnobId::OutputShadowRed, KnobId::OutputHighlightRed),
            (KnobId::OutputShadowGreen, KnobId::OutputHighlightGreen),
            (KnobId::OutputShadowBlue, KnobId::OutputHighlightBlue),
        ][ch];
        panel = panel
            .children(self.knob_row(min, &setting, cx))
            .children(self.knob_row(max, &setting, cx));
        let c = &setting.correction;
        let p = palette(cx);
        for (end, title, ids) in [
            (
                End::Shadow,
                t!("output-levels-below"),
                ["end-min-cut", "end-min-round", "end-min-force"],
            ),
            (
                End::Highlight,
                t!("output-levels-above"),
                ["end-max-cut", "end-max-round", "end-max-force"],
            ),
        ] {
            let labels = [
                t!("output-levels-cut-off"),
                t!("output-levels-round-off"),
                match end {
                    End::Shadow => t!("output-levels-force-min"),
                    End::Highlight => t!("output-levels-force-max"),
                },
            ];
            let mut seg = segmented(cx);
            for ((to, id), label) in EndPoint::ALL.into_iter().zip(ids).zip(labels) {
                let on = tone::end_point(c, end) == to;
                seg =
                    seg.child(segment(id, &label, None, on, false, cx).on_click(
                        cx.listener(move |this, _, _, cx| this.set_end_point(end, to, cx)),
                    ));
            }
            panel = panel
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .pt_3()
                        .pb_1()
                        .child(title),
                )
                .child(seg);
        }
        if tone::has_output(c) {
            panel = panel.child(
                div().h_flex().pt_2().child(tid(
                    "output-reset",
                    button("output-reset", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::RotateCcw))
                        .label(t!("output-levels-reset"))
                        .tooltip(t!("output-levels-reset-tip"))
                        .on_click(cx.listener(|this, _, _, cx| this.reset_output(cx))),
                )),
            );
        }
        panel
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
        let (head, open) =
            self.header_with_help("Curves", Some(t!("curves-help").into()), None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        panel = panel.child(self.apply_switch(
            "curves-on",
            t!("curves-apply"),
            setting.correction.apply_curves(),
            |s, on| {
                s.correction.apply_curves = Some(on);
                true
            },
            cx,
        ));
        let gray = develop::is_gray(&setting);
        let k = if gray { 0 } else { self.tone.curve };
        if !gray {
            let mut seg = segmented(cx);
            for (n, (id, label)) in CURVE_TABS.into_iter().enumerate() {
                let edited = !tone::is_identity(&tone::curve(&setting.correction, n));
                let label = if edited {
                    t!("curves-tab-edited", channel = label)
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
        let samples = self.curve_samples(&pts);
        let color: Hsla = match k {
            1..=6 => rgba(CHANNEL_INK[k - 1]).into(),
            _ => p.fg,
        };
        let (grid, faint) = (p.border, p.muted.opacity(0.5));
        // The picture's histogram behind the curve, on the curve's input axis.
        let hist_bins = self.curve_hist(&setting, k);
        let hist_fill = p.muted.opacity(0.25);
        let marker = self.curve_marker();
        let picked = self.selected_point();
        let readout = self
            .tone
            .hover
            .map(|x| {
                let out = samples.get(x.clamp(0, LEVEL_MAX) as usize).copied();
                (x, (out.unwrap_or(0.0) * LEVEL_MAX as f32).round() as i64)
            })
            .or(picked.map(|n| pts[n]));
        let accent = p.accent;
        let bounds = self.tone.curve_bounds.clone();
        let points = pts.clone();
        // A readout left from a pointer that went away with the editor (another group, a
        // collapsed section) clears once the editor is drawn again with no pointer over it.
        let stale_check = self.tone.hover.is_some().then(|| cx.entity().downgrade());
        // A drag that leaves the editor keeps moving its point, held to the edge.
        let dragging = self.tone.drag.is_some().then(|| cx.entity().downgrade());
        let editor = canvas(
            move |b, _, _| bounds.set(b),
            move |b, _, window, cx| {
                if let Some(this) = stale_check.clone()
                    && !b.contains(&window.mouse_position())
                {
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |w, cx| w.curve_leave(cx));
                    });
                }
                if let Some(this) = dragging.clone() {
                    // A drag whose mouse-up went elsewhere ends at the next press.
                    let pressed = this.clone();
                    window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = pressed.update(cx, |w, cx| w.curve_up(cx));
                        }
                    });
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && !b.contains(&ev.position) {
                            let _ = this.update(cx, |w, cx| w.curve_move(ev, cx));
                        }
                    });
                }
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
                if let Some(bins) = &hist_bins {
                    let bw = w / bins.len() as f32;
                    for (n, &v) in bins.iter().enumerate() {
                        if v > 0.0 {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(x0 + n as f32 * bw), px(y0 + (1.0 - v) * h)),
                                    size(px(bw), px(v * h)),
                                ),
                                hist_fill,
                            ));
                        }
                    }
                }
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
                for (n, &(px_, py_)) in points.iter().enumerate() {
                    let c = at(px_ as f32 / LEVEL_MAX as f32, py_ as f32 / LEVEL_MAX as f32);
                    let on = picked == Some(n);
                    let r = px(if on { 5.0 } else { 4.0 });
                    window.paint_quad(
                        fill(
                            Bounds::new(point(c.x - r, c.y - r), size(r * 2.0, r * 2.0)),
                            color,
                        )
                        .border_widths(px(if on { 2.0 } else { 1.0 }))
                        .border_color(if on {
                            accent
                        } else {
                            black().opacity(0.5)
                        }),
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
                .h(px(curve_h(self.tool_w().into())))
                .rounded(px(4.))
                .border_1()
                .border_color(p.border)
                .bg(p.panel)
                .cursor_crosshair()
                .child(editor)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        // The arrow keys then move the point, not a field or a slider.
                        window.focus(&this.focus, cx);
                        this.curve_down(ev, cx)
                    }),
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
                )
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if !hovered {
                        this.curve_leave(cx);
                    }
                })),
        ));
        let edited = !tone::is_identity(&pts);
        let mut row = div().h_flex().flex_wrap().gap_1().pt_1().child(tid(
            "pick-curve",
            self.pick_button(
                "pick-curve",
                t!("curves-find-tone"),
                t!("curves-find-tone-tip"),
                self.tone.tool == Some(ToneTool::Curve),
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_tone_tool(ToneTool::Curve, cx))),
        ));
        row = row.child(tid(
            "bend-curve",
            help_area(
                "bend-curve",
                button("bend-curve", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::ArrowUpDown))
                    .label(t!("curves-bend"))
                    .tooltip(t!("curves-bend", "tooltip"))
                    .toggle_on(self.bending(), IconName::ArrowUpDown, cx)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.toggle_tone_tool(ToneTool::Bend, cx)),
                    ),
            ),
        ));
        if marker.is_some() && !self.bending() {
            row = row.child(tid(
                "curve-add-marker",
                button(
                    "curve-add-marker",
                    ButtonKind::Ghost,
                    ButtonSize::XSmall,
                    cx,
                )
                .icon(icon(IconName::Plus))
                .label(t!("curves-add-point"))
                .tooltip(t!("curves-add-point-tip"))
                .on_click(cx.listener(|this, _, _, cx| this.add_marker_point(cx))),
            ));
        }
        let mut edits = div().h_flex().gap_1().child(tid(
            "curve-reset",
            button("curve-reset", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::RotateCcw))
                .label(t!("curves-reset"))
                .tooltip(t!("curves-reset-tip"))
                .disabled(!edited)
                .on_click(cx.listener(|this, _, _, cx| this.reset_curve(cx))),
        ));
        let any = tone::has_curves(&setting.correction);
        edits = edits.child(tid(
            "curve-save",
            button("curve-save", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::BookmarkPlus))
                .label(t!("curves-save"))
                .tooltip(t!("curves-save-tip"))
                .disabled(!any)
                .on_click(cx.listener(|this, _, window, cx| this.save_curves(window, cx))),
        ));
        // The value under the pointer, else the selected point's, else the marked tone.
        let note = match (readout, marker) {
            (Some((x, out)), _) => Some(t!("curves-readout", input = x, output = out)),
            (None, Some(m)) => Some(t!("curves-marked", tone = m)),
            (None, None) => None,
        };
        // The line keeps its place when empty, so the rows under it do not jump.
        let line = div()
            .min_h(px(18.))
            .text_role(TextRole::Caption, cx)
            .text_color(p.muted)
            .pt_1();
        panel.child(row).child(edits).child(match note {
            Some(note) => tid("curve-readout", line.child(note)).into_any_element(),
            None => line.into_any_element(),
        })
    }

    /// Saves the selected picture's neutral as a preset named after it.
    fn save_neutral_preset(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let s = self.docs[i].setting();
        let (classic, values) = match develop::adjustments(&s) {
            Adjustments::Classic { .. } => (true, tone::neutral(&s.correction).map(|v| v as f32)),
            Adjustments::Negative { balance, .. } => (false, balance),
        };
        let base = t!("neutral-preset-name", name = self.docs[i].name.clone());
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
        self.status = t!("status-preset-saved", name = name.clone());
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
            t!("status-neutral-applied", name = p.name.clone())
        } else {
            t!("status-preset-no-change", name = p.name.clone())
        };
        self.pending_slider_sync = true;
        cx.notify();
    }

    fn delete_neutral_preset(&mut self, n: usize, cx: &mut Context<Self>) {
        if n < self.settings.neutral_presets.len() {
            let p = self.settings.neutral_presets.remove(n);
            self.status = t!("status-preset-deleted", name = p.name.clone());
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
                            t!("names-delete-tip"),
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
                .label(t!("neutral-save"))
                .tooltip(t!("neutral-save-tip"))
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
                    .child(t!("neutral-presets")),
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
                    .label(t!("tone-auto-on-crop"))
                    .checked(on)
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_auto_on_crop(cx))),
            )),
        )
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn tone_state(&self) -> String {
        let head = format!(
            "tone: channel={} curve={} tool={:?} marker={:?} auto_on_crop={} auto_done={} hover={:?} point={:?}\n",
            self.tone.levels_channel,
            self.tone.curve,
            self.tone.tool,
            self.curve_marker(),
            self.settings.auto_on_new_crop,
            self.selected.is_some_and(|i| self.auto_done(i)),
            self.tone.hover,
            self.selected_point(),
        );
        let Some(i) = self.selected else {
            return head;
        };
        let s = self.docs[i].setting();
        let c = &s.correction;
        let levels = develop::levels(&s);
        let l = levels.as_deref().unwrap_or(c);
        let lv = |end| -> Vec<i64> { (0..4).map(|ch| tone::level(l, ch, end)).collect() };
        let out = |end| -> Vec<i64> { (1..4).map(|ch| tone::output(c, ch, end)).collect() };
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
             cast={},{} enhanced={}\noutput: min={:?} max={:?} ends={:?} \
             apply levels={} curves={} sliders={}\ncurves: {}\n",
            lv(tone::End::Shadow),
            lv(tone::End::Highlight),
            tone::midtone(l),
            c.lightness.unwrap_or(0),
            tone::neutral(l),
            c.auto_shadow.unwrap_or(0),
            c.auto_highlight.unwrap_or(0),
            c.remove_cast_shadow.unwrap_or(false),
            c.remove_cast_highlight.unwrap_or(false),
            c.enhanced_shadow.unwrap_or(false),
            out(End::Shadow),
            out(End::Highlight),
            c.end_points(),
            l.apply_histogram(),
            c.apply_curves(),
            c.apply_sliders(),
            curves.join(" | "),
        )
    }
}

/// What the histogram behind the curve was made from.
struct CurveHistKey {
    picture: Arc<Image>,
    rect: Region,
    curve: usize,
    master: Vec<(i64, i64)>,
}

impl PartialEq for CurveHistKey {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.picture, &o.picture)
            && (self.rect, self.curve) == (o.rect, o.curve)
            && self.master == o.master
    }
}

/// The histogram that goes behind curve `k` (see `CURVE_TABS`), in [`BINS`] bins on the curve's
/// input axis, each 0..1 of the tallest. `h` counts the picture before its curves. The master
/// curve's axis is the input of all three channels (their mean); a channel curve's axis is after
/// the master curve (`master`), and C, M and Y show their opposite channel. The two end bins
/// (clipped black and white) do not set the scale.
pub(super) fn curve_histogram(h: &Histogram, k: usize, master: &[i32]) -> Vec<f32> {
    let count = |c: usize, b: usize| {
        let ch = h.channels.get(c).or(h.channels.first());
        ch.map_or(0.0, |ch| ch[b] as f32)
    };
    let mut counts = vec![0.0f32; BINS];
    if k == 0 {
        for (b, v) in counts.iter_mut().enumerate() {
            *v = (0..3).map(|c| count(c, b)).sum::<f32>() / 3.0;
        }
    } else {
        // Each bin's count spreads evenly over where the master curve takes the bin.
        let per = (curves::MAX as usize + 1) / BINS;
        let to = |x: usize| {
            let v = master[x.min(curves::MAX as usize)].clamp(0, curves::MAX);
            v as f32 / per as f32
        };
        for b in 0..BINS {
            let (p, q) = (to(b * per), to((b + 1) * per));
            let (lo, hi) = (p.min(q), p.max(q));
            let (first, last) = (lo as usize, (hi as usize).min(BINS - 1));
            let n = count((k - 1) % 3, b);
            if hi - lo < 1e-3 {
                counts[first.min(BINS - 1)] += n;
                continue;
            }
            for (t, v) in counts.iter_mut().enumerate().take(last + 1).skip(first) {
                let part = hi.min(t as f32 + 1.0) - lo.max(t as f32);
                *v += n * part.max(0.0) / (hi - lo);
            }
        }
    }
    let top = counts[1..BINS - 1].iter().copied().fold(0.0, f32::max);
    if top <= 0.0 {
        return vec![0.0; BINS];
    }
    counts.iter().map(|&c| (c / top).min(1.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::{BINS, Histogram, curve_h, curve_histogram, end_corner, move_point};
    use flexdrum_imaging::curves;

    fn hist() -> Histogram {
        let mut c = [0u32; BINS];
        for (b, v) in c.iter_mut().enumerate() {
            *v = (b as u32 % 7) * 10 + 5;
        }
        Histogram {
            channels: vec![c; 3],
            gray: false,
        }
    }

    #[test]
    fn the_curve_grows_with_the_panel() {
        assert_eq!(curve_h(280.), 196.);
        assert_eq!(curve_h(300.), 196.);
        assert_eq!(curve_h(440.), 280.);
    }

    #[test]
    fn with_a_straight_master_every_curve_shows_the_pictures_histogram() {
        let h = hist();
        let id: Vec<i32> = (0..=curves::MAX).collect();
        let top = h.channels[0][1..BINS - 1].iter().copied().max().unwrap() as f32;
        for k in 0..7 {
            let v = curve_histogram(&h, k, &id);
            for b in 0..BINS {
                let want = (h.channels[0][b] as f32 / top).min(1.0);
                // The last level of the last bin has no next one to end at.
                let near = if b < BINS - 1 { 0.02 } else { 0.05 };
                assert!(
                    (v[b] - want).abs() < near,
                    "{k} bin {b}: {} vs {want}",
                    v[b]
                );
            }
        }
    }

    #[test]
    fn a_channel_curve_sees_the_tones_the_master_curve_moved() {
        let mut c = [0u32; BINS];
        c[40] = 100;
        let h = Histogram {
            channels: vec![c; 3],
            gray: false,
        };
        // A black point at 32 of 128 bins: bin 40 goes to 8 / 96 of the range.
        let master = curves::point_curve(&[(64, 0), (255, 255)]);
        let v = curve_histogram(&h, 1, &master);
        let peak = (0..BINS).max_by(|&a, &b| v[a].total_cmp(&v[b])).unwrap();
        assert!((10..=11).contains(&peak), "peak at {peak}");
        let v = curve_histogram(&h, 0, &master);
        assert_eq!(v[40], 1.0, "the master curve's own axis stays put");
    }

    #[test]
    fn a_moved_point_stays_between_its_neighbors() {
        let pts = [(0, 0), (100, 90), (102, 110), (255, 255)];
        assert_eq!(move_point(&pts, 1, (50, 300)).unwrap()[1], (50, 255));
        assert_eq!(move_point(&pts, 1, (200, 90)).unwrap()[1], (101, 90));
        assert_eq!(move_point(&pts, 0, (-1, -1)).unwrap()[0], (0, 0));
        assert_eq!(move_point(&pts, 3, (60, 255)).unwrap()[3], (103, 255));
        assert_eq!(move_point(&pts, 4, (0, 0)), None);
    }

    #[test]
    fn only_the_ends_have_a_corner() {
        assert_eq!(end_corner(0, 3), Some((0, 0)));
        assert_eq!(end_corner(1, 3), None);
        assert_eq!(end_corner(2, 3), Some((255, 255)));
    }
}
