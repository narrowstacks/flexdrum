//! The Scan button's glow, a view of its own: while a scan runs it pulses every frame, and only
//! this view is drawn again for that, not the workspace around it. The pulse holds still with
//! reduced motion on; Flat has no glow at all.

use std::time::Duration;

use gpui_kit::*;

use crate::theme::{Style, effects, palette};

/// How the Scan button glows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Glow {
    /// No glow (Scan cannot be used now).
    #[default]
    Off,
    /// The steady accent glow of the primary action.
    Still,
    /// Breathing while a scan runs.
    Pulse,
}

/// The glow behind the Scan button: put it under the button at the button's size, as a cached
/// view, and set its state with [`ScanGlow::set`].
#[derive(Default)]
pub struct ScanGlow {
    glow: Glow,
    /// What the glow is drawn from: the accent, the style and the button's radius.
    look: Option<(Hsla, Style, f32)>,
}

impl ScanGlow {
    /// Changes the glow, drawing this view again only when it or the look changed.
    pub fn set(&mut self, glow: Glow, cx: &mut Context<Self>) {
        let p = palette(cx);
        let look = Some((p.accent, p.style, p.radius.control));
        if self.glow != glow || self.look != look {
            self.glow = glow;
            self.look = look;
            cx.notify();
        }
    }

    /// The style a cached [`ScanGlow`] view is laid out at: over its parent, under the button.
    pub fn layout() -> StyleRefinement {
        StyleRefinement::default()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }
}

impl Render for ScanGlow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let base = div().size_full().rounded(px(p.radius.control));
        let pulse = self.glow == Glow::Pulse && effects::scan_pulse(&p) && !cx.reduce_motion();
        match self.glow {
            Glow::Off => base.into_any_element(),
            _ if pulse => base
                .with_animation(
                    "scan-pulse",
                    Animation::new(Duration::from_secs_f32(effects::PULSE_SECONDS))
                        .repeat()
                        .with_easing(bounce(ease_in_out)),
                    move |d, t| d.shadow(effects::pulse_glow(&p, t)),
                )
                .into_any_element(),
            _ => base.shadow(effects::primary_glow(&p)).into_any_element(),
        }
    }
}
