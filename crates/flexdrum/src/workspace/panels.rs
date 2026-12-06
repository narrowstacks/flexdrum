//! The window layout: toolbar, holder list, viewer, inspector, filmstrip and status bar.

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use crate::theme::palette;

/// Space between the cards and around them.
pub(super) const GAP: Pixels = px(8.);
/// Corner radius of the layered cards.
pub(super) const CARD_RADIUS: Pixels = px(10.);

/// A layered card: `content` on a rounded tile. GPUI clips children to rectangles only, so a
/// ring in the ground colour masks the four corners over whatever the content paints, and a
/// faint inner outline lifts the card off the ground in dark themes.
fn card(content: AnyElement, ground: Hsla, surface: Hsla) -> Div {
    let r = CARD_RADIUS;
    let mut corners = div()
        .absolute()
        .top(-r)
        .left(-r)
        .right(-r)
        .bottom(-r)
        .rounded(r * 2.)
        .border_color(ground);
    corners.style().border_widths = EdgesRefinement {
        top: Some(r.into()),
        right: Some(r.into()),
        bottom: Some(r.into()),
        left: Some(r.into()),
    };
    div()
        .relative()
        .rounded(r)
        .overflow_hidden()
        .bg(surface)
        .child(content)
        .child(corners)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(r)
                .border_1()
                .border_color(white().opacity(0.05)),
        )
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::render::free_unused_images(window, cx);
        self.ensure_clip_overlays(cx);
        // The frame can change from many places (holder detection, the frame list, a profile).
        self.keep_resolution_offered();
        if std::mem::take(&mut self.pending_slider_sync) {
            self.sync_sliders(window, cx);
        }
        self.sync_roll_inputs(window, cx);
        self.library_frame(window, cx);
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
        let sheet = self.sheet_layer(window, cx);
        if self.regions.is_none() {
            self.regions = Some(super::regions::Regions::new(&cx.entity(), cx));
        }
        let r = self.regions.as_ref().expect("regions made above");
        // Layered cards: every region is a rounded card on the darker window ground, with gaps
        // instead of divider lines.
        let ground = p.app;
        let surface = p.panel;
        let card = |e: AnyElement| card(e, ground, surface);
        let main = div()
            .h_flex()
            .flex_1()
            .min_h_0()
            .gap(GAP)
            .when(self.library.open, |d| {
                d.child(card(r.library()).flex_1().min_w_0().h_full())
            })
            .when(!self.library.open, |d| match &self.editor {
                Some((e, _)) => d.child(
                    card(e.clone().into_any_element())
                        .flex_1()
                        .min_w_0()
                        .h_full(),
                ),
                None => d.child(card(r.viewer()).flex_1().min_w_0().h_full()),
            })
            // The holder editor has its own sidebar; adjustments don't apply to it.
            .when(
                !self.library.open && self.settings.show_right && self.editor.is_none(),
                |d| {
                    d.child(
                        div()
                            .v_flex()
                            .w(px(300.))
                            .flex_shrink_0()
                            .h_full()
                            .gap(GAP)
                            .child(card(r.right()).flex_1().min_h_0())
                            .child(card(self.scan_footer(cx).into_any_element()).flex_shrink_0()),
                    )
                },
            )
            // Hiding the inspector keeps Preview and Scan.
            .when(
                !self.library.open && !self.settings.show_right && self.editor.is_none(),
                |d| {
                    d.child(
                        div()
                            .v_flex()
                            .w(px(300.))
                            .flex_shrink_0()
                            .h_full()
                            .justify_end()
                            .child(card(self.scan_footer(cx).into_any_element())),
                    )
                },
            );
        let in_library = self.library.open;
        let holder = (self.holder_open && !in_library).then(|| self.holder_scrim(cx));
        let body = div()
            .track_focus(&self.focus)
            .key_context("Workspace")
            .relative()
            .v_flex()
            .size_full()
            .bg(p.app)
            .text_color(p.fg)
            .child(self.toolbar(cx))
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
                        d.child(card(r.filmstrip()).w_full().flex_shrink_0())
                    }),
            )
            .child(self.status_bar(cx))
            // Sheets draw under deferred popovers, so the queue steps aside for them.
            .when(
                self.drawer_open && !in_library && self.sheet.is_none(),
                |d| d.child(self.drawer(window, cx)),
            )
            .children(holder)
            .children(sheet);
        self.action_handlers(body, cx)
    }
}
