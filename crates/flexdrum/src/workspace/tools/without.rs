//! The eye in a tool's title: the viewer develops the picture without that tool. It is a state of
//! the view, like Compare. The setting, the history, exports and thumbnails do not know of it:
//! only [`Doc::render_setting`](super::super::Doc::render_setting), what the viewer develops,
//! leaves the tools out.

use std::sync::Arc;

use flexdrum_imaging::develop::{self, GrayMix, ModernSharpening, NoiseReduction};
use flexdrum_imaging::knobs::{KNOBS, Knob};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::component::Sizable;
use gpui_kit::*;

use super::changed::reset_value;
use super::{Tool, why_not};
use crate::batch::{Crop, Orient};
use crate::icons::IconName;
use crate::t;
use crate::theme::icon;
use crate::widgets::{ButtonKind, ButtonSize, ToggleOn, button, tool_button};
use crate::workspace::help_panel::help_area;
use crate::workspace::testid::tid;
use crate::workspace::{Doc, Mode, Workspace};

impl Tool {
    /// Whether its title has the eye. Film and Negative make the picture from the scan, so there
    /// is none without them.
    fn has_eye(self) -> bool {
        match self {
            Tool::Light
            | Tool::Balance
            | Tool::Levels
            | Tool::Curves
            | Tool::Color
            | Tool::Noise
            | Tool::Sharpening
            | Tool::Dust => true,
            Tool::Film | Tool::Negative | Tool::Lut => false,
        }
    }
}

/// `s` as if nobody had used `tool`: its sliders where Reset puts them, and nothing of what else
/// it holds. The other tools and their switches stay.
fn without(tool: Tool, mut s: ImageSetting) -> ImageSetting {
    let before = s.correction.clone();
    for k in sliders(tool, &s) {
        let to = reset_value(k, &s, &s);
        k.set(&mut s, to);
    }
    let classic = develop::engine(&s) == EngineKind::Classic;
    let c = &mut s.correction;
    // A slider turns the switch of its group on, which can be the switch of another tool.
    c.apply_cc = before.apply_cc;
    c.apply_histogram = before.apply_histogram;
    c.apply_sliders = before.apply_sliders;
    match tool {
        Tool::Light => develop::set_gray_mix(&mut s, GrayMix::default()),
        Tool::Levels => {
            c.enhanced_shadow = None;
            develop::edit_levels(&mut s, |c| {
                // Without values, FlexColor's shadow would not be at 0.
                (c.shadow, c.highlight) = (Some(vec![0; 4]), Some(vec![16383; 4]));
                (c.gray, c.dot_color, c.end_points) = (None, None, None);
                // FlexColor's Midtone is a slider of Light, and it needs this switch.
                if classic {
                    c.gamma = before.gamma;
                    c.apply_histogram = before.apply_histogram;
                } else {
                    (c.gamma, c.apply_histogram) = (None, None);
                }
                true
            });
        }
        Tool::Curves => {
            c.gradations = None;
            c.apply_curves = Some(false);
        }
        Tool::Noise => {
            c.apply_color_noise = Some(false);
            develop::set_noise_reduction(&mut s, &NoiseReduction::DEFAULT);
            let mut d = develop::dust(&s);
            d.grain = false;
            develop::set_dust(&mut s, &d);
        }
        Tool::Sharpening => {
            c.apply_usm = Some(false);
            develop::set_modern_sharpening(&mut s, &ModernSharpening::DEFAULT);
        }
        Tool::Dust => {
            let mut d = develop::dust(&s);
            d.on = false;
            develop::set_dust(&mut s, &d);
            develop::set_dust_edits(&mut s, None);
        }
        // Color is sliders alone: its switch is also the one of Saturation.
        Tool::Color | Tool::Balance | Tool::Film | Tool::Negative | Tool::Lut => {}
    }
    s
}

/// The sliders of `tool` on a picture with setting `s`.
fn sliders(tool: Tool, s: &ImageSetting) -> Vec<&'static Knob> {
    let engine = develop::engine(s);
    let of_tool = |k: &&Knob| Tool::of_knob(k, engine) == tool && k.shows(s);
    KNOBS.iter().filter(of_tool).collect()
}

