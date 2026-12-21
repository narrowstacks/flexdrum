//! Help: the topic list by section with a search field, the topic text from `help.rs`, Back and
//! Forward through the topics seen, F1 for the part of the window under the pointer, and links to
//! other topics, to the website and to the docs. Help shows docked beside the inspector (one
//! column: a toolbar, the search field, then the list, the matches or a topic) or in a window of
//! its own (`help_window.rs`: the list in a sidebar, the topic beside it).
//!
//! Help ids are the UI test ids (`tid`): a topic lists the ids it describes in its header, and
//! [`help_id`] marks an element so F1 over it finds that topic.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::help_window::{self, HelpWindow};
use super::testid::tid;
use crate::help::{self, Block, Inline, Target, Topic};
use crate::icons::IconName;
use crate::theme::{self, TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, SelectionExt, button, card, tool_button};

pub(super) const HELP_W: Pixels = px(300.);
/// Width of the help window's topic list.
pub(super) const SIDEBAR_W: Pixels = px(232.);
/// The widest the help window lets a topic's text grow, so lines stay easy to read.
const PAGE_MAX_W: Pixels = px(640.);

actions!(help_nav, [HelpBack, HelpForward, FindInHelp]);

/// The keys of Back, Forward and Find in help on macOS (`mac`) or on Windows and Linux. The
/// generated shortcuts topic lists them too.
pub(super) fn help_nav_keys(mac: bool) -> (&'static str, &'static str, &'static str) {
    if mac {
        ("cmd-[", "cmd-]", "cmd-f")
    } else {
        ("alt-left", "alt-right", "ctrl-f")
    }
}

/// Back, Forward and Find in help (the docked panel while a part of it has focus, and the help
/// window). The actions live outside the `flexdrum` namespace, so the shortcut editor neither
/// lists nor replaces them.
pub(super) fn bind_help_keys(cx: &mut App) {
    let (back, forward, find) = help_nav_keys(crate::platform::MAC);
    cx.set_global(crate::widgets::info::HelpOpener(|id, window, cx| {
        if let Some(ws) = super::main_window::workspace(cx) {
            ws.update(cx, |w, cx| w.show_help_topic(id, window, cx));
        }
    }));
    cx.bind_keys([
        KeyBinding::new(back, HelpBack, Some("Help && !Input")),
        KeyBinding::new(forward, HelpForward, Some("Help && !Input")),
        KeyBinding::new(find, FindInHelp, Some("Help")),
    ]);
}

/// A place in help: a topic (none: the topic list) and how far down it was scrolled.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Visit {
    topic: Option<&'static str>,
    /// The scroll offset (0 or less, as GPUI keeps it).
    scroll: f32,
}

/// The places seen before and after the shown one, as a browser keeps them.
#[derive(Default)]
struct History {
    back: Vec<Visit>,
    forward: Vec<Visit>,
}

impl History {
    /// The most places Back remembers.
    const MAX: usize = 100;

    /// Leaving `here` for a new place: Back returns to it, and the Forward places are lost.
    fn go(&mut self, here: Visit) {
        if self.back.len() == Self::MAX {
            self.back.remove(0);
        }
        self.back.push(here);
        self.forward.clear();
    }

    /// The place before `here`, if any; Forward then returns to `here`.
    fn back(&mut self, here: Visit) -> Option<Visit> {
        let to = self.back.pop()?;
        self.forward.push(here);
        Some(to)
    }

    /// The place after `here`, if any; Back then returns to `here`.
    fn forward(&mut self, here: Visit) -> Option<Visit> {
        let to = self.forward.pop()?;
        self.back.push(here);
        Some(to)
    }
}

