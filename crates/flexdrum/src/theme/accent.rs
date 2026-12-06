//! Accent colors: a fixed set, plus System, which follows the accent chosen in macOS settings.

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

    /// The color of a fixed accent; None for System.
    pub fn fixed_rgb(self) -> Option<u32> {
        Some(match self {
            Accent::Amber => 0xf2a93b,
            Accent::Orange => 0xf0803c,
            Accent::Red => 0xef5b5b,
            Accent::Magenta => 0xd9508a,
            Accent::Purple => 0x9d7bf0,
            Accent::Blue => 0x4a90e2,
            Accent::Teal => 0x2db0b0,
            Accent::Green => 0x3fb27f,
            Accent::Graphite => 0xa3a3aa,
            Accent::System => return None,
        })
    }

    /// The color now: System reads the OS setting each time.
    pub fn rgb(self) -> u32 {
        self.fixed_rgb().or_else(system_accent).unwrap_or(0xf2a93b)
    }

    /// Whether this platform has a system accent to follow.
    pub fn available(self) -> bool {
        self != Accent::System || cfg!(target_os = "macos")
    }
}

/// macOS's `NSColor.controlAccentColor` in sRGB.
#[cfg(target_os = "macos")]
pub fn system_accent() -> Option<u32> {
    use objc2_app_kit::{NSColor, NSColorSpace};
    let c = NSColor::controlAccentColor();
    let c = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    Some(ch(c.redComponent()) << 16 | ch(c.greenComponent()) << 8 | ch(c.blueComponent()))
}

#[cfg(not(target_os = "macos"))]
pub fn system_accent() -> Option<u32> {
    None
}
