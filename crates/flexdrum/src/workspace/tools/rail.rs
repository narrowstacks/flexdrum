//! The rail at the inspector's edge in Edit: one entry for each tool, and one for Info.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::changed::changed;
use super::{TOOLS, Tool, WhyNot, why_not};
use crate::icons::IconName;
use crate::t;
use crate::widgets::{RailEntry, RailNext, RailPress, RailPrevious, rail, rail_entry, rail_step};
use crate::workspace::Workspace;
use crate::workspace::help_panel::help_id;
use crate::workspace::inspector::InspectorTab;
use crate::workspace::testid::tid;

/// What an entry of the rail shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Tool(Tool),
    Info,
}

const LEN: usize = TOOLS.len() + 1;

fn entry(n: usize) -> Entry {
    TOOLS.get(n).map_or(Entry::Info, |d| Entry::Tool(d.tool))
}

/// Whether a line above entry `n` starts a new group.
fn starts_group(n: usize) -> bool {
    n > 0 && TOOLS.get(n).map(|d| d.group) != Some(TOOLS[n - 1].group)
}

/// What the rail says of a tool: its name for a screen reader, and its tooltip.
fn words(title: &str, why: Option<WhyNot>, changed: bool) -> (String, String) {
    let name = if changed {
        t!("rail-changed-name", tool = title)
    } else {
        title.to_string()
    };
    let mut tip = title.to_string();
    for line in changed
        .then(|| t!("rail-changed-tip"))
        .into_iter()
        .chain(why.map(WhyNot::text))
    {
        tip = format!("{tip}\n{line}");
    }
    (name, tip)
}

/// The entries' focus and the rail's scroll.
pub(super) struct RailUi {
    focus: [FocusHandle; LEN],
    /// The entry that Tab goes to: the last one that had the focus.
    at: usize,
    scroll: ScrollHandle,
}

impl RailUi {
    pub fn new(cx: &mut Context<Workspace>) -> Self {
        RailUi {
            focus: std::array::from_fn(|n| cx.focus_handle().tab_stop(n == 0)),
            at: 0,
            scroll: ScrollHandle::new(),
        }
    }
}

impl Workspace {
    /// A click on an entry: it opens what is closed, and closes what is open, also a kept tool.
    fn press_rail(&mut self, entry: Entry, cx: &mut Context<Self>) {
        match entry {
            Entry::Tool(t) if self.tool_open(t) => {
                self.settings.open_tools.close(t);
                self.save_settings(cx);
            }
            Entry::Tool(t) => self.show_tool(t, cx),
            Entry::Info if self.info_open() => self.set_inspector_tab(InspectorTab::Develop, cx),
            Entry::Info => {
                self.set_inspector_tab(InspectorTab::Info, cx);
            }
        }
    }

    fn info_open(&self) -> bool {
        self.settings.inspector_tab == InspectorTab::Info
    }

    /// Whether the entry `rail-<id>` is on, for the UI test harness.
    pub fn rail_entry_open(&self, id: &str) -> Option<bool> {
        if id == "info" {
            return Some(self.info_open());
        }
        let d = TOOLS.iter().find(|d| d.tool.id() == id)?;
        Some(self.tool_open(d.tool))
    }

    fn step_rail(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ui = &mut self.tools_ui.rail;
        let to = rail_step(ui.at, LEN, down);
        // Tab goes to one entry of the rail only.
        ui.focus[ui.at] = ui.focus[ui.at].clone().tab_stop(false);
        ui.focus[to] = ui.focus[to].clone().tab_stop(true);
        ui.at = to;
        window.focus(&ui.focus[to], cx);
        ui.scroll.scroll_to_item(to);
        self.notify_right(cx);
    }

    pub(in crate::workspace) fn tools_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = &self.tools_ui.rail;
        let doc = self.selected.map(|i| &self.docs[i]);
        let setting = doc.map(|d| d.setting());
        let entries = (0..LEN).map(|n| {
            let entry = entry(n);
            let (id, icon, label, title, why, dot, on) = match entry {
                Entry::Tool(t) => (
                    t.id(),
                    t.def().icon,
                    t.word(),
                    t.title(),
                    why_not(t, setting.as_ref()),
                    (doc.zip(setting.as_ref())).is_some_and(|(d, s)| changed(t, s, d.start())),
                    self.tool_open(t),
                ),
                Entry::Info => (
                    "info".into(),
                    IconName::Info,
                    t!("rail-info"),
                    t!("rail-info", "tooltip"),
                    None,
                    false,
                    self.info_open(),
                ),
            };
            let (name, tooltip) = words(&title, why, dot);
            let e = RailEntry {
                id: format!("rail-{id}").into(),
                icon,
                label,
                name,
                tooltip,
                on,
                dot,
                // Film stays in use without a picture, for the next preview, but looks like the
                // others: there is nothing to edit.
                dim: why.is_some() || (doc.is_none() && entry != Entry::Info),
                line: starts_group(n),
                focus: ui.focus[n].clone(),
            };
            let click = cx.listener(move |this, e: &ClickEvent, window, cx| {
                this.clicked_elsewhere(e, window, cx);
                this.press_rail(entry, cx)
            });
            rail_entry(e, click, cx)
        });
        let entries: Vec<_> = entries.collect();
        let rail = rail("tools-rail", &ui.scroll, cx)
            .aria_label(t!("rail-name"))
            .children(entries)
            .on_action(
                cx.listener(|this, _: &RailPrevious, window, cx| this.step_rail(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &RailNext, window, cx| this.step_rail(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &RailPress, _, cx| {
                this.press_rail(entry(this.tools_ui.rail.at), cx)
            }));
        // The Sets button is no entry of the rail: the rail's keys do not reach it, and it stays
        // in view when the rail scrolls.
        let rail = tid("tools-rail", help_id("tools-rail", rail))
            .h_auto()
            .flex_1()
            .min_h_0();
        div()
            .v_flex()
            .h_full()
            .flex_shrink_0()
            .child(rail)
            .child(self.sets_button(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, LEN, Tool, WhyNot, entry, starts_group, words};

    #[test]
    fn the_rail_has_every_tool_and_then_info() {
        assert_eq!(entry(0), Entry::Tool(Tool::Film));
        assert_eq!(entry(LEN - 2), Entry::Tool(Tool::Dust));
        assert_eq!(entry(LEN - 1), Entry::Info);
    }

    #[test]
    fn a_line_starts_each_group() {
        let lines: Vec<_> = (0..LEN).filter(|&n| starts_group(n)).map(entry).collect();
        assert_eq!(
            lines,
            [
                Entry::Tool(Tool::Levels),
                Entry::Tool(Tool::Color),
                Entry::Tool(Tool::Noise),
                Entry::Info
            ]
        );
    }

    #[test]
    fn the_words_say_what_the_look_says() {
        let (name, tip) = words("Curves", None, false);
        assert_eq!((name.as_str(), tip.as_str()), ("Curves", "Curves"));
        let (name, tip) = words("Levels", Some(WhyNot::Flat), true);
        assert_ne!(name, "Levels");
        assert_eq!(tip.lines().count(), 3);
    }
}