/// Help: whether it is open, the topic it shows (none: the topic list), the search and the
/// history.
#[derive(Default)]
pub(super) struct HelpState {
    open: bool,
    topic: Option<&'static str>,
    search: Option<Entity<InputState>>,
    query: String,
    /// The topics that match `query`, found when the query changes.
    hits: Vec<&'static str>,
    history: History,
    /// The topic text's scroll, set back to the top (or to where it was, for Back and Forward)
    /// when the topic changes.
    scroll: ScrollHandle,
    /// The help window, while it is open (`Settings::help_window`).
    window: Option<(AnyWindowHandle, WeakEntity<HelpWindow>)>,
}

/// The tagged elements under the pointer, outermost first.
#[derive(Default)]
struct Hovered(Vec<&'static str>);

impl Global for Hovered {}

/// Marks an element as the place help id `id` (a `tid` id) describes: F1 over it opens its topic.
pub(super) fn help_id<E: StatefulInteractiveElement>(id: &'static str, element: E) -> E {
    element.on_hover(move |over, _, cx| {
        let hovered = cx.default_global::<Hovered>();
        hovered.0.retain(|h| *h != id);
        if *over {
            hovered.0.push(id);
        }
    })
}

/// Puts `child` in an area that F1 knows as help id `id`, for controls that cannot take
/// [`help_id`] themselves (buttons, tabs).
pub(super) fn help_area(id: &'static str, child: impl IntoElement) -> Stateful<Div> {
    help_id(
        id,
        div()
            .id(SharedString::from(format!("help-area-{id}")))
            .child(child),
    )
}

/// The topic for the innermost tagged element under the pointer.
fn hovered_topic(cx: &App) -> Option<&'static Topic> {
    cx.try_global::<Hovered>()?
        .0
        .iter()
        .rev()
        .find_map(|id| help::for_element(id))
}

/// A help picture, decoded once, with its width over its height: it fills the text column at
/// any width.
struct Picture {
    image: Arc<Image>,
    ratio: f32,
}

fn picture(src: &str) -> Option<Arc<Picture>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Picture>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(p) = cache.lock().ok()?.get(src) {
        return Some(p.clone());
    }
    let bytes = help::image(src)?;
    let format = if src.ends_with(".png") {
        ImageFormat::Png
    } else {
        ImageFormat::Webp
    };
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    let pic = Arc::new(Picture {
        image: Arc::new(Image::from_bytes(format, bytes.to_vec())),
        ratio: w as f32 / h.max(1) as f32,
    });
    cache.lock().ok()?.insert(src.to_string(), pic.clone());
    Some(pic)
}

impl HelpState {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

/// Where help draws: the docked panel (one narrow column) or the help window.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Docked,
    Window,
}

