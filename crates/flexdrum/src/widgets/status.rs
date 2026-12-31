//! One look for a state: a small icon in the state's color, then the text in the normal text
//! color, so that the color is never the only sign.

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{Palette, TextRole, TextRoleExt, icon, palette};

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
    let p = palette(cx);
    div()
        .h_flex()
        .items_start()
        .gap_2()
        .child(icon(status.icon()).small().text_color(status.color(&p)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_role(TextRole::Body, cx)
                .child(text.into()),
        )
}
