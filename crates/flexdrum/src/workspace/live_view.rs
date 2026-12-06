//! The live scan over the viewer, a view of its own: while an animated scan runs its effects and
//! scan line move every frame, and only this view is drawn again for that. `Workspace` (and the
//! regions that observe it) is notified when scan data arrives, not on every animation frame.
//!
//! The scan stays on `Workspace`; this view draws it through [`Workspace::live_layers`]. It is a
//! cached view, so it observes `Workspace` and notifies itself when it does, as the regions do.

use gpui_kit::*;

use super::Workspace;

pub(super) struct LiveView {
    ws: WeakEntity<Workspace>,
    /// Where the scan is drawn: x, y, w, h in viewer points.
    area: (f32, f32, f32, f32),
    _observe: Subscription,
}

impl LiveView {
    pub(super) fn new(ws: &Entity<Workspace>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| LiveView {
            ws: ws.downgrade(),
            area: (0.0, 0.0, 0.0, 0.0),
            _observe: cx.observe(ws, |_, _, cx| cx.notify()),
        })
    }

    /// Moves the scan to `area`, drawing this view again only when it changed.
    pub(super) fn set_area(&mut self, area: (f32, f32, f32, f32), cx: &mut Context<Self>) {
        if self.area != area {
            self.area = area;
            cx.notify();
        }
    }

    /// The style the cached view is laid out at: over the whole viewer, whose points `area` is in.
    pub(super) fn layout() -> StyleRefinement {
        StyleRefinement::default()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }
}

impl Render for LiveView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cx: &App = cx;
        let layers = self.ws.upgrade().and_then(|ws| {
            let w = ws.read(cx);
            w.live.as_ref().map(|l| w.live_layers(l, self.area, cx))
        });
        div().size_full().children(layers.into_iter().flatten())
    }
}
