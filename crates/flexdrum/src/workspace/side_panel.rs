//! The panel over the picture in Edit that the toolbar opens: Setups or History, one at a time,
//! next to the inspector, so the tools stay in view. The frame here (place, title, close button)
//! is the same for each; a new one is an entry in [`SidePanel`] and its content in
//! `Workspace::side_panel`.

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::help_panel::{forget_hover, help_area, help_id};
use super::shortcuts::with_hint;
use super::testid::tid;
use super::{Mode, Workspace};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon};
use crate::widgets::{
    ButtonKind, ButtonSize, ToggleOn, button, over_picture, popover_surface, tool_button,
};

const W: Pixels = px(276.);
/// Between the panel and the edges of the viewer.
const INSET: Pixels = px(8.);

/// What the panel over the picture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SidePanel {
    Setups,
    History,
}

impl SidePanel {
    pub const ALL: [SidePanel; 2] = [SidePanel::Setups, SidePanel::History];

    pub(super) fn icon(self) -> IconName {
        match self {
            SidePanel::Setups => IconName::Bookmark,
            SidePanel::History => IconName::Clock,
        }
    }

    /// Other names to find it by, with a comma between them.
    pub(super) fn other_names(self) -> String {
        match self {
            SidePanel::Setups => t!("side-names-setups"),
            SidePanel::History => t!("side-names-history"),
        }
    }

    pub(super) fn title(self) -> String {
        match self {
            SidePanel::Setups => t!("section-setups"),
            SidePanel::History => t!("section-history"),
        }
    }

    fn tooltip(self, cx: &App) -> String {
        match self {
            SidePanel::Setups => t!("side-setups-tip"),
            SidePanel::History => with_hint(&t!("side-history-tip"), "ToggleHistory", cx),
        }
    }

    /// The toolbar button's id.
    fn button_id(self) -> &'static str {
        match self {
            SidePanel::Setups => "toggle-setups",
            SidePanel::History => "toggle-history",
        }
    }

    /// The panel's id, which its help topic claims.
    fn id(self) -> &'static str {
        match self {
            SidePanel::Setups => "setups",
            SidePanel::History => "history",
        }
    }
}

/// What a press on the button of `pressed` leaves open: that panel in place of the other one, or
/// nothing when it was open.
fn press(open: Option<SidePanel>, pressed: SidePanel) -> Option<SidePanel> {
    (open != Some(pressed)).then_some(pressed)
}

/// The panel is as high as its content, up to this much of the viewer's height, so the picture
/// shows under it. In a low viewer it takes what there is: a few rows are no use.
fn max_height(viewer: f32) -> f32 {
    (viewer * 0.7).max(360.).min(viewer - 2. * f32::from(INSET))
}

impl Workspace {
    /// The panel that shows now.
    pub(super) fn side_shown(&self) -> Option<SidePanel> {
        let picture = self.mode() == Mode::Edit && self.editor.is_none() && !self.in_survey();
        self.side.filter(|_| picture)
    }

    /// How much of the viewer's right side the open panel takes: what else floats there (the tool
    /// cards, the histogram) stays to the left of it.
    pub(super) fn side_reach(&self) -> Pixels {
        self.side_shown().map_or(px(0.), |_| W + INSET)
    }

    /// Opens a panel in place of the other one. Only Edit shows it.
    pub(super) fn open_side(&mut self, panel: SidePanel, cx: &mut Context<Self>) {
        self.set_side(Some(panel), cx);
    }

    pub(super) fn toggle_side(
        &mut self,
        panel: SidePanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode() == Mode::Edit {
            self.set_side(press(self.side, panel), cx);
            // A field in the panel that closed can have the focus.
            window.focus(&self.focus, cx);
        }
    }

    /// Closes the panel when one shows.
    pub(super) fn close_side(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(panel) = self.side_shown() else {
            return false;
        };
        self.toggle_side(panel, window, cx);
        true
    }

    pub(super) fn set_side(&mut self, to: Option<SidePanel>, cx: &mut Context<Self>) {
        if self.side != to {
            if let Some(closed) = std::mem::replace(&mut self.side, to) {
                // It can close under the pointer, which then never leaves it.
                forget_hover(closed.id(), cx);
            }
            self.end_setup_preview();
            self.stop_naming_setup();
            self.refresh_menus(cx);
            cx.notify();
        }
    }

    /// The toolbar's buttons that open the panels.
    pub(super) fn side_buttons(&self, names: bool, cx: &mut Context<Self>) -> Div {
        let shown = self.side_shown();
        div().h_flex().gap_1().children(SidePanel::ALL.map(|panel| {
            let on = shown == Some(panel);
            let id = panel.button_id();
            super::toolbar::control(
                id,
                help_area(
                    panel.id(),
                    button(id, ButtonKind::Ghost, ButtonSize::Small, cx)
                        .icon(icon(panel.icon()))
                        .when(names, |b| b.label(panel.title()))
                        .tooltip(panel.tooltip(cx))
                        .toggle_on(on, panel.icon(), cx)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_side(panel, window, cx)
                        })),
                ),
            )
        }))
    }

    /// The open panel over the viewer, at its right edge. The rest of the layer lets clicks
    /// through to the picture.
    pub(super) fn side_layer(&self, cx: &mut Context<Self>) -> Div {
        let layer = div().size_full();
        let Some(panel) = self.side_shown() else {
            return layer;
        };
        let body = div()
            .id(("side-panel-body", panel as usize))
            .v_flex()
            .min_h_0()
            .px_3()
            .pt_1()
            .pb_3()
            .overflow_y_scroll();
        let (actions, body) = match panel {
            SidePanel::Setups => (
                self.setups_title_buttons(cx).into_any_element(),
                self.setups_list(body, cx),
            ),
            SidePanel::History => (div().into_any_element(), body.child(self.history_list(cx))),
        };
        let close = tool_button("side-close", IconName::X, t!("side-close"))
            .xsmall()
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_side(window, cx);
            }));
        let title = div()
            .h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_3()
            .pt_2()
            .child(
                div()
                    .flex_1()
                    .text_role(TextRole::Header, cx)
                    .child(panel.title()),
            )
            .child(actions)
            .child(tid("side-close", close));
        let viewer = f32::from(self.viewer_bounds.get().size.height);
        let surface = over_picture(popover_surface(cx).id("side-panel"), &self.focus)
            .role(Role::Group)
            .aria_label(panel.title())
            .w(W)
            .max_h(px(max_height(viewer)))
            .v_flex()
            // A field in the panel would keep the key to itself.
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && this.close_side(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(title)
            .child(body);
        // Written out, because a test looks for each id that a help topic claims.
        let surface = match panel {
            SidePanel::Setups => help_id("setups", surface),
            SidePanel::History => help_id("history", surface),
        };
        layer.child(
            div()
                .absolute()
                .top(INSET)
                .right(INSET)
                .child(tid(panel.id(), surface)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::SidePanel::{History, Setups};
    use super::{max_height, press};

    #[test]
    fn one_panel_is_open_at_a_time() {
        assert_eq!(press(None, Setups), Some(Setups));
        assert_eq!(press(Some(Setups), History), Some(History));
        assert_eq!(press(Some(History), History), None);
    }

    #[test]
    fn the_panel_leaves_a_part_of_the_viewer_free() {
        assert_eq!(max_height(1000.), 700.);
        assert_eq!(max_height(400.), 360.);
        assert_eq!(max_height(300.), 284.);
    }
}
