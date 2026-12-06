//! The window layout: toolbar, holder list, viewer, inspector, filmstrip and status bar.

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use crate::theme::palette;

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
        let main = div()
            .h_flex()
            .flex_1()
            .min_h_0()
            .when(self.library.open, |d| d.child(r.library()))
            .when(!self.library.open && self.settings.show_left, |d| {
                d.child(r.left())
            })
            .when(!self.library.open, |d| match &self.editor {
                Some((e, _)) => d.child(div().flex_1().min_w_0().h_full().child(e.clone())),
                None => d.child(r.viewer()),
            })
            // The holder editor has its own sidebar; adjustments don't apply to it.
            .when(
                !self.library.open && self.settings.show_right && self.editor.is_none(),
                |d| d.child(r.right()),
            );
        let body = div()
            .track_focus(&self.focus)
            .key_context("Workspace")
            .relative()
            .v_flex()
            .size_full()
            .bg(p.app)
            .text_color(p.fg)
            .child(self.toolbar(cx))
            .child(main)
            .when(self.settings.show_filmstrip && !self.library.open, |d| {
                d.child(r.filmstrip())
            })
            .child(self.status_bar(cx))
            .children(sheet);
        self.action_handlers(body, cx)
    }
}
