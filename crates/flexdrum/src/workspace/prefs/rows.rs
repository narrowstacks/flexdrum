//! The building blocks of a Settings pane: labelled rows, notes, group headings and switches.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::model::AppSettings;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{info_button, switch};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

/// Width of the label column and height of one control line in a Settings row.
const LABEL_W: f32 = 160.;
const ROW_H: f32 = 28.;

impl Workspace {
    /// One setting: a right-aligned label, the control beside it, an optional note below the
    /// control. The label lines up with the control's first line whatever the control's height.
    pub(in crate::workspace) fn pref_row(
        label: &str,
        control: impl IntoElement,
        note: Option<AnyElement>,
        cx: &App,
    ) -> Div {
        Self::pref_row_info(label, None, control, note, cx)
    }

    /// [`pref_row`](Self::pref_row) with an info card: an ⓘ button after the label that opens
    /// `info`, the setting's "how it works" text (`docs/style/ui-text.md`).
    pub(in crate::workspace) fn pref_row_info(
        label: &str,
        info: Option<String>,
        control: impl IntoElement,
        note: Option<AnyElement>,
        cx: &App,
    ) -> Div {
        let p = palette(cx);
        div()
            .h_flex()
            .items_start()
            .gap_3()
            .py_1()
            .child(
                div()
                    .w(px(LABEL_W))
                    .h(px(ROW_H))
                    .flex_shrink_0()
                    .h_flex()
                    .justify_end()
                    .text_role(TextRole::Label, cx)
                    .gap_1()
                    .text_color(p.muted)
                    .child(label.to_string())
                    .children(info.map(|text| {
                        info_button(
                            ElementId::Name(format!("pref-info-{label}").into()),
                            label,
                            text,
                            cx,
                        )
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .min_h(px(ROW_H))
                            .v_flex()
                            .justify_center()
                            .child(control),
                    )
                    .children(note),
            )
    }

    /// Muted help text under a control.
    pub(in crate::workspace) fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
        div()
            .text_role(TextRole::Caption, cx)
            .text_color(palette(cx).muted)
            .child(text.into())
            .into_any_element()
    }

    /// Controls stacked under one label, one per line.
    pub(super) fn stack(items: impl IntoIterator<Item = AnyElement>) -> Div {
        div().v_flex().children(
            items
                .into_iter()
                .map(|i| div().h(px(ROW_H)).h_flex().child(i)),
        )
    }

    /// A small heading over a group of rows in a pane.
    pub(in crate::workspace) fn pref_group(title: &str, cx: &App) -> Div {
        div()
            .pt_4()
            .pb_1()
            .text_role(TextRole::Caption, cx)
            .font_semibold()
            .text_color(palette(cx).muted)
            .child(title.to_uppercase())
    }

    /// A switch that flips one setting and saves.
    pub(super) fn pref_check(
        id: &'static str,
        label: impl Into<SharedString>,
        on: bool,
        f: fn(&mut AppSettings),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        tid(
            id,
            switch(id, cx)
                .label(label.into())
                .checked(on)
                .on_click(cx.listener(move |this, _: &bool, _, cx| {
                    f(&mut this.settings);
                    this.save_settings(cx);
                })),
        )
        .into_any_element()
    }
}
