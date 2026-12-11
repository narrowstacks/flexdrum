//! Accent colors: a fixed set, plus System, which follows the accent chosen in macOS settings.
//! Each fixed accent has a value for dark themes and a deeper one for light themes, so the
//! accent fill carries its text and reads as text on the panel in both.

use super::model::{Color, WHITE, contrast};

/// The accent setting (names are stored in settings files; keep them).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Accent {
    /// Darkroom safelight amber.
    Amber,
    Orange,
    Red,
    Magenta,
    Purple,
    Blue,
    Teal,
    Green,
    Graphite,
    /// The accent color chosen in macOS System Settings (Amber elsewhere).
    System,
}

impl Accent {
    pub const ALL: [Accent; 10] = [
        Accent::Amber,
        Accent::Orange,
        Accent::Red,
        Accent::Magenta,
        Accent::Purple,
        Accent::Blue,
        Accent::Teal,
        Accent::Green,
        Accent::Graphite,
        Accent::System,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Accent::Amber => "Amber",
            Accent::Orange => "Orange",
            Accent::Red => "Red",
            Accent::Magenta => "Magenta",
            Accent::Purple => "Purple",
            Accent::Blue => "Blue",
            Accent::Teal => "Teal",
            Accent::Green => "Green",
            Accent::Graphite => "Graphite",
            Accent::System => "System",
        }
    }

    /// The accent's name as shown; [`Accent::label`] stays the English id.
    pub fn name(self) -> String {
        match self {
            Accent::Amber => crate::t!("accent-amber"),
            Accent::Orange => crate::t!("accent-orange"),
            Accent::Red => crate::t!("accent-red"),
            Accent::Magenta => crate::t!("accent-magenta"),
            Accent::Purple => crate::t!("accent-purple"),
            Accent::Blue => crate::t!("accent-blue"),
            Accent::Teal => crate::t!("accent-teal"),
            Accent::Green => crate::t!("accent-green"),
            Accent::Graphite => crate::t!("accent-graphite"),
            Accent::System => crate::t!("accent-system"),
        }
    }

    /// A fixed accent's fill in dark themes and in light themes; None for System.
    pub fn fixed_rgb(self) -> Option<(u32, u32)> {
        Some(match self {
            Accent::Amber => (0xf2a93b, 0x9a5608),
            Accent::Orange => (0xf0803c, 0xa8480f),
            Accent::Red => (0xef5b5b, 0xb8352a),
            Accent::Magenta => (0xd9508a, 0xa8306a),
            Accent::Purple => (0x9d7bf0, 0x6c4bc8),
            Accent::Blue => (0x4a90e2, 0x1d66b8),
            Accent::Teal => (0x2db0b0, 0x0c7070),
            Accent::Green => (0x3fb27f, 0x1b744b),
            Accent::Graphite => (0xa3a3aa, 0x5f5f66),
            Accent::System => return None,
        })
    }

    /// The fill now, for a dark or a light theme. System reads the OS setting each time; in
    /// light themes it is deepened until white text and text on `panel` both read on it.
    pub fn fill(self, dark: bool, panel: Color) -> Color {
        if let Some((d, l)) = self.fixed_rgb() {
            return Color(if dark { d } else { l });
        }
        let os = Color(crate::platform::system_accent().unwrap_or(0xf2a93b));
        if dark { os } else { deepen(os, panel) }
    }

    /// Whether this platform has a system accent to follow.
    pub fn available(self) -> bool {
        self != Accent::System || crate::platform::MAC
    }
}

/// Darkens `c` until white reads on it and it reads as text on `panel` (both 4.5:1).
fn deepen(c: Color, panel: Color) -> Color {
    (0..=20)
        .map(|i| c.shade(-0.04 * i as f32))
        .find(|&a| contrast(WHITE, a) >= 4.5 && contrast(a, panel) >= 4.5)
        .unwrap_or(c.shade(-0.8))
}
