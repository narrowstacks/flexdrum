//! Named text roles with fixed pixel sizes, so text no longer hangs off the rem (`text_xs` is
//! 10.5 px at the default size). Settings > Text size scales every role.

use gpui_kit::{App, FontFeatures, FontWeight, Styled, px};
use serde::{Deserialize, Serialize};

/// Sizes in pixels at the Normal text size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeScale {
    pub caption: f32,
    pub body: f32,
    pub label: f32,
    pub title: f32,
    pub header: f32,
}

impl Default for TypeScale {
    fn default() -> Self {
        TypeScale {
            caption: 11.0,
            body: 12.5,
            label: 12.5,
            title: 13.0,
            header: 13.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    /// Notes, help text, small values.
    Caption,
    Body,
    /// Control labels (medium weight).
    Label,
    /// Sheet and dialog titles.
    Title,
    /// Panel and section headers.
    Header,
}

impl TypeScale {
    pub fn size(&self, role: TextRole) -> f32 {
        match role {
            TextRole::Caption => self.caption,
            TextRole::Body => self.body,
            TextRole::Label => self.label,
            TextRole::Title => self.title,
            TextRole::Header => self.header,
        }
    }

    pub fn weight(role: TextRole) -> FontWeight {
        match role {
            TextRole::Caption | TextRole::Body => FontWeight::NORMAL,
            TextRole::Label => FontWeight::MEDIUM,
            TextRole::Title | TextRole::Header => FontWeight::SEMIBOLD,
        }
    }

    pub fn scaled(&self, factor: f32) -> TypeScale {
        TypeScale {
            caption: self.caption * factor,
            body: self.body * factor,
            label: self.label * factor,
            title: self.title * factor,
            header: self.header * factor,
        }
    }

    /// The sizes theme files may use, in pixels.
    pub const RANGE: (f32, f32) = (8.0, 24.0);

    pub fn all(&self) -> [f32; 5] {
        [self.caption, self.body, self.label, self.title, self.header]
    }
}

/// Figures of equal width, so changing values do not jiggle.
///
/// The two GPUI backends build the list differently: upstream GPUI keeps tag names as strings,
/// GPUI Fast keeps checked four-byte tags.
pub fn tabular_figures() -> FontFeatures {
    #[cfg(feature = "gpui-fast")]
    {
        FontFeatures::new([(gpui_kit::FontFeatureTag::expect_valid(*b"tnum"), 1)])
    }
    #[cfg(not(feature = "gpui-fast"))]
    {
        FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
    }
}

/// Text roles for any element: `div().text_role(TextRole::Caption, cx)`.
pub trait TextRoleExt: Styled + Sized {
    /// Sets the role's size and weight.
    fn text_role(self, role: TextRole, cx: &App) -> Self {
        self.text_role_with(role, &super::palette(cx))
    }

    /// [`Self::text_role`] from a palette already at hand, for closures that cannot borrow `cx`.
    fn text_role_with(self, role: TextRole, p: &super::Palette) -> Self {
        self.text_size(px(p.type_scale.size(role)))
            .font_weight(TypeScale::weight(role))
    }

    /// A number in the UI font with tabular figures.
    fn numeric(self) -> Self {
        self.font_features(tabular_figures())
    }
}

impl<T: Styled> TextRoleExt for T {}
