//! The help panel docked beside the inspector: the topic list by section with a search field,
//! the topic text from `help.rs`, F1 for the part of the window under the pointer, and links to
//! other topics, to the website and to the docs.
//!
//! Help ids are the UI test ids (`tid`): a topic lists the ids it describes in its header, and
//! [`help_id`] marks an element so F1 over it finds that topic.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::help_window::{self, HelpWindow};
use super::testid::tid;
use crate::help::{self, Block, Inline, Target, Topic};
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, card, tool_button};

pub(super) const HELP_W: Pixels = px(300.);
/// Width of the panel's text column: the panel less its padding.
const TEXT_W: f32 = 300. - 2. * 12.;

/// The help panel: whether it is open, the topic it shows (none: the topic list) and the search.
#[derive(Default)]
pub(super) struct HelpState {
    open: bool,
    topic: Option<&'static str>,
    search: Option<Entity<InputState>>,
    query: String,
    /// The topics that match `query`, found when the query changes.
    hits: Vec<&'static str>,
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

/// The topic for the innermost tagged element under the pointer.
fn hovered_topic(cx: &App) -> Option<&'static Topic> {
    cx.try_global::<Hovered>()?
        .0
        .iter()
        .rev()
        .find_map(|id| help::for_element(id))
}

/// A help picture, decoded once, with its height for the panel's width.
struct Picture {
    image: Arc<Image>,
    height: f32,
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
        height: TEXT_W * h as f32 / w.max(1) as f32,
    });
    cache.lock().ok()?.insert(src.to_string(), pic.clone());
    Some(pic)
}

impl HelpState {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

impl Workspace {
    /// F1 and Help > Flexdrum Help: open help for what the pointer is over, or close it when it
    /// already shows that.
    pub(super) fn toggle_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = hovered_topic(cx).map(|t| t.id);
        let h = &mut self.help;
        let close = h.open && (target.is_none() || target == h.topic);
        if !close {
            h.topic = target.or(h.topic).or(Some(help::HOME));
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
        cx.notify();
    }

    fn open_help_window(&mut self, cx: &mut Context<Self>) {
        self.help.open = true;
        help_window::open(cx.entity(), cx);
        cx.notify();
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
    fn dock_help(&mut self, cx: &mut Context<Self>) {
        self.settings.help_window = false;
        self.save_settings(cx);
        if let Some((handle, _)) = self.help.window.take() {
            help_window::close(handle, cx);
        }
        self.help.open = true;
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
    pub(super) fn help_search(&mut self, query: String, enter: bool, cx: &mut Context<Self>) {
        if enter {
            if let Some(id) = self.help.hits.first().copied() {
                self.show_topic(Some(id), cx);
            }
        } else if query != self.help.query {
            self.help.hits = help::search(&query).iter().map(|t| t.id).collect();
            self.help.query = query;
            self.help_changed(cx);
        }
    }

    /// Creates the search field the first time help opens.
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
            |this: &mut Self, i, ev: &InputEvent, _, cx| {
                let enter = match ev {
                    InputEvent::Change => false,
                    InputEvent::PressEnter { .. } => true,
                    _ => return,
                };
                let query = i.read(cx).value().to_string();
                this.help_search(query, enter, cx);
            },
        );
        self._subscriptions.push(sub);
        self.help.search = Some(input);
    }

    fn show_topic(&mut self, id: Option<&'static str>, cx: &mut Context<Self>) {
        self.help.topic = id;
        self.help_changed(cx);
    }

    fn follow(&mut self, target: &Target, cx: &mut Context<Self>) {
        match target {
            Target::Topic(id) => match help::topic(id) {
                Some(t) if t.web_only => cx.open_url(&t.web_url()),
                Some(t) => self.show_topic(Some(t.id), cx),
                None => {}
            },
            Target::Url(url) => cx.open_url(url),
        }
    }

    /// The docked help panel, when help is open and not in its own window.
    pub(super) fn help_column(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.help.open || self.settings.help_window {
            return None;
        }
        let p = palette(cx);
        let search = self.help.search.clone();
        let panel = self
            .help_view(false, search.as_ref(), cx)
            .into_any_element();
        Some(
            tid(
                "help-panel",
                card(panel, &p).w(HELP_W).flex_shrink_0().h_full(),
            )
            .into_any_element(),
        )
    }

