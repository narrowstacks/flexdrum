//! The search field and the list of Find a Tool. A view of its own: typing draws only this.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::super::testid::tid;
use super::index::{Entry, Goal, search};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::popover_surface;

const W: Pixels = px(520.);
const ROW_H: Pixels = px(28.);
/// The most rows that show without a scroll: all tools and panels fit.
const ROWS: usize = 13;

pub enum FinderEvent {
    Close,
    /// Go to this entry.
    Go(Goal),
}

pub struct Finder {
    input: Entity<InputState>,
    entries: Vec<Entry>,
    /// The entries that fit the search, the best first.
    hits: Vec<usize>,
    /// The marked row, which Enter opens.
    at: usize,
    scroll: UniformListScrollHandle,
    _typed: Subscription,
}

impl EventEmitter<FinderEvent> for Finder {}

/// The row that an arrow key marks: past an end it goes to the other end.
fn step(at: usize, down: bool, len: usize) -> usize {
    match len {
        0 => 0,
        _ if down => (at + 1) % len,
        _ => (at + len - 1) % len,
    }
}

impl Finder {
    /// With an empty search field that has the focus.
    pub fn new(entries: Vec<Entry>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t!("find-placeholder")));
        input.update(cx, |st, cx| st.focus(window, cx));
        let typed = cx.subscribe(&input, |this, input, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                this.hits = search(&this.entries, &input.read(cx).value());
                this.mark(0, cx);
            }
        });
        Finder {
            hits: search(&entries, ""),
            input,
            entries,
            at: 0,
            scroll: UniformListScrollHandle::new(),
            _typed: typed,
        }
    }

    fn mark(&mut self, at: usize, cx: &mut Context<Self>) {
        self.at = at;
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Opens a row, unless it does nothing now: its reason stays to read.
    fn open(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(&i) = self.hits.get(row) else {
            return;
        };
        if self.entries[i].why.is_some() {
            return self.mark(row, cx);
        }
        // The view goes away with this, and its list with it.
        let entry = self.entries.swap_remove(i);
        self.hits.clear();
        cx.emit(FinderEvent::Go(entry.goal));
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.modified() {
            return;
        }
        match k.key.as_str() {
            "escape" => cx.emit(FinderEvent::Close),
            "enter" => self.open(self.at, cx),
            "down" => self.mark(step(self.at, true, self.hits.len()), cx),
            "up" => self.mark(step(self.at, false, self.hits.len()), cx),
            // The list has no other stop, and a Tab would leave it open without the focus.
            "tab" => {}
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let e = &self.entries[self.hits[row]];
        let off = e.why.is_some();
        let marked = row == self.at;
        let lead = match &e.goal {
            Goal::Tool(t) | Goal::Section(t, _) => t.def().icon,
            Goal::Slider(..) => IconName::SlidersHorizontal,
            Goal::Panel(panel) => panel.icon(),
            Goal::Command(_) => IconName::ChevronRight,
        };
        let detail = e.why.as_ref().unwrap_or(&e.place);
        tid(
            format_args!("find-row-{row}"),
            div()
                .id(("find-row", row))
                .role(Role::ListBoxOption)
                .aria_label(format!("{}, {detail}", e.name))
                .aria_selected(marked)
                .h_flex()
                .h(ROW_H)
                .w_full()
                .gap_2()
                .px_2()
                .items_center()
                .rounded(px(6.))
                .when(marked, |d| d.bg(p.raised))
                .when(!marked, |d| d.hover(|s| s.bg(p.hover)))
                .when(off, |d| d.text_color(p.muted))
                .on_click(cx.listener(move |this, _, _, cx| this.open(row, cx)))
                .child(
                    icon(lead)
                        .xsmall()
                        .text_color(if off { p.muted } else { p.fg }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_role(TextRole::Body, cx)
                        .child(e.name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(detail.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(e.keys.join("  ")),
                ),
        )
        .into_any_element()
    }

    /// For the UI test harness: the search, the number of rows, and the marked row.
    pub fn state(&self, cx: &App) -> String {
        let marked = self.hits.get(self.at).map(|&i| &self.entries[i]);
        format!(
            "find: query={:?} rows={} marked={:?} in={:?} why={:?}\n",
            self.input.read(cx).value(),
            self.hits.len(),
            marked.map(|e| &e.name),
            marked.map(|e| &e.place),
            marked.and_then(|e| e.why.as_ref()),
        )
    }
}

impl Render for Finder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let n = self.hits.len();
        let list = match n {
            0 => div()
                .px_2()
                .py_2()
                .text_role(TextRole::Body, cx)
                .text_color(p.muted)
                .child(t!("find-no-match"))
                .into_any_element(),
            _ => uniform_list(
                "find-list",
                n,
                cx.processor(|this, rows: std::ops::Range<usize>, _, cx| {
                    rows.map(|r| this.row(r, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .h(ROW_H * n.min(ROWS) as f32)
            .into_any_element(),
        };
        popover_surface(cx)
            .id("finder")
            .occlude()
            .role(Role::Dialog)
            .aria_label(t!("action-find-tool"))
            .w(W)
            .v_flex()
            // The field would keep Escape and Enter to itself.
            .capture_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(FinderEvent::Close)))
            .child(
                div().p_2().border_b_1().border_color(p.border).child(tid(
                    "find-field",
                    Input::new(&self.input)
                        .small()
                        .prefix(icon(IconName::Search).xsmall()),
                )),
            )
            .child(
                div()
                    .id("find-results")
                    .role(Role::ListBox)
                    .p_1()
                    .child(list),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn the_arrow_keys_go_around() {
        assert_eq!(step(0, true, 3), 1);
        assert_eq!(step(2, true, 3), 0);
        assert_eq!(step(0, false, 3), 2);
        assert_eq!(step(0, true, 0), 0);
    }
}
