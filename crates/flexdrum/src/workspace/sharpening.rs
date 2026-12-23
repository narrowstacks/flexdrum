//! The Sharpening section of the adjustments panel: the classic engine's unsharp mask, stored in
//! FlexColor's own setting keys, or the Print and Flat engines' modern sharpener.

use flexdrum_imaging::develop::{self, Adjustments};
use flexdrum_imaging::knobs::KnobId;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::widgets::switch;

impl Workspace {
    /// Collapsed by default.
    pub(super) fn sharpening_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        let adjustments = develop::adjustments(&setting);
        // How it works goes in the section's info card, not under the sliders (issue 721).
        let help = match adjustments {
            Adjustments::Classic { .. } => t!("sharpen-classic-help"),
            _ => t!("sharpen-modern-help"),
        };
        let (head, open) = self.header_with_help(
            "Sharpening",
            IconName::Aperture,
            Some(help.into()),
            None,
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let Adjustments::Classic { sharpen, .. } = adjustments else {
            return panel
                .children(self.knob_row(KnobId::ModernAmount, &setting, cx))
                .children(self.knob_row(KnobId::ModernRadius, &setting, cx))
                .children(self.knob_row(KnobId::ModernGrain, &setting, cx));
        };
        panel
            .child(
                div().py_1().child(tid(
                    "usm-on",
                    switch("usm-on", cx)
                        .label(t!("sharpen-usm"))
                        .checked(sharpen.usm)
                        .on_click(cx.listener(|this, _: &bool, _, cx| {
                            this.set_sharpening(|u| u.usm = !u.usm, cx)
                        })),
                )),
            )
            .children(self.knob_row(KnobId::UsmAmount, &setting, cx))
            .children(self.knob_row(KnobId::UsmRadius, &setting, cx))
            .children(self.knob_row(KnobId::UsmThreshold, &setting, cx))
            .children(self.knob_row(KnobId::UsmDarkLimit, &setting, cx))
    }
}
