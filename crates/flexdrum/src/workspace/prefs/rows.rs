//! The building blocks of a Settings pane: labelled rows, notes, group headings and switches.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::model::{AppSettings, SettingsPane};
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{info_button, switch};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

/// Width of the label column and height of one control line in a Settings row.
const LABEL_W: f32 = 160.;
const ROW_H: f32 = 28.;

/// The Settings pane on screen, set while Settings draws, so a row's info card can link to the
/// pane's help topic.
pub(in crate::workspace) struct ShownPane(pub SettingsPane);

impl Global for ShownPane {}

/// The setting that a Settings search result points at: its row (or group heading) is marked,
/// and the pane scrolls it into view once.
#[derive(Clone)]
pub(in crate::workspace) struct SearchHit {
    /// The label as the row shows it.
    pub label: String,
    /// The scroll of the pane that shows it.
    pub scroll: ScrollHandle,
    /// Frames spent waiting to scroll to it; `u8::MAX` once it has.
    pub tries: Rc<Cell<u8>>,
}

impl Global for SearchHit {}

/// Marks `row` when it is the search result shown, and scrolls its pane to it the first time it
/// is laid out.
fn mark_hit(row: Div, label: &str, cx: &App) -> Div {
    let Some(hit) = cx
        .try_global::<SearchHit>()
        .filter(|h| h.label == label)
        .cloned()
    else {
        return row;
    };
    let p = palette(cx);
    row.relative()
        .rounded(px(6.))
        .bg(p.accent.opacity(0.14))
        .child(
            canvas(
                move |bounds, window, cx| {
                    let tries = hit.tries.get();
                    if tries == u8::MAX {
                        return;
                    }
                    let view = hit.scroll.bounds();
                    let at = hit.scroll.offset();
                    let max = hit.scroll.max_offset();
                    // A pane that just opened has no scroll extent yet: try again next frame.
                    if bounds.bottom() > view.bottom() && max.y <= px(0.) && tries < 10 {
                        hit.tries.set(tries + 1);
                        redraw_view(window, cx);
                        return;
                    }
                    hit.tries.set(u8::MAX);
                    // A little room above the row, so its group heading shows too.
                    let y = at.y - (bounds.top() - view.top() - px(32.));
                    hit.scroll.set_offset(point(at.x, y.clamp(-max.y, px(0.))));
                    redraw_view(window, cx);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
}

/// Draws the view being laid out (the sheet, a cached view) again: a window refresh alone would
/// reuse its last frame.
fn redraw_view(window: &mut Window, cx: &mut App) {
    cx.notify(window.current_view());
    window.refresh();
}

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
        let row = div()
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
                            cx.try_global::<ShownPane>()
                                .map(|p| super::super::help_topics::settings_topic_id(p.0)),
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
            );
        mark_hit(row, label, cx)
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
        let heading = div()
            .pt_4()
            .pb_1()
            .text_role(TextRole::Caption, cx)
            .font_semibold()
            .text_color(palette(cx).muted)
            .child(title.to_uppercase());
        mark_hit(heading, title, cx)
    }

    /// A switch that flips one setting and saves.
    pub(in crate::workspace) fn pref_check(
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
