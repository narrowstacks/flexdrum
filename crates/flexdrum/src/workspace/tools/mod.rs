//! The editing tools of Edit. [`TOOLS`] has one entry for each, and everything that lists tools
//! (the inspector, the kept tools, the cards) reads it: a new tool is one variant of [`Tool`] and
//! one entry here.

mod cards;
mod place;

use std::cell::Cell;
use std::rc::Rc;

use flexdrum_imaging::develop;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

pub(super) use place::OpenTools;
use place::Place;

use super::help_panel::help_area;
use super::inspector::{DevelopGroup, InspectorTab, section_title};
use super::testid::{Tagged, tid};
use super::{Mode, Workspace};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{DragGhost, ToggleOn, tool_button};

/// A tool of Edit. Settings keep the variant names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Tool {
    Film,
    Light,
    Levels,
    Curves,
    Balance,
    Color,
    Negative,
    Lut,
    Noise,
    Sharpening,
    Dust,
}

type Draw = fn(&Workspace, Stateful<Div>, &mut Context<Workspace>) -> Stateful<Div>;

/// What the app knows about a tool.
pub(super) struct ToolDef {
    pub tool: Tool,
    /// The section whose title names the tool, by its id (see `section_title`). A tool can draw
    /// more sections under it.
    pub section: &'static str,
    pub icon: IconName,
    pub group: DevelopGroup,
    /// Adds the tool's sections to a panel.
    draw: Draw,
}

/// Every tool, in the order it shows.
pub(super) const TOOLS: [ToolDef; 11] = {
    const fn def(
        tool: Tool,
        section: &'static str,
        icon: IconName,
        group: DevelopGroup,
        draw: Draw,
    ) -> ToolDef {
        ToolDef {
            tool,
            section,
            icon,
            group,
            draw,
        }
    }
    use DevelopGroup::{Basic, Color, Detail, Tone};
    type W = Workspace;
    [
        def(Tool::Film, "Film", IconName::Film, Basic, W::film_tool),
        def(Tool::Light, "Light", IconName::Sun, Basic, W::light_section),
        def(
            Tool::Levels,
            "Levels",
            IconName::Contrast,
            Tone,
            W::levels_tool,
        ),
        def(
            Tool::Curves,
            "Curves",
            IconName::Spline,
            Tone,
            W::curves_section,
        ),
        def(
            Tool::Balance,
            "Balance",
            IconName::Blend,
            Color,
            W::balance_section,
        ),
        def(
            Tool::Color,
            "Color",
            IconName::Palette,
            Color,
            W::color_section,
        ),
        def(
            Tool::Negative,
            "Negative",
            IconName::Layers,
            Color,
            W::negative_section,
        ),
        def(Tool::Lut, "Lut", IconName::Palette, Color, W::lut_section),
        def(
            Tool::Noise,
            "Noise",
            IconName::Grip,
            Detail,
            W::noise_section,
        ),
        def(
            Tool::Sharpening,
            "Sharpening",
            IconName::Aperture,
            Detail,
            W::sharpening_section,
        ),
        def(
            Tool::Dust,
            "Dust",
            IconName::ScanSearch,
            Detail,
            W::dust_section,
        ),
    ]
};

impl Tool {
    pub(super) fn def(self) -> &'static ToolDef {
        TOOLS
            .iter()
            .find(|d| d.tool == self)
            .expect("every tool is in TOOLS")
    }

    /// The tool whose title is section `id`.
    pub fn of_section(id: &str) -> Option<Tool> {
        TOOLS.iter().find(|d| d.section == id).map(|d| d.tool)
    }

    /// Stable id for test ids; never shown.
    pub fn id(self) -> String {
        self.def().section.to_lowercase()
    }

    pub fn title(self) -> String {
        section_title(self.def().section)
    }
}

/// Why a tool has nothing to change on a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WhyNot {
    NoPicture,
    /// A gray picture has no color.
    Gray,
    /// Flat has no levels.
    Flat,
    OnlyFlexColor,
    /// Print and Flat have it, FlexColor does not.
    NotFlexColor,
    OnlyNegatives,
}

