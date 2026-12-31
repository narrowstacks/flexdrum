//! The inspector on the right: the histogram, then the selected document's scan, develop and
//! info sections.

mod develop;
mod footer;
pub(in crate::workspace) mod pinned;
pub(in crate::workspace) mod scan;

use flexdrum_imaging::knobs::{KnobId, knob};
use flexdrum_imaging::settings::ImageSetting;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::help_panel::{help_area, help_id};
use super::shortcuts;
use super::testid::tid;
use super::viewer::histogram_plot;
use super::{Mode, Workspace};
use crate::batch::OutputFormat;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{
    self, ButtonKind, ButtonSize, Fill, button, info_button, section_header, slider_row, tabs,
    tool_button,
};

/// The fold key of the histogram in Scan mode; see [`fold_key`].
pub(in crate::workspace) const SCAN_HISTOGRAM: &str = "Scan histogram";

/// The warm end of the Temperature slider's track, as RGBA: amber light.
pub(in crate::workspace) const WARM_INK: u32 = 0xe8a33dff;

/// The inspector's tabs: capture, develop, and what is known about the picture.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum InspectorTab {
    #[default]
    Scan,
    Develop,
    Info,
    /// The steps, snapshots and virtual copies of the picture (issue 725).
    History,
}

impl InspectorTab {
    pub const ALL: [InspectorTab; 4] = [
        InspectorTab::Scan,
        InspectorTab::Develop,
        InspectorTab::Info,
        InspectorTab::History,
    ];

    /// Stable id for test ids; never shown.
    pub fn id(self) -> &'static str {
        match self {
            InspectorTab::Scan => "Scan",
            InspectorTab::Develop => "Develop",
            InspectorTab::Info => "Info",
            InspectorTab::History => "History",
        }
    }

    pub fn label(self) -> String {
        match self {
            InspectorTab::Scan => crate::t!("inspector-tab-scan"),
            InspectorTab::Develop => crate::t!("inspector-tab-develop"),
            InspectorTab::Info => crate::t!("inspector-tab-info"),
            InspectorTab::History => crate::t!("section-history"),
        }
    }
}

/// What the History toggle goes back to.
#[derive(Clone, Copy)]
pub(in crate::workspace) struct BeforeHistory {
    pub tab: InspectorTab,
    /// The inspector was open.
    pub inspector: bool,
    /// The panels that Hide Panels kept: opening History can end that state.
    pub hidden: Option<super::hide_panels::Panels>,
}

impl Default for BeforeHistory {
    fn default() -> Self {
        BeforeHistory {
            tab: InspectorTab::Develop,
            inspector: true,
            hidden: None,
        }
    }
}

/// The Develop tab's groups of tools: one shows at a time, under a row of chips, so each fits
/// without a long scroll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DevelopGroup {
    /// Film, conversion and the Light sliders.
    #[default]
    Basic,
    /// Levels and Curves.
    Tone,
    /// Color balance, selective color and the negative's film base.
    Color,
    /// Sharpening and dust.
    Detail,
}

impl DevelopGroup {
    pub const ALL: [DevelopGroup; 4] = [
        DevelopGroup::Basic,
        DevelopGroup::Tone,
        DevelopGroup::Color,
        DevelopGroup::Detail,
    ];

    /// Stable id for test ids; never shown.
    pub fn id(self) -> &'static str {
        match self {
            DevelopGroup::Basic => "basic",
            DevelopGroup::Tone => "tone",
            DevelopGroup::Color => "color",
            DevelopGroup::Detail => "detail",
        }
    }

    pub fn label(self) -> String {
        match self {
            DevelopGroup::Basic => crate::t!("develop-group-basic"),
            DevelopGroup::Tone => crate::t!("develop-group-tone"),
            DevelopGroup::Color => crate::t!("develop-group-color"),
            DevelopGroup::Detail => crate::t!("develop-group-detail"),
        }
    }
}

