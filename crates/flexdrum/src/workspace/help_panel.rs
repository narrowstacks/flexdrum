//! The help panel docked beside the inspector: the topic text from `help.rs`, F1 for the part
//! of the window under the pointer, and links to other topics and to the docs.
//!
//! Help ids are the UI test ids (`tid`): a topic lists the ids it describes in its header, and
//! [`help_id`] marks an element so F1 over it finds that topic.

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::help::{self, Block, Topic};
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, card, tool_button};

pub(super) const HELP_W: Pixels = px(300.);

/// The help panel: whether it is open and the topic it shows (none: the topic list).
#[derive(Default)]
pub(super) struct HelpState {
    open: bool,
    topic: Option<&'static str>,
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

impl HelpState {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

impl Workspace {
    /// F1 and Help > Flexdrum Help: open help for what the pointer is over, or close it when it
    /// already shows that.
    pub(super) fn toggle_help(&mut self, cx: &mut Context<Self>) {
        let target = hovered_topic(cx).map(|t| t.id);
        let h = &mut self.help;
        if h.open && (target.is_none() || target == h.topic) {
            h.open = false;
        } else {
            h.open = true;
            h.topic = target.or(h.topic).or(Some(help::HOME));
        }
        cx.notify();
    }

    fn show_topic(&mut self, id: Option<&'static str>, cx: &mut Context<Self>) {
        self.help.topic = id;
        cx.notify();
    }

    fn open_help_link(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.open_url(url);
    }

    pub(super) fn help_column(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.help.open {
            return None;
        }
        let p = palette(cx);
        let topic = self.help.topic.and_then(help::topic);
        let title = topic.map_or_else(|| crate::t!("help-topics"), |t| t.title.to_string());
        let mut body = div().v_flex().gap_2().p_3();
        match topic {
            Some(t) => {
                for (n, block) in help::blocks(t.body).into_iter().enumerate() {
                    body = body.child(self.help_block(n, block, cx));
                }
            }
            None => {
                for t in help::topics() {
                    body = body.child(self.help_topic_link(t.title.into(), t.id, cx));
                }
            }
        }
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
            .child(tid(
                "help-close",
                tool_button("help-close", IconName::X, crate::t!("help-close"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_help(cx))),
            ));
        let panel = div()
            .v_flex()
            .size_full()
            .child(header)
            .child(
                div()
                    .id("help-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element();
        Some(
            tid(
                "help-panel",
                card(panel, &p).w(HELP_W).flex_shrink_0().h_full(),
            )
            .into_any_element(),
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

    fn help_block(&self, n: usize, block: Block, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let text = div().text_role(TextRole::Body, cx).text_color(p.fg);
        match block {
            Block::Heading(h) => text.font_semibold().pt_1().child(h).into_any_element(),
            Block::Paragraph(s) => text.child(s).into_any_element(),
            Block::Bullet(s) => text
                .pl_2()
                .child(format!("\u{2022} {s}"))
                .into_any_element(),
            Block::Topic { label, id } => match help::topic(&id) {
                Some(t) => self.help_topic_link(label.into(), t.id, cx),
                None => text.child(label).into_any_element(),
            },
            Block::Link { label, url } => {
                let key = format!("help-link-{n}");
                div()
                    .h_flex()
                    .child(tid(
                        key.clone(),
                        button(key, ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(label)
                            .tooltip(url.clone())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.open_help_link(&url, cx)),
                            ),
                    ))
                    .into_any_element()
            }
        }
    }

    /// The panel's state for the UI test harness.
    pub(super) fn help_state(&self) -> String {
        format!(
            "help: open={} topic={:?}\n",
            self.help.open, self.help.topic
        )
    }
}