impl WhyNot {
    pub fn text(self) -> String {
        match self {
            WhyNot::NoPicture => t!("tool-needs-picture"),
            WhyNot::Gray => t!("tool-needs-color"),
            WhyNot::Flat => t!("levels-not-on-flat"),
            WhyNot::OnlyFlexColor => t!("tool-only-flexcolor"),
            WhyNot::NotFlexColor => t!("tool-not-flexcolor"),
            WhyNot::OnlyNegatives => t!("tool-only-negatives"),
        }
    }
}

/// Why `tool` does nothing on a picture with this setting (none: no picture is open), when it
/// does not.
pub(super) fn why_not(tool: Tool, s: Option<&ImageSetting>) -> Option<WhyNot> {
    // The film type is for the next preview too.
    if tool == Tool::Film {
        return None;
    }
    let Some(s) = s else {
        return Some(WhyNot::NoPicture);
    };
    let gray = develop::is_gray(s);
    let classic = develop::engine(s) == EngineKind::Classic;
    let positive = develop::film(s).is_positive();
    match tool {
        Tool::Levels => develop::levels(s).is_none().then_some(WhyNot::Flat),
        Tool::Balance if gray => Some(WhyNot::Gray),
        Tool::Color if gray => Some(WhyNot::Gray),
        Tool::Color if !classic => Some(WhyNot::OnlyFlexColor),
        Tool::Negative | Tool::Lut if positive => Some(WhyNot::OnlyNegatives),
        Tool::Lut if gray => Some(WhyNot::Gray),
        Tool::Negative | Tool::Lut if classic => Some(WhyNot::NotFlexColor),
        _ => None,
    }
}

/// What the inspector and the picture area show, for [`on_screen`].
#[derive(Clone, Copy, Debug)]
struct Showing {
    /// The inspector shows the tools of this group.
    group: Option<DevelopGroup>,
    /// The inspector shows the kept tools.
    kept: bool,
    cards: bool,
}

/// Whether a tool at `place` is on the screen (it can be scrolled away).
fn on_screen(tool: Tool, place: Place, showing: Showing) -> bool {
    match place {
        Place::Card => showing.cards,
        Place::Kept => showing.kept,
        Place::Group => showing.group == Some(tool.def().group),
    }
}

/// A kept tool's title on its way to a new place.
struct KeptDrag(Tool);

/// What of the tools' places is not in the settings.
#[derive(Default)]
pub(super) struct ToolsUi {
    /// The picture area that the cards are in, as last drawn.
    area: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<cards::CardDrag>,
    /// The press that just ended moved a card: its click must not fold the tool.
    moved: bool,
    /// The sections drawn now go in a card, not in the inspector.
    in_card: Cell<bool>,
}

impl Workspace {
    fn film_tool(&self, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let panel = self.film_section(panel, cx);
        let panel =
            panel.children((self.auto_rotate_notice(cx)).map(|n| help_area("auto-rotate", n)));
        self.conversion_section(panel, cx)
    }

    fn levels_tool(&self, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let panel = self.levels_section(panel, cx);
        self.output_levels_section(panel, cx)
    }

    /// Whether a tool is on the screen now (it can be scrolled away), and not folded.
    pub(super) fn tool_shown(&self, tool: Tool) -> bool {
        let mode = self.mode();
        let develop = mode == Mode::Edit
            && self.settings.show_right
            && mode.inspector_tab(self.settings.inspector_tab) == InspectorTab::Develop;
        let group = develop && !self.setups_shelf_open();
        let showing = Showing {
            group: group.then_some(self.settings.develop_group),
            kept: group,
            cards: self.cards_show(),
        };
        on_screen(tool, self.settings.open_tools.place(tool), showing)
            && !self.collapsed.contains(tool.def().section)
    }

    /// A tool's sections, or its title with the reason why it does nothing here.
    fn tool_body(&self, tool: Tool, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let def = tool.def();
        let setting = self.selected.map(|i| self.docs[i].setting());
        let Some(why) = why_not(tool, setting.as_ref()) else {
            return (def.draw)(self, panel, cx);
        };
        let (head, open) = self.header(def.section, def.icon, None, cx);
        let note = open.then(|| {
            tid(
                format_args!("tool-unavailable-{}", tool.id()),
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(palette(cx).muted)
                    .pb_1()
                    .child(why.text()),
            )
        });
        panel.child(head).children(note)
    }

