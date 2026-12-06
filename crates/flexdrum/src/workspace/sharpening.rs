//! The Sharpening section of the adjustments panel: the classic engine's unsharp mask and color
//! noise filter, stored in FlexColor's own setting keys.

use flexdrum_imaging::develop::{self, Adjustments, Sharpening};
use gpui_kit::component::slider::SliderState;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{Fill, switch};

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
        let Adjustments::Classic { sharpen, .. } = develop::adjustments(&self.docs[i].setting())
        else {
            return panel.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child("The Print and Flat engines have no sharpener yet."),
            );
        };
        let s = &self.sliders;
        let val = |e: &Entity<SliderState>, cx: &App| e.read(cx).value().start();
        let tenths = |v: f32| format!("{:.1} px", v / 10.0);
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
            .child(self.slider_row(
                "usm-amount",
                "Amount",
                format!("{:.0}%", val(&s.usm_amount, cx)),
                &s.usm_amount,
                0.0,
                Fill::Left,
                cx,
            ))
            .child(self.slider_row(
                "usm-radius",
                "Radius",
                tenths(val(&s.usm_radius, cx)),
                &s.usm_radius,
                10.0,
                Fill::Left,
                cx,
            ))
            .child(self.slider_row(
                "usm-threshold",
                "Threshold",
                format!("{:.0}", val(&s.usm_threshold, cx)),
                &s.usm_threshold,
                0.0,
                Fill::Left,
                cx,
            ))
            .child(div().py_1().child(toggle(
                "cnf-on",
                "Color noise filter",
                sharpen.color_noise,
                |u| u.color_noise = !u.color_noise,
                cx,
            )))
            .child(self.slider_row(
                "cnf-strength",
                "Filter strength",
                tenths(val(&s.color_noise, cx)),
                &s.color_noise,
                0.0,
                Fill::Left,
                cx,
            ))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .pt_1()
                    .child(
                        "As FlexColor 4.8. The color noise filter is skipped in small previews.",
                    ),
            )
    }
}