/// A button's tooltip with the reason it is not available now, when there is one (issue 713):
/// disabled looks dimmer, and the tooltip says why.
pub(in crate::workspace) fn tip_with_reason(tip: String, reason: Option<String>) -> String {
    match reason {
        Some(r) => format!("{tip}\n{r}"),
        None => tip,
    }
}

/// A collapsible section's title from its id ("Film"). Ids are English and never shown: they
/// key the collapsed list in settings and the test ids.
pub(in crate::workspace) fn section_title(id: &str) -> String {
    match id {
        "Histogram" => crate::t!("section-histogram"),
        "Scan" => crate::t!("section-scan"),
        "Crops" => crate::t!("section-crops"),
        "Linked export" => crate::t!("section-linked-export"),
        "Output" => crate::t!("section-output"),
        "Film" => crate::t!("section-film"),
        "Conversion" => crate::t!("section-conversion"),
        "Light" => crate::t!("section-light"),
        "Balance" => crate::t!("section-balance"),
        "Levels" => crate::t!("section-levels"),
        "OutputLevels" => crate::t!("section-output-levels"),
        "Curves" => crate::t!("section-curves"),
        "Color" => crate::t!("section-color"),
        "Negative" => crate::t!("section-negative"),
        "Lut" => crate::t!("section-lut"),
        "Noise" => crate::t!("section-noise"),
        "Sharpening" => crate::t!("section-sharpening"),
        "Dust" => crate::t!("section-dust"),
        "History" => crate::t!("section-history"),
        "Setups" => crate::t!("section-setups"),
        "Densitometer" => crate::t!("section-densitometer"),
        "Info" => crate::t!("section-info"),
        "Roll" => crate::t!("section-roll"),
        "Resolution" => crate::t!("section-resolution"),
        other => other.to_string(),
    }
}

/// The key a section's fold is kept under. The histogram has its own in Scan, where it starts as
/// one line, so opening it there does not change Edit (issue 712).
fn fold_key(title: &str, mode: Mode) -> &str {
    match (title, mode) {
        ("Histogram", Mode::Scan) => SCAN_HISTOGRAM,
        _ => title,
    }
}

impl Workspace {
    pub(in crate::workspace) fn set_inspector_tab(
        &mut self,
        t: InspectorTab,
        cx: &mut Context<Self>,
    ) {
        let from = self.settings.inspector_tab;
        if from != t {
            if t == InspectorTab::History {
                self.before_history = BeforeHistory {
                    tab: from,
                    inspector: true,
                    hidden: None,
                };
            }
            // Each tab keeps its own scroll position.
            let at = self.tab_scroll.insert(t, Default::default());
            self.tab_scroll.insert(from, self.inspector_scroll.offset());
            self.inspector_scroll.set_offset(at.unwrap_or_default());
        }
        self.settings.inspector_tab = t;
        self.save_settings(cx);
    }

    pub(in crate::workspace) fn set_develop_group(
        &mut self,
        g: DevelopGroup,
        cx: &mut Context<Self>,
    ) {
        self.settings.develop_group = g;
        self.close_setups_shelf();
        self.save_settings(cx);
    }

    /// The History tab shows: Edit, with the inspector open on it.
    pub(in crate::workspace) fn history_shows(&self) -> bool {
        let mode = self.mode();
        mode.shows_history()
            && self.settings.show_right
            && mode.inspector_tab(self.settings.inspector_tab) == InspectorTab::History
    }

    /// Shows the History tab, or goes back to what showed before it: the earlier tab, or no
    /// inspector. Only Edit has it.
    pub(in crate::workspace) fn toggle_history(&mut self, cx: &mut Context<Self>) {
        if !self.mode().shows_history() {
            return;
        }
        if self.history_shows() {
            if !self.before_history.inspector {
                self.settings.show_right = false;
                let hidden = self.before_history.hidden.take();
                let kept = &mut self.settings.hidden_panels;
                *kept = kept.take().or(hidden);
            }
            self.set_inspector_tab(self.before_history.tab, cx);
        } else {
            let inspector = std::mem::replace(&mut self.settings.show_right, true);
            let hidden = self.settings.hidden_panels;
            self.set_inspector_tab(InspectorTab::History, cx);
            self.before_history.inspector = inspector;
            self.before_history.hidden = hidden;
        }
    }