/// All that `tool` holds in `s`, as text, to see whether an edit changed it.
fn own(tool: Tool, s: &ImageSetting) -> String {
    let c = &s.correction;
    let values: Vec<_> = (sliders(tool, s).into_iter())
        .map(|k| (k.id, k.get(s)))
        .collect();
    let more = match tool {
        Tool::Light => format!("{:?}", (c.apply_sliders(), develop::gray_mix(s))),
        Tool::Levels => {
            let casts = (c.remove_cast_shadow, c.remove_cast_highlight);
            let levels = develop::levels(s).map(|c| {
                let ends = (c.shadow.clone(), c.highlight.clone(), c.gray.clone());
                let output = (c.dot_color.clone(), c.end_points());
                format!("{:?}", (ends, output, c.apply_histogram()))
            });
            format!("{:?}", (levels, c.enhanced_shadow, casts))
        }
        Tool::Curves => format!("{:?}", (&c.gradations, c.apply_curves())),
        Tool::Color => format!("{:?}", c.apply_cc()),
        Tool::Noise => {
            let noise = develop::noise_reduction(s);
            format!("{:?}", (c.apply_color_noise, noise, develop::dust(s).grain))
        }
        Tool::Sharpening => format!("{:?}", (c.apply_usm(), develop::modern_sharpening(s))),
        Tool::Dust => {
            let mut d = develop::dust(s);
            d.grain = false;
            format!("{:?}", (d, develop::dust_edits(s)))
        }
        Tool::Balance | Tool::Film | Tool::Negative | Tool::Lut => String::new(),
    };
    format!("{values:?} {more}")
}

/// The tools of `off` that stay off after the setting went from `was` to `now`. A tool that was
/// changed comes back, because nobody can judge a change that does not show, and so does one that
/// the picture does not have any more.
fn still_off(off: &[Tool], was: &ImageSetting, now: &ImageSetting) -> Vec<Tool> {
    let stays = |t: &Tool| why_not(*t, Some(now)).is_none() && own(*t, was) == own(*t, now);
    off.iter().copied().filter(stays).collect()
}

/// How a picture lies and what of it shows. A render of another shape is of no use for it.
type Shape = (Orient, Option<Crop>);

/// The tools that the viewer leaves out of a picture. Empty: all count.
#[derive(Default)]
pub(in crate::workspace) struct ToolsOff {
    tools: Vec<Tool>,
    /// The setting at the last look, to see which tool an edit changed.
    was: ImageSetting,
    /// The last picture with all tools and its shape, for the thumbnails.
    whole: Option<(Arc<RenderImage>, Shape)>,
}

impl Doc {
    /// The setting that the viewer develops: the document's own, without the tools whose eye is
    /// off. It stands in front of [`OpenDoc::render_setting`](crate::doc::OpenDoc::render_setting)
    /// for everything in the workspace.
    pub(in crate::workspace) fn render_setting(&self) -> ImageSetting {
        let s = self.open.render_setting();
        self.tools_off
            .tools
            .iter()
            .fold(s, |s, &tool| without(tool, s))
    }

    fn shape(&self) -> Shape {
        (self.orientation(), self.scan_crop())
    }

    /// The picture for a thumbnail: the last render with all tools, also while one is off.
    pub(in crate::workspace) fn whole_picture(&self) -> Option<&Arc<RenderImage>> {
        match &self.tools_off.whole {
            // After a turn or a crop the viewer's picture is nearer.
            Some((img, shape)) if self.has_tools_off() && *shape == self.shape() => Some(img),
            _ => self.rendered.as_ref(),
        }
    }

    fn has_tools_off(&self) -> bool {
        !self.tools_off.tools.is_empty()
    }

    /// Before a render: a tool that an edit changed comes back.
    pub(in crate::workspace) fn note_edit_of_hidden_tool(&mut self) {
        if !self.has_tools_off() {
            return;
        }
        let now = self.setting();
        let off = &mut self.tools_off;
        off.tools = still_off(&off.tools, &off.was, &now);
        off.was = now;
    }

    /// The picture on screen fits the setting: with all tools on, the thumbnails follow it.
    pub(in crate::workspace) fn note_current_render(&mut self) {
        if !self.has_tools_off() {
            let shape = self.shape();
            self.tools_off.whole = self.rendered.clone().map(|r| (r, shape));
        }
    }
}

