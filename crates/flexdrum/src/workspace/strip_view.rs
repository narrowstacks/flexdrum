//! The preview of a film strip lying down (issue 751): the frames go across the wide viewer, so
//! they are several times larger than in a tall strip fitted to its height. Only the view turns:
//! crops stay in film space and scans come out as they did ([`crate::doc::OpenDoc::show_strip`]).

use gpui_kit::component::StyledExt;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

use super::testid::tid;
use super::{Doc, Workspace};
use crate::doc::{self, Kind};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{segment, segmented};

fn is_strip(d: &Doc) -> bool {
    matches!(d.kind(), Kind::Preview { frame, .. } if doc::is_strip(frame))
}

impl Workspace {
    /// Shows the selected strip across the viewer or up it, and later previews of strips too.
    fn set_strip_across(&mut self, across: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.settings.strip_across = across;
        self.save_settings(cx);
        if self.docs[i].show_strip(across) {
            self.view_turned(i, cx);
        }
    }

    /// The Vertical / Horizontal switch in the viewer's bar, for a preview of a strip.
    pub(super) fn strip_switch(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let d = &self.docs[self.selected?];
        if !is_strip(d) {
            return None;
        }
        let p = palette(cx);
        let now = d.orientation().swaps();
        let mut switch = segmented(cx);
        for (id, label, across) in [
            ("strip-vertical", t!("viewer-strip-vertical"), false),
            ("strip-horizontal", t!("viewer-strip-horizontal"), true),
        ] {
            switch = switch.child(
                segment(id, &label, None, now == across, false, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_strip_across(across, cx))),
            );
        }
        Some(tid(
            "strip-switch",
            div()
                .id("strip-switch")
                .h_flex()
                .gap_1p5()
                .child(div().w(px(1.)).h(px(16.)).mx_1().bg(p.border))
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(t!("viewer-strip")),
                )
                .child(switch)
                .tooltip(|window, cx| Tooltip::new(t!("viewer-strip-tip")).build(window, cx)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use crate::doc;
    use flextight::frames::FRAMES_848;

    fn frame(name: &str) -> &'static flextight::frames::Frame {
        FRAMES_848.iter().find(|f| f.name == name).unwrap()
    }

    #[test]
    fn frames_of_several_pictures_are_strips() {
        for name in ["24x36x2", "24x36x4", "24x36x6 HiRes", "36x24x5", "60x60x3"] {
            assert!(doc::is_strip(frame(name)), "{name}");
        }
        for name in ["24x36 / 36x24", "24x36", "24x65", "60x170", "A4", "4\"x5\""] {
            assert!(!doc::is_strip(frame(name)), "{name}");
        }
    }
}
