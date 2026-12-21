//! The window layout: toolbar, holder list, viewer, inspector, filmstrip and status bar.

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::help_panel::help_id;
use super::testid::tid;
use crate::theme::{effects, palette};
use crate::widgets::{card, inspector_card};

/// Space between the cards and around them.
pub(super) const GAP: Pixels = px(8.);
/// The inspector's width (its cards').
pub(super) const RIGHT_W: Pixels = px(300.);
/// The History panel's width.
pub(super) const HISTORY_W: Pixels = px(240.);
/// The narrowest viewer that a side panel can leave. Below it, the newest side panel closes
/// the other one (History or docked Help).
pub(super) const MIN_VIEWER_W: Pixels = px(600.);

/// Whether the viewer keeps `MIN_VIEWER_W` in a window `window_w` wide, beside the inspector
/// and the side panels that are open.
pub(super) fn viewer_fits(window_w: Pixels, history: bool, help: bool) -> bool {
    let mut used = GAP + inspector_reach();
    if history {
        used += HISTORY_W + GAP;
    }
    if help {
        used += super::help_panel::HELP_W + GAP;
    }
    window_w - used >= MIN_VIEWER_W
}

/// The floating Preview and Scan card's width, at the viewer's bottom right while the
/// inspector is hidden in Scan mode.
pub(super) const SCAN_FLOAT_W: Pixels = px(200.);
/// From the viewer card's edges to the floating Preview and Scan card: the docked bar's.
pub(super) const SCAN_FLOAT_INSET: Pixels = crate::widgets::dock::INSET;
/// From the window's right edge to the inspector's left edge, the window margin included.
pub(super) fn inspector_reach() -> Pixels {
    GAP * 2. + RIGHT_W
}

impl Workspace {
    /// The History panel shows: it is on, the mode has it, and the inspector shows.
    pub(super) fn history_shows(&self) -> bool {
        let mode = self.mode();
        self.settings.show_history
            && mode.shows_history()
            && mode.shows_viewer()
            && self.editor.is_none()
    }

    /// History and docked Help do not show together when the viewer would get narrower than
    /// `MIN_VIEWER_W` (issue 743). Help is kept: opening History closes Help itself, so here
    /// Help is the newer one (opened, docked, restored, a mode change or a smaller window).
    fn keep_viewer_room(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.help_docked()
            && self.history_shows()
            && !viewer_fits(window.viewport_size().width, true, true)
        {
            self.settings.show_history = false;
            self.save_settings(cx);
        }
    }
}

/// Where Preview and Scan go: under the inspector when it shows, in a floating card over the
/// viewer when it is hidden, so no empty column is left. Only in Scan mode, with the viewer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ScanButtons {
    None,
    UnderInspector,
    Floating,
}

