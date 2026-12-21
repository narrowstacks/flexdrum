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
/// The right column's width while the inspector is hidden in Scan mode: Preview and Scan only,
/// one above the other.
pub(super) const FOOTER_ONLY_W: Pixels = px(200.);
/// From the window's right edge to the right column's left edge, the window margin included.
pub(super) fn inspector_reach(column_w: Pixels) -> Pixels {
    GAP * 2. + column_w
}

/// How wide the right column is, or `None` when there is none: the full inspector when it
/// shows, Preview and Scan alone (narrow) when it is hidden in Scan mode, and nothing when it
/// is hidden in a mode without them or the viewer is not on screen.
pub(super) fn right_column_w(viewer: bool, show_right: bool, scan_footer: bool) -> Option<Pixels> {
    match (viewer, show_right, scan_footer) {
        (false, _, _) => None,
        (true, true, _) => Some(RIGHT_W),
        (true, false, true) => Some(FOOTER_ONLY_W),
        (true, false, false) => None,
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
        let column_w = right_column_w(
            inspector,
            self.settings.show_right,
            mode.shows_scan_footer(),
        );
        let column = column_w.map(|w| {
            let col = if self.settings.show_right {
                // Preview and Scan sit under the inspector in Scan mode only.
                let footer = mode
                    .shows_scan_footer()
                    .then(|| side_card(r.scan_footer()).flex_shrink_0());
                div()
                    .v_flex()
                    .gap(GAP)
                    .child(side_card(r.right()).flex_1().min_h_0())
                    .children(footer)
            } else {
                // Hiding the inspector keeps Preview and Scan, one above the other in a narrow
                // column, so the picture gets the room.
                div()
                    .v_flex()
                    .justify_end()
                    .child(side_card(r.scan_footer()).flex_shrink_0())
            };
            let col = col.w(w).flex_shrink_0().h_full();
            tid("inspector", help_id("inspector", col.id("inspector-help")))
        });
        // The History panel, left of the inspector; closed until the user opens it.
        let history =
            (inspector && mode.shows_history() && self.settings.show_history).then(|| {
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
        let help = self.help_column(cx);
        let main = div()
            .relative()
            .h_flex()
            .flex_1()
            .min_h_0()
            .gap(GAP)
            .child(center.flex_1().min_w_0().h_full())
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
mod column_tests {
    use super::{FOOTER_ONLY_W, RIGHT_W, right_column_w};

    #[test]
    fn the_right_column_shrinks_to_preview_and_scan_or_goes() {
        assert_eq!(right_column_w(true, true, true), Some(RIGHT_W));
        assert_eq!(right_column_w(true, true, false), Some(RIGHT_W));
        // Hidden in Scan: Preview and Scan stay, in a narrow column.
        assert_eq!(right_column_w(true, false, true), Some(FOOTER_ONLY_W));
        // Hidden in Edit: nothing is left, so the picture takes the room.
        assert_eq!(right_column_w(true, false, false), None);
        assert_eq!(right_column_w(false, true, true), None);
    }
}
