//! The theme as plain data: every color, radius and text size a look is made of. Built-in themes
//! and user theme files (see docs/theming.md) are both values of [`ThemeSpec`].

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::type_scale::TypeScale;

/// An opaque sRGB color, written `#rrggbb` in theme files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    /// Reads `#rrggbb` (or `#rgb`).
    pub fn parse(s: &str) -> Result<Color, String> {
        let hex = s
            .strip_prefix('#')
            .ok_or_else(|| format!("\"{s}\" is not a #rrggbb color"))?;
        let bad = || format!("\"{s}\" is not a #rrggbb color");
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(bad());
        }
        match hex.len() {
            6 => u32::from_str_radix(hex, 16).map(Color).map_err(|_| bad()),
            3 => {
                let v = u32::from_str_radix(hex, 16).map_err(|_| bad())?;
                let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
                Ok(Color((r * 0x11) << 16 | (g * 0x11) << 8 | (b * 0x11)))
            }
            _ => Err(bad()),
        }
    }

    pub fn hex(self) -> String {
        format!("#{:06x}", self.0)
    }

    pub fn hsla(self) -> gpui_kit::Hsla {
        gpui_kit::rgb(self.0).into()
    }

    fn channels(self) -> [f32; 3] {
        [16, 8, 0].map(|s| ((self.0 >> s) & 0xff) as f32 / 255.0)
    }

    fn from_channels(c: [f32; 3]) -> Color {
        let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32);
        Color(r << 16 | g << 8 | b)
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f32 {
        let lin = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let [r, g, b] = self.channels().map(lin);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// `self` with `other` laid over it at opacity `t` (0..1), as normal alpha blending draws it.
    pub fn mix(self, other: Color, t: f32) -> Color {
        let (a, b) = (self.channels(), other.channels());
        Color::from_channels([0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t))
    }

    /// Moves each channel `t` of the way to white (t > 0) or black (t < 0).
    pub fn shade(self, t: f32) -> Color {
        Color::from_channels(self.channels().map(|c| {
            if t >= 0.0 {
                c + (1.0 - c) * t
            } else {
                c * (1.0 + t)
            }
        }))
    }
}

/// WCAG contrast ratio of two colors, 1 to 21.
pub fn contrast(a: Color, b: Color) -> f32 {
    let (la, lb) = (a.luminance(), b.luminance());
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        let s = String::deserialize(d)?;
        Color::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Backgrounds and lines, darkest to lightest in the dark themes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surfaces {
    /// The window's ground, behind the panels' cards.
    pub app: Color,
    /// Panels and cards.
    pub panel: Color,
    /// Controls and popovers on a panel.
    pub raised: Color,
    pub hover: Color,
    pub border: Color,
    /// Behind thumbnails and the loupe (the main viewer uses the viewer surround setting).
    pub viewer: Color,
    /// Neutral fill of slider tracks, so they never tint the picture.
    pub control: Color,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub fg: Color,
    /// Help text and secondary values.
    pub muted: Color,
    /// Labels of controls that cannot be used now.
    pub disabled: Color,
    /// Unused since checkboxes took the accent; still read so older theme files load.
    pub on_control: Color,
}

/// Status colors, also used as text on panels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Semantic {
    pub danger: Color,
    pub ok: Color,
    pub warn: Color,
}

/// Corner radii in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Radii {
    /// Buttons, fields, segments.
    pub control: f32,
    /// Cards and sheets.
    pub card: f32,
}

/// How much depth the interface draws, independent of the palette and accent. Rich adds
/// hairline edges, shadows under what floats, a translucent inspector and the Scan ring while a
/// batch scans; Flat draws solid fills and 1 px lines. Widgets never check it: they ask `theme::effects`, which returns nothing in Flat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    #[default]
    Rich,
    Flat,
}

impl Style {
    pub const ALL: [Style; 2] = [Style::Rich, Style::Flat];

    pub fn label(self) -> &'static str {
        match self {
            Style::Rich => "Rich",
            Style::Flat => "Flat",
        }
    }

    /// A stable id for test ids.
    pub fn id(self) -> &'static str {
        match self {
            Style::Rich => "rich",
            Style::Flat => "flat",
        }
    }

    /// The style's name as shown; [`Style::label`] stays the English id.
    pub fn name(self) -> String {
        match self {
            Style::Rich => crate::t!("appearance-style-rich"),
            Style::Flat => crate::t!("appearance-style-flat"),
        }
    }
}

