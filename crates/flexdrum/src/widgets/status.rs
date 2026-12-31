//! One look for a state: a small icon in the state's color, then the text in the normal text
//! color, so that the color is never the only sign.

use gpui_kit::component::{Icon, Sizable, StyledExt};
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{Palette, TextRole, TextRoleExt, icon, palette};

/// GPUI's line height, as a part of the text size.
const LINE_HEIGHT: f32 = 1.618;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Done, installed, connected.
    Ok,
    /// It works, but the person should look at it.
    Warn,
    /// It failed.
    Error,
    /// It runs now.
    Busy,
    /// Not set up, or not necessary.
    Off,
}

impl Status {
    pub fn icon(self) -> IconName {
        match self {
            Status::Ok => IconName::CircleCheck,
            Status::Warn => IconName::TriangleAlert,
            Status::Error => IconName::CircleX,
            Status::Busy => IconName::LoaderCircle,
            Status::Off => IconName::Info,
        }
    }

    pub fn color(self, p: &Palette) -> Hsla {
        match self {
            Status::Ok => p.ok,
            Status::Warn => p.warn,
            Status::Error => p.danger,
            Status::Busy | Status::Off => p.muted,
        }
    }
}

/// `text` after the icon of `status`. A long text wraps beside the icon.
pub fn status_line(status: Status, text: impl Into<SharedString>, cx: &App) -> Div {
    line(status, text.into(), TextRole::Body, cx)
}

/// [`status_line`] in small text, for a narrow panel.
pub fn status_caption(status: Status, text: impl Into<SharedString>, cx: &App) -> Div {
    line(status, text.into(), TextRole::Caption, cx)
}

fn line(status: Status, text: SharedString, role: TextRole, cx: &App) -> Div {
    let p = palette(cx);
    let mark = icon(status.icon()).text_color(status.color(&p));
    // The icon goes in the middle of the first line of text, also when the text wraps.
    let line_h = px(p.type_scale.size(role) * LINE_HEIGHT);
    let boxed = |g: Icon| div().h(line_h).flex_shrink_0().h_flex().child(g);
    // Not wider than its place, so that long text wraps there.
    let row = div().h_flex().items_start().max_w_full();
    match role {
        TextRole::Caption => row.gap_1p5().child(boxed(mark.xsmall())),
        _ => row.gap_2().child(boxed(mark.small())),
    }
    .child(div().flex_1().min_w_0().text_role(role, cx).child(text))
}
