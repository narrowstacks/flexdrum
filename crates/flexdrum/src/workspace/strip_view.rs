//! The preview of a film strip lying down (issue 751): the frames go across the wide viewer, so
//! they are several times larger than in a tall strip fitted to its height. Only the view turns:
//! crops stay in film space and scans come out as they did ([`crate::doc::OpenDoc::lie_down`]).

use gpui_kit::component::StyledExt;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

use super::testid::tid;
use super::{Doc, Workspace};
use crate::batch::Orient;
use crate::doc::{self, Kind, LYING};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{segment, segmented};

/// How a new preview of `frame`, turned by `display`, is shown when strips lie down (`across`).
/// One the user already turned on its side stays as it is.
pub(super) fn shown(frame: &flextight::frames::Frame, display: Orient, across: bool) -> Orient {
    if across && doc::is_strip(frame) && !display.swaps() {
        LYING.after(display)
    } else {
        display
    }
}

fn is_strip(d: &Doc) -> bool {
    matches!(d.kind(), Kind::Preview { frame, .. } if doc::is_strip(frame))
}

impl Workspace {
    /// Lays a new preview down when it is a strip and strips are shown across.
    pub(super) fn lay_strip(&self, d: &mut Doc) {
        if self.settings.strip_across && is_strip(d) {
            d.lie_down(true);
        }
    }

    /// Shows the selected strip across the viewer or up it, and later previews of strips too.
    fn set_strip_across(&mut self, across: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.settings.strip_across = across;
        self.save_settings(cx);
        if self.docs[i].lie_down(across) {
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
    use super::shown;
    use crate::batch::Orient;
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

    #[test]
    fn a_strip_lies_down_with_its_first_frame_on_the_left() {
        let strip = frame("24x36x6");
        let o = shown(strip, Orient::IDENTITY, true);
        assert!(o.swaps());
        // The middle of the strip's top edge, where the first frame is.
        assert_eq!(o.point((0.5, 0.0)), (0.0, 0.5));
        // Off, turned already, or not a strip: as it is.
        let turned = Orient::IDENTITY.rotated(1);
        assert_eq!(shown(strip, Orient::IDENTITY, false), Orient::IDENTITY);
        assert_eq!(shown(strip, turned, true), turned);
        assert_eq!(
            shown(frame("24x36"), Orient::IDENTITY, true),
            Orient::IDENTITY
        );
    }
}
