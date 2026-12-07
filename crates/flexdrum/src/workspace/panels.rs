//! The window layout: toolbar, holder list, viewer, inspector, filmstrip and status bar.

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::theme::{Palette, effects, palette, texture};
use crate::widgets::{card, floating_panel, inspector_card, picture_card};

/// Space between the cards and around them.
pub(super) const GAP: Pixels = px(8.);
/// The inspector's width (its cards').
pub(super) const RIGHT_W: Pixels = px(300.);
/// The floating inspector's distance from the viewer's edges.
const FLOAT: Pixels = px(8.);
/// Around and between the floating inspector's cards.
const INNER_GAP: Pixels = px(6.);

/// How much of the viewer's right side the inspector covers: none when it stands beside the
/// viewer, its width and margin when it floats over it (the picture is laid out left of that).
pub(super) fn inspector_overlap(p: &Palette) -> Pixels {
    if effects::inspector_floats(p) {
        RIGHT_W + INNER_GAP * 2. + FLOAT * 2.
    } else {
        px(0.)
    }
}

/// From the window's right edge to the inspector's left edge, the window margin included.
pub(super) fn inspector_reach(p: &Palette) -> Pixels {
    if effects::inspector_floats(p) {
        GAP + inspector_overlap(p) - FLOAT
    } else {
        GAP * 2. + RIGHT_W
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::render::free_unused_images(window, cx);
        texture::set_scale(window.scale_factor());
        self.ensure_clip_overlays(cx);
        self.ensure_focus(cx);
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
        if self.live_view.is_none() {
            self.live_view = Some(super::live_view::LiveView::new(&cx.entity(), cx));
        }
        if self.scan_glow.is_none() {
            self.scan_glow = Some(cx.new(|_| crate::widgets::ScanGlow::default()));
        }
        if self.scan_spinner.is_none() {
            self.scan_spinner = Some(cx.new(|_| crate::widgets::ScanSpinner::default()));
        }
        let r = self.regions.as_ref().expect("regions made above");
        // Layered cards: every region is a rounded card on the darker window ground, with gaps
        // instead of divider lines. Rich floats the inspector over the viewer's surround.
        let floats = effects::inspector_floats(&p);
        let card = |e: AnyElement| card(e, &p);
        let side_card = |e: AnyElement| {
            if floats {
                inspector_card(e, &p)
            } else {
                card(e)
            }
        };
        let inspector = !self.library.open && self.editor.is_none();
        let column = inspector.then(|| {
            let footer = side_card(self.scan_footer(cx).into_any_element()).flex_shrink_0();
            let col = if self.settings.show_right {
                div()
                    .v_flex()
                    .gap(if floats { INNER_GAP } else { GAP })
                    .child(side_card(r.right()).flex_1().min_h_0())
                    .child(footer)
            } else {
                // Hiding the inspector keeps Preview and Scan.
                div().v_flex().justify_end().child(footer)
            };
            let col = if floats {
                floating_panel(&p)
                    .absolute()
                    .right(FLOAT)
                    .bottom(FLOAT)
                    .when(self.settings.show_right, |d| d.top(FLOAT))
                    .w(RIGHT_W + INNER_GAP * 2.)
                    .p(INNER_GAP)
                    .child(col.size_full())
            } else {
                col.w(RIGHT_W).flex_shrink_0().h_full()
            };
            tid("inspector", col)
        });
        let center = if self.library.open {
            picture_card(r.library(), &p)
        } else {
            match &self.editor {
                Some((e, _)) => card(e.clone().into_any_element()),
                None => picture_card(tid("viewer-card", r.viewer()).into_any_element(), &p),
            }
        };
        let main = div()
            .relative()
            .h_flex()
            .flex_1()
            .min_h_0()
            .gap(GAP)
            .child(center.flex_1().min_w_0().h_full())
            .children(column);
        let in_library = self.library.open;
        let holder = (self.holder_open && !in_library).then(|| self.holder_scrim(cx));
        let body = div()
            .track_focus(&self.focus)
            .key_context("Workspace")
            .relative()
            .v_flex()
            .size_full()
            .bg(effects::ground_fill(&p).unwrap_or(p.app.into()))
            .text_color(p.fg)
            .children(texture::grain(&p, 1, px(0.)))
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
                        d.child(picture_card(r.filmstrip(), &p).w_full().flex_shrink_0())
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
