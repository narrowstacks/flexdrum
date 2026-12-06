//! Links from the panels into a pane of Settings, for values that are changed there.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::prefs::SettingsPane;
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};

impl Workspace {
    /// Opens Settings on `pane`.
    pub(super) fn open_settings_on(
        &mut self,
        pane: SettingsPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.settings_pane = pane;
        self.settings.save();
        self.open_sheet(Sheet::Preferences, window, cx);
    }

    /// "Names: Default", the scan naming preset in use, as a link to the Output pane where
    /// presets are made and picked.
    pub(super) fn names_link(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .h_flex()
            .gap_1()
            .text_role(TextRole::Caption, cx)
            .text_color(p.muted)
            .child("Names:")
            .child(tid(
                "names-link",
                div()
                    .id("names-link")
                    .h_flex()
                    .gap_1()
                    .text_color(p.accent_text)
                    .cursor_pointer()
                    .hover(|d| d.underline())
                    .child(self.settings.name_presets.scan_preset().name.clone())
                    .child(icon(IconName::Settings).size(px(11.)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings_on(SettingsPane::Output, window, cx)
                    })),
            ))
    }
}