    pub(in crate::workspace) fn toggle_section(&mut self, name: &str, cx: &mut Context<Self>) {
        let key = fold_key(name, self.mode());
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_string());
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

    /// A section header with an info card (ⓘ) that carries the section's help text.
    pub(in crate::workspace) fn header_with_help(
        &self,
        title: &'static str,
        icon_name: IconName,
        help: Option<SharedString>,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> (Div, bool) {
        let collapsed = self.collapsed.contains(fold_key(title, self.mode()));
        let info = help.map(|help| {
            tid(
                format_args!("help-{title}"),
                div()
                    .id(SharedString::from(format!("help-{title}")))
                    .child(info_button(
                        SharedString::from(format!("help-card-{title}")),
                        &section_title(title),
                        help,
                        crate::help::for_element(&format!("section-{}", title.to_lowercase()))
                            .map(|t| t.id),
                        cx,
                    ))
                    // The card explains; a click on the button must not fold the section.
                    .on_click(|_, _, cx| cx.stop_propagation()),
            )
        });
        let h = section_header(
            SharedString::from(format!("section-{title}")),
            &section_title(title),
            Some(icon_name),
            Some(collapsed),
            cx,
        )
        .flex_1()
        .children(info)
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(title, cx)));
        // F1 over the header opens the topic that claims the section.
        let h = match crate::help::claimed(&format!("section-{}", title.to_lowercase())) {
            Some(id) => help_id(id, h),
            None => h,
        };
        // The histogram sits above the scroll area: only the sections in it can pin.
        let marker = (title != "Histogram")
            .then(|| pinned::header_marker(&self.inspector_pins, title, icon_name));
        (
            div()
                .relative()
                .h_flex()
                .items_end()
                .children(marker)
                .child(h)
                .children(trailing),
            !collapsed,
        )
    }

    /// The row of a knob's slider, when the knob applies to `setting`.
    pub(in crate::workspace) fn knob_row(
        &self,
        id: KnobId,
        setting: &ImageSetting,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let k = knob(id);
        if !k.shows(setting) {
            return None;
        }
        let s = &self.sliders[&id];
        let value = self.knob_value(id, k.test_id, cx);
        let fill = if k.centered {
            Fill::Neutral
        } else {
            Fill::Left
        };
        let ws = cx.weak_entity();
        let press = move |clicks: usize, window: &mut Window, cx: &mut App| {
            // The workspace is gone only when its window is.
            let _ = ws.update(cx, |this, cx| this.press_knob(id, clicks, window, cx));
        };
        let reset = cx.listener(move |this, _, window, cx| this.reset_knob(id, window, cx));
        // The color sliders show their colors on the track, low end to high end (issue 722).
        // A higher balance is less of its channel (`NegativeParams::place`), so the channel's
        // color is at the low end and its opposite at the high end; the color balance knobs
        // also name the two colors at the two ends. A higher temperature is warmer, a higher
        // tint more magenta (`white_balance`).
        let ink = |n: usize| -> Hsla { rgba(super::tone::CHANNEL_INK[n]).into() };
        let (ends, tint) = match id {
            KnobId::Red => (
                Some((t!("hue-red"), t!("hue-cyan"))),
                Some((ink(0), ink(3))),
            ),
            KnobId::Green => (
                Some((t!("hue-green"), t!("hue-magenta"))),
                Some((ink(1), ink(4))),
            ),
            KnobId::Blue => (
                Some((t!("hue-blue"), t!("hue-yellow"))),
                Some((ink(2), ink(5))),
            ),
            KnobId::NoiseShadows => (
                Some((t!("noise-light-tones"), t!("noise-dark-tones"))),
                None,
            ),
            KnobId::Temperature => (None, Some((ink(2), rgba(WARM_INK).into()))),
            KnobId::Tint => (None, Some((ink(1), ink(4)))),
            _ => (None, None),
        };
        // Under the "Auto %" caption, these need only the end they are for.
        let short = match id {
            KnobId::AutoShadow => Some(t!("levels-cast-shadow")),
            KnobId::AutoHighlight => Some(t!("levels-cast-highlight")),
            _ => None,
        };
        let lead = match &ends {
            Some((low, high)) => widgets::Lead::Ends(low, high),
            None => widgets::Lead::Label(short.as_deref().unwrap_or(k.label)),
        };
        Some(slider_row(
            k.test_id, lead, tint, value, s, k.neutral, fill, press, reset, cx,
        ))
    }

    pub(in crate::workspace) fn right_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        // Scan mode shows the scan controls alone; Edit mode tabs Develop and Info.
        let mode = self.mode();
        let tab = mode.inspector_tab(self.settings.inspector_tab);
        let mut row = tabs(cx);
        for &t in mode.inspector_tabs() {
            row = row.child(
                widgets::tab(
                    SharedString::from(format!("tab-{}", t.id())),
                    &t.label(),
                    None,
                    tab == t,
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
            .overflow_y_scroll()
            .track_scroll(&self.inspector_scroll)
            .on_scroll(cx.listener(|this, _, window, cx| this.on_inspector_wheel(window, cx)))
            .child(pinned::start_marker(&self.inspector_pins));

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
                            .text_role(TextRole::Caption, cx)
                            .numeric()
                            .font_semibold()
                            .child(crate::t!(
                                "inspector-documents-selected",
                                count = self.marked.len()
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(tid(
                                "sync",
                                button("sync", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                                    .icon(icon(IconName::Copy))
                                    .label(crate::t!("inspector-apply-to-all"))
                                    .on_click(cx.listener(|this, _, _, cx| this.sync_marked(cx))),
                            ))
                            .child(tid(
                                "close-marked",
                                tool_button(
                                    "close-marked",
                                    IconName::X,
                                    shortcuts::with_hint(
                                        &crate::t!("inspector-close-selected"),
                                        "CloseDocument",
                                        cx,
                                    ),
                                )
                                .xsmall()
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.close_marked(window, cx)
                                    }),
                                ),
                            )),
                    ),
            );
        }

        panel = match tab {
            InspectorTab::Scan => {
                // What changes with every holder comes first, then the scan options (issue 712).
                // The holder and the resolution are above, outside the scroll area.
                // The film type, so a preview shows as a positive; the rest of the look is Edit's.
                let panel = self.film_section(panel, cx);
                let panel = self.crops_section(panel, cx);
                let panel = self.roll_row(panel, cx);
                let panel = self.scan_section(panel, cx);
                self.output_section(panel, cx)
            }
            InspectorTab::Develop if self.setups_shelf_open() => self.setups_shelf_list(panel, cx),
            InspectorTab::Develop => match self.settings.develop_group {
                DevelopGroup::Basic => {
                    let panel = self.film_section(panel, cx);
                    let panel = panel.children(
                        (self.auto_rotate_notice(cx)).map(|n| help_area("auto-rotate", n)),
                    );
                    let panel = self.conversion_section(panel, cx);
                    self.light_section(panel, cx)
                }
                DevelopGroup::Tone => {
                    let panel = self.levels_section(panel, cx);
                    let panel = self.output_levels_section(panel, cx);
                    self.curves_section(panel, cx)
                }
                DevelopGroup::Color => {
                    let panel = self.balance_section(panel, cx);
                    let panel = self.color_section(panel, cx);
                    let panel = self.negative_section(panel, cx);
                    self.lut_section(panel, cx)
                }
                DevelopGroup::Detail => {
                    let panel = self.noise_section(panel, cx);
                    let panel = self.sharpening_section(panel, cx);
                    self.dust_section(panel, cx)
                }
            },
            InspectorTab::Info => {
                // An opened export's round trip: a file of Edit's, not of a scan.
                let panel = self.linked_export_section(panel, cx);
                let panel = self.densitometer_section(panel, cx);
                let panel = self.info_section(panel, cx);
                let panel = self.best_dpi_section(panel, cx);
                self.roll_section(panel, cx)
            }
            InspectorTab::History => panel.child(tid(
                "history",
                help_id("history", self.history_tab(cx).id("history-help")),
            )),
        };
        let panel = panel.child(self.end_marker(cx));
        let pinned = self.pinned_header(cx);
        // A pinned header has its own line under it: then the histogram needs none.
        let edge = mode.inspector_tabs().is_empty() && pinned.is_none();
        let histogram = self.histogram_section(edge, cx);
        let core =
            (tab == InspectorTab::Scan).then(|| self.scan_core(edge && histogram.is_none(), cx));
        let panel = div()
            .relative()
            .v_flex()
            .flex_1()
            .min_h_0()
            .child(panel)
            .children(pinned);
        let develop = tab == InspectorTab::Develop;
        div()
            .v_flex()
            .w(px(300.))
            .flex_shrink_0()
            .h_full()
            .children(core)
            .children(histogram)
            .when(!mode.inspector_tabs().is_empty(), |d| {
                d.child(div().flex_shrink_0().px_3().pt_3().pb_1().child(row))
            })
            .when(develop, |d| d.child(self.develop_groups(cx)))
            .child(panel)
            .when(develop, |d| {
                d.child(tid(
                    "develop-shelf",
                    help_id("develop-shelf", self.develop_shelf(cx)),
                ))
            })
    }

    /// Whether the Tone group's curve editor is in the inspector now (it can be scrolled away).
    pub(in crate::workspace) fn curves_shown(&self) -> bool {
        let mode = self.mode();
        self.settings.show_right
            && !mode.inspector_tabs().is_empty()
            && mode.inspector_tab(self.settings.inspector_tab) == InspectorTab::Develop
            && !self.setups_shelf_open()
            && self.settings.develop_group == DevelopGroup::Tone
            && !self.collapsed.contains(fold_key("Curves", mode))
    }

    /// The selected document's histogram, pinned above the tabs so every tab shows it. With
    /// `edge` (Scan, which has no tabs under it, and no pinned section header), a gap and a
    /// line end it, so the scrolled controls under it clip at a clear edge and do not look
    /// drawn under the card (issue 728).
    fn histogram_section(&self, edge: bool, cx: &mut Context<Self>) -> Option<Div> {
        if !self.settings.show_histogram {
            return None;
        }
        let hist = self.histogram_data()?;
        // Folded, the header line shows the bars small, so it still tells something.
        let folded = self.collapsed.contains(fold_key("Histogram", self.mode()));
        let strip = folded.then(|| {
            tid(
                "histogram-strip",
                div()
                    .id("histogram-strip")
                    .w(px(150.))
                    .h(px(16.))
                    .mb_1p5()
                    .rounded(px(3.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(palette(cx).raised)
                    .child(histogram_plot(hist.0.clone(), cx).size_full())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_section("Histogram", cx))),
            )
            .into_any_element()
        });
        let (head, open) = self.header("Histogram", IconName::ChartColumn, strip, cx);
        let line = palette(cx).border;
        Some(
            div()
                .flex_shrink_0()
                .px_3()
                .child(head)
                .when(open, |d| {
                    d.child(tid(
                        "histogram-pinned",
                        div().child(self.histogram_view(hist, cx)),
                    ))
                })
                .when(edge, |d| d.child(div().mt_2().mb_1().h(px(1.)).bg(line))),
        )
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

#[cfg(test)]
mod tests {
    use super::{Mode, SCAN_HISTOGRAM, fold_key};

    #[test]
    fn the_histogram_folds_apart_in_scan() {
        assert_eq!(fold_key("Histogram", Mode::Scan), SCAN_HISTOGRAM);
        assert_eq!(fold_key("Histogram", Mode::Edit), "Histogram");
        assert_eq!(fold_key("Film", Mode::Scan), "Film");
    }
}
