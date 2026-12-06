//! The inspector on the right: the selected document's scan, develop and info sections.

mod develop;
mod scan;

use gpui_kit::component::button::Button;
use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::batch::OutputFormat;
use crate::icons::IconName;
use crate::theme::{icon, palette, section_header, tool_button};

impl Workspace {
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
        let collapsed = self.collapsed.contains(title);
        let h = section_header(
            SharedString::from(format!("section-{title}")),
            title,
            Some(icon_name),
            Some(collapsed),
            cx,
        )
        .flex_1()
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
                            .child(div().font_family("Menlo").text_color(p.muted).child(value))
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
            .child(tid(format_args!("slider-{id}"), Slider::new(s)))
    }

    pub(in crate::workspace) fn right_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut panel = div()
            .id("adjust")
            .v_flex()
            .w(px(300.))
            .flex_shrink_0()
            .h_full()
            .px_3()
            .pb_4()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(p.border)
            .bg(p.panel);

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

        panel = self.histogram_section(panel, cx);
        panel = self.scan_section(panel, cx);
        panel = self.film_section(panel, cx);
        panel = self.conversion_section(panel, cx);
        panel = self.adjust_section(panel, cx);
        panel = self.crops_section(panel, cx);
        panel = self.output_section(panel, cx);
        panel = self.batch_section(panel, cx);
        panel = self.queue_section(panel, cx);
        let panel = self.roll_section(panel, cx);
        let panel = self.history_section(panel, cx);
        let panel = self.sharpening_section(panel, cx);
        let panel = self.negative_section(panel, cx);
        let panel = self.dust_section(panel, cx);
        let panel = self.densitometer_section(panel, cx);
        self.info_section(panel, cx)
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
