//! Find a Tool: one search over the tools, the sliders and the menu
//! commands. [`index`] says what is in it, [`view`] draws it, and here a result is opened. A new
//! kind of result is a variant of [`Goal`](index::Goal).

mod index;
mod view;

use std::time::Duration;

use flexdrum_imaging::knobs::{KnobId, Section, knob};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::help_panel::help_area;
use super::shortcut_editor::shown_keys;
use super::shortcuts::{is_action, with_hint};
use super::testid::tid;
use super::{Mode, Workspace};
use crate::icons::IconName;
use crate::t;
use crate::theme::icon;
use crate::widgets::{ButtonKind, ButtonSize, button, float};
pub(super) use index::levels_tab;
use index::{Entry, Goal, Picture};
use view::{Finder, FinderEvent};

/// How long the found slider stays marked.
const MARK: Duration = Duration::from_millis(1800);

/// From the top of the window: under the toolbar, with room for the menu row.
const TOP: Pixels = px(84.);

struct OpenFinder {
    finder: Entity<Finder>,
    /// The mode and the picture that the list is for.
    of: (Mode, Option<u64>),
    _events: Subscription,
}

#[derive(Default)]
pub(super) struct FindUi {
    open: Option<OpenFinder>,
    /// The slider that a search just found, and what ends the mark.
    marked: Option<(KnobId, Task<()>)>,
}

impl Workspace {
    fn find_entries(&self) -> Vec<Entry> {
        let setting = self.selected.map(|i| self.docs[i].setting());
        let picture = match &setting {
            _ if self.mode() != Mode::Edit => Picture::Unknown(self.engine),
            Some(s) => Picture::Open(s),
            None => Picture::None(self.engine),
        };
        let mut out = index::places(&picture);
        let binds = self.key_binds();
        self.each_command(|menu, name, action, state| {
            let id = action.name().trim_start_matches("flexdrum::");
            if is_action(id) && id != "FindTool" {
                out.push(Entry {
                    name: name.to_string(),
                    place: t!("find-in-menu", menu = menu),
                    words: String::new(),
                    keys: shown_keys(&binds, id),
                    why: state.disabled.then(|| t!("find-not-now")),
                    goal: Goal::Command(action.boxed_clone()),
                });
            }
        });
        out
    }

    /// Opens the search, or closes it when it is open.
    pub(super) fn toggle_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.open.is_some() {
            return self.close_find(window, cx);
        }
        // A sheet asks something first, and the holder editor hides the tools.
        if self.sheet.is_some() || self.editor.is_some() {
            return;
        }
        let entries = self.find_entries();
        let finder = cx.new(|cx| Finder::new(entries, window, cx));
        let events = cx.subscribe_in(&finder, window, |this, _, ev, window, cx| {
            this.close_find(window, cx);
            if let FinderEvent::Go(goal) = ev {
                this.go_to(goal, window, cx);
            }
        });
        self.find.open = Some(OpenFinder {
            finder,
            of: self.find_subject(),
            _events: events,
        });
        cx.notify();
    }

    fn find_subject(&self) -> (Mode, Option<u64>) {
        (self.mode(), self.selected.map(|i| self.docs[i].id))
    }

    /// Closes the search when a shortcut opened a sheet over it, or went to another mode or
    /// picture, which its list is not for. Each frame calls it.
    pub(super) fn settle_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.find.open else { return };
        if self.sheet.is_some() {
            self.find.open = None;
        } else if open.of != self.find_subject() {
            self.close_find(window, cx);
        }
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn go_to(&mut self, goal: &Goal, window: &mut Window, cx: &mut Context<Self>) {
        if let Goal::Command(action) = goal {
            return window.dispatch_action(action.boxed_clone(), cx);
        }
        self.set_mode(Mode::Edit, cx);
        self.close_survey(cx);
        match *goal {
            Goal::Tool(tool) => self.show_tool(tool, cx),
            Goal::Section(tool, section) => self.show_section(tool, section, cx),
            Goal::Slider(tool, id) => self.show_slider(tool, id, cx),
            Goal::Panel(panel) => self.set_side(Some(panel), cx),
            Goal::Command(_) => {}
        }
    }

    /// Opens a slider's tool, scrolls to the slider and marks it for a moment.
    fn show_slider(&mut self, tool: super::tools::Tool, id: KnobId, cx: &mut Context<Self>) {
        // The tool shows some sliders for one channel or hue at a time.
        if let Some(tab) = index::levels_tab(knob(id)) {
            self.tone.levels_channel = tab;
        }
        if let KnobId::ColorCorr(n) = id {
            self.tone.hue = usize::from(n) / 6;
        }
        match knob(id).section {
            Section::OutputLevels => self.collapsed.remove("OutputLevels"),
            Section::Conversion => self.collapsed.remove("Conversion"),
            _ => false,
        };
        self.show_tool(tool, cx);
        self.inspector_pins.borrow_mut().show_row();
        let end = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MARK).await;
            // The workspace is gone only when its window is.
            let _ = this.update(cx, |this, cx| {
                this.find.marked = None;
                this.notify_right(cx);
            });
        });
        self.find.marked = Some((id, end));
        cx.notify();
    }

    /// Whether a search just found this slider.
    pub(super) fn just_found(&self, id: KnobId) -> bool {
        self.find.marked.as_ref().is_some_and(|m| m.0 == id)
    }

    /// The toolbar's button.
    pub(super) fn find_button(&self, name: bool, cx: &mut Context<Self>) -> impl IntoElement {
        super::toolbar::control(
            "find-tool",
            help_area(
                "find-tool",
                button("find-tool", ButtonKind::Ghost, ButtonSize::Small, cx)
                    .icon(icon(IconName::Search))
                    .when(name, |b| b.label(t!("find-button")))
                    .tooltip(with_hint(&t!("find-button", "tooltip"), "FindTool", cx))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_find(window, cx))),
            ),
        )
    }

    /// The search over the window's content, at the top.
    pub(super) fn find_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let finder = self.find.open.as_ref()?.finder.clone();
        Some(float(
            div()
                .id("find-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .pt(TOP)
                .flex()
                .justify_center()
                .items_start()
                // A click beside the list only closes it, also one on the button that opened it.
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_find(window, cx)),
                )
                .child(tid(
                    "finder",
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(finder),
                )),
        ))
    }

    /// A line for the UI test harness's `state`.
    pub(super) fn find_state(&self, cx: &App) -> String {
        let open = self.find.open.as_ref();
        let found = self.find.marked.as_ref().map(|m| m.0);
        let list = open.map_or("find: closed\n".into(), |o| o.finder.read(cx).state(cx));
        format!("{list}found: {found:?}\n")
    }
}
