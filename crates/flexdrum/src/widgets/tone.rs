//! Colors the widgets derive from the palette: hover shades and the selection. Accent
//! text is the palette's `accent_text`. Solid colors only, no gradients or shadows.

use gpui_kit::{Hsla, black, transparent_black, white};

use crate::theme::{Palette, effects};

/// A fill 6% lighter, for the hover of solid buttons.
pub fn lighten(c: Hsla) -> Hsla {
    c.blend(white().opacity(0.06))
}

/// A fill 6% further from the panel: lighter in dark themes, darker in light ones, where a
/// lighter raised surface would vanish.
pub fn hover_of(c: Hsla, dark: bool) -> Hsla {
    if dark {
        lighten(c)
    } else {
        c.blend(black().opacity(0.06))
    }
}

/// Selected rows and cards: the style's tint (Rich), else the hover fill.
pub fn selection_fill(p: &Palette) -> Hsla {
    effects::selection_fill(p).unwrap_or(p.hover)
}

/// Muted text in rows and cards that take the hover or selection fill: `muted`, lightened (dark
/// themes) or darkened until it reads at 4.5:1 on that fill as well. The fill is lighter than the
/// panel in dark themes, enough to pull `muted` under 4.5:1 in Black and Medium.
pub fn row_muted(p: &Palette) -> Hsla {
    effects::readable(p.muted, &[selection_fill(p), p.hover], p.dark)
}

/// Selected rows and cards: a 1 px ring in the text color at 55% (Flat; Rich draws none).
pub fn selection_ring(p: &Palette) -> Hsla {
    if effects::selection_ring(p) {
        p.fg.opacity(0.55)
    } else {
        transparent_black()
    }
}