    /// The kept tools, in their order, with a line under them.
    pub(super) fn kept_tools(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let mut any = false;
        for tool in self.settings.open_tools.at_top() {
            any = true;
            let id = format!("kept-{}", tool.id());
            let block = div().id(SharedString::from(id.clone())).v_flex();
            let block = self
                .tool_body(tool, block, cx)
                .drag_over::<KeptDrag>(move |s, _, _, _| s.bg(p.hover))
                .on_drop(cx.listener(move |this, d: &KeptDrag, _, cx| {
                    this.settings.open_tools.move_kept(d.0, tool);
                    this.save_settings(cx);
                }));
            panel = panel.child(tid(id, block));
        }
        if any {
            panel = panel.child(div().mt_3().h(px(1.)).flex_shrink_0().bg(p.border));
        }
        panel
    }

    /// The tools of the chosen group, less the ones that are open in another place.
    pub(super) fn group_tools(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut left = 0;
        for def in self.tools_in_group() {
            left += 1;
            panel = (def.draw)(self, panel, cx);
        }
        if left == 0 && self.selected.is_some() {
            panel = panel.child(tid(
                "group-elsewhere",
                div()
                    .pt_3()
                    .text_role(TextRole::Caption, cx)
                    .text_color(palette(cx).muted)
                    .child(t!("group-has-no-more-tools")),
            ));
        }
        panel
    }

