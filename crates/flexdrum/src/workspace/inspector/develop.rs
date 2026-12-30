//! Develop: film, conversion and the adjustment sliders.

use flexdrum_imaging::develop::{self, GrayMix};
use flexdrum_imaging::knobs::{KNOBS, KnobId, Section};
use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::DevelopGroup;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, ToggleOn, button, checkbox, segment, segmented};
use crate::workspace::Workspace;
use crate::workspace::menus::{
    ResetConversion, ResetCrops, ResetDustMarks, ResetEverything, ResetFilmType, ResetRollFit,
    ResetRotation, label_of,
};
use crate::workspace::reset::Reset;
use crate::workspace::shortcuts;
use crate::workspace::testid::tid;

impl Workspace {
    /// Film type.
    pub(in crate::workspace) fn film_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (head, open) = self.header("Film", IconName::Film, None, cx);
        panel = panel.child(head);
        if open {
            let idle = self.edit_has_nothing();
            let mut seg = segmented(cx);
            for (id, label, f) in [
                ("film-pos", crate::t!("film-short-positive"), Film::Positive),
                (
                    "film-neg",
                    crate::t!("film-short-color-negative"),
                    Film::ColorNegative,
                ),
                (
                    "film-bw",
                    crate::t!("film-short-bw-negative"),
                    Film::BwNegative,
                ),
                (
                    "film-bwpos",
                    crate::t!("film-short-bw-positive"),
                    Film::BwPositive,
                ),
            ] {
                seg = seg.child(
                    segment(id, &label, None, self.film == f, idle, cx).when(!idle, |s| {
                        s.on_click(cx.listener(move |this, _, _, cx| this.set_film(f, cx)))
                    }),
                );
            }
            panel = panel.child(seg).child(
                div().pt_1p5().child(tid(
                    "film-auto",
                    checkbox("film-auto")
                        .label(crate::t!("film-auto"))
                        .checked(self.film_auto)
                        .disabled(idle)
                        .on_click(
                            cx.listener(|this, on: &bool, _, cx| this.set_film_auto(*on, cx)),
                        ),
                )),
            );
            if self.film_auto && !idle {
                let p = palette(cx);
                // What Auto picked, and that a film type picks by hand.
                let (text, warn) = match self.film_guess {
                    Some(g) if g.sure => (
                        crate::t!(
                            "film-auto-picked",
                            film = crate::workspace::film_name(g.film),
                            why = crate::labels::film_clue(g.why)
                        ),
                        false,
                    ),
                    Some(g) => (
                        crate::t!(
                            "film-auto-unsure",
                            why = crate::labels::film_clue(g.why),
                            film = crate::workspace::film_name(g.film)
                        ),
                        true,
                    ),
                    None => (crate::t!("film-auto-waiting"), false),
                };
                panel = panel.child(tid(
                    "film-auto-pick",
                    div()
                        .pt_1()
                        .text_role(TextRole::Caption, cx)
                        .text_color(if warn { p.warn } else { p.muted })
                        .child(text),
                ));
            }
        }
        panel
    }

    /// The conversion engine and what it does.
    pub(in crate::workspace) fn conversion_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let help = self.engine.description(self.film);
        let (head, open) =
            self.header_with_help("Conversion", IconName::Layers, Some(help.into()), None, cx);
        panel = panel.child(head);
        if open {
            let idle = self.edit_has_nothing();
            let mut seg = segmented(cx);
            for e in EngineKind::ALL {
                let id = SharedString::from(format!("eng-{}", e.code()));
                seg = seg.child(
                    segment(
                        id,
                        &crate::labels::engine(e),
                        None,
                        self.engine == e,
                        idle,
                        cx,
                    )
                    .when(!idle, |s| {
                        s.on_click(cx.listener(move |this, _, _, cx| this.set_engine(e, cx)))
                    }),
                );
            }
            panel = panel.child(seg);
            panel = self.fade_row(panel, cx);
        }
        panel
    }

    /// Faded-dye restoration, for color slides on Print or Flat: the strength, and which dye the
    /// fit finds faded.
    fn fade_row(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(setting) = self.selected.map(|i| self.docs[i].setting()) else {
            return panel;
        };
        let Some(fade) = develop::fade(&setting) else {
            return panel;
        };
        if let Some(row) = self.knob_row(KnobId::FadeRestore, &setting, cx) {
            panel = panel.child(div().pt_1p5().child(row));
        }
        let p = palette(cx);
        panel.child(tid(
            "fade-note",
            div()
                .pt_1()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(fade_note(&fade)),
        ))
    }

    /// The engine's sliders, copy and paste.
    pub(in crate::workspace) fn adjust_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        if let Some(i) = self.selected {
            let done = self.auto_done(i);
            let auto = button("auto", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(if done {
                    IconName::Check
                } else {
                    IconName::WandSparkles
                }))
                .label(crate::t!("adjust-auto"))
                .tooltip(shortcuts::with_hint(
                    &crate::t!("adjust-auto-tooltip"),
                    "AutoAdjust",
                    cx,
                ))
                .on_click(cx.listener(|this, _, _, cx| this.auto_adjust(cx)));
            let (head, open) = self.header(
                "Adjust",
                IconName::SlidersHorizontal,
                Some(tid("auto", auto).into_any_element()),
                cx,
            );
            panel = panel.child(head);
            if open {
                // Gray documents have no color to adjust: saturation and balance are hidden.
                let setting = self.selected.map(|i| self.docs[i].setting());
                let gray = setting.as_ref().is_some_and(develop::is_gray);
                if let Some(setting) = &setting {
                    // Print has its Midtone in Levels only: here are its own tone sliders.
                    let here = |id| id != KnobId::Midtone || self.engine == EngineKind::Classic;
                    let adjust = KNOBS.iter().filter(|k| k.section == Section::Adjust);
                    for k in adjust.filter(|k| here(k.id)) {
                        panel = panel.children(self.knob_row(k.id, setting, cx));
                    }
                    panel = panel.children(self.apply_sliders_row(setting, cx));
                }
                if self.engine != EngineKind::Classic {
                    if gray {
                        let mix = setting.as_ref().map(develop::gray_mix).unwrap_or_default();
                        let mut seg = segmented(cx);
                        for (id, label, m) in [
                            (
                                "mix-lum",
                                crate::t!("gray-mix-luminance"),
                                GrayMix::Luminance,
                            ),
                            ("mix-red", crate::t!("gray-mix-red"), GrayMix::Red),
                            ("mix-green", crate::t!("gray-mix-green"), GrayMix::Green),
                            ("mix-blue", crate::t!("gray-mix-blue"), GrayMix::Blue),
                        ] {
                            seg =
                                seg.child(segment(id, &label, None, mix == m, false, cx).on_click(
                                    cx.listener(move |this, _, _, cx| this.set_gray_mix(m, cx)),
                                ));
                        }
                        panel = panel
                            .child(
                                div()
                                    .text_role(TextRole::Caption, cx)
                                    .text_color(p.muted)
                                    .pt_1()
                                    .child(crate::t!("gray-mix-title")),
                            )
                            .child(seg);
                    } else {
                        panel = panel
                            .child(div().pt_1().child(self.wb_pick_button(cx)))
                            .child(self.neutral_presets_row(false, cx));
                    }
                }
                panel = panel.children(self.auto_on_crop_row(cx));
            }
        }
        panel
    }
    /// The chips that pick the Develop tab's group of tools, over the tools' scroll.
    pub(in crate::workspace) fn develop_groups(&self, cx: &mut Context<Self>) -> Div {
        // While the setups show, no group is selected: a click on one shows its tools again.
        // With no picture open in Edit there is nothing to develop: the chips are disabled.
        let idle = self.edit_has_nothing();
        let current = (!self.setups_shelf_open()).then_some(self.settings.develop_group);
        let mut seg = segmented(cx);
        for g in DevelopGroup::ALL {
            seg = seg.child(
                segment(
                    SharedString::from(format!("devgroup-{}", g.id())),
                    &g.label(),
                    None,
                    current == Some(g),
                    idle,
                    cx,
                )
                .when(!idle, |s| {
                    s.on_click(cx.listener(move |this, _, _, cx| this.set_develop_group(g, cx)))
                }),
            );
        }
        div().flex_shrink_0().px_3().pt_2().pb_1().child(seg)
    }

    /// The shelf under the Develop tab's tools, which does not scroll away: Setups (which shows
    /// the setups in place of the tools), Reset, and copy and paste of
    /// adjustments.
    pub(in crate::workspace) fn develop_shelf(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let setups_open = self.setups_shelf_open();
        let shelf = div()
            .id("develop-shelf")
            .flex_shrink_0()
            .v_flex()
            .gap_1()
            .mx_3()
            .mb_2()
            .pt_2()
            .border_t_1()
            .border_color(p.border);
        let toggles = div().h_flex().gap_1().child(tid(
            "setups-toggle",
            button("setups-toggle", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::Bookmark))
                .label(crate::t!("section-setups"))
                .tooltip(crate::t!("develop-setups-tip"))
                .toggle_on(setups_open, IconName::Bookmark, cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_setups_shelf(cx))),
        ));
        let reset = tid(
            "reset-edits",
            button("reset-edits", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::RotateCcw))
                .label(crate::t!("adjust-reset"))
                .tooltip(shortcuts::with_hint(
                    &crate::t!("adjust-reset-tooltip"),
                    "ResetEdits",
                    cx,
                ))
                .disabled(self.selected.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.reset(Reset::Edits, cx))),
        );
        shelf
            .child(
                toggles
                    .justify_between()
                    .child(div().h_flex().child(reset).child(self.reset_menu(cx))),
            )
            .child(self.copy_paste_row(cx))
    }

    /// The menu next to Reset: each part on its own, and everything.
    fn reset_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        tid(
            "reset-menu",
            button("reset-menu", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::ChevronDown))
                .tooltip(crate::t!("adjust-reset-more"))
                .disabled(self.selected.is_none())
                .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                    menu = menu.action_context(focus.clone());
                    let parts: [Box<dyn Action>; 6] = [
                        Box::new(ResetCrops),
                        Box::new(ResetRotation),
                        Box::new(ResetFilmType),
                        Box::new(ResetConversion),
                        Box::new(ResetDustMarks),
                        Box::new(ResetRollFit),
                    ];
                    for a in parts {
                        menu = menu.menu(label_of(&*a), a);
                    }
                    menu.separator()
                        .menu(label_of(&ResetEverything), Box::new(ResetEverything))
                }),
        )
    }

    /// Copy, Paste and Paste some of the selected document's adjustments.
    fn copy_paste_row(&self, cx: &mut Context<Self>) -> Div {
        let copy = self.selected.is_some();
        let paste_reason = self
            .clipboard
            .is_none()
            .then(|| crate::t!("adjust-paste-unavailable"));
        div()
            .h_flex()
            .gap_1()
            .child(tid(
                "copy-adj",
                button("copy-adj", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::Clipboard))
                    .label(crate::t!("adjust-copy"))
                    .tooltip(shortcuts::with_hint(
                        &crate::t!("adjust-copy-tooltip"),
                        "CopySettings",
                        cx,
                    ))
                    .disabled(!copy)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_settings(cx))),
            ))
            .child(tid(
                "paste-adj",
                button("paste-adj", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::ClipboardPaste))
                    .label(crate::t!("adjust-paste"))
                    .tooltip(super::tip_with_reason(
                        shortcuts::with_hint(
                            &crate::t!("adjust-paste-tooltip"),
                            "PasteSettings",
                            cx,
                        ),
                        paste_reason.clone(),
                    ))
                    .disabled(self.clipboard.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.paste_settings(cx))),
            ))
            .child(tid(
                "paste-some",
                button("paste-some", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .label(crate::t!("adjust-paste-some"))
                    .tooltip(super::tip_with_reason(
                        shortcuts::with_hint(
                            &crate::t!("adjust-paste-some-tooltip"),
                            "PasteSettingsSelectively",
                            cx,
                        ),
                        paste_reason.clone(),
                    ))
                    .disabled(self.clipboard.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.open_paste_sheet(window, cx))),
            ))
    }
}

/// What the fade fit found: the dye that lost the most density, or that none did.
fn fade_note(fade: &develop::Fade) -> String {
    let (c, g) = fade
        .gamma
        .iter()
        .copied()
        .enumerate()
        .fold((0, 1.0), |a, (c, g)| if g > a.1 { (c, g) } else { a });
    if g < FADED {
        return crate::t!("fade-none");
    }
    let percent = (100.0 / g).round();
    match c {
        0 => crate::t!("fade-cyan", percent = percent),
        1 => crate::t!("fade-magenta", percent = percent),
        _ => crate::t!("fade-yellow", percent = percent),
    }
}

/// Strongest restoration under which a slide counts as unfaded: scene color alone moves the
/// fit by up to about 0.2.
const FADED: f32 = 1.25;
