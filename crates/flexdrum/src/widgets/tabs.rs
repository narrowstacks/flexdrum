//! Tabs that switch what a place shows: the inspector's Scan, Develop and Info, and the toolbar's
//! Scan and Library. Drawn like a segmented control for now; kept apart from [`segmented`] so the
//! two can look different.
//!
//! [`segmented`]: super::segmented

use gpui_kit::*;

use super::segmented::{segment, segmented};
use crate::icons::IconName;
use crate::workspace::testid::Tagged;

/// The row of tabs; add `tab`s as children.
pub fn tabs(cx: &App) -> Div {
    segmented(cx)
}

/// One tab of [`tabs`].
pub fn tab(
    id: impl Into<ElementId>,
    label: &str,
    icon_name: Option<IconName>,
    selected: bool,
    cx: &App,
) -> Tagged<Stateful<Div>> {
    segment(id, label, icon_name, selected, false, cx)
}
