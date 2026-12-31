//! Tools in cards over the picture. A card is the tool as the inspector shows it: its title moves
//! the card, and a click on the title folds it. The cards are one cached region, so a pan of the
//! picture under them does not draw them again.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::super::testid::tid;
use super::super::{Mode, Workspace};
use super::Tool;
use super::place::{Place, ToolCard, fit};
use crate::widgets::{Follow, follow_pointer, over_picture, popover_surface};

/// The width of a card. The inspector's width does not change it.
pub(super) const CARD_W: Pixels = px(300.);
/// The pointer must move this far before a press on a title moves the card.
const START: f32 = 3.;

/// A press on a card's title.
pub(super) struct CardDrag {
    tool: Tool,
    from: Point<Pixels>,
    /// From the card's corner to the pointer.
    grab: (f32, f32),
    moving: bool,
}

impl Workspace {
    /// The cards show in Edit, over the picture. Hide Panels hides them too.
    pub(in crate::workspace) fn cards_show(&self) -> bool {
        self.mode() == Mode::Edit
            && self.editor.is_none()
            && self.settings.show_cards
            && !self.settings.open_tools.cards.is_empty()
    }

    /// The part of the viewer that the cards have.
    fn card_area(&self) -> (f32, f32) {
        let s = self.tools_ui.area.get().size;
        ((s.width - self.side_reach()).into(), s.height.into())
    }

    fn card_at(&self, c: &ToolCard) -> (f32, f32) {
        fit((c.x, c.y), CARD_W.into(), self.card_area())
    }

    pub(super) fn pop_tool_out(&mut self, tool: Tool, cx: &mut Context<Self>) {
        // No card shows yet, so the area is not known: the viewer fills it.
        let w = f32::from(self.viewer_bounds.get().size.width - self.side_reach());
        self.settings.open_tools.pop_out(tool, CARD_W.into(), w);
        self.show_tool(tool, cx);
    }

    /// Puts a card's tool back in the inspector and shows it there.
    pub(super) fn put_card_back(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.settings.open_tools.put_back(tool);
        self.show_tool(tool, cx);
    }

    pub(super) fn press_card(&mut self, tool: Tool, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.tools_ui.moved = false;
        let Some(c) = self.settings.open_tools.card(tool) else {
            return;
        };
        let (x, y) = self.card_at(&c);
        self.settings.open_tools.raise(tool);
        self.tools_ui.drag = Some(CardDrag {
            tool,
            from: at,
            grab: (f32::from(at.x) - x, f32::from(at.y) - y),
            moving: false,
        });
        self.notify_cards(cx);
    }

    fn follow_card(&mut self, what: Follow, cx: &mut Context<Self>) {
        let area = self.card_area();
        let Some(d) = &mut self.tools_ui.drag else {
            return;
        };
        match what {
            Follow::Move(p) => {
                let by = p - d.from;
                d.moving |= f32::from(by.x).hypot(f32::from(by.y)) > START;
                if d.moving {
                    let to = (f32::from(p.x) - d.grab.0, f32::from(p.y) - d.grab.1);
                    let to = fit(to, CARD_W.into(), area);
                    self.settings.open_tools.move_card(d.tool, to);
                    self.notify_cards(cx);
                }
            }
            Follow::Release => {
                self.tools_ui.moved = d.moving;
                self.tools_ui.drag = None;
                self.save_settings(cx);
            }
        }
    }

    /// Draws the cards again, not the other regions.
    pub(in crate::workspace) fn notify_cards(&self, cx: &mut Context<Self>) {
        match &self.regions {
            Some(r) if self.cards_show() => r.notify_cards(cx),
            _ => {}
        }
    }

    /// The layer over the picture that holds the cards. It takes no clicks outside them.
    pub(in crate::workspace) fn tool_cards(&self, cx: &mut Context<Self>) -> Div {
        let cell = self.tools_ui.area.clone();
        let ws = cx.weak_entity();
        // A card that a smaller window pushed is placed from the area of the last draw.
        let area = canvas(
            move |b, window, cx| {
                if cell.replace(b).size != b.size {
                    let ws = ws.clone();
                    window.defer(cx, move |_, cx| {
                        ws.update(cx, |ws, cx| ws.notify_cards(cx)).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let mut layer = div().relative().size_full().child(area);
        for c in &self.settings.open_tools.cards {
            debug_assert_eq!(self.settings.open_tools.place(c.tool), Place::Card);
            let (x, y) = self.card_at(c);
            let id = format!("tool-card-{}", c.tool.id());
            self.section_above.set(false);
            self.tools_ui.in_card.set(Some(c.tool));
            let body = div()
                .id(SharedString::from(format!("{id}-body")))
                .v_flex()
                .max_h_full()
                .px_3()
                .pb_3()
                .overflow_y_scroll()
                .track_scroll(self.card_scroll(c.tool));
            let card = popover_surface(cx).id(SharedString::from(id.clone()));
            let card = over_picture(card, &self.focus)
                .w(CARD_W)
                .max_h_full()
                .v_flex()
                .child(self.tool_body(c.tool, body, cx));
            // The place reaches to the area's lower edge: a longer tool scrolls in its card.
            let place = div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .bottom(px(12.))
                .child(tid(id, card));
            layer = layer.child(place);
        }
        self.tools_ui.in_card.set(None);
        if self.tools_ui.drag.is_some() {
            let ws = cx.weak_entity();
            layer = layer.child(follow_pointer(move |what, _, _, cx| {
                // The workspace is gone only when its window is.
                let _ = ws.update(cx, |this, cx| this.follow_card(what, cx));
            }));
        }
        layer
    }
}
