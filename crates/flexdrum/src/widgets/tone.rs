//! Colors the widgets derive from the palette: hover shades and the neutral selection. Accent
//! text is the palette's `accent_text`. Flat only: solid colors, no gradients or shadows.

use gpui_kit::{Hsla, black, white};

use crate::theme::Palette;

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

/// Selected rows and cards: the hover fill.
pub fn selection_fill(p: &Palette) -> Hsla {
    p.hover
}

/// Selected rows and cards: a 1 px ring in the text color at 55%.
pub fn selection_ring(p: &Palette) -> Hsla {
    p.fg.opacity(0.55)
}
