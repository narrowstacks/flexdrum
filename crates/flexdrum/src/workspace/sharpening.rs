//! The Sharpening section of the adjustments panel: the classic engine's unsharp mask and color
//! noise filter, stored in FlexColor's own setting keys.

use flexdrum_imaging::develop::{self, Adjustments, Sharpening};
use flexdrum_imaging::knobs::KnobId;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::switch;

impl Workspace {
    /// Collapsed by default. The modern engines have no sharpener yet, so they only get a note.
    pub(super) fn sharpening_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let p = palette(cx);
        let (head, open) = self.header("Sharpening", IconName::Aperture, None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let setting = self.docs[i].setting();
        let Adjustments::Classic { sharpen, .. } = develop::adjustments(&setting) else {
            return panel.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child("The Print and Flat engines have no sharpener yet."),
            );
        };
        let toggle = |id: &'static str,
                      label: &'static str,
                      on: bool,
                      f: fn(&mut Sharpening),
                      cx: &mut Context<Self>| {
            tid(
                id,
                switch(id, cx)
                    .label(label)
                    .checked(on)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| this.set_sharpening(f, cx))),
            )
        };
        panel
            .child(div().py_1().child(toggle(
                "usm-on",
                "Unsharp mask",
                sharpen.usm,
                |u| u.usm = !u.usm,
                cx,
            )))
            .children(self.knob_row(KnobId::UsmAmount, &setting, cx))
            .children(self.knob_row(KnobId::UsmRadius, &setting, cx))
            .children(self.knob_row(KnobId::UsmThreshold, &setting, cx))
            .children(self.knob_row(KnobId::UsmDarkLimit, &setting, cx))
            .child(div().py_1().child(toggle(
                "cnf-on",
                "Color noise filter",
                sharpen.color_noise,
                |u| u.color_noise = !u.color_noise,
                cx,
            )))
            .children(self.knob_row(KnobId::ColorNoise, &setting, cx))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .pt_1()
                    .child(
                        "As FlexColor 4.8. Grain limit spares fine grain, Dark limit the \
                         shadows. The color noise filter is skipped in small previews.",
                    ),
            )
    }
}
