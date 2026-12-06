//! The inspector on the right: the selected document's scan, develop and info sections.

mod develop;
mod footer;
mod scan;

use gpui_kit::component::button::Button;
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::batch::OutputFormat;
use crate::icons::IconName;
use crate::theme::{
    TextRole, TextRoleExt, icon, palette, section_header, segment, segmented, tool_button,
};

/// The inspector's tabs: capture, develop, and what is known about the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum InspectorTab {
    #[default]
    Scan,
    Develop,
    Info,
}

impl InspectorTab {
    pub const ALL: [InspectorTab; 3] = [
        InspectorTab::Scan,
        InspectorTab::Develop,
        InspectorTab::Info,
    ];

    pub fn label(self) -> &'static str {
        match self {
            InspectorTab::Scan => "Scan",
            InspectorTab::Develop => "Develop",
            InspectorTab::Info => "Info",
        }
    }
}

impl Workspace {
    pub(in crate::workspace) fn set_inspector_tab(
        &mut self,
        t: InspectorTab,
        cx: &mut Context<Self>,
    ) {
        self.settings.inspector_tab = t;
        self.save_settings(cx);
    }

    pub(in crate::workspace) fn toggle_section(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(name) {
            self.collapsed.insert(name.to_string());
        }
        self.save_settings(cx);
    }

    /// A collapsible section header; returns whether the body should be drawn.
    pub(in crate::workspace) fn header(
        &self,
        title: &'static str,
        icon_name: IconName,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> (Div, bool) {
        self.header_with_help(title, icon_name, None, trailing, cx)
    }

    /// A section header with an info icon whose tooltip carries the section's help text.
    pub(in crate::workspace) fn header_with_help(
        &self,
        title: &'static str,
        icon_name: IconName,
        help: Option<SharedString>,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> (Div, bool) {
        let p = palette(cx);
        let collapsed = self.collapsed.contains(title);
        let info = help.map(|help| {
            tid(
                format_args!("help-{title}"),
                div()
                    .id(SharedString::from(format!("help-{title}")))
                    .child(icon(IconName::Info).xsmall().text_color(p.muted))
                    .tooltip(move |window, cx| Tooltip::new(help.clone()).build(window, cx))
                    // Hovering explains; a click on the icon must not fold the section.
                    .on_click(|_, _, cx| cx.stop_propagation()),
            )
        });
        let h = section_header(
            SharedString::from(format!("section-{title}")),
            title,
            Some(icon_name),
            Some(collapsed),
            cx,
        )
        .flex_1()
        .children(info)
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(title, cx)));
        (
            div().h_flex().items_end().child(h).children(trailing),
            !collapsed,
        )
    }

    pub(in crate::workspace) fn slider_row(
        &self,
        id: &'static str,
        label: &str,
        value: String,
        s: &Entity<SliderState>,
        neutral: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let entity = s.clone();
        div()
            .v_flex()
            .gap_1()
            .py_1()
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .text_xs()
                    .child(label.to_string())
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_role(TextRole::Caption, cx)
                                    .numeric()
                                    .text_color(p.muted)
                                    .child(value),
                            )
                            .child(tid(
                                format_args!("reset-{id}"),
                                tool_button(
                                    SharedString::from(format!("reset-{id}")),
                                    IconName::RefreshCw,
                                    "Reset",
                                )
                                .xsmall()
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.reset_slider(&entity, neutral, window, cx)
                                    },
                                )),
                            )),
                    ),
            )
            .child(tid(
                format_args!("slider-{id}"),
                crate::workspace::sliders::slider(s, None, cx),
            ))
    }

    pub(in crate::workspace) fn right_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let tab = self.settings.inspector_tab;
        let mut tabs = segmented(cx);
        for t in InspectorTab::ALL {
            tabs = tabs.child(
                segment(
                    SharedString::from(format!("tab-{}", t.label())),
                    t.label(),
                    None,
                    tab == t,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_inspector_tab(t, cx))),
            );
        }
        let mut panel = div()
            .id("adjust")
            .v_flex()
            .flex_1()
            .min_h_0()
            .px_3()
            .pb_4()
            .overflow_y_scroll();

        // Several documents picked in the filmstrip.
        if self.marked.len() > 1 {
            panel = panel.child(
                div()
                    .mt_3()
                    .p_2()
                    .rounded(px(6.))
                    .bg(p.accent_soft)
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(format!("{} documents selected", self.marked.len())),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(tid(
                                "sync",
                                Button::new("sync")
                                    .xsmall()
                                    .icon(icon(IconName::Copy))
                                    .label("Apply these adjustments to all")
                                    .on_click(cx.listener(|this, _, _, cx| this.sync_marked(cx))),
                            ))
                            .child(tid(
                                "close-marked",
                                tool_button(
                                    "close-marked",
                                    IconName::X,
                                    "Close selected (Cmd/Ctrl W)",
                                )
                                .xsmall()
                                .on_click(cx.listener(|this, _, _, cx| this.close_marked(cx))),
                            )),
                    ),
            );
        }

        panel = match tab {
            InspectorTab::Scan => {
                let panel = self.scan_section(panel, cx);
                let panel = self.crops_section(panel, cx);
                self.output_section(panel, cx)
            }
            InspectorTab::Develop => {
                let panel = self.histogram_section(panel, cx);
                let panel = self.film_section(panel, cx);
                let panel = self.conversion_section(panel, cx);
                let panel = self.adjust_section(panel, cx);
                let panel = self.negative_section(panel, cx);
                let panel = self.sharpening_section(panel, cx);
                let panel = self.dust_section(panel, cx);
                self.history_section(panel, cx)
            }
            InspectorTab::Info => {
                let panel = self.densitometer_section(panel, cx);
                let panel = self.info_section(panel, cx);
                self.roll_section(panel, cx)
            }
        };
        div()
            .v_flex()
            .w(px(300.))
            .flex_shrink_0()
            .h_full()
            .bg(p.panel)
            .child(div().flex_shrink_0().px_3().pt_3().pb_1().child(tabs))
            .child(panel)
    }

    /// Samples and depth of what this scan will be exported as (the app exports 16-bit TIFFs).
    pub(in crate::workspace) fn output_format(&self) -> OutputFormat {
        OutputFormat {
            gray: self.film.is_gray(),
            bits: 16,
        }
    }

    pub(in crate::workspace) fn is_preview_selected(&self) -> bool {
        self.selected.is_some_and(|i| self.docs[i].is_preview())
    }
}
