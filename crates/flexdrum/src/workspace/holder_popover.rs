//! The holder and frame list: automatic detection, the standard frames by format, and custom
//! holders.

use flextight::frames::{FORMAT_GROUPS, Frame, format_group};
use flextight::optics;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::scanner_models::standard_frames;
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::status::{Status, status_caption};
use crate::widgets::tone::row_muted;
use crate::widgets::{
    ButtonKind, ButtonSize, SelectionExt, button, checkbox, float, popover_surface, section_header,
    select_chrome, select_content, tool_button,
};

/// What the last holder read found: its message, and whether it named a known holder.
#[derive(Clone, Debug)]
pub(super) struct HolderRead {
    pub text: String,
    pub found: bool,
}

impl Workspace {
    pub(in crate::workspace) fn frame_row(
        &self,
        id: impl Into<ElementId>,
        f: Frame,
        label: String,
        indent: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        // Shown to the nearest 10: custom widths land a few dpi off the standard frames.
        let dpi = (optics::native_dpi(self.model(), f.width_mode1) / 10.0).round() * 10.0;
        let selected = f.id == self.frame.id;
        div()
            .id(id)
            .h_flex()
            .justify_between()
            .pl(px(if indent { 22. } else { 10. }))
            .pr_2()
            .py(px(3.))
            .rounded(px(5.))
            .text_role(TextRole::Body, cx)
            .cursor_pointer()
            .text_color(p.fg)
            .selected_row(selected, cx)
            .when(!selected, |d| d.hover(|d| d.bg(p.hover)))
            .child(div().truncate().child(label))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(row_muted(&p))
                    .child(t!(
                        "holder-frame-dpi",
                        dpi = crate::i18n::decimal(f64::from(dpi), 0)
                    )),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.frame = f;
                this.holder_open = false;
                this.refresh_menus(cx);
                cx.notify();
            }))
    }

    pub(in crate::workspace) fn left_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut list = div()
            .id("frames")
            .flex_1()
            .overflow_y_scroll()
            .v_flex()
            .gap_px()
            .pb_3();
        let model = self.model();
        for g in FORMAT_GROUPS {
            let collapsed = self.collapsed.contains(g);
            let name = g.to_string();
            list = list.child(
                section_header(
                    SharedString::from(format!("group-{g}")),
                    g,
                    None,
                    Some(collapsed),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(&name, cx))),
            );
            if collapsed {
                continue;
            }
            for (i, f) in standard_frames(model)
                .iter()
                .enumerate()
                .filter(|(_, f)| format_group(f) == g)
            {
                list = list.child(tid(
                    format_args!("frame-{i}"),
                    self.frame_row(("frame", i), *f, f.name.to_string(), false, cx),
                ));
            }
            let holders: Vec<_> = self
                .profiles
                .read(cx)
                .store
                .holders
                .iter()
                .filter(|h| h.group() == g)
                .cloned()
                .collect();
            for h in holders {
                let id = h.id;
                list = list.child(
                    div()
                        .h_flex()
                        .justify_between()
                        .pl(px(10.))
                        .pt_1()
                        .text_role(TextRole::Body, cx)
                        .child(
                            div()
                                .h_flex()
                                .gap_1()
                                .min_w_0()
                                .child(icon(IconName::Frame).xsmall().text_color(p.muted))
                                .child(div().truncate().child(match h.code {
                                    Some(c) => format!("{}  ({c:04X})", h.name),
                                    None => h.name.clone(),
                                })),
                        )
                        .child(
                            tool_button(
                                ("edit-holder", id as usize),
                                IconName::SlidersHorizontal,
                                t!("holder-edit"),
                            )
                            .xsmall()
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.open_editor(id, window, cx),
                            )),
                        ),
                );
                for (n, f) in h.frames().into_iter().enumerate() {
                    let label = h.apertures[n].name.clone();
                    list = list.child(self.frame_row(
                        ("custom-frame", f.id as usize),
                        f,
                        label,
                        true,
                        cx,
                    ));
                }
            }
        }

        // New / import, at the end of the list.
        let collapsed = self.collapsed.contains("Custom holders");
        list = list.child(
            section_header(
                "group-custom",
                &t!("holder-custom-group"),
                None,
                Some(collapsed),
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_section("Custom holders", cx))),
        );
        if !collapsed {
            if self.profiles.read(cx).store.holders.is_empty() {
                list = list.child(
                    div()
                        .px_2()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(t!("holder-custom-empty")),
                );
            }
            list = list.child(
                div()
                    .v_flex()
                    .items_start()
                    .gap_1()
                    .px_2()
                    .pt_1()
                    .child(tid(
                        "new-holder",
                        button("new-holder", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                            .icon(icon(IconName::Plus))
                            .label(t!("holder-new"))
                            .tooltip(t!("holder-new-tip"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.new_holder(window, cx)),
                            ),
                    ))
                    .child(tid(
                        "import-holders",
                        button("import-holders", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .icon(icon(IconName::FolderOpen))
                            .label(t!("holder-import"))
                            .tooltip(t!("holder-import-tip"))
                            .on_click(cx.listener(|this, _, _, cx| this.import_holders(cx))),
                    )),
            );
        }

        let auto = self.detects_holder();
        let reads = model.reads_holder_code();
        let note = match (&self.detected, auto) {
            _ if !reads => t!("holder-note-no-code", scanner = model.name()),
            (Some(d), true) => t!("holder-note-detected", detected = d.text.clone()),
            (None, true) => t!("holder-note-auto"),
            (_, false) => t!("holder-note-manual", frame = self.frame.name),
        };
        let mark = (self.detected.as_ref().filter(|_| auto && reads)).map(|d| match d.found {
            true => Status::Ok,
            false => Status::Warn,
        });
        div()
            .v_flex()
            .w(px(232.))
            .flex_shrink_0()
            .h_full()
            .px_2()
            .bg(p.panel)
            .child(section_header(
                "holder-head",
                &t!("holder-title"),
                None,
                None,
                cx,
            ))
            .when(reads, |d| {
                d.child(tid(
                    "auto-holder",
                    checkbox("auto-holder")
                        .label(t!("holder-auto"))
                        .checked(auto)
                        .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_auto_detect(cx))),
                ))
            })
            .child(
                match mark {
                    Some(m) => status_caption(m, note, cx),
                    None => (div().text_role(TextRole::Caption, cx))
                        .text_color(p.muted)
                        .child(note),
                }
                .py_1(),
            )
            .child(list)
    }

    /// Opens or closes the holder list. Opening it shows the Scan panel, which holds its pill;
    /// the Library and the holder editor have no pill.
    pub(in crate::workspace) fn toggle_holder_list(&mut self, cx: &mut Context<Self>) {
        if !self.holder_open {
            // No holder list with no scanner and no preview: the Scan panel has no pill for it
            // (issue 708).
            if self.in_library() || self.editor.is_some() || !self.scan_settings_known() {
                return;
            }
            self.end_cropping(cx);
            self.show_all_tools(|_| true, cx);
            self.settings.show_right = true;
            self.settings.mode = crate::workspace::Mode::Scan;
            self.save_settings(cx);
        }
        self.holder_open = !self.holder_open;
        self.refresh_menus(cx);
        cx.notify();
    }

    /// "Holder: 60x60 / 60x45 (auto)" at the top of the Scan panel; opens the holder and frame
    /// list.
    pub(in crate::workspace) fn holder_pill(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let auto = self.detects_holder();
        // Detection failed (no holder, unknown code): the pill says so in the warning colour.
        let warn = auto && self.detected.as_ref().is_some_and(|d| !d.found);
        tid(
            "holder-pill",
            select_chrome(div().id("holder-pill"), self.holder_open, cx)
                .relative()
                .cursor_pointer()
                .hover(|d| d.bg(p.hover))
                .child(select_content(
                    IconName::Frame,
                    warn,
                    if auto {
                        t!("holder-pill-auto", frame = self.frame.name)
                    } else {
                        t!("holder-pill", frame = self.frame.name)
                    },
                    cx,
                ))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_holder_list(cx)))
                .when(self.holder_open && !self.in_library(), |d| {
                    d.children(self.holder_popover(cx))
                }),
        )
        .into_any_element()
    }

    /// A transparent layer over the window while the holder list is open: a click anywhere
    /// outside the list closes it.
    pub(in crate::workspace) fn holder_scrim(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("holder-scrim")
            .absolute()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.holder_open = false;
                    this.refresh_menus(cx);
                    cx.notify();
                }),
            )
    }

    /// The holder list floating under the pill, drawn above the scrim and the inspector, and kept
    /// inside the window.
    fn holder_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.regions.as_ref()?.left();
        let card = popover_surface(cx)
            .id("holder-popover")
            .h(px(560.))
            .w(px(232.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list);
        Some(float(div().absolute().top(px(30.)).left_0().child(
            anchored().snap_to_window_with_margin(px(8.)).child(card),
        )))
    }
}
