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
use crate::theme::palette;
use crate::widgets::section_header;
use crate::workspace::Workspace;

/// A section header as it was last drawn.
#[derive(Clone, Copy, Debug)]
pub(in crate::workspace) struct PinHeader {
    pub title: &'static str,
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
    /// What to scroll to once the next draw has recorded where it is.
    reveal: Option<Reveal>,
}

/// What the next draw brings into view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reveal {
    Section(&'static str),
    /// A section of a tool in a card.
    CardSection(&'static str),
    /// The marked row, in the inspector or in a card.
    Row,
}

/// Whether a header at `y` in the content shows with room for some of its section, in a view of
/// height `h` scrolled to `scroll_y`.
fn in_view(y: f32, scroll_y: f32, h: f32) -> bool {
    y >= scroll_y && y <= scroll_y + h * 0.6
}

pub(in crate::workspace) type Pins = Rc<RefCell<PinState>>;

/// The header to pin at scroll position `scroll_y` (points from the content's top): the last
/// header above the top, while the section's own header is out of view and the next section's
/// header is not yet under the pinned copy. Headers are in content order.
pub(in crate::workspace) fn pinned(headers: &[PinHeader], scroll_y: f32) -> Option<usize> {
    let i = headers.iter().rposition(|h| h.y <= scroll_y)?;
    let h = &headers[i];
    // A part of its own header still shows at the top: a copy over it would look like a double image.
    if scroll_y < h.y + h.h {
        return None;
    }
    // The next header comes up under the copy: let it scroll in rather than hide it.
    if headers.get(i + 1).is_some_and(|n| n.y < scroll_y + h.h) {
        return None;
    }
    Some(i)
}

impl PinState {
    /// Scrolls to a section after the next draw, when it does not already show.
    pub(in crate::workspace) fn show(&mut self, title: &'static str) {
        self.reveal = Some(Reveal::Section(title));
    }

    /// [`Self::show`] for a section of a tool in a card.
    pub(in crate::workspace) fn show_in_card(&mut self, title: &'static str) {
        self.reveal = Some(Reveal::CardSection(title));
    }

    /// Scrolls to the row that has a [`Workspace::row_marker`] after the next draw, when it does not show.
    pub(in crate::workspace) fn show_row(&mut self) {
        self.reveal = Some(Reveal::Row);
    }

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
pub(in crate::workspace) fn header_marker(pins: &Pins, title: &'static str) -> impl IntoElement {
    let pins = pins.clone();
    canvas(
        move |bounds, _, _| {
            let mut s = pins.borrow_mut();
            let Some(top) = s.top else { return };
            s.headers.push(PinHeader {
                title,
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

/// How far to scroll so that a row from `top` to `bottom` shows in a view of height `h`, all from
/// the view's top. It then sits in the upper third, clear of a pinned header. None: it shows.
fn row_scroll(top: f32, bottom: f32, h: f32) -> Option<f32> {
    // The height of the pinned header that can cover the row.
    const COVERED: f32 = 36.;
    (top < COVERED || bottom > h).then_some(top - h / 3.)
}

/// How far the content is scrolled when it is drawn, from the scroll area's `offset` (negative) and
/// how far it can go. A wheel can move the offset past the ends, and GPUI takes it back only while
/// it draws, after the pinned header is chosen.
fn drawn_scroll_y(offset: f32, max: f32) -> f32 {
    (-offset).clamp(0., max.max(0.))
}

impl Workspace {
    /// Fills a row's box and brings the row into view when [`PinState::show_row`] asked for it.
    pub(in crate::workspace) fn row_marker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.reveal_marker(Reveal::Row, cx)
    }

    /// The same for the title of a section in a card, and [`PinState::show_in_card`].
    pub(in crate::workspace) fn card_section_marker(
        &self,
        title: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.reveal_marker(Reveal::CardSection(title), cx)
    }

    fn reveal_marker(&self, what: Reveal, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pins = self.inspector_pins.clone();
        let scroll = self.tool_scroll().clone();
        let ws = cx.weak_entity();
        canvas(
            move |row, window, cx| {
                let mut s = pins.borrow_mut();
                if s.reveal != Some(what) {
                    return;
                }
                s.reveal = None;
                let view = scroll.bounds();
                let from_top = |y: Pixels| (y - view.top()).as_f32();
                let (top, bottom) = (from_top(row.top()), from_top(row.bottom()));
                if let Some(by) = row_scroll(top, bottom, view.size.height.as_f32()) {
                    let at = scroll.offset();
                    let y = (at.y - px(by)).clamp(-scroll.max_offset().y, px(0.));
                    scroll.set_offset(point(at.x, y));
                    window.defer(cx, move |_, cx| {
                        // The workspace is gone only when its window is.
                        let _ = ws.update(cx, |ws, cx| ws.notify_right(cx));
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn inspector_scroll_y(&self) -> f32 {
        let scroll = &self.inspector_scroll;
        drawn_scroll_y(scroll.offset().y.as_f32(), scroll.max_offset().y.as_f32())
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
                let target = match s.reveal {
                    Some(Reveal::Section(t)) => {
                        s.reveal = None;
                        Some(t)
                    }
                    // The element's own marker does it.
                    Some(Reveal::Row | Reveal::CardSection(_)) | None => None,
                };
                let (at, h) = (
                    -scroll.offset().y.as_f32(),
                    scroll.bounds().size.height.as_f32(),
                );
                let target = target.and_then(|t| {
                    let found = s.headers.iter().find(|h| h.title == t)?;
                    (!in_view(found.y, at, h)).then_some(found)
                });
                if let Some(h) = target {
                    scroll.set_offset(point(scroll.offset().x, px(-h.y)));
                }
                let now = s.current(-scroll.offset().y.as_f32()).map(|h| h.title);
                if target.is_some() || now != s.shown {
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
            None,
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

    /// Draws the inspector and the tools in cards again, not the other regions.
    pub(in crate::workspace) fn notify_right(&self, cx: &mut Context<Self>) {
        match &self.regions {
            Some(r) => r.notify_right(cx),
            None => cx.notify(),
        }
        self.notify_cards(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{PinHeader, drawn_scroll_y, in_view, pinned, row_scroll};

    fn h(y: f32) -> PinHeader {
        PinHeader {
            title: "S",
            y,
            h: 30.0,
        }
    }

    #[test]
    fn nothing_pins_at_the_top() {
        let hs = [h(0.0), h(200.0)];
        assert_eq!(pinned(&hs, 0.0), None);
        assert_eq!(pinned(&[], 50.0), None);
    }

    #[test]
    fn a_wheel_past_the_end_pins_nothing_that_still_shows() {
        let hs = [h(0.0), h(200.0)];
        // Nothing to scroll, however hard the wheel turns.
        assert_eq!(pinned(&hs, drawn_scroll_y(-600., 0.)), None);
        assert_eq!(drawn_scroll_y(600., 300.), 0.);
        assert_eq!(drawn_scroll_y(-40., 300.), 40.);
        assert_eq!(drawn_scroll_y(-900., 300.), 300.);
    }

    #[test]
    fn the_section_above_pins_once_its_header_is_gone() {
        let hs = [h(0.0), h(200.0), h(500.0)];
        assert_eq!(pinned(&hs, 6.0), None);
        assert_eq!(pinned(&hs, 29.0), None);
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
    fn a_section_that_shows_needs_no_scroll() {
        assert!(in_view(120.0, 100.0, 400.0));
        // Above the top, or so low that only its title would show.
        assert!(!in_view(90.0, 100.0, 400.0));
        assert!(!in_view(450.0, 100.0, 400.0));
    }

    #[test]
    fn a_found_row_comes_into_view_under_the_pinned_header() {
        assert_eq!(row_scroll(100., 128., 600.), None);
        assert_eq!(row_scroll(900., 928., 600.), Some(700.));
        // Above the view, or covered by the pinned header.
        assert_eq!(row_scroll(-100., -72., 600.), Some(-300.));
        assert_eq!(row_scroll(10., 38., 600.), Some(-190.));
    }

    #[test]
    fn content_before_the_first_header_pins_nothing() {
        let hs = [h(120.0)];
        assert_eq!(pinned(&hs, 60.0), None);
    }
}
