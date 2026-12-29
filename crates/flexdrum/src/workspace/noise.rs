//! The Noise reduction section of the adjustments panel: FlexColor's color noise filter on the
//! classic engine or Flexdrum's own noise reduction on Print and Flat, and FlexColor's grain
//! filter, which runs on the scan data before any engine.

use flexdrum_imaging::develop::{self, Adjustments};
use flexdrum_imaging::knobs::KnobId;
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::doc::Step;
use crate::icons::IconName;
use crate::t;
use crate::widgets::info::info_button;
use crate::widgets::switch;

/// The rows on the Print and Flat engines; the color ones have none for a gray picture.
const MODERN: [KnobId; 6] = [
    KnobId::NoiseGrain,
    KnobId::NoiseGrainSize,
    KnobId::NoiseDetail,
    KnobId::NoiseColor,
    KnobId::NoiseColorSize,
    KnobId::NoiseShadows,
];

impl Workspace {
    pub(super) fn noise_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        let adjustments = develop::adjustments(&setting);
        let help = match adjustments {
            Adjustments::Classic { .. } => t!("noise-classic-help"),
            _ => t!("noise-modern-help"),
        };
        let (head, open) =
            self.header_with_help("Noise", IconName::Grip, Some(help.into()), None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        if let Adjustments::Classic { sharpen, .. } = adjustments {
            panel = panel
                .child(
                    div().py_1().child(tid(
                        "cnf-on",
                        switch("cnf-on", cx)
                            .label(t!("noise-color-filter"))
                            .checked(sharpen.color_noise)
                            .on_click(cx.listener(|this, _: &bool, _, cx| {
                                this.set_sharpening(|u| u.color_noise = !u.color_noise, cx)
                            })),
                    )),
                )
                .children(self.knob_row(KnobId::ColorNoise, &setting, cx));
        } else {
            for id in MODERN {
                panel = panel.children(self.knob_row(id, &setting, cx));
            }
        }
        panel.child(
            div()
                .py_1()
                .h_flex()
                .gap_1()
                .child(tid(
                    "dust-grain",
                    switch("dust-grain", cx)
                        .label(t!("noise-grain-filter"))
                        .checked(develop::dust(&setting).grain)
                        .on_click(cx.listener(|this, _: &bool, _, cx| {
                            this.set_dust(|d| d.grain = !d.grain, Step::New, cx)
                        })),
                ))
                .child(info_button(
                    "dust-grain-info",
                    &t!("noise-grain-filter"),
                    t!("noise-grain-filter", "info"),
                    None,
                    cx,
                )),
        )
    }
}