pub(super) fn scan_buttons(viewer: bool, show_right: bool, scan_mode: bool) -> ScanButtons {
    match (viewer && scan_mode, show_right) {
        (false, _) => ScanButtons::None,
        (true, true) => ScanButtons::UnderInspector,
        (true, false) => ScanButtons::Floating,
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::perf::count(crate::perf::Work::WorkspaceRender);
        crate::render::free_unused_images(window, cx);
        self.ensure_clip_overlays(cx);
        self.ensure_pixels(cx);
        self.ensure_focus(cx);
        self.settle_hidden_panels(cx);
        self.screen_scale = window.scale_factor();
        self.ensure_tiles(cx);
        // The frame can change from many places (holder detection, the frame list, a profile).
        self.keep_resolution_offered();
        if std::mem::take(&mut self.pending_slider_sync) {
            self.sync_sliders(window, cx);
        }
        self.sync_roll_inputs(window, cx);
        self.sync_crop_inputs(window, cx);
        self.library_frame(window, cx);
        self.keep_viewer_room(window, cx);
        self.setups_frame(window, cx);
        // Shortcuts need focus inside the window; nothing focused (at start, or after a field
        // went away) means the workspace takes it.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        if let Some((editor, _)) = &self.editor {
            let b = self.backdrop();
            editor.clone().update(cx, |e, cx| e.set_backdrop(b, cx));
        }
        let p = palette(cx);
        if self.regions.is_none() {
            self.regions = Some(super::regions::Regions::new(
                &cx.entity(),
                &self.progress,
                cx,
            ));
        }
        if self.live_view.is_none() {
            self.live_view = Some(super::live_view::LiveView::new(&cx.entity(), cx));
        }
        if self.scan_glow.is_none() {
            self.scan_glow = Some(cx.new(|_| crate::widgets::ScanGlow::default()));
        }
        if self.scan_spinner.is_none() {
            self.scan_spinner = Some(cx.new(|_| crate::widgets::ScanSpinner::default()));
        }
        let file_drop = self.file_drop_layer(cx);
        let r = self.regions.as_ref().expect("regions made above");
        let sheet = self.sheet.is_some().then(|| r.sheet());
        // Layered cards: every region is a rounded card on the darker window ground, with gaps
        // instead of divider lines. Rich draws the inspector's cards translucent but takes the same
        // room as Flat: the style never moves an element.
        let translucent = effects::inspector_opacity(&p).0 < 1.;
        let card = |e: AnyElement| card(e, &p);
        let side_card = |e: AnyElement| {
            if translucent {
                inspector_card(e, &p)
            } else {
                card(e)
            }
        };
        let mode = self.mode();
        let inspector = mode.shows_viewer() && self.editor.is_none();
        let buttons = scan_buttons(
            inspector,
            self.settings.show_right,
            mode.shows_scan_footer(),
        );
        let column = (inspector && self.settings.show_right).then(|| {
            let footer = (buttons == ScanButtons::UnderInspector)
                .then(|| side_card(r.scan_footer()).flex_shrink_0());
            let col = div()
                .v_flex()
                .gap(GAP)
                .child(side_card(r.right()).flex_1().min_h_0())
                .children(footer)
                .w(RIGHT_W)
                .flex_shrink_0()
                .h_full();
            tid("inspector", help_id("inspector", col.id("inspector-help")))
        });
        // With the inspector hidden, Preview and Scan float at the viewer's bottom right.
        let scan_float = (buttons == ScanButtons::Floating).then(|| {
            tid(
                "scan-float",
                // The docked bar's look: a solid panel with a 1 px border.
                // It takes its own clicks and scrolls, so none starts a crop or zooms the
                // picture under it.
                div()
                    .id("scan-float-card")
                    .occlude()
                    .absolute()
                    .right(SCAN_FLOAT_INSET)
                    .bottom(SCAN_FLOAT_INSET)
                    .w(SCAN_FLOAT_W)
                    .rounded(px(p.radius.card))
                    .overflow_hidden()
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.border)
                    .child(r.scan_footer()),
            )
        });
        // The History panel, left of the inspector; closed until the user opens it.
        let history = self.history_shows().then(|| {
            tid(
                "history",
                help_id(
                    "history",
                    side_card(r.history())
                        .id("history-help")
                        .w(HISTORY_W)
                        .flex_shrink_0()
                        .h_full(),
                ),
            )
        });
        let center = if self.in_library() {
            card(r.library())
        } else {
            match &self.editor {
                Some((e, _)) => card(e.clone().into_any_element()),
                None => card(tid("viewer-card", r.viewer()).into_any_element()),
            }
        };
        let viewer_showing = !self.in_library() && self.editor.is_none();
        let center = center.id("center-help");
        let center = if viewer_showing {
            help_id("viewer-card", center)
        } else {
            center
        };
        let center = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(center.size_full())
            .children(scan_float);
        let help = self.help_column(cx);
        let main = div()
            .relative()
            .h_flex()
            .flex_1()
            .min_h_0()
            .gap(GAP)
            .child(center)
            .children(help)
            .children(history)
            .children(column);
        let in_library = self.in_library();
        let holder = (self.holder_open && !in_library).then(|| self.holder_scrim(cx));
        let idle = self.focus.is_focused(window) || window.focused(cx).is_none();
        let body = div()
            .track_focus(&self.focus)
            // Library adds its own context, so X can reject there and turn the crop elsewhere.
            // Idle: the workspace itself has the focus, or nothing has, so no field or control.
            // Tab hides the panels only then, so it still moves the focus between controls
            // (issue 758).
            .key_context(match (in_library, idle) {
                (true, true) => "Workspace Library Idle",
                (true, false) => "Workspace Library",
                (false, true) => "Workspace Idle",
                (false, false) => "Workspace",
            })
            .relative()
            .v_flex()
            .size_full()
            .bg(p.app)
            .text_color(p.fg)
            .child(r.toolbar(self.menu_bar.is_some()))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(GAP)
                    .px(GAP)
                    .pb(GAP)
                    .child(main)
                    .when(self.settings.show_filmstrip && !in_library, |d| {
                        d.child(
                            card(r.filmstrip(self.strip_is_empty()))
                                .w_full()
                                .flex_shrink_0(),
                        )
                    }),
            )
            .children(self.cleaning_notice(cx))
            .child(r.status_bar())
            .children(self.perf_overlay_layer())
            // Sheets draw under deferred popovers, so the queue steps aside for them.
            .when(
                self.drawer_open && !in_library && self.sheet.is_none(),
                |d| d.child(r.drawer()),
            )
            .when(self.sheet.is_none(), |d| d.children(self.details_card(cx)))
            .children(holder)
            .children(sheet)
            .children(file_drop);
        let body = self.file_drop_target(body, cx);
        self.action_handlers(body, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::viewer_fits;
    use gpui_kit::px;

    #[test]
    fn history_and_help_fit_only_in_a_wide_window() {
        assert!(viewer_fits(px(1440.), true, false));
        assert!(viewer_fits(px(1440.), false, true));
        assert!(!viewer_fits(px(1440.), true, true));
        assert!(viewer_fits(px(1920.), true, true));
    }
}

#[cfg(test)]
mod column_tests {
    use super::{ScanButtons, scan_buttons};

    #[test]
    fn preview_and_scan_float_when_the_inspector_is_hidden() {
        assert_eq!(scan_buttons(true, true, true), ScanButtons::UnderInspector);
        assert_eq!(scan_buttons(true, false, true), ScanButtons::Floating);
        // Edit has no Preview and Scan.
        assert_eq!(scan_buttons(true, false, false), ScanButtons::None);
        assert_eq!(scan_buttons(false, false, true), ScanButtons::None);
    }
}
