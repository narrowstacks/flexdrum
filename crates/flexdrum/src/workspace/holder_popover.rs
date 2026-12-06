//! The holder and frame list: automatic detection, the standard frames by format, and custom
//! holders.

use flextight::frames::{FORMAT_GROUPS, FRAMES_848, Frame, format_group};
use flextight::optics;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::theme::{icon, palette, section_header, tool_button};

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
        let dpi =
            (optics::take_one_dpi(optics::clamp_field_width(f.width_mode1)) / 10.0).round() * 10.0;
        let selected = f.id == self.frame.id;
        div()
            .id(id)
            .h_flex()
            .justify_between()
            .pl(px(if indent { 22. } else { 10. }))
            .pr_2()
            .py(px(3.))
            .rounded(px(5.))
            .text_sm()
            .cursor_pointer()
            .when(selected, |d| {
                d.bg(p.accent_soft)
                    .text_color(p.fg)
                    .border_l_2()
                    .border_color(p.accent)
            })
            .when(!selected, |d| d.hover(|d| d.bg(p.hover)))
            .child(div().truncate().child(label))
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(format!("{dpi:.0} dpi")),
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
            for (i, f) in FRAMES_848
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
                        .text_sm()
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
                                "Edit holder",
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
            section_header("group-custom", "Custom holders", None, Some(collapsed), cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_section("Custom holders", cx))),
        );
        if !collapsed {
            if self.profiles.read(cx).store.holders.is_empty() {
                list = list.child(div().px_2().text_xs().text_color(p.muted).child("Your own holders and frames appear with the standard ones, under the format you choose."));
            }
            list = list.child(
                div()
                    .v_flex()
                    .items_start()
                    .gap_1()
                    .px_2()
                    .pt_1()
                    .child(tid("new-holder", Button::new("new-holder")
                            .xsmall()
                            .icon(icon(IconName::Plus))
                            .label("New from selected")
                            .tooltip("Start a custom holder from the selected frame's size and position")
                            .on_click(cx.listener(|this, _, window, cx| this.new_holder(window, cx))),))
                    .child(tid("import-holders", Button::new("import-holders")
                            .xsmall()
                            .ghost()
                            .icon(icon(IconName::FolderOpen))
                            .label("Import FlexColor...")
                            .tooltip("Bring custom frames and holders over from FlexColor's \"FlexColor Frame Preferences.xml\"")
                            .on_click(cx.listener(|this, _, _, cx| this.import_holders(cx))),)),
            );
        }

        let auto = self.settings.auto_detect_holder;
        let note = match (&self.detected, auto) {
            (Some(d), true) => format!("{d}. Preview reads the holder again."),
            (None, true) => "Preview reads the holder's code and picks the frame.".to_string(),
            (_, false) => format!("Previewing {} as chosen below.", self.frame.name),
        };
        let warn = auto
            && self
                .detected
                .as_ref()
                .is_some_and(|d| !d.starts_with("Holder:"));
        div()
            .v_flex()
            .w(px(232.))
            .flex_shrink_0()
            .h_full()
            .px_2()
            .bg(p.panel)
            .child(section_header(
                "holder-head",
                "Holder",
                Some(IconName::Frame),
                None,
                cx,
            ))
            .child(tid(
                "auto-holder",
                Checkbox::new("auto-holder")
                    .label("Detect holder automatically")
                    .checked(auto)
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_auto_detect(cx))),
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(if warn { p.warn } else { p.muted })
                    .pt_1()
                    .pb_1()
                    .child(note),
            )
            .child(list)
    }

    pub(in crate::workspace) fn toggle_holder_list(&mut self, cx: &mut Context<Self>) {
        self.holder_open = !self.holder_open;
        self.refresh_menus(cx);
        cx.notify();
    }

    /// "Holder: 60x60 / 60x45 (auto)" in the toolbar; opens the holder and frame list.
    pub(in crate::workspace) fn holder_pill(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let auto = self.settings.auto_detect_holder;
        // Detection failed (no holder, unknown code): the pill says so in the warning colour.
        let warn = auto
            && self
                .detected
                .as_ref()
                .is_some_and(|d| !d.starts_with("Holder:"));
        tid(
            "holder-pill",
            div()
                .id("holder-pill")
                .relative()
                .h_flex()
                .gap_1()
                .px_2()
                .py_1()
                .rounded(px(6.))
                .text_xs()
                .cursor_pointer()
                .bg(if self.holder_open { p.hover } else { p.raised })
                .hover(|d| d.bg(p.hover))
                .child(icon(IconName::Frame).xsmall().text_color(if warn {
                    p.warn
                } else {
                    p.muted
                }))
                .child(div().max_w(px(220.)).truncate().child(format!(
                    "Holder: {}{}",
                    self.frame.name,
                    if auto { " (auto)" } else { "" }
                )))
                .child(icon(IconName::ChevronDown).xsmall().text_color(p.muted))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_holder_list(cx)))
                .when(self.holder_open && !self.library.open, |d| {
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

    /// The holder list floating under the pill, drawn above the scrim.
    fn holder_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.regions.as_ref()?.left();
        let p = palette(cx);
        let card = div()
            .id("holder-popover")
            .h(px(560.))
            .w(px(232.))
            .rounded(cx.theme().radius_lg)
            .overflow_hidden()
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list);
        Some(
            deferred(div().absolute().top(px(30.)).left_0().child(card))
                .with_priority(1)
                .into_any_element(),
        )
    }
}
