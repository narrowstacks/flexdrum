//! Develop: film, conversion and the adjustment sliders.

use flexdrum_imaging::develop::{self, GrayMix};
use flexdrum_imaging::knobs::{KNOBS, Section};
use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, checkbox, segment, segmented};
use crate::workspace::Workspace;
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
            let mut seg = segmented(cx);
            for (id, label, f) in [
                ("film-pos", "Positive", Film::Positive),
                ("film-neg", "Color neg", Film::ColorNegative),
                ("film-bw", "B&W neg", Film::BwNegative),
                ("film-bwpos", "B&W pos", Film::BwPositive),
            ] {
                seg = seg.child(
                    segment(id, label, None, self.film == f, false, cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_film(f, cx))),
                );
            }
            panel = panel.child(seg).child(
                div().pt_1p5().child(tid(
                    "film-auto",
                    checkbox("film-auto")
                        .label("Auto: pick from each preview")
                        .checked(self.film_auto)
                        .on_click(
                            cx.listener(|this, on: &bool, _, cx| this.set_film_auto(*on, cx)),
                        ),
                )),
            );
            if self.film_auto {
                let p = palette(cx);
                // What Auto picked, and that a film type picks by hand.
                let (text, warn) = match self.film_guess {
                    Some(g) if g.sure => (
                        format!(
                            "Picked {} ({}). Pick another film type to override.",
                            crate::workspace::film_name(g.film),
                            g.why
                        ),
                        false,
                    ),
                    Some(g) => (
                        format!(
                            "Could not tell ({}): {} kept.",
                            g.why,
                            crate::workspace::film_name(g.film)
                        ),
                        true,
                    ),
                    None => ("The next preview picks the film type.".into(), false),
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
        let pos = self.film.is_positive();
        let help = match self.engine {
            EngineKind::Classic => "FlexColor 4.8's own correction, as in the original app.",
            EngineKind::Print if pos => {
                "White balance in linear light, soft highlights that keep their hue, nothing clipped."
            }
            EngineKind::Print => "Film base removed in density space, print-like contrast.",
            EngineKind::Flat => "Flat, unclipped positive to finish in other software.",
        };
        let (head, open) =
            self.header_with_help("Conversion", IconName::Layers, Some(help.into()), None, cx);
        panel = panel.child(head);
        if open {
            let mut seg = segmented(cx);
            for (id, label, e) in [
                ("eng-classic", "FlexColor", EngineKind::Classic),
                ("eng-print", "Print", EngineKind::Print),
                ("eng-flat", "Flat", EngineKind::Flat),
            ] {
                seg = seg.child(
                    segment(id, label, None, self.engine == e, false, cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_engine(e, cx))),
                );
            }
            panel = panel.child(seg);
            panel = self.fade_row(panel, cx);
        }
        panel
    }

    /// Faded-dye restoration, for color slides on Print or Flat: the toggle, and which dye the
    /// fit finds faded.
    fn fade_row(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(fade) = self
            .selected
            .and_then(|i| develop::fade(&self.docs[i].setting()))
        else {
            return panel;
        };
        let on = fade.restore > 0.0;
        panel = panel.child(
            div().pt_1p5().child(tid(
                "fade-restore",
                checkbox("fade-restore")
                    .label("Restore faded dyes")
                    .checked(on)
                    .on_click(cx.listener(|this, on: &bool, _, cx| this.set_fade_restore(*on, cx))),
            )),
        );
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
        if self.selected.is_some() {
            let auto = button("auto", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::WandSparkles))
                .label("Auto")
                .tooltip(shortcuts::with_hint(
                    "Fit levels (or film base and ranges) to the selected crop or the whole image",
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
                    for k in KNOBS.iter().filter(|k| k.section == Section::Adjust) {
                        panel = panel.children(self.knob_row(k.id, setting, cx));
                    }
                }
                if self.engine != EngineKind::Classic {
                    if gray {
                        let mix = setting.as_ref().map(develop::gray_mix).unwrap_or_default();
                        let mut seg = segmented(cx);
                        for (id, label, m) in [
                            ("mix-lum", "Luminance", GrayMix::Luminance),
                            ("mix-red", "Red", GrayMix::Red),
                            ("mix-green", "Green", GrayMix::Green),
                            ("mix-blue", "Blue", GrayMix::Blue),
                        ] {
                            seg =
                                seg.child(segment(id, label, None, mix == m, false, cx).on_click(
                                    cx.listener(move |this, _, _, cx| this.set_gray_mix(m, cx)),
                                ));
                        }
                        panel = panel
                            .child(
                                div()
                                    .text_role(TextRole::Caption, cx)
                                    .text_color(p.muted)
                                    .pt_1()
                                    .child("Gray from"),
                            )
                            .child(seg);
                    } else {
                        panel = panel
                            .child(div().pt_1().child(self.wb_pick_button(cx)))
                            .child(self.neutral_presets_row(false, cx));
                    }
                }
                panel = panel.children(self.auto_on_crop_row(cx));
                let copy = self.selected.is_some();
                panel = panel.child(
                    div()
                        .h_flex()
                        .gap_1()
                        .pt_1()
                        .child(tid(
                            "copy-adj",
                            button("copy-adj", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                                .icon(icon(IconName::Clipboard))
                                .label("Copy")
                                .tooltip(shortcuts::with_hint(
                                    "Copy adjustments",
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
                                .label("Paste")
                                .tooltip(shortcuts::with_hint(
                                    "Paste adjustments onto the selected documents",
                                    "PasteSettings",
                                    cx,
                                ))
                                .disabled(self.clipboard.is_none())
                                .on_click(cx.listener(|this, _, _, cx| this.paste_settings(cx))),
                        ))
                        .child(tid(
                            "paste-some",
                            button("paste-some", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                                .label("Paste some...")
                                .tooltip(shortcuts::with_hint(
                                    "Choose which groups of adjustments to paste",
                                    "PasteSettingsSelectively",
                                    cx,
                                ))
                                .disabled(self.clipboard.is_none())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_paste_sheet(window, cx)
                                })),
                        )),
                );
            }
        }
        panel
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
        return "No faded dye found.".into();
    }
    let dye = ["Cyan", "Magenta", "Yellow"][c];
    format!(
        "{dye} dye looks faded: about {:.0} % of its density left.",
        100.0 / g
    )
}

/// Strongest restoration under which a slide counts as unfaded: scene color alone moves the
/// fit by up to about 0.2.
const FADED: f32 = 1.25;