/// A complete theme.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeSpec {
    pub name: String,
    /// Dark themes get the component library's dark defaults for anything not set here.
    pub dark: bool,
    pub surfaces: Surfaces,
    pub text: Text,
    /// The theme's own accent; when None the accent chosen in Settings is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<Color>,
    /// Text on the accent; when None the better of near-black and white is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_accent: Option<Color>,
    /// The accent as text on panels; when None the accent, lightened (dark themes) or darkened
    /// (light themes) until it reads at 4.5:1 on the panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_text: Option<Color>,
    /// The theme's own appearance style; when None the style chosen in Settings is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
    pub semantic: Semantic,
    pub radius: Radii,
    #[serde(rename = "type")]
    pub type_scale: TypeScale,
}

/// Near-black used for text on light accents.
pub const INK: Color = Color(0x17171a);
pub const WHITE: Color = Color(0xffffff);

/// The accent fill and its text color, with the fill nudged lighter or darker when neither
/// near-black nor white reaches 4.5:1 on it (macOS's own blue, for one).
pub fn accent_pair(accent: Color, on_accent: Option<Color>) -> (Color, Color) {
    if let Some(fg) = on_accent {
        return (accent, fg);
    }
    let best = |a: Color| {
        if contrast(INK, a) >= contrast(WHITE, a) {
            (a, INK)
        } else {
            (a, WHITE)
        }
    };
    let (a, fg) = best(accent);
    if contrast(fg, a) >= 4.5 {
        return (a, fg);
    }
    // Push the fill away from its text until the pair passes.
    let dir = if fg == INK { 1.0 } else { -1.0 };
    for i in 1..=20 {
        let a2 = accent.shade(dir * 0.025 * i as f32);
        if contrast(fg, a2) >= 4.5 {
            return (a2, fg);
        }
    }
    (accent.shade(dir * 0.5), fg)
}

/// The accent as drawn in one theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentColors {
    pub fill: Color,
    /// Text and icons on the fill.
    pub on_fill: Color,
    /// The accent as text on the panel.
    pub text: Color,
    /// The accent as text on a selected chip, whose fill is the accent at
    /// [`SELECTED_TINT`] over the panel.
    pub selected_text: Color,
}

/// The accent's opacity in a selected segment chip's fill.
pub const SELECTED_TINT: f32 = 0.1;

/// The accent colors for `fill` in `spec`: the theme's own `on_accent` and `accent_text` when
/// set, otherwise ones that reach 4.5:1 (see [`accent_pair`] and [`accent_text`]).
pub fn accent_colors(spec: &ThemeSpec, fill: Color) -> AccentColors {
    let (fill, on_fill) = accent_pair(fill, spec.on_accent);
    let text = spec
        .accent_text
        .unwrap_or_else(|| accent_text(fill, spec.surfaces.panel, spec.dark));
    let chip = spec.surfaces.panel.mix(fill, SELECTED_TINT);
    AccentColors {
        fill,
        on_fill,
        text,
        selected_text: accent_text(text, chip, spec.dark),
    }
}

/// `accent` as text on `panel`: as it is when it reads at 4.5:1, else lightened (dark themes) or
/// darkened (light ones) until it does.
pub fn accent_text(accent: Color, panel: Color, dark: bool) -> Color {
    let dir = if dark { 1.0 } else { -1.0 };
    (0..=20)
        .map(|i| accent.shade(dir * 0.05 * i as f32))
        .find(|&c| contrast(c, panel) >= 4.5)
        .unwrap_or(accent.shade(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_colors() {
        assert_eq!(Color::parse("#a8650a"), Ok(Color(0xa8650a)));
        assert_eq!(Color::parse("#fff"), Ok(Color(0xffffff)));
        assert!(Color::parse("a8650a").is_err());
        assert!(Color::parse("#a8650").is_err());
        assert!(Color::parse("#gggggg").is_err());
    }

    #[test]
    fn contrast_matches_wcag() {
        assert!((contrast(Color(0), WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(WHITE, Color(0x4a90e2)) - 3.29).abs() < 0.02);
    }

    #[test]
    fn accent_pair_reaches_aa() {
        for c in [
            0x007aff, 0xff3b30, 0xffcc00, 0x4a90e2, 0x8e8e93, 0x000000, 0xffffff,
        ] {
            let (a, fg) = accent_pair(Color(c), None);
            assert!(contrast(a, fg) >= 4.5, "{:06x}", c);
        }
    }
}
