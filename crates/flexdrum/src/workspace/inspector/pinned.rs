//! The pinned section header (issue 727): when the inspector scrolls a section's header out of
//! view, a copy of it stays at the top, so each slider shows which tool it belongs to.
//!
//! GPUI has no sticky positioning. Each section header records where it is while drawing, as
//! a position in the scrolled content, and the inspector draws the header of the section at
//! the top over the scroll area. The inspector is a cached view, so a wheel event, or a draw
//! that moves the headers, asks for it to be drawn again only when the pinned section changes.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::*;

use super::section_title;
use crate::icons::IconName;
use crate::theme::palette;
use crate::widgets::section_header;
use crate::workspace::Workspace;

/// A section header as it was last drawn.
#[derive(Clone, Copy, Debug)]
pub(in crate::workspace) struct PinHeader {
    pub title: &'static str,
    pub icon: IconName,
    /// The header's top in the scrolled content, in points from the content's top.
    pub y: f32,
    pub h: f32,
}

/// What the inspector's headers recorded in the last draw.
#[derive(Default)]
pub(in crate::workspace) struct PinState {
    /// The scrolled content's top in window coordinates, recorded first in each draw.
    top: Option<f32>,
    headers: Vec<PinHeader>,
    /// The section whose header the inspector draws at the top now.
    pub shown: Option<&'static str>,
    /// A section to scroll to once it is drawn, for a command that opens something in it.
    pub reveal: Option<&'static str>,
}

pub(in crate::workspace) type Pins = Rc<RefCell<PinState>>;

/// The header to pin at scroll position `scroll_y` (points from the content's top): the last
/// header above the top, while the section's own header is out of view and the next section's
/// header is not yet under the pinned copy. Headers are in content order.
pub(in crate::workspace) fn pinned(headers: &[PinHeader], scroll_y: f32) -> Option<usize> {
    let i = headers.iter().rposition(|h| h.y <= scroll_y)?;
    let h = &headers[i];
    // Its own header still shows at the top (one point of slack for rounding).
    if scroll_y <= h.y + 1.0 {
        return None;
    }
    // The next header comes up under the copy: let it scroll in rather than hide it.
    if headers.get(i + 1).is_some_and(|n| n.y < scroll_y + h.h) {
        return None;
    }
    Some(i)
}

/// The space a section needs in view to show its first control (the header and one row).
const REVEAL_H: f32 = 80.0;

/// Where to scroll so the section at `y` shows, or `None` when its first control already does.
fn reveal_y(y: f32, scroll_y: f32, view_h: f32) -> Option<f32> {
    let shows = y >= scroll_y && y + REVEAL_H <= scroll_y + view_h;
    (!shows).then_some(y)
}

impl PinState {
    fn current(&self, scroll_y: f32) -> Option<PinHeader> {
        pinned(&self.headers, scroll_y).map(|i| self.headers[i])
    }
}

