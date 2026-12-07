//! Develop: film, conversion and the adjustment sliders.

use flexdrum_imaging::develop::{self, GrayMix};
use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Fill, button, segment, segmented};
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
            panel = panel.child(seg);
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
            EngineKind::Classic if pos => {
                "FlexColor 4.8's own correction. Print and Flat are negative conversions."
            }
            EngineKind::Classic => "FlexColor 4.8's own correction, as in the original app.",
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
                let disabled = pos && e != EngineKind::Classic;
                seg = seg.child(
                    segment(id, label, None, self.engine == e, disabled, cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_engine(e, cx))),
                );
            }
            panel = panel.child(seg);
        }
        panel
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
                    "Fit to this image again",
                    "AutoAdjust",
                    cx,
                ))
                .on_click(cx.listener(|this, _, _, cx| this.refit(cx)));
            let (head, open) = self.header(
                "Adjust",
                IconName::SlidersHorizontal,
                Some(tid("auto", auto).into_any_element()),
                cx,
            );
            panel = panel.child(head);
            if open {
                let s = &self.sliders;
                let val = |e: &Entity<SliderState>, cx: &App| e.read(cx).value().start();
                // Gray documents have no color to adjust: saturation and balance are hidden.
                let setting = self.selected.map(|i| self.docs[i].setting());
                let gray = setting.as_ref().is_some_and(develop::is_gray);
                if self.engine == EngineKind::Classic {
                    if !gray {
                        panel = panel.child(self.slider_row(
                            "sat",
                            "Saturation",
                            format!("{:.0}", val(&s.saturation, cx)),
                            &s.saturation,
                            0.0,
                            Fill::Left,
                            cx,
                        ));
                    }
                    panel = panel
                        .child(self.slider_row(
                            "con",
                            "Contrast",
                            format!("{:.0}", val(&s.contrast, cx)),
                            &s.contrast,
                            0.0,
                            Fill::Left,
                            cx,
                        ))
                        .child(self.slider_row(
                            "bri",
                            "Brightness",
                            format!("{:.0}", val(&s.brightness, cx)),
                            &s.brightness,
                            0.0,
                            Fill::Left,
                            cx,
                        ));
                } else {
                    panel = panel.child(self.slider_row(
                        "exp",
                        "Exposure",
                        format!("{:+.2} EV", val(&s.exposure, cx)),
                        &s.exposure,
                        0.0,
                        Fill::Neutral,
                        cx,
                    ));
                    if self.engine == EngineKind::Print {
                        panel = panel.child(self.slider_row(
                            "pcon",
                            "Contrast",
                            format!("{:.2}", val(&s.print_contrast, cx)),
                            &s.print_contrast,
                            1.0,
                            Fill::Left,
                            cx,
                        ));
                    }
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
                            .child(self.slider_row(
                                "red",
                                "Cyan / Red",
                                format!("{:+.3}", val(&s.red, cx)),
                                &s.red,
                                0.0,
                                Fill::Neutral,
                                cx,
                            ))
                            .child(self.slider_row(
                                "green",
                                "Magenta / Green",
                                format!("{:+.3}", val(&s.green, cx)),
                                &s.green,
                                0.0,
                                Fill::Neutral,
                                cx,
                            ))
                            .child(self.slider_row(
                                "blue",
                                "Yellow / Blue",
                                format!("{:+.3}", val(&s.blue, cx)),
                                &s.blue,
                                0.0,
                                Fill::Neutral,
                                cx,
                            ))
                            .child(div().pt_1().child(self.wb_pick_button(cx)));
                    }
                }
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
                        )),
                );
            }
        }
        panel
    }
}
