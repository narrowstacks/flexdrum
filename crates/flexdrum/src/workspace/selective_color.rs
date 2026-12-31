//! The Color tool of Edit: FlexColor's selective color correction for the classic
//! engine (`TColorCorrWindow`). Pick a hue region, by hand or with the dominant color picker, and
//! add or remove each of six colors in it. The values are FlexColor's ColorCorr key, the math is
//! `flexdrum_imaging::color` (docs/re/image-pipeline.md §I.5.1).

use flexdrum_imaging::color::{self, HUES};
use flexdrum_imaging::develop;
use flexdrum_imaging::knobs::KnobId;
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use super::tone::ToneTool;
use crate::doc::Step;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, segment, segmented, switch};

/// Test ids of the hue tabs, in `HUES` order.
const HUE_TABS: [&str; 6] = [
    "cc-hue-r", "cc-hue-g", "cc-hue-b", "cc-hue-c", "cc-hue-m", "cc-hue-y",
];

/// The ColorCorr knob of `hue` that adds color `added`.
fn knob_id(hue: usize, added: usize) -> KnobId {
    KnobId::ColorCorr((hue * 6 + added) as u8)
}

/// The hue that a ColorCorr knob corrects, as text in a sentence.
pub(super) fn hue_of(entry: u8) -> String {
    HUES[usize::from(entry) / 6].to_lowercase()
}

/// A 14-bit color as a swatch (FlexColor's `>> 6`, shown as is).
fn swatch(v: [u16; 3]) -> Hsla {
    let [r, g, b] = v.map(|c| u32::from(c.min(16383) >> 6));
    rgb((r << 16) | (g << 8) | b).into()
}

impl Workspace {
    fn set_hue(&mut self, hue: usize, cx: &mut Context<Self>) {
        self.tone.hue = hue;
        cx.notify();
    }

    fn toggle_apply_cc(&mut self, cx: &mut Context<Self>) {
        self.edit_selected(Step::New, cx, |s| {
            let c = &mut s.correction;
            c.apply_cc = Some(!c.apply_cc());
            true
        });
        cx.notify();
    }

    /// Sets the six colors of the shown hue back to 0.
    fn reset_hue(&mut self, cx: &mut Context<Self>) {
        let hue = self.tone.hue;
        self.edit_selected(Step::New, cx, |s| {
            let mut cc = s.correction.color_corr();
            if cc[hue * 6..hue * 6 + 6].iter().all(|v| *v == 0) {
                return false;
            }
            cc[hue * 6..hue * 6 + 6].fill(0);
            s.correction.color_corr = Some(cc.to_vec());
            true
        });
        self.pending_slider_sync = true;
        cx.notify();
    }

    /// Classic engine, color documents only.
    pub(in crate::workspace) fn color_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        if develop::engine(&setting) != EngineKind::Classic || develop::is_gray(&setting) {
            return panel;
        }
        let p = palette(cx);
        let (head, open) = self.header_with_help("Color", Some(t!("color-help").into()), None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let c = &setting.correction;
        let cc = c.color_corr();
        let hue = self.tone.hue.min(5);
        let mut seg = segmented(cx);
        for (n, id) in HUE_TABS.iter().enumerate() {
            // A dot marks hues that hold a correction, as FlexColor bolds them in its menu.
            let edited = cc[n * 6..n * 6 + 6].iter().any(|v| *v != 0);
            let initial: String = crate::labels::hue(n).chars().take(1).collect();
            let label = format!("{initial}{}", if edited { "•" } else { "" });
            seg = seg.child(
                segment(*id, &label, None, hue == n, false, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_hue(n, cx))),
            );
        }
        panel = panel
            .child(
                div().pt_1().pb_2().child(tid(
                    "cc-on",
                    switch("cc-on", cx)
                        .label(t!("color-apply"))
                        .checked(c.apply_cc())
                        .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_apply_cc(cx))),
                )),
            )
            .child(div().pb_1().child(seg))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .pb_0p5()
                    .child(t!("color-in-hue", hue = HUES[hue].to_lowercase())),
            );
        for added in 0..6 {
            panel = panel.children(self.knob_row(knob_id(hue, added), &setting, cx));
        }
        let picking = self.tone.tool == Some(ToneTool::Hue);
        let row = div()
            .h_flex()
            .gap_1()
            .pt_1()
            .items_center()
            .child(tid(
                "pick-hue",
                self.pick_button(
                    "pick-hue",
                    t!("color-pick-hue"),
                    t!("color-pick-hue-tip"),
                    picking,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_tone_tool(ToneTool::Hue, cx))),
            ))
            .child(tid(
                "cc-reset-hue",
                button("cc-reset-hue", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::RotateCcw))
                    .label(t!("color-reset-hue"))
                    .tooltip(t!("color-reset-hue-tip"))
                    .on_click(cx.listener(|this, _, _, cx| this.reset_hue(cx))),
            ));
        let mut chips = None;
        if let Some(sample) = self.tone.hue_sample {
            let corrected = color::corrected_color(c, sample);
            let chip = |id: &'static str, label: String, v: [u16; 3]| {
                tid(
                    id,
                    div()
                        .h_flex()
                        .gap_1()
                        .items_center()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(
                            div()
                                .size(px(14.))
                                .rounded(px(3.))
                                .border_1()
                                .border_color(p.border)
                                .bg(swatch(v)),
                        )
                        .child(label),
                )
            };
            // On a line of their own: beside the buttons they are wider than the inspector.
            chips = Some(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_x_3()
                    .pt_1()
                    .child(chip("cc-sample", t!("color-picked"), sample))
                    .child(chip("cc-corrected", t!("color-corrected"), corrected)),
            );
        }
        panel.child(row).children(chips)
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn color_state(&self) -> String {
        let head = format!(
            "color: hue={} picking={} sample={:?}",
            HUES[self.tone.hue.min(5)],
            self.tone.tool == Some(ToneTool::Hue),
            self.tone.hue_sample,
        );
        let Some(i) = self.selected else {
            return head + "\n";
        };
        let s = self.docs[i].setting();
        let c = &s.correction;
        let cc = c.color_corr();
        let rows: Vec<String> = (0..6)
            .map(|h| {
                let r = &cc[h * 6..h * 6 + 6];
                if r.iter().all(|v| *v == 0) {
                    "-".into()
                } else {
                    r.iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                }
            })
            .collect();
        let corrected = self.tone.hue_sample.map(|v| color::corrected_color(c, v));
        format!(
            "{head} corrected={corrected:?} apply_cc={} cc={}\n",
            c.apply_cc(),
            rows.join(" | ")
        )
    }
}