impl Workspace {
    /// F1 and Help > Flexdrum Help: open help for what the pointer is over, or close it when it
    /// already shows that.
    pub(super) fn toggle_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = hovered_topic(cx).map(|t| t.id);
        let h = &self.help;
        let close = h.open && (target.is_none() || target == h.topic);
        if !close {
            match target {
                Some(id) => self.go_to_topic(Some(id), cx),
                None if self.help.topic.is_none() => self.help.topic = Some(help::HOME),
                None => {}
            }
        }
        if self.settings.help_window {
            match (close, self.help.window.clone()) {
                (true, Some((handle, _))) => {
                    self.help_window_closed(cx);
                    help_window::close(handle, cx);
                }
                (_, Some((handle, _))) => {
                    help_window::activate(handle, cx);
                    self.help_changed(cx);
                }
                (_, None) => self.open_help_window(cx),
            }
            return;
        }
        self.ensure_help_search(window, cx);
        let h = &mut self.help;
        if close {
            h.open = false;
            // The search field leaves with the panel: give the keys back to the window.
            window.focus(&self.focus, cx);
        } else {
            h.open = true;
        }
        self.remember_help_open(cx);
        cx.notify();
    }

    /// Closes docked Help (History opens in a narrow window).
    pub(super) fn close_docked_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.help.open = false;
        window.focus(&self.focus, cx);
        self.remember_help_open(cx);
    }

    /// Opens help at topic `id` (an info card's "More in Help"), docked or in its window.
    pub(super) fn show_help_topic(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_topic(Some(id), cx);
        if self.settings.help_window {
            match self.help.window.clone() {
                Some((handle, _)) => help_window::activate(handle, cx),
                None => self.open_help_window(cx),
            }
        } else {
            self.ensure_help_search(window, cx);
            self.help.open = true;
            self.remember_help_open(cx);
            cx.notify();
        }
    }

    fn open_help_window(&mut self, cx: &mut Context<Self>) {
        self.help.open = true;
        self.remember_help_open(cx);
        help_window::open(cx.entity(), cx);
        cx.notify();
    }

    /// Opens or closes docked help (Tab hides and shows the panels). Help in its own window
    /// stays as it is.
    pub(super) fn set_docked_help(
        &mut self,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.help_window || self.help.open == open {
            return;
        }
        if open {
            if self.help.topic.is_none() {
                self.help.topic = Some(help::HOME);
            }
            self.ensure_help_search(window, cx);
        } else {
            // The search field leaves with the panel: give the keys back to the window.
            window.focus(&self.focus, cx);
        }
        self.help.open = open;
        self.remember_help_open(cx);
    }

    /// Keeps whether help is open, so it opens again at the next start.
    fn remember_help_open(&mut self, cx: &mut Context<Self>) {
        if self.settings.help_open != self.help.open {
            self.settings.help_open = self.help.open;
            self.save_settings(cx);
        }
    }

    /// At start: opens help again (at its first topic) if it was open when the app closed.
    pub(super) fn restore_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings.help_open {
            return;
        }
        self.help.topic = Some(help::HOME);
        if self.settings.help_window {
            // The workspace is not ready to own a window until it is made.
            cx.defer_in(window, |this, _, cx| this.open_help_window(cx));
        } else {
            self.ensure_help_search(window, cx);
            self.help.open = true;
        }
    }

    /// The help window is open: note it, so F1 and the menu can reach it.
    pub(super) fn help_window_opened(
        &mut self,
        handle: AnyWindowHandle,
        view: WeakEntity<HelpWindow>,
        cx: &mut Context<Self>,
    ) {
        self.help.window = Some((handle, view));
        cx.notify();
    }

    /// The help window closed (its close button, F1 in it, or F1 here).
    pub(super) fn help_window_closed(&mut self, cx: &mut Context<Self>) {
        self.help.window = None;
        self.help.open = false;
        self.remember_help_open(cx);
        cx.notify();
    }

    /// Moves help into its own window, and keeps that choice for next time.
    fn pop_out_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.help_window = true;
        self.save_settings(cx);
        window.focus(&self.focus, cx);
        self.open_help_window(cx);
    }

    /// Puts help back beside the inspector, and keeps that choice for next time.
    pub(super) fn dock_help(&mut self, cx: &mut Context<Self>) {
        self.settings.help_window = false;
        self.save_settings(cx);
        if let Some((handle, _)) = self.help.window.take() {
            help_window::close(handle, cx);
        }
        self.help.open = true;
        self.remember_help_open(cx);
        if let Some(main) = super::main_window::window(cx) {
            help_window::activate(main, cx);
        }
        cx.notify();
    }

    /// Redraws what shows help: the docked panel, or the help window.
    fn help_changed(&mut self, cx: &mut Context<Self>) {
        match self.help.window.as_ref().and_then(|(_, v)| v.upgrade()) {
            Some(view) => view.update(cx, |_, cx| cx.notify()),
            None => cx.notify(),
        }
    }

    /// A change in a help search field: a new query, or Enter, which opens the first match.
    /// `window` is the window of that field.
    pub(super) fn help_search(
        &mut self,
        query: String,
        enter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if enter {
            if let Some(id) = self.help.hits.first().copied() {
                self.pick_topic(id, window, cx);
            }
        } else if query != self.help.query {
            self.help.hits = help::search(&query).iter().map(|t| t.id).collect();
            self.help.query = query;
            self.help_changed(cx);
        }
    }

    /// Creates the docked panel's search field the first time help opens.
    fn ensure_help_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.help.search.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::t!("help-search-placeholder"))
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, i, ev: &InputEvent, window, cx| {
                let enter = match ev {
                    InputEvent::Change => false,
                    InputEvent::PressEnter { .. } => true,
                    _ => return,
                };
                let query = i.read(cx).value().to_string();
                this.help_search(query, enter, window, cx);
            },
        );
        self._subscriptions.push(sub);
        self.help.search = Some(input);
    }

    /// Where help is now, for the history.
    fn help_here(&self) -> Visit {
        Visit {
            topic: self.help.topic,
            scroll: self.help.scroll.offset().y.into(),
        }
    }

    /// Shows the place `to`, scrolled as it says.
    fn arrive(&mut self, to: Visit, cx: &mut Context<Self>) {
        self.help.topic = to.topic;
        self.help.scroll.set_offset(point(px(0.), px(to.scroll)));
        self.help_changed(cx);
    }

    /// Shows topic `id` (none: the topic list) from its top; Back returns to where help was.
    fn go_to_topic(&mut self, id: Option<&'static str>, cx: &mut Context<Self>) {
        if id == self.help.topic {
            return;
        }
        let here = self.help_here();
        self.help.history.go(here);
        self.arrive(
            Visit {
                topic: id,
                scroll: 0.,
            },
            cx,
        );
    }

    /// A topic picked from the list or the search matches. The docked panel shows the topic
    /// in place of the matches, so its search field empties; the help window keeps its matches
    /// in the sidebar.
    fn pick_topic(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_topic(Some(id), cx);
        if self.help.window.is_none()
            && !self.help.query.is_empty()
            && let Some(input) = self.help.search.clone()
        {
            input.update(cx, |s, cx| s.set_value("", window, cx));
            self.help.query.clear();
            self.help.hits.clear();
            self.help_changed(cx);
        }
    }

    pub(super) fn help_back(&mut self, cx: &mut Context<Self>) {
        let here = self.help_here();
        if let Some(to) = self.help.history.back(here) {
            self.arrive(to, cx);
        }
    }

    pub(super) fn help_forward(&mut self, cx: &mut Context<Self>) {
        let here = self.help_here();
        if let Some(to) = self.help.history.forward(here) {
            self.arrive(to, cx);
        }
    }

    fn follow(&mut self, target: &Target, cx: &mut Context<Self>) {
        match target {
            Target::Topic(id) => match help::topic(id) {
                Some(t) if t.web_only => cx.open_url(&t.web_url()),
                Some(t) => self.go_to_topic(Some(t.id), cx),
                None => {}
            },
            Target::Url(url) => cx.open_url(url),
        }
    }

    /// Help shows docked beside the inspector (open, and not in its own window).
    pub(super) fn help_docked(&self) -> bool {
        self.help.open && !self.settings.help_window
    }

    /// The docked help panel, when help is open and not in its own window.
    pub(super) fn help_column(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.help_docked() {
            return None;
        }
        let p = palette(cx);
        let panel = self.docked_help(cx).into_any_element();
        Some(
            tid(
                "help-panel",
                card(panel, &p).w(HELP_W).flex_shrink_0().h_full(),
            )
            .into_any_element(),
        )
    }

    /// Back and Forward, each greyed out when there is no place to go.
    pub(super) fn help_nav_buttons(&self, cx: &mut Context<Self>) -> Div {
        let (back, forward) = if crate::platform::MAC {
            ("\u{2318}[", "\u{2318}]")
        } else {
            ("Alt+\u{2190}", "Alt+\u{2192}")
        };
        div()
            .h_flex()
            .gap_0p5()
            .child(tid(
                "help-back",
                tool_button(
                    "help-back",
                    IconName::ArrowLeft,
                    format!("{} ({back})", crate::t!("help-back")),
                )
                .disabled(self.help.history.back.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.help_back(cx))),
            ))
            .child(tid(
                "help-forward",
                tool_button(
                    "help-forward",
                    IconName::ArrowRight,
                    format!("{} ({forward})", crate::t!("help-forward")),
                )
                .disabled(self.help.history.forward.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.help_forward(cx))),
            ))
    }

    /// The keys and mouse buttons that move through help, on the element that holds it.
    pub(super) fn help_keys<E: InteractiveElement>(&self, element: E, cx: &mut Context<Self>) -> E {
        element
            .key_context("Help")
            .on_action(cx.listener(|this, _: &HelpBack, _, cx| this.help_back(cx)))
            .on_action(cx.listener(|this, _: &HelpForward, _, cx| this.help_forward(cx)))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.help_back(cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| this.help_forward(cx)),
            )
    }

    /// The docked panel: a toolbar (Back, Forward, the topic list, pop out, close), the search
    /// field, then the matches, the topic list or the topic.
    fn docked_help(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let toolbar = div()
            .h_flex()
            .gap_0p5()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(p.border)
            .child(self.help_nav_buttons(cx))
            .child(tid(
                "help-topics",
                tool_button("help-topics", IconName::BookOpen, crate::t!("help-topics"))
                    .disabled(self.help.topic.is_none() && self.help.query.trim().is_empty())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(input) = this.help.search.clone() {
                            input.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        this.go_to_topic(None, cx);
                    })),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .children(self.docked_title(cx)),
            )
            .child(tid(
                "help-pop-out",
                tool_button(
                    "help-pop-out",
                    IconName::SquareArrowOutUpRight,
                    crate::t!("help-pop-out"),
                )
                .on_click(cx.listener(|this, _, window, cx| this.pop_out_help(window, cx))),
            ))
            .child(tid(
                "help-close",
                tool_button("help-close", IconName::X, crate::t!("help-close"))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_help(window, cx))),
            ));
        let search = self.help.search.as_ref().map(|input| {
            div()
                .px_2p5()
                .py_2()
                .border_b_1()
                .border_color(p.border)
                .child(tid(
                    "help-search",
                    Input::new(input).small().cleanable(true),
                ))
        });
        let topic = self.help.topic.and_then(help::topic);
        let body = if !self.help.query.trim().is_empty() {
            self.search_hits(cx)
        } else {
            match topic {
                Some(t) => self.topic_page(t, Place::Docked, cx),
                None => self.topic_rows(cx).p_2(),
            }
        };
        self.help_keys(div().id("help-docked"), cx)
            .v_flex()
            .size_full()
            .child(toolbar)
            .children(search)
            .child(
                div()
                    .id("help-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.help.scroll)
                    .child(body),
            )
    }

    /// The docked toolbar's title: the shown topic, or "Help topics" on the list. None while a
    /// search shows its matches.
    fn docked_title(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.help.query.trim().is_empty() {
            return None;
        }
        let p = palette(cx);
        let title = match self.help.topic.and_then(help::topic) {
            Some(t) => SharedString::from(t.title),
            None => crate::t!("help-topics").into(),
        };
        Some(
            tid(
                "help-title",
                div()
                    .text_role(TextRole::Label, cx)
                    .font_semibold()
                    .text_color(p.fg)
                    .text_ellipsis()
                    .line_clamp(2)
                    .child(title),
            )
            .into_any_element(),
        )
    }

    /// The help window's sidebar: the search field, then the matches or every topic by
    /// section, with the shown topic marked.
    pub(super) fn help_sidebar(&self, search: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let list = if self.help.query.trim().is_empty() {
            self.topic_rows(cx)
        } else {
            self.search_hits(cx)
        };
        div()
            .v_flex()
            .w(SIDEBAR_W)
            .flex_shrink_0()
            .h_full()
            .bg(p.app)
            .border_r_1()
            .border_color(p.border)
            .child(div().p_2().child(tid(
                "help-search",
                Input::new(search).small().cleanable(true),
            )))
            .child(
                div()
                    .id("help-nav")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_2()
                    .child(list),
            )
    }

    /// The help window's topic, centered at a width that reads well. With no topic chosen it
    /// shows the first topic: the list is always in the sidebar.
    pub(super) fn help_window_page(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self
            .help
            .topic
            .and_then(help::topic)
            .or_else(|| help::topic(help::HOME));
        div()
            .id("help-body")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.help.scroll)
            .child(
                div().w_full().h_flex().justify_center().child(
                    div()
                        .w_full()
                        .max_w(PAGE_MAX_W)
                        .px_6()
                        .py_5()
                        .when_some(t, |d, t| d.child(self.topic_page(t, Place::Window, cx))),
                ),
            )
    }

    /// Every topic shown on this system, by section, as rows; the shown topic is marked.
    fn topic_rows(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let shown = self
            .help
            .topic
            .or(self.help.window.as_ref().map(|_| help::HOME));
        let mut list = div().v_flex().gap_0p5();
        for s in help::sections() {
            let mut topics = help::section_topics(s.id).peekable();
            if topics.peek().is_none() {
                continue;
            }
            list = list.child(
                div()
                    .px_2()
                    .pt_2()
                    .pb_0p5()
                    .text_role(TextRole::Caption, cx)
                    .font_semibold()
                    .text_color(p.muted)
                    .child(s.title.to_uppercase()),
            );
            for t in topics {
                list = list.child(self.topic_row(t, shown == Some(t.id), false, cx));
            }
        }
        list
    }

    /// The topics that match the search, each with its section and description.
    fn search_hits(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        if self.help.hits.is_empty() {
            return div().p_3().child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(crate::t!("help-search-none")),
            );
        }
        let docked = self.help.window.is_none();
        let mut list = div().v_flex().gap_0p5().when(docked, |d| d.p_2());
        for (i, id) in self.help.hits.iter().enumerate() {
            if let Some(t) = help::topic(id) {
                // Enter opens the first match: mark it while the panel shows matches only.
                let marked = if docked {
                    i == 0
                } else {
                    self.help.topic == Some(t.id)
                };
                list = list.child(self.topic_row(t, marked, true, cx));
            }
        }
        list
    }

    /// One topic in a list: its title, and with `detail` its section and description.
    fn topic_row(
        &self,
        t: &'static Topic,
        selected: bool,
        detail: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let key = format!("help-topic-{}", t.id);
        let id = t.id;
        let about = detail.then(|| {
            let section = help::sections()
                .iter()
                .find(|s| s.id == t.section)
                .map_or("", |s| s.title);
            if t.description.is_empty() {
                section.to_string()
            } else {
                format!("{section}. {}", t.description)
            }
        });
        tid(
            key.clone(),
            div()
                .id(SharedString::from(key))
                .v_flex()
                .px_2()
                .py_1()
                .rounded(px(6.))
                .text_role(TextRole::Body, cx)
                .text_color(p.fg)
                .selected_row(selected, cx)
                .when(!selected, |d| d.cursor_pointer().hover(|d| d.bg(p.hover)))
                .child(t.title)
                .when_some(about, |d, about| {
                    d.child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(about),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| this.pick_topic(id, window, cx))),
        )
        .into_any_element()
    }

    /// A topic: its section and title, its blocks, then a footer with its link to the website.
    fn topic_page(&self, t: &'static Topic, place: Place, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let section = help::sections().iter().find(|s| s.id == t.section);
        let title_role = match place {
            Place::Docked => TextRole::Header,
            Place::Window => TextRole::Title,
        };
        let mut page = div()
            .v_flex()
            .gap_2()
            .when(place == Place::Docked, |d| d.p_3())
            .children(section.map(|s| {
                div()
                    .text_role(TextRole::Caption, cx)
                    .font_semibold()
                    .text_color(p.muted)
                    .child(s.title.to_uppercase())
            }))
            // Docked, the toolbar shows the title, so it stays in view (issue 743).
            .when(place == Place::Window, |d| {
                d.child(tid(
                    "help-title",
                    div()
                        .pb_1()
                        .text_role(title_role, cx)
                        .font_semibold()
                        .text_color(p.fg)
                        .child(t.title),
                ))
            });
        for (n, block) in t.blocks().iter().enumerate() {
            page = page.child(self.help_block(n, block, cx));
        }
        let url = t.web_url();
        page.child(
            div()
                .mt_3()
                .pt_3()
                .border_t_1()
                .border_color(p.border)
                .gap_2()
                // The docked panel is too narrow for the note and the button on one line.
                .map(|d| match place {
                    Place::Docked => d.v_flex().items_start(),
                    Place::Window => d.h_flex().justify_between(),
                })
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(crate::t!("help-on-web")),
                )
                .child(tid(
                    "help-open-web",
                    button(
                        "help-open-web",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(crate::t!("help-open-web"))
                    .icon(theme::icon(IconName::SquareArrowOutUpRight).small())
                    .tooltip(url.clone())
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                )),
        )
    }

    /// Text with bold, code and link runs. Links follow on click.
    fn rich_text(&self, n: usize, runs: &[Inline], cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let mut text = String::new();
        let mut marks = Vec::new();
        let mut links = Vec::new();
        let mut targets = Vec::new();
        for run in runs {
            let start = text.len();
            match run {
                Inline::Text(s) => text.push_str(s),
                Inline::Bold(s) => {
                    text.push_str(s);
                    marks.push((
                        start..text.len(),
                        HighlightStyle {
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    ));
                }
                Inline::Code(s) => {
                    text.push_str(s);
                    marks.push((
                        start..text.len(),
                        HighlightStyle {
                            background_color: Some(p.raised),
                            ..Default::default()
                        },
                    ));
                }
                Inline::Link { label, target } => {
                    text.push_str(label);
                    marks.push((
                        start..text.len(),
                        HighlightStyle {
                            color: Some(p.accent_text),
                            underline: Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(p.accent_text),
                                wavy: false,
                            }),
                            ..Default::default()
                        },
                    ));
                    links.push(start..text.len());
                    targets.push(target.clone());
                }
            }
        }
        let styled = StyledText::new(text).with_highlights(marks);
        if links.is_empty() {
            return styled.into_any_element();
        }
        let this = cx.entity().downgrade();
        InteractiveText::new(ElementId::Name(format!("help-text-{n}").into()), styled)
            .on_click(links, move |ix, _, cx| {
                if let Some(target) = targets.get(ix) {
                    this.update(cx, |this, cx| this.follow(target, cx)).ok();
                }
            })
            .into_any_element()
    }

    fn help_block(&self, n: usize, block: &Block, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let text = div().text_role(TextRole::Body, cx).text_color(p.fg);
        match block {
            Block::Heading(h) => text
                .font_semibold()
                .pt_1()
                .child(h.clone())
                .into_any_element(),
            Block::Paragraph(runs) => text.child(self.rich_text(n, runs, cx)).into_any_element(),
            Block::Bullet(runs) => text
                .h_flex()
                .items_start()
                .gap_1p5()
                .pl_1()
                .child(div().flex_shrink_0().child("\u{2022}"))
                .child(div().flex_1().min_w_0().child(self.rich_text(n, runs, cx)))
                .into_any_element(),
            Block::Step(num, runs) => text
                .h_flex()
                .items_start()
                .gap_1p5()
                .child(
                    div()
                        .flex_shrink_0()
                        .min_w(px(16.))
                        .font_semibold()
                        .text_color(p.muted)
                        .child(format!("{num}.")),
                )
                .child(div().flex_1().min_w_0().child(self.rich_text(n, runs, cx)))
                .into_any_element(),
            Block::Image { alt, src } => match picture(src) {
                Some(pic) => div()
                    .w_full()
                    .aspect_ratio(pic.ratio)
                    .rounded(px(p.radius.control))
                    .overflow_hidden()
                    .border_1()
                    .border_color(p.border)
                    .child(img(ImageSource::Image(pic.image.clone())).size_full())
                    .into_any_element(),
                None => text
                    .text_color(p.muted)
                    .child(alt.clone())
                    .into_any_element(),
            },
            Block::Topic { label, id } => match help::topic(id) {
                Some(t) if !t.web_only => self.help_topic_link(n, label, t.id, cx),
                // A web-only topic opens on the website.
                Some(t) => self.help_web_link(n, label, t.web_url(), cx),
                None => text.child(label.clone()).into_any_element(),
            },
            Block::Link { label, url } => self.help_web_link(n, label, url.clone(), cx),
        }
    }

    /// A line that is only a link to another topic: a row with an arrow, as in the topic list.
    fn help_topic_link(
        &self,
        n: usize,
        label: &str,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.link_row(n, label, IconName::ChevronRight, None, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.go_to_topic(Some(id), cx)))
            .into_any_element()
    }

    /// A line that is only a link to a web page: a row with the open-in-browser mark.
    fn help_web_link(
        &self,
        n: usize,
        label: &str,
        url: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = url.clone();
        self.link_row(n, label, IconName::SquareArrowOutUpRight, Some(url), cx)
            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&open)))
            .into_any_element()
    }

    fn link_row(
        &self,
        n: usize,
        label: &str,
        mark: IconName,
        tooltip: Option<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let key = SharedString::from(format!("help-link-{n}"));
        div()
            .id(key)
            .h_flex()
            .justify_between()
            .gap_2()
            // The row's padding sits outside the text column, so the label lines up with the text.
            .mx(px(-8.))
            .px_2()
            .py_1()
            .text_role(TextRole::Body, cx)
            .rounded(px(6.))
            .text_color(p.accent_text)
            .cursor_pointer()
            .hover(|d| d.bg(p.hover))
            .child(label.to_string())
            .child(theme::icon(mark).small().text_color(p.muted))
            .when_some(tooltip, |d, tip| {
                d.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
            })
    }

    /// The help window, while help is in its own window (for the UI test harness).
    pub fn help_window_handle(&self) -> Option<AnyWindowHandle> {
        self.help.window.as_ref().map(|(handle, _)| *handle)
    }

    /// The panel's state for the UI test harness.
    pub(super) fn help_state(&self) -> String {
        format!(
            "help: open={} topic={:?} window={} back={} forward={} kept={}\n",
            self.help.open,
            self.help.topic,
            self.help.window.is_some(),
            self.help.history.back.len(),
            self.help.history.forward.len(),
            self.settings.help_open
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{History, Visit};

    fn at(topic: &'static str) -> Visit {
        Visit {
            topic: Some(topic),
            scroll: 0.,
        }
    }

    #[test]
    fn history_goes_back_and_forward_like_a_browser() {
        let mut h = History::default();
        h.go(at("welcome"));
        h.go(at("viewer"));
        // Now at "shortcuts": Back goes to "viewer", then "welcome", then nowhere.
        assert_eq!(h.back(at("shortcuts")), Some(at("viewer")));
        assert_eq!(h.back(at("viewer")), Some(at("welcome")));
        assert_eq!(h.back(at("welcome")), None);
        // Forward retraces the steps.
        assert_eq!(h.forward(at("welcome")), Some(at("viewer")));
        // A new place drops the places after this one.
        h.go(at("viewer"));
        assert_eq!(h.forward(at("themes")), None);
        assert_eq!(h.back(at("themes")), Some(at("viewer")));
    }

    #[test]
    fn history_keeps_the_scroll_and_a_limit() {
        let mut h = History::default();
        let down = Visit {
            topic: Some("welcome"),
            scroll: -240.,
        };
        h.go(down);
        assert_eq!(h.back(at("viewer")).map(|v| v.scroll), Some(-240.));
        for _ in 0..History::MAX + 20 {
            h.go(at("viewer"));
        }
        assert_eq!(h.back.len(), History::MAX);
    }
}