impl Workspace {
    /// The eye in a tool's title, for the tools that can be left out.
    pub(super) fn eye_button(&self, tool: Tool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = &self.docs[self.selected.filter(|_| tool.has_eye())?];
        if why_not(tool, Some(&d.setting())).is_some() {
            return None;
        }
        let off = d.tools_off.tools.contains(&tool);
        let id = format!("tool-eye-{}", tool.id());
        let (icon, tip) = match (off, tool) {
            (true, _) => (IconName::EyeOff, t!("tool-eye-off-tip")),
            // These have a switch of their own, which the file keeps.
            (false, Tool::Levels | Tool::Curves) => (IconName::Eye, t!("tool-eye-switch-tip")),
            (false, _) => (IconName::Eye, t!("tool-eye-tip")),
        };
        let eye = tool_button(SharedString::from(id.clone()), icon, tip)
            .xsmall()
            .toggle_on(off, icon, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_eye(tool, cx)));
        Some(help_area("tool-eye", tid(id, eye)).into_any_element())
    }

    /// The view of the selected picture leaves `tool` out.
    pub(in crate::workspace) fn tool_is_off(&self, tool: Tool) -> bool {
        (self.selected).is_some_and(|i| self.docs[i].tools_off.tools.contains(&tool))
    }

    fn toggle_eye(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        // A picker reads the picture with all tools.
        self.end_picks();
        let d = &mut self.docs[i];
        let now = d.setting();
        let off = &mut d.tools_off;
        off.was = now;
        match off.tools.iter().position(|t| *t == tool) {
            Some(n) => {
                off.tools.remove(n);
            }
            None => off.tools.push(tool),
        }
        self.ensure_render(i, cx);
        cx.notify();
    }

    /// Shows all tools again on the pictures that `which` takes.
    pub(in crate::workspace) fn show_all_tools(
        &mut self,
        which: impl Fn(&Doc) -> bool,
        cx: &mut Context<Self>,
    ) {
        for i in 0..self.docs.len() {
            let d = &mut self.docs[i];
            if d.has_tools_off() && which(d) {
                d.tools_off.tools.clear();
                self.ensure_render(i, cx);
                cx.notify();
            }
        }
    }

    /// The part of the status bar that says which tools are off. A click shows them again.
    pub(in crate::workspace) fn tools_off_note(&self, cx: &mut Context<Self>) -> Option<Div> {
        let d = &self.docs[self.selected.filter(|_| self.mode() == Mode::Edit)?];
        let names: Vec<String> = d.tools_off.tools.iter().map(|t| t.title()).collect();
        (!names.is_empty()).then(|| {
            div().flex_shrink_0().child(tid(
                "tools-off",
                help_area(
                    "tools-off",
                    button("tools-off", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::EyeOff))
                        .label(t!("tools-off", tools = names.join(", ")))
                        .tooltip(t!("tools-off", "tooltip"))
                        .on_click(cx.listener(|this, _, _, cx| this.show_all_tools(|_| true, cx))),
                ),
            ))
        })
    }

    /// The tools that are off on the selected picture, and whether its thumbnails show another
    /// picture than the viewer, for the UI test harness's `state`.
    pub(super) fn tools_off_state(&self) -> String {
        let Some(d) = self.selected.map(|i| &self.docs[i]) else {
            return "[]".into();
        };
        let ids: Vec<_> = d.tools_off.tools.iter().map(|t| t.id()).collect();
        let apart = match (d.whole_picture(), &d.rendered) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            _ => false,
        };
        format!("[{}] own-thumbnail={apart}", ids.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{TOOLS, Tool, why_not};
    use super::{still_off, without};
    use flexdrum_imaging::develop;
    use flexdrum_imaging::image::Image;
    use flexdrum_imaging::knobs::{KNOBS, KnobId, knob};
    use flexdrum_imaging::settings::ImageSetting;
    use flexdrum_imaging::tone;
    use flexdrum_imaging::workflow::{self, EngineKind, Film};

    fn fitted(engine: EngineKind) -> (ImageSetting, Image) {
        let pixels = (0..64 * 64 * 3).map(|i| 3000 + (i * 37 % 20000) as u16);
        let image = Image::from_interleaved(64, pixels.collect());
        let start = workflow::default_setting(Film::ColorNegative);
        (develop::fit(start, engine, &image, false).unwrap(), image)
    }

    fn eyes(s: &ImageSetting) -> impl Iterator<Item = Tool> {
        TOOLS
            .iter()
            .map(|d| d.tool)
            .filter(move |t| t.has_eye() && why_not(*t, Some(s)).is_none())
    }

    /// Moves every slider of `tool`.
    fn moved(tool: Tool, s: &ImageSetting) -> ImageSetting {
        let mut out = s.clone();
        let engine = develop::engine(s);
        for k in KNOBS.iter().filter(|k| Tool::of_knob(k, engine) == tool) {
            if k.shows(s) {
                let to = if k.get(s) == Some(k.max) {
                    k.min
                } else {
                    k.max
                };
                k.set(&mut out, to);
            }
        }
        out
    }

    #[test]
    fn without_a_tool_its_changes_do_not_show() {
        for engine in [EngineKind::Classic, EngineKind::Print, EngineKind::Flat] {
            let (s, image) = fitted(engine);
            let show = |s: &ImageSetting| develop::develop(&image, s, 0.0, 2000.0, false).image;
            for tool in eyes(&s) {
                let m = moved(tool, &s);
                assert!(
                    show(&without(tool, m)).data == show(&without(tool, s.clone())).data,
                    "{tool:?} on {engine:?}"
                );
            }
        }
    }

    /// The other tools stay as they are.
    #[test]
    fn only_that_tool_goes() {
        let (s, _) = fitted(EngineKind::Print);
        let mut m = s.clone();
        knob(KnobId::Exposure).set(&mut m, 1.0);
        knob(KnobId::Tint).set(&mut m, 20.0);
        let w = without(Tool::Light, m);
        assert_eq!(knob(KnobId::Exposure).get(&w), Some(0.0));
        assert_eq!(knob(KnobId::Tint).get(&w), Some(20.0));
    }

    #[test]
    fn a_tool_that_is_changed_comes_back() {
        let (s, _) = fitted(EngineKind::Print);
        let off = [Tool::Light, Tool::Balance];
        assert_eq!(still_off(&off, &s, &s), off);
        let mut light = s.clone();
        knob(KnobId::Exposure).set(&mut light, 1.0);
        assert_eq!(still_off(&off, &s, &light), [Tool::Balance]);
        // One step can change more than one, as a setup does.
        knob(KnobId::Tint).set(&mut light, 20.0);
        assert_eq!(still_off(&off, &s, &light), []);
        // An edit of a tool that shows changes nothing here.
        let mut sharp = s.clone();
        knob(KnobId::ModernAmount).set(&mut sharp, 50.0);
        assert_eq!(still_off(&off, &s, &sharp), off);
    }

    /// The changes that are no slider, one of each kind.
    #[test]
    fn a_change_that_is_no_slider_counts_and_does_not_show() {
        type Edit = fn(&mut ImageSetting);
        let edits: [(Tool, Edit); 9] = [
            (Tool::Light, |s| s.correction.apply_sliders = Some(false)),
            (Tool::Levels, |s| s.correction.enhanced_shadow = Some(true)),
            (Tool::Levels, |s| s.correction.end_points = Some(vec![0, 0])),
            (Tool::Levels, |s| {
                develop::edit_levels(s, |c| tone::set_level(c, 1, tone::End::Shadow, 40));
            }),
            (Tool::Curves, |s| {
                tone::set_curve(&mut s.correction, 0, &[(0, 0), (90, 160), (255, 255)]);
            }),
            (Tool::Noise, |s| {
                let mut d = develop::dust(s);
                d.grain = true;
                develop::set_dust(s, &d);
            }),
            (Tool::Sharpening, |s| {
                s.correction.apply_usm = Some(!s.correction.apply_usm());
            }),
            (Tool::Dust, |s| {
                let mut d = develop::dust(s);
                d.on = true;
                develop::set_dust(s, &d);
            }),
            (Tool::Color, |s| s.correction.apply_cc = Some(false)),
        ];
        let (s, image) = fitted(EngineKind::Classic);
        let show = |s: &ImageSetting| develop::develop(&image, s, 0.0, 2000.0, false).image;
        for (n, (tool, edit)) in edits.into_iter().enumerate() {
            let mut e = s.clone();
            edit(&mut e);
            assert_eq!(still_off(&[tool], &s, &e), [], "{tool:?}, edit {n}");
            // The switches of Light and Color belong to more than their own sliders.
            if !matches!(tool, Tool::Light | Tool::Color) {
                let (a, b) = (without(tool, s.clone()), without(tool, e));
                assert!(show(&a).data == show(&b).data, "{tool:?}, edit {n}");
            }
        }
    }

    /// FlexColor has a switch for some sliders of two tools.
    #[test]
    fn the_switches_of_other_tools_stay() {
        let (mut s, _) = fitted(EngineKind::Classic);
        knob(KnobId::Midtone).set(&mut s, 130.0);
        let levels = without(Tool::Levels, s.clone());
        assert_eq!(knob(KnobId::Midtone).get(&levels), Some(130.0));
        assert!(levels.correction.apply_histogram());
        assert!(without(Tool::Color, s.clone()).correction.apply_cc());
        s.correction.apply_histogram = Some(false);
        s.correction.apply_cc = Some(false);
        for tool in [Tool::Light, Tool::Balance] {
            let c = without(tool, s.clone()).correction;
            assert!(!c.apply_histogram() && !c.apply_cc(), "{tool:?}");
        }
    }

    /// Color is FlexColor's: on Print nothing could bring it back.
    #[test]
    fn a_tool_that_the_picture_lost_comes_back() {
        let (s, _) = fitted(EngineKind::Classic);
        let (print, _) = fitted(EngineKind::Print);
        assert_eq!(still_off(&[Tool::Color], &s, &print), []);
    }
}