    /// The header, then the topic or the topic list. `in_window`: for the help window, which
    /// has a button to dock help again in place of the close button.
    pub(super) fn help_view(
        &self,
        in_window: bool,
        search: Option<&Entity<InputState>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let topic = self.help.topic.and_then(help::topic);
        let title = topic.map_or_else(|| crate::t!("help-topics"), |t| t.title.to_string());
        let body = match topic {
            Some(t) => self.topic_body(t, cx),
            None => self.topic_list(search, cx),
        };
        let header = div()
            .h_flex()
            .gap_1()
            .px_2()
            .py_1p5()
            .border_b_1()
            .border_color(p.border)
            .when(topic.is_some(), |d| {
                d.child(tid(
                    "help-topics",
                    tool_button(
                        "help-topics",
                        IconName::ChevronLeft,
                        crate::t!("help-all-topics"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.show_topic(None, cx))),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_role(TextRole::Body, cx)
                    .font_semibold()
                    .child(title),
            )
            .map(|d| {
                if in_window {
                    d.child(tid(
                        "help-dock",
                        tool_button("help-dock", IconName::PanelRight, crate::t!("help-dock"))
                            .on_click(cx.listener(|this, _, _, cx| this.dock_help(cx))),
                    ))
                } else {
                    d.child(tid(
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
                        tool_button("help-close", IconName::X, crate::t!("help-close")).on_click(
                            cx.listener(|this, _, window, cx| this.toggle_help(window, cx)),
                        ),
                    ))
                }
            });
        div().v_flex().size_full().child(header).child(
            div()
                .id("help-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
    }

    /// The search field, then the matches or every topic by section.
    fn topic_list(&self, search: Option<&Entity<InputState>>, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let mut body = div().v_flex().gap_2().p_3();
        if let Some(input) = search {
            body = body.child(tid(
                "help-search",
                Input::new(input).small().cleanable(true),
            ));
        }
        if !self.help.query.trim().is_empty() {
            if self.help.hits.is_empty() {
                return body.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(crate::t!("help-search-none")),
                );
            }
            for id in &self.help.hits {
                if let Some(t) = help::topic(id) {
                    body = body.child(self.help_topic_link(t.title.into(), t.id, cx));
                }
            }
            return body;
        }
        for s in help::sections() {
            let mut topics = help::section_topics(s.id).peekable();
            if topics.peek().is_none() {
                continue;
            }
            body = body.child(
                div()
                    .pt_1()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .font_semibold()
                    .child(s.title),
            );
            for t in topics {
                body = body.child(self.help_topic_link(t.title.into(), t.id, cx));
            }
        }
        body
    }

    /// A topic's blocks, then its link to the website.
    fn topic_body(&self, t: &'static Topic, cx: &mut Context<Self>) -> Div {
        let mut body = div().v_flex().gap_2().p_3();
        for (n, block) in t.blocks().iter().enumerate() {
            body = body.child(self.help_block(n, block, cx));
        }
        let url = t.web_url();
        body.child(
            div().pt_2().h_flex().child(tid(
                "help-open-web",
                button("help-open-web", ButtonKind::Ghost, ButtonSize::Small, cx)
                    .label(crate::t!("help-open-web"))
                    .tooltip(url.clone())
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
            )),
        )
    }

    fn help_topic_link(
        &self,
        label: SharedString,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("help-topic-{id}");
        div()
            .h_flex()
            .child(tid(
                key.clone(),
                button(key, ButtonKind::Secondary, ButtonSize::Small, cx)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_topic(Some(id), cx))),
            ))
            .into_any_element()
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
                    .w(px(TEXT_W))
                    .h(px(pic.height))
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
                Some(t) if !t.web_only => self.help_topic_link(label.clone().into(), t.id, cx),
                // A web-only topic opens on the website.
                Some(t) => self.help_web_link(n, label, t.web_url(), cx),
                None => text.child(label.clone()).into_any_element(),
            },
            Block::Link { label, url } => self.help_web_link(n, label, url.clone(), cx),
        }
    }

    /// A button that opens `url` in the browser.
    fn help_web_link(
        &self,
        n: usize,
        label: &str,
        url: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("help-link-{n}");
        div()
            .h_flex()
            .child(tid(
                key.clone(),
                button(key, ButtonKind::Secondary, ButtonSize::Small, cx)
                    .label(label.to_string())
                    .tooltip(url.clone())
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
            ))
            .into_any_element()
    }

    /// The panel's state for the UI test harness.
    pub(super) fn help_state(&self) -> String {
        format!(
            "help: open={} topic={:?} window={}\n",
            self.help.open,
            self.help.topic,
            self.help.window.is_some()
        )
    }
}