    /// The tools that the chosen group shows for the selected picture, less the ones that are open
    /// in another place. Levels shows a note where it has nothing to change.
    fn tools_in_group(&self) -> impl Iterator<Item = &'static ToolDef> {
        let setting = self.selected.map(|i| self.docs[i].setting());
        TOOLS.iter().filter(move |d| {
            d.group == self.settings.develop_group
                && self.settings.open_tools.place(d.tool) == Place::Group
                && matches!(why_not(d.tool, setting.as_ref()), None | Some(WhyNot::Flat))
        })
    }

    /// The first tool that the inspector shows under the kept ones, by its section.
    pub(super) fn first_group_section(&self) -> Option<&'static str> {
        self.tools_in_group().map(|d| d.section).next()
    }

    /// Whether the section title drawn now goes in a card.
    pub(super) fn drawing_card(&self) -> bool {
        self.tools_ui.in_card.get()
    }

    /// The buttons at the end of a tool's title: keep it open, and take it out into a card.
    pub(super) fn title_buttons(&self, tool: Tool, cx: &mut Context<Self>) -> Div {
        let id = tool.id();
        let place = self.settings.open_tools.place(tool);
        let row = div().h_flex().flex_shrink_0().pb_0p5();
        let on = place == Place::Kept;
        let keep = (place != Place::Card).then(|| {
            let id = format!("tool-pin-{id}");
            let tip = if on {
                t!("tool-unpin-tip")
            } else {
                t!("tool-pin-tip")
            };
            tid(
                id.clone(),
                tool_button(SharedString::from(id), IconName::Pin, tip)
                    .xsmall()
                    .toggle_on(on, IconName::Pin, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.open_tools.toggle_kept(tool);
                        this.save_settings(cx);
                    })),
            )
        });
        let out = place == Place::Card;
        let (id, icon, tip) = if out {
            (
                format!("tool-put-back-{id}"),
                IconName::PanelRight,
                t!("tool-put-back-tip"),
            )
        } else {
            (
                format!("tool-pop-out-{id}"),
                IconName::PictureInPicture2,
                t!("tool-pop-out-tip"),
            )
        };
        let card = tid(
            id.clone(),
            tool_button(SharedString::from(id), icon, tip)
                .xsmall()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if out {
                        this.put_card_back(tool, cx);
                    } else {
                        this.pop_tool_out(tool, cx);
                    }
                })),
        );
        row.children(keep).child(card)
    }

    /// What a drag of a tool's title does: it moves a card, or gives a kept tool a new place.
    pub(super) fn title_drag(
        &self,
        tool: Tool,
        title: Tagged<Stateful<Div>>,
        cx: &mut Context<Self>,
    ) -> Tagged<Stateful<Div>> {
        match self.settings.open_tools.place(tool) {
            Place::Group => title,
            Place::Kept => title.on_drag(KeptDrag(tool), |d, _, _, cx| {
                let name = d.0.title();
                cx.new(|_| DragGhost(name))
            }),
            Place::Card => title.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.press_card(tool, ev.position, cx);
                }),
            ),
        }
    }

    /// Whether the click that ends a press only ended a card's move.
    pub(super) fn title_click_was_a_move(&mut self) -> bool {
        std::mem::take(&mut self.tools_ui.moved)
    }

    /// A line for the UI test harness's `state`.
    pub(super) fn tools_state(&self) -> String {
        let o = &self.settings.open_tools;
        let kept: Vec<_> = o.kept.iter().map(|t| t.id()).collect();
        let cards: Vec<_> = o
            .cards
            .iter()
            .map(|c| format!("{}@{:.0},{:.0}", c.tool.id(), c.x, c.y))
            .collect();
        format!(
            "tools: kept=[{}] cards=[{}] curves-shown={}\n",
            kept.join(" "),
            cards.join(" "),
            self.tool_shown(Tool::Curves)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{DevelopGroup, Place, Showing, TOOLS, Tool, WhyNot, on_screen, why_not};
    use flexdrum_imaging::develop;
    use flexdrum_imaging::image::Image;
    use flexdrum_imaging::settings::ImageSetting;
    use flexdrum_imaging::workflow::{self, EngineKind, Film};

    fn setting(film: Film, engine: EngineKind) -> ImageSetting {
        let image = Image::from_interleaved(64, vec![9000; 64 * 64 * 3]);
        develop::fit(workflow::default_setting(film), engine, &image, false).unwrap()
    }

    #[test]
    fn each_tool_has_one_entry_and_a_title_of_its_own() {
        for d in &TOOLS {
            assert_eq!(TOOLS.iter().filter(|o| o.tool == d.tool).count(), 1);
            assert_eq!(Tool::of_section(d.section), Some(d.tool));
            assert!(std::ptr::eq(d.tool.def(), d) || d.tool.def().section == d.section);
        }
        assert_eq!(Tool::of_section("Conversion"), None);
    }

    #[test]
    fn a_tool_says_why_it_does_nothing() {
        let s = setting(Film::ColorNegative, EngineKind::Print);
        let on = |t| why_not(t, Some(&s));
        assert_eq!(on(Tool::Color), Some(WhyNot::OnlyFlexColor));
        for t in [Tool::Levels, Tool::Balance, Tool::Negative, Tool::Lut] {
            assert_eq!(on(t), None, "{t:?}");
        }
        let s = setting(Film::ColorNegative, EngineKind::Flat);
        assert_eq!(why_not(Tool::Levels, Some(&s)), Some(WhyNot::Flat));
        let s = setting(Film::Positive, EngineKind::Print);
        assert_eq!(
            why_not(Tool::Negative, Some(&s)),
            Some(WhyNot::OnlyNegatives)
        );
        let s = setting(Film::BwNegative, EngineKind::Print);
        assert_eq!(why_not(Tool::Balance, Some(&s)), Some(WhyNot::Gray));
        assert_eq!(why_not(Tool::Negative, Some(&s)), None);
        assert_eq!(why_not(Tool::Curves, None), Some(WhyNot::NoPicture));
        assert_eq!(why_not(Tool::Film, None), None);
    }

    #[test]
    fn a_kept_tool_shows_with_every_group() {
        let tone = Showing {
            group: Some(DevelopGroup::Tone),
            kept: true,
            cards: true,
        };
        let color = Showing {
            group: Some(DevelopGroup::Color),
            ..tone
        };
        assert!(on_screen(Tool::Curves, Place::Group, tone));
        assert!(!on_screen(Tool::Curves, Place::Group, color));
        assert!(on_screen(Tool::Curves, Place::Kept, color));
        // Info and History have no tools, and a hidden inspector has none either.
        let none = Showing {
            group: None,
            kept: false,
            cards: true,
        };
        assert!(!on_screen(Tool::Curves, Place::Kept, none));
        assert!(on_screen(Tool::Curves, Place::Card, none));
    }
}
