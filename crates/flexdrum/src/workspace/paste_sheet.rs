//! Selective paste (a sheet with one checkbox per group of adjustments) and the sheet that asks
//! once before closing documents with unsaved changes.

use flexdrum_imaging::develop;
use flexdrum_imaging::paste::{PasteGroup, PasteGroups};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{Sheet, Workspace};
use crate::doc::Clip;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, checkbox};

impl Workspace {
    /// Edit > Paste Adjustments Selectively: asks which groups of the copied adjustments to
    /// paste onto the selected documents.
    pub(super) fn open_paste_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard.is_none() || self.marked.is_empty() {
            return;
        }
        self.open_sheet(Sheet::PasteSelected, window, cx);
    }

    /// Pastes the chosen groups onto every marked document, one undo step each.
    pub(super) fn paste_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, clip)) = self.clipboard.clone() else {
            return;
        };
        let (groups, any_frame) = (self.paste_groups, self.paste_any_frame);
        self.close_sheet(window, cx);
        self.apply_groups_to_marked(&clip, groups, any_frame, cx);
    }

    pub(super) fn apply_groups_to_marked(
        &mut self,
        clip: &Clip,
        groups: PasteGroups,
        any_frame: bool,
        cx: &mut Context<Self>,
    ) {
        let (mut changed, mut skipped) = (0, 0);
        for i in 0..self.docs.len() {
            if !self.marked.contains(&self.docs[i].id) {
                continue;
            }
            let r = self.docs[i].paste_groups(clip, groups, any_frame);
            skipped += usize::from(r.crops_skipped);
            if !r.changed {
                continue;
            }
            // Orientation and crops change what the before picture shows.
            self.docs[i].before = None;
            self.ensure_render(i, cx);
            changed += 1;
        }
        if let Some(i) = self.selected {
            let s = self.docs[i].setting();
            self.engine = develop::engine(&s);
            self.film = develop::film(&s);
            self.crop_sel = self.crop_sel.filter(|&c| c < self.docs[i].boxes().len());
            if self.compare.is_some() {
                self.ensure_before(i, cx);
            }
        }
        self.clamp_pan();
        self.pending_slider_sync = true;
        self.status = if skipped > 0 {
            t!(
                "status-pasted-skipped",
                groups = crate::labels::paste_groups(groups),
                changed = changed,
                skipped = skipped
            )
        } else {
            t!(
                "status-pasted",
                groups = crate::labels::paste_groups(groups),
                changed = changed
            )
        };
        self.refresh_menus(cx);
        cx.notify();
    }

    /// The paste sheet's body: a checkbox per group, the frame size choice, and the buttons.
    pub(super) fn paste_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let from = self
            .clipboard
            .as_ref()
            .map(|(n, _)| n.clone())
            .unwrap_or_default();
        let n = self.marked.len();
        let groups = self.paste_groups;
        let mut list = div().v_flex().gap_1().pt_2();
        for g in PasteGroup::ALL {
            let id = format!("paste-group-{}", g.slug());
            list = list.child(
                div()
                    .v_flex()
                    .child(tid(
                        &id,
                        checkbox(SharedString::from(id.clone()))
                            .label(crate::labels::paste_group(g))
                            .checked(groups.contains(g))
                            .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                let on = !this.paste_groups.contains(g);
                                this.paste_groups = this.paste_groups.with(g, on);
                                cx.notify();
                            })),
                    ))
                    .child(
                        div()
                            .pl(px(26.))
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(crate::labels::paste_group_detail(g)),
                    ),
            );
        }
        let crops = groups.contains(PasteGroup::Crop);
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child(t!(
                "paste-intro",
                from = from,
                count = n
            )))
            .child(list)
            .child(
                div().pt_1().child(tid(
                    "paste-any-frame",
                    checkbox("paste-any-frame")
                        .label(t!("paste-any-frame"))
                        .checked(self.paste_any_frame)
                        .disabled(!crops)
                        .on_click(cx.listener(|this, _: &bool, _, cx| {
                            this.paste_any_frame = !this.paste_any_frame;
                            cx.notify();
                        })),
                )),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("paste-any-frame-note")),
            )
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "paste-cancel",
                        button("paste-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(t!("export-cancel"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                            ),
                    ))
                    .child(tid(
                        "paste-apply",
                        button("paste-apply", ButtonKind::Primary, ButtonSize::Small, cx)
                            .label(t!("paste-apply"))
                            .disabled(groups.is_empty())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.paste_selected(window, cx)),
                            ),
                    )),
            )
    }

    /// The unsaved-changes sheet: one question for every document the close would drop.
    pub(super) fn close_unsaved_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let names: Vec<&str> = self
            .docs
            .iter()
            .filter(|d| self.close_pending.contains(&d.id) && (d.is_dirty() || d.unwritten()))
            .map(|d| d.name.as_str())
            .collect();
        let lost = (self.docs.iter())
            .filter(|d| self.close_pending.contains(&d.id) && d.unwritten())
            .count();
        // The other documents, whose changes would be lost.
        let n = self.unsaved_among(&self.close_pending) - lost;
        let total = self.close_pending.len();
        let shown = super::names_shown(names.into_iter());
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .when(lost > 0, |d| {
                d.child(
                    div()
                        .text_role(TextRole::Body, cx)
                        .child(t!("close-not-saved", count = lost)),
                )
            })
            .when(n > 0 || lost == 0, |d| {
                d.child(div().text_role(TextRole::Body, cx).child(t!(
                    "close-unsaved",
                    count = n,
                    total = total
                )))
            })
            .when(!shown.is_empty(), |d| {
                d.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(shown),
                )
            })
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(tid(
                        "close-cancel",
                        button("close-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(t!("close-keep-open"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                            ),
                    ))
                    .child(tid(
                        "close-discard",
                        button(
                            "close-discard",
                            if lost > 0 {
                                ButtonKind::Danger
                            } else {
                                ButtonKind::Primary
                            },
                            ButtonSize::Small,
                            cx,
                        )
                        .label(t!("close-discard"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let ids = std::mem::take(&mut this.close_pending);
                            this.close_sheet(window, cx);
                            this.discard_docs(ids, cx);
                        })),
                    )),
            )
    }
}