/// A zero-size marker, first in the scrolled content: it starts a new record of the headers.
pub(in crate::workspace) fn start_marker(pins: &Pins) -> impl IntoElement {
    let pins = pins.clone();
    canvas(
        move |bounds, _, _| {
            let mut s = pins.borrow_mut();
            s.top = Some(bounds.top().as_f32());
            s.headers.clear();
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_0()
}

/// Fills a section header's box and records where it is.
pub(in crate::workspace) fn header_marker(
    pins: &Pins,
    title: &'static str,
    icon: IconName,
) -> impl IntoElement {
    let pins = pins.clone();
    canvas(
        move |bounds, _, _| {
            let mut s = pins.borrow_mut();
            let Some(top) = s.top else { return };
            s.headers.push(PinHeader {
                title,
                icon,
                y: bounds.top().as_f32() - top,
                h: bounds.size.height.as_f32(),
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl Workspace {
    fn inspector_scroll_y(&self) -> f32 {
        -self.inspector_scroll.offset().y.as_f32()
    }

    /// Draws the inspector again when the pinned header it shows is no longer the right one.
    fn refresh_pinned(&mut self, cx: &mut Context<Self>) {
        let y = self.inspector_scroll_y();
        let now = {
            let s = self.inspector_pins.borrow();
            s.current(y).map(|h| h.title)
        };
        if now != self.inspector_pins.borrow().shown {
            self.notify_right(cx);
        }
    }

    /// A zero-size marker, last in the scrolled content: when the headers moved in this draw
    /// (a section opened or a tab changed), it asks for the pinned header to be drawn again.
    pub(in crate::workspace) fn end_marker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pins = self.inspector_pins.clone();
        let scroll = self.inspector_scroll.clone();
        let ws = cx.entity().downgrade();
        canvas(
            move |_, window, cx| {
                let mut s = pins.borrow_mut();
                let target = s
                    .reveal
                    .and_then(|t| s.headers.iter().find(|h| h.title == t))
                    .map(|h| h.y);
                if let Some(y) = target {
                    s.reveal = None;
                    let offset = scroll.offset();
                    let view_h = scroll.bounds().size.height.as_f32();
                    if let Some(y) = reveal_y(y, -offset.y.as_f32(), view_h) {
                        let (ws, scroll) = (ws.clone(), scroll.clone());
                        window.defer(cx, move |_, cx| {
                            scroll.set_offset(point(offset.x, px(-y)));
                            ws.update(cx, |ws, cx| ws.notify_right(cx)).ok();
                        });
                        return;
                    }
                }
                let now = s.current(-scroll.offset().y.as_f32()).map(|h| h.title);
                if now != s.shown {
                    let ws = ws.clone();
                    window.defer(cx, move |_, cx| {
                        ws.update(cx, |ws, cx| ws.notify_right(cx)).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .size_0()
    }

    /// A wheel over the inspector: after the scroll moves, check the pinned header.
    pub(in crate::workspace) fn on_inspector_wheel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.on_next_frame(window, |this, _, cx| this.refresh_pinned(cx));
    }

    /// The copy of the header at the top, when a section's own header is scrolled away. A
    /// click scrolls back to the section's start.
    pub(in crate::workspace) fn pinned_header(&self, cx: &mut Context<Self>) -> Option<Div> {
        let y = self.inspector_scroll_y();
        let current = self.inspector_pins.borrow().current(y);
        self.inspector_pins.borrow_mut().shown = current.map(|h| h.title);
        let h = current?;
        let p = palette(cx);
        let scroll = self.inspector_scroll.clone();
        let header = section_header(
            SharedString::from(format!("pinned-section-{}", h.title)),
            &section_title(h.title),
            Some(h.icon),
            None,
            cx,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            let x = scroll.offset().x;
            scroll.set_offset(point(x, px(-h.y)));
            this.notify_right(cx);
        }));
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .px_3()
                .bg(p.panel)
                .border_b_1()
                .border_color(p.border)
                // Clicks and hovers stop here, not on the slider under it; the wheel still
                // scrolls the inspector.
                .block_mouse_except_scroll()
                .child(header),
        )
    }

    /// Draws the inspector again, not the other regions.
    pub(in crate::workspace) fn notify_right(&self, cx: &mut Context<Self>) {
        match &self.regions {
            Some(r) => r.notify_right(cx),
            None => cx.notify(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{IconName, PinHeader, pinned, reveal_y};

    fn h(y: f32) -> PinHeader {
        PinHeader {
            title: "S",
            icon: IconName::Film,
            y,
            h: 30.0,
        }
    }

    #[test]
    fn a_section_scrolls_in_only_when_it_is_out_of_view() {
        assert_eq!(reveal_y(300.0, 0.0, 500.0), None);
        assert_eq!(reveal_y(450.0, 0.0, 500.0), Some(450.0));
        assert_eq!(reveal_y(100.0, 200.0, 500.0), Some(100.0));
    }

    #[test]
    fn nothing_pins_at_the_top() {
        let hs = [h(0.0), h(200.0)];
        assert_eq!(pinned(&hs, 0.0), None);
        assert_eq!(pinned(&[], 50.0), None);
    }

    #[test]
    fn the_section_above_pins_once_its_header_is_gone() {
        let hs = [h(0.0), h(200.0), h(500.0)];
        assert_eq!(pinned(&hs, 40.0), Some(0));
        assert_eq!(pinned(&hs, 250.0), Some(1));
        assert_eq!(pinned(&hs, 900.0), Some(2));
    }

    #[test]
    fn the_next_header_scrolls_in_without_a_copy_over_it() {
        let hs = [h(0.0), h(200.0)];
        // 175 + 30 > 200: the Dust header would be under the pinned copy.
        assert_eq!(pinned(&hs, 175.0), None);
        assert_eq!(pinned(&hs, 169.0), Some(0));
        // At the next header's own top it shows itself.
        assert_eq!(pinned(&hs, 200.0), None);
    }

    #[test]
    fn content_before_the_first_header_pins_nothing() {
        let hs = [h(120.0)];
        assert_eq!(pinned(&hs, 60.0), None);
    }
}
