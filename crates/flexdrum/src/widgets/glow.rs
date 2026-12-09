//! The Scan button's glow, a view of its own: when a batch starts it pulses a few times
//! (`Performance::pulse_cycles`, none under Reduced), drawing only this view again each frame,
//! then holds still at the pulse's rest (`pulse_glow` at 0) for the rest of the batch, so a long
//! batch draws no frames for it. The pulse holds still with reduced motion on; Flat has no glow
//! at all.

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
    /// Breathing when a batch starts, then held at the pulse's rest while it runs.
    Pulse,
}

/// The glow behind the Scan button: put it under the button at the button's size, as a cached
/// view, and set its state with [`ScanGlow::set`].
#[derive(Default)]
pub struct ScanGlow {
    glow: Glow,
    /// What the glow is drawn from: the accent, the style and the button's radius.
    look: Option<(Hsla, Style, f32)>,
    /// The pulse is still running its cycles; the task ends them.
    breathing: bool,
    _settle: Option<Task<()>>,
}

impl ScanGlow {
    /// Changes the glow, drawing this view again only when it or the look changed. A pulse
    /// that starts breathes `cycles` times.
    pub fn set(&mut self, glow: Glow, cycles: u32, cx: &mut Context<Self>) {
        let p = palette(cx);
        let look = Some((p.accent, p.style, p.radius.control));
        if self.glow != glow || self.look != look {
            if glow == Glow::Pulse && self.glow != Glow::Pulse {
                self.breathe(cycles, cx);
            }
            self.glow = glow;
            self.look = look;
            cx.notify();
        }
    }

    /// Starts the pulse's `cycles` and the timer that holds it still after them.
    fn breathe(&mut self, cycles: u32, cx: &mut Context<Self>) {
        self.breathing = cycles > 0;
        self._settle = self.breathing.then(|| {
            let length = Duration::from_secs_f32(effects::PULSE_SECONDS * cycles as f32);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(length).await;
                this.update(cx, |g, cx| {
                    g.breathing = false;
                    cx.notify();
                })
                .ok();
            })
        });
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
            _ if pulse && self.breathing => base
                .with_animation(
                    "scan-pulse",
                    Animation::new(Duration::from_secs_f32(effects::PULSE_SECONDS))
                        .repeat()
                        .with_easing(bounce(ease_in_out)),
                    move |d, t| d.shadow(effects::pulse_glow(&p, t)),
                )
                .into_any_element(),
            // Held where a cycle ends, so the last one runs into it without a jump.
            _ if pulse => base.shadow(effects::pulse_glow(&p, 0.)).into_any_element(),
            _ => base.shadow(effects::primary_glow(&p)).into_any_element(),
        }
    }
}
