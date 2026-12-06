//! The toolbar, the frames panel, the adjustments panel, the filmstrip, the status bar, and
//! the window layout that holds them.

use flexdrum_imaging::develop::{self, GrayMix};
use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::workflow::{EngineKind, Film};
use flextight::frames::{FORMAT_GROUPS, FRAMES_848, Frame, format_group};
use flextight::optics;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Selectable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{Aspect, JobState, Kind, SaveState, Sheet, Workspace};
use crate::batch::{self, OutputFormat, Resolution};
use crate::icons::IconName;
use crate::session::{Command, Source};
use crate::theme::{
    TextRole, TextRoleExt, badge, icon, palette, section_header, segment, segmented, tool_button,
};

/// The line under the resolution control: what a scan makes now, and a hint or warning.
pub(super) struct Readout {
    /// "3200 dpi · 7992 x 14364 px · 689 MB · ~8 min".
    pub line: String,
    /// The scan does not get the dpi asked for, or zoom falls back.
    pub warn: bool,
    /// What the holder allows, or why the dpi differs; and whether it is a warning.
    pub hint: Option<(String, bool)>,
    /// File sizes.
    pub sizes: Option<String>,
}

impl Workspace {
    fn toggle_section(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(name) {
            self.collapsed.insert(name.to_string());
        }
        self.save_settings(cx);
    }

    /// A collapsible section header; returns whether the body should be drawn.
    pub(super) fn header(
        &self,
        title: &'static str,
        icon_name: IconName,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> (Div, bool) {
        let collapsed = self.collapsed.contains(title);
        let h = section_header(
            SharedString::from(format!("section-{title}")),
            title,
            Some(icon_name),
            Some(collapsed),
            cx,
        )
        .flex_1()
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(title, cx)));
        (
            div().h_flex().items_end().child(h).children(trailing),
            !collapsed,
        )
    }

    fn divider(cx: &App) -> Div {
        div().w(px(1.)).h(px(20.)).mx_1().bg(palette(cx).border)
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let can_scan = self.can_scan();
        let doc = self.selected.is_some();
        let mut bar = div()
            .h_flex()
            .gap_1()
            .px_2()
            .py_1p5()
            .border_b_1()
            .border_color(p.border)
            .bg(p.panel)
            .items_center();
        let in_library = self.library.open;
        bar = bar
            .child(tid(
                "library",
                Button::new("library")
                    .small()
                    .when(in_library, |b| b.primary())
                    .when(!in_library, |b| b.ghost())
                    .icon(icon(IconName::LibraryBig))
                    .label(if in_library {
                        "Back to scanning"
                    } else {
                        "Library"
                    })
                    .tooltip("Browse every scan you made or opened")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_library(cx))),
            ))
            .child(Self::divider(cx));
        match &self.connected {
            Some((name, serial)) => {
                bar = bar
                    .child(
                        div()
                            .h_flex()
                            .gap_1p5()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .bg(p.raised)
                            .text_xs()
                            .child(div().size(px(7.)).rounded_full().bg(if self.busy {
                                p.warn
                            } else {
                                p.ok
                            }))
                            .child(format!("{name} {serial}")),
                    )
                    .child(tid(
                        "disconnect",
                        tool_button("disconnect", IconName::Unplug, "Disconnect").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.session.send(Command::Disconnect);
                                cx.notify();
                            }),
                        ),
                    ));
            }
            None => {
                for (i, d) in self.devices.iter().enumerate() {
                    let info = d.clone();
                    bar = bar.child(tid(
                        format_args!("dev-{i}"),
                        Button::new(("dev", i))
                            .small()
                            .primary()
                            .icon(icon(IconName::Cable))
                            .label(format!("Connect {} {}", d.vendor, d.product))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.connect_device(info.clone(), window, cx)
                            })),
                    ));
                }
                // The start card has its own, bigger "Use simulator".
                bar = bar
                    .when(!self.shows_start_card(), |b| {
                        b.child(tid(
                            "sim",
                            Button::new("sim")
                                .small()
                                .icon(icon(IconName::Cpu))
                                .label("Use simulator")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.session.send(Command::Connect(Source::Simulator));
                                    cx.notify();
                                })),
                        ))
                    })
                    .child(tid(
                        "rescan",
                        tool_button("rescan", IconName::ScanSearch, "Find scanners")
                            .on_click(cx.listener(|this, _, _, cx| this.find_scanners(cx))),
                    ));
            }
        }
        bar = bar
            .child(Self::divider(cx))
            .child(tid(
                "preview",
                Button::new("preview")
                    .small()
                    .icon(icon(IconName::Eye))
                    .label("Preview")
                    .tooltip("Preview (Cmd/Ctrl P)")
                    .disabled(!can_scan)
                    .on_click(cx.listener(|this, _, _, cx| this.start_preview(cx))),
            ))
            .child(tid(
                "scan",
                Button::new("scan")
                    .small()
                    .primary()
                    .icon(icon(IconName::ScanLine))
                    .child(self.scan_button_content())
                    .tooltip("Scan (Cmd/Ctrl R)")
                    .loading(self.scan_running())
                    .disabled(!can_scan && !self.scan_running())
                    .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
            ))
            .when(self.busy, |b| {
                b.child(tid(
                    "cancel",
                    Button::new("cancel")
                        .small()
                        .danger()
                        .label("Cancel")
                        .tooltip("Cancel (Esc)")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.session.cancel();
                            this.status = "Canceling...".into();
                            cx.notify();
                        })),
                ))
            })
            .child(div().flex_1())
            .child(tid(
                "open",
                tool_button(
                    "open",
                    IconName::FolderOpen,
                    "Open 3F or TIFF... (Cmd/Ctrl O)",
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_files(cx))),
            ))
            .child(tid(
                "save",
                tool_button("save", IconName::Save, "Save 3F (Cmd/Ctrl S)")
                    .disabled(!doc)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            ))
            .child(tid(
                "save-fc",
                tool_button(
                    "save-fc",
                    IconName::HardDriveDownload,
                    "Save for FlexColor 4.8...",
                )
                .disabled(!doc)
                .on_click(cx.listener(|this, _, _, cx| this.save_selected(Flavor::FlexColor, cx))),
            ))
            .child(tid(
                "export",
                tool_button("export", IconName::ImageDown, "Export... (Cmd/Ctrl E)")
                    .disabled(!doc)
                    .on_click(cx.listener(|this, _, _, cx| this.export_selected(cx))),
            ))
            // The panels these toggle are not in the Library.
            .when(!in_library, |b| {
                b.child(Self::divider(cx))
                    .child(tid(
                        "toggle-left",
                        tool_button("toggle-left", IconName::PanelLeft, "Frames panel")
                            .selected(self.settings.show_left)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.show_left = !this.settings.show_left;
                                this.save_settings(cx);
                            })),
                    ))
                    .child(tid(
                        "toggle-strip",
                        tool_button("toggle-strip", IconName::PanelBottom, "Filmstrip")
                            .selected(self.settings.show_filmstrip)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.show_filmstrip = !this.settings.show_filmstrip;
                                this.save_settings(cx);
                            })),
                    ))
                    .child(tid(
                        "toggle-right",
                        tool_button("toggle-right", IconName::PanelRight, "Adjustments panel")
                            .selected(self.settings.show_right)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.show_right = !this.settings.show_right;
                                this.save_settings(cx);
                            })),
                    ))
            })
            .child(tid(
                "settings",
                tool_button("settings", IconName::Settings, "Settings (Cmd/Ctrl ,)").on_click(
                    cx.listener(|this, _, window, cx| {
                        this.open_sheet(Sheet::Preferences, window, cx)
                    }),
                ),
            ));
        bar
    }

    fn frame_row(
        &self,
        id: impl Into<ElementId>,
        f: Frame,
        label: String,
        indent: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        // Shown to the nearest 10: custom widths land a few dpi off the standard frames.
        let dpi =
            (optics::take_one_dpi(optics::clamp_field_width(f.width_mode1)) / 10.0).round() * 10.0;
        let selected = f.id == self.frame.id;
        div()
            .id(id)
            .h_flex()
            .justify_between()
            .pl(px(if indent { 22. } else { 10. }))
            .pr_2()
            .py(px(3.))
            .rounded(px(5.))
            .text_sm()
            .cursor_pointer()
            .when(selected, |d| {
                d.bg(p.accent_soft)
                    .text_color(p.fg)
                    .border_l_2()
                    .border_color(p.accent)
            })
            .when(!selected, |d| d.hover(|d| d.bg(p.hover)))
            .child(div().truncate().child(label))
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child(format!("{dpi:.0} dpi")),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.frame = f;
                this.refresh_menus(cx);
                cx.notify();
            }))
    }

    pub(super) fn left_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut list = div()
            .id("frames")
            .flex_1()
            .overflow_y_scroll()
            .v_flex()
            .gap_px()
            .pb_3();
        for g in FORMAT_GROUPS {
            let collapsed = self.collapsed.contains(g);
            let name = g.to_string();
            list = list.child(
                section_header(
                    SharedString::from(format!("group-{g}")),
                    g,
                    None,
                    Some(collapsed),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(&name, cx))),
            );
            if collapsed {
                continue;
            }
            for (i, f) in FRAMES_848
                .iter()
                .enumerate()
                .filter(|(_, f)| format_group(f) == g)
            {
                list = list.child(tid(
                    format_args!("frame-{i}"),
                    self.frame_row(("frame", i), *f, f.name.to_string(), false, cx),
                ));
            }
            let holders: Vec<_> = self
                .profiles
                .read(cx)
                .store
                .holders
                .iter()
                .filter(|h| h.group() == g)
                .cloned()
                .collect();
            for h in holders {
                let id = h.id;
                list = list.child(
                    div()
                        .h_flex()
                        .justify_between()
                        .pl(px(10.))
                        .pt_1()
                        .text_sm()
                        .child(
                            div()
                                .h_flex()
                                .gap_1()
                                .min_w_0()
                                .child(icon(IconName::Frame).xsmall().text_color(p.muted))
                                .child(div().truncate().child(match h.code {
                                    Some(c) => format!("{}  ({c:04X})", h.name),
                                    None => h.name.clone(),
                                })),
                        )
                        .child(
                            tool_button(
                                ("edit-holder", id as usize),
                                IconName::SlidersHorizontal,
                                "Edit holder",
                            )
                            .xsmall()
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.open_editor(id, window, cx),
                            )),
                        ),
                );
                for (n, f) in h.frames().into_iter().enumerate() {
                    let label = h.apertures[n].name.clone();
                    list = list.child(self.frame_row(
                        ("custom-frame", f.id as usize),
                        f,
                        label,
                        true,
                        cx,
                    ));
                }
            }
        }

        // New / import, at the end of the list.
        let collapsed = self.collapsed.contains("Custom holders");
        list = list.child(
            section_header("group-custom", "Custom holders", None, Some(collapsed), cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_section("Custom holders", cx))),
        );
        if !collapsed {
            if self.profiles.read(cx).store.holders.is_empty() {
                list = list.child(div().px_2().text_xs().text_color(p.muted).child("Your own holders and frames appear with the standard ones, under the format you choose."));
            }
            list = list.child(
                div()
                    .v_flex()
                    .items_start()
                    .gap_1()
                    .px_2()
                    .pt_1()
                    .child(tid("new-holder", Button::new("new-holder")
                            .xsmall()
                            .icon(icon(IconName::Plus))
                            .label("New from selected")
                            .tooltip("Start a custom holder from the selected frame's size and position")
                            .on_click(cx.listener(|this, _, window, cx| this.new_holder(window, cx))),))
                    .child(tid("import-holders", Button::new("import-holders")
                            .xsmall()
                            .ghost()
                            .icon(icon(IconName::FolderOpen))
                            .label("Import FlexColor...")
                            .tooltip("Bring custom frames and holders over from FlexColor's \"FlexColor Frame Preferences.xml\"")
                            .on_click(cx.listener(|this, _, _, cx| this.import_holders(cx))),)),
            );
        }

        let auto = self.settings.auto_detect_holder;
        let note = match (&self.detected, auto) {
            (Some(d), true) => format!("{d}. Preview reads the holder again."),
            (None, true) => "Preview reads the holder's code and picks the frame.".to_string(),
            (_, false) => format!("Previewing {} as chosen below.", self.frame.name),
        };
        let warn = auto
            && self
                .detected
                .as_ref()
                .is_some_and(|d| !d.starts_with("Holder:"));
        div()
            .v_flex()
            .w(px(232.))
            .flex_shrink_0()
            .h_full()
            .px_2()
            .border_r_1()
            .border_color(p.border)
            .bg(p.panel)
            .child(section_header(
                "holder-head",
                "Holder",
                Some(IconName::Frame),
                None,
                cx,
            ))
            .child(tid(
                "auto-holder",
                Checkbox::new("auto-holder")
                    .label("Detect holder automatically")
                    .checked(auto)
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_auto_detect(cx))),
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(if warn { p.warn } else { p.muted })
                    .pt_1()
                    .pb_1()
                    .child(note),
            )
            .child(list)
    }

    pub(super) fn slider_row(
        &self,
        id: &'static str,
        label: &str,
        value: String,
        s: &Entity<SliderState>,
        neutral: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let entity = s.clone();
        div()
            .v_flex()
            .gap_1()
            .py_1()
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .text_xs()
                    .child(label.to_string())
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_role(TextRole::Caption, cx)
                                    .numeric()
                                    .text_color(p.muted)
                                    .child(value),
                            )
                            .child(tid(
                                format_args!("reset-{id}"),
                                tool_button(
                                    SharedString::from(format!("reset-{id}")),
                                    IconName::RefreshCw,
                                    "Reset",
                                )
                                .xsmall()
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.reset_slider(&entity, neutral, window, cx)
                                    },
                                )),
                            )),
                    ),
            )
            .child(tid(
                format_args!("slider-{id}"),
                super::sliders::slider(s, None, cx),
            ))
    }

    pub(super) fn right_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut panel = div()
            .id("adjust")
            .v_flex()
            .w(px(300.))
            .flex_shrink_0()
            .h_full()
            .px_3()
            .pb_4()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(p.border)
            .bg(p.panel);

        // Several documents picked in the filmstrip.
        if self.marked.len() > 1 {
            panel = panel.child(
                div()
                    .mt_3()
                    .p_2()
                    .rounded(px(6.))
                    .bg(p.accent_soft)
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(format!("{} documents selected", self.marked.len())),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(tid(
                                "sync",
                                Button::new("sync")
                                    .xsmall()
                                    .icon(icon(IconName::Copy))
                                    .label("Apply these adjustments to all")
                                    .on_click(cx.listener(|this, _, _, cx| this.sync_marked(cx))),
                            ))
                            .child(tid(
                                "close-marked",
                                tool_button(
                                    "close-marked",
                                    IconName::X,
                                    "Close selected (Cmd/Ctrl W)",
                                )
                                .xsmall()
                                .on_click(cx.listener(|this, _, _, cx| this.close_marked(cx))),
                            )),
                    ),
            );
        }

        if let (true, Some(hist)) = (
            self.settings.show_histogram,
            self.selected.and_then(|i| self.docs[i].histogram.clone()),
        ) {
            let (head, open) = self.header("Histogram", IconName::ChartColumn, None, cx);
            panel = panel.child(head);
            if open {
                panel = panel.child(self.histogram_view(hist, cx));
            }
        }
        // Scan settings, kept near the top so the resolution is always in view.
        let (head, open) = self.header("Scan", IconName::ScanLine, None, cx);
        panel = panel.child(head);
        if open {
            let native = self.native_dpi();
            let mut res = segmented(cx);
            for c in batch::resolution_choices(native, self.zoom) {
                let (id, label) = match c.resolution {
                    Resolution::Native => ("res-Native".to_string(), format!("Native {native:.0}")),
                    Resolution::Dpi(d) => (format!("res-{d:.0}"), format!("{d:.0}")),
                };
                let selected = self.resolution == c.resolution;
                let r = c.resolution;
                let dpi = c.dpi;
                let seg = segment(
                    SharedString::from(id),
                    &label,
                    None,
                    selected,
                    !c.enabled,
                    cx,
                )
                .px_1p5();
                res = res.child(if c.enabled {
                    seg.on_click(cx.listener(move |this, _, _, cx| this.set_resolution(r, cx)))
                } else {
                    // Above native the lens has to zoom in on a crop: shown, not selectable.
                    seg.tooltip(move |window, cx| {
                        Tooltip::new(format!(
                            "{dpi:.0} dpi needs Zoom lens to crop, above this holder's native {native:.0} dpi"
                        ))
                        .build(window, cx)
                    })
                });
            }
            panel = panel.child(res).child(self.scan_readout(cx)).child(
                div().pt_1p5().child(tid(
                    "zoom",
                    Checkbox::new("zoom")
                        .label("Zoom lens to crop (true resolution)")
                        .checked(self.zoom)
                        .on_click(
                            cx.listener(|this, checked: &bool, _, cx| this.set_zoom(*checked, cx)),
                        ),
                )),
            );
        }

        let pos = self.film.is_positive();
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
        let (head, open) = self.header("Conversion", IconName::Layers, None, cx);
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
            panel = panel.child(seg).child(div().text_xs().text_color(p.muted).pt_1p5().child(match self.engine {
                EngineKind::Classic if pos => "FlexColor 4.8's own correction. Print and Flat are negative conversions.",
                EngineKind::Classic => "FlexColor 4.8's own correction, as in the original app.",
                EngineKind::Print => "Film base removed in density space, print-like contrast.",
                EngineKind::Flat => "Flat, unclipped positive to finish in other software.",
            }));
        }

        if self.selected.is_some() {
            let auto = Button::new("auto")
                .xsmall()
                .ghost()
                .icon(icon(IconName::WandSparkles))
                .label("Auto")
                .tooltip("Fit to this image again (Cmd/Ctrl L)")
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
                            cx,
                        ))
                        .child(self.slider_row(
                            "bri",
                            "Brightness",
                            format!("{:.0}", val(&s.brightness, cx)),
                            &s.brightness,
                            0.0,
                            cx,
                        ));
                } else {
                    panel = panel.child(self.bipolar_slider_row(
                        "exp",
                        "Exposure",
                        format!("{:+.2} EV", val(&s.exposure, cx)),
                        &s.exposure,
                        0.0,
                        cx,
                    ));
                    if self.engine == EngineKind::Print {
                        panel = panel.child(self.slider_row(
                            "pcon",
                            "Contrast",
                            format!("{:.2}", val(&s.print_contrast, cx)),
                            &s.print_contrast,
                            1.0,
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
                                    .text_xs()
                                    .text_color(p.muted)
                                    .pt_1()
                                    .child("Gray from"),
                            )
                            .child(seg);
                    } else {
                        panel = panel
                            .child(self.bipolar_slider_row(
                                "red",
                                "Cyan / Red",
                                format!("{:+.3}", val(&s.red, cx)),
                                &s.red,
                                0.0,
                                cx,
                            ))
                            .child(self.bipolar_slider_row(
                                "green",
                                "Magenta / Green",
                                format!("{:+.3}", val(&s.green, cx)),
                                &s.green,
                                0.0,
                                cx,
                            ))
                            .child(self.bipolar_slider_row(
                                "blue",
                                "Yellow / Blue",
                                format!("{:+.3}", val(&s.blue, cx)),
                                &s.blue,
                                0.0,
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
                        .child(tid("copy-adj", Button::new("copy-adj").xsmall().ghost().icon(icon(IconName::Clipboard)).label("Copy").tooltip("Copy adjustments (Shift Cmd/Ctrl C)").disabled(!copy).on_click(cx.listener(|this, _, _, cx| this.copy_settings(cx)))))
                        .child(tid("paste-adj", Button::new("paste-adj")
                                .xsmall()
                                .ghost()
                                .icon(icon(IconName::ClipboardPaste))
                                .label("Paste")
                                .tooltip("Paste adjustments onto the selected documents (Shift Cmd/Ctrl V)")
                                .disabled(self.clipboard.is_none())
                                .on_click(cx.listener(|this, _, _, cx| this.paste_settings(cx))),)),
                );
            }
        }

        if self.is_preview_selected() {
            let (head, open) = self.header("Crops", IconName::Crop, None, cx);
            panel = panel.child(head);
            if open {
                // Eight presets: two rows of four in one control.
                let mut aspects = segmented(cx).flex_wrap();
                for (label, a) in Aspect::PRESETS {
                    aspects = aspects.child(
                        segment(
                            SharedString::from(format!("aspect-{label}")),
                            label,
                            None,
                            self.aspect == a,
                            false,
                            cx,
                        )
                        .min_w(px(56.))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_aspect(a, cx))),
                    );
                }
                let mut orient = segmented(cx).child(
                    segment(
                        "landscape",
                        "Landscape",
                        Some(IconName::RectangleHorizontal),
                        !self.portrait,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_portrait(false, cx))),
                );
                orient = orient.child(
                    segment(
                        "portrait",
                        "Portrait",
                        Some(IconName::RectangleVertical),
                        self.portrait,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_portrait(true, cx))),
                );
                let mut orient_row = div().h_flex().gap_1().pt_1p5().child(orient.flex_1());
                let i = self.selected.unwrap_or(0);
                let crops = self.docs[i].crops().to_vec();
                if !crops.is_empty() {
                    orient_row = orient_row
                        .child(tid(
                            "crops-rotate-left",
                            tool_button(
                                "crops-rotate-left",
                                IconName::RotateCcwSquare,
                                "Rotate all crops left (Alt Cmd/Ctrl [)",
                            )
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.orient_all(-1, cx))),
                        ))
                        .child(tid(
                            "crops-rotate-right",
                            tool_button(
                                "crops-rotate-right",
                                IconName::RotateCwSquare,
                                "Rotate all crops right (Alt Cmd/Ctrl ])",
                            )
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.orient_all(1, cx))),
                        ));
                }
                let aspects = div().v_flex().child(aspects).child(orient_row);
                panel = panel.child(aspects).child(self.detect_row(cx));
                if crops.is_empty() {
                    panel = panel.child(div().text_xs().text_color(p.muted).pt_1p5().child("Drag on the preview to add crops. Without crops the whole frame is scanned."));
                } else {
                    let (wcm, hcm) = self.docs[i].size_cm();
                    for (n, c) in crops.iter().enumerate() {
                        let sel = self.crop_sel == Some(n);
                        panel =
                            panel.child(tid(
                                format_args!("crop-row-{n}"),
                                div()
                                    .id(("crop-row", n))
                                    .h_flex()
                                    .justify_between()
                                    .mt_1()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(5.))
                                    .text_xs()
                                    .cursor_pointer()
                                    .when(sel, |d| d.bg(p.accent_soft))
                                    .hover(|d| d.bg(p.hover))
                                    .child({
                                        // Size as the scan comes out, place on the film.
                                        let (ow, oh) = c.output_cm((wcm, hcm));
                                        let turn = c.orient.label();
                                        format!(
                                            "{}   {ow:.1} x {oh:.1} cm   at {:.1}, {:.1}{}{}",
                                            n + 1,
                                            c.x * wcm,
                                            c.y * hcm,
                                            if turn.is_empty() {
                                                String::new()
                                            } else {
                                                format!("   {turn}")
                                            },
                                            if c.skew == 0.0 {
                                                String::new()
                                            } else {
                                                format!("   {:+.1}°", c.skew)
                                            }
                                        )
                                    })
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_shrink_0()
                                            .child(tid(
                                                format_args!("crop-rotl-{n}"),
                                                tool_button(
                                                    ("crop-rotl", n),
                                                    IconName::RotateCcw,
                                                    "Rotate this crop's scan left (Cmd/Ctrl [)",
                                                )
                                                .xsmall()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.crop_sel = Some(n);
                                                    this.orient(-1, false, cx)
                                                })),
                                            ))
                                            .child(tid(
                                                format_args!("crop-rotr-{n}"),
                                                tool_button(
                                                    ("crop-rotr", n),
                                                    IconName::RotateCw,
                                                    "Rotate this crop's scan right (Cmd/Ctrl ])",
                                                )
                                                .xsmall()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.crop_sel = Some(n);
                                                    this.orient(1, false, cx)
                                                })),
                                            ))
                                            .child(tid(
                                                format_args!("crop-del-{n}"),
                                                tool_button(
                                                    ("crop-del", n),
                                                    IconName::Trash,
                                                    "Remove crop",
                                                )
                                                .xsmall()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.remove_crop(n, cx)
                                                })),
                                            )),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.crop_sel = Some(n);
                                        this.refresh_menus(cx);
                                        cx.notify();
                                    })),
                            ));
                    }
                }
            }
        }

        // Where scans go.
        let (head, open) = self.header("Output", IconName::FolderOpen, None, cx);
        panel = panel.child(head);
        if open {
            let out = self.output_dir();
            let folder = out
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| out.display().to_string());
            panel = panel
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .child(icon(IconName::FolderOpen).xsmall().text_color(p.muted))
                        .child(div().flex_1().min_w_0().truncate().text_xs().child(folder))
                        .child(tid(
                            "out-choose",
                            tool_button(
                                "out-choose",
                                IconName::FolderCog,
                                "Choose output folder...",
                            )
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.choose_output_dir(cx))),
                        ))
                        .child(tid(
                            "out-reveal",
                            tool_button("out-reveal", IconName::Eye, "Show output folder")
                                .xsmall()
                                .on_click(cx.listener(|this, _, _, cx| this.reveal_output(cx))),
                        )),
                )
                .child(self.names_link(cx));
        }

        if self.is_preview_selected() {
            let jobs = self.jobs();
            let title = "Batch";
            let (head, open) = self.header(
                title,
                IconName::ListOrdered,
                Some(
                    badge(format!("{}", jobs.len()), p.raised, p.muted)
                        .mb_1p5()
                        .into_any_element(),
                ),
                cx,
            );
            panel = panel.child(head);
            if open {
                let out = self.output_format();
                for job in jobs {
                    let line = job.detail();
                    let est = job.estimate(out);
                    let name = job.name;
                    panel = panel.child(
                        div()
                            .v_flex()
                            .py_0p5()
                            .child(div().text_xs().child(name))
                            .child(div().text_xs().text_color(p.muted).child(line))
                            .when_some(est, |d, e| {
                                d.child(div().text_xs().text_color(p.muted).child(e.size_line(out)))
                                    .child(div().text_xs().text_color(p.muted).child(e.time_line()))
                                    .children(e.warnings.iter().map(|w| {
                                        div().text_xs().text_color(p.warn).child(w.text())
                                    }))
                            }),
                    );
                }
            }
        }

        if !self.queue.is_empty() {
            let active = self
                .queue
                .iter()
                .filter(|q| {
                    matches!(
                        q.state,
                        JobState::Waiting | JobState::Scanning | JobState::Saving
                    )
                })
                .count();
            let clear = Button::new("queue-clear")
                .xsmall()
                .ghost()
                .label("Clear finished")
                .on_click(cx.listener(|this, _, _, cx| this.clear_finished_jobs(cx)));
            let (head, open) = self.header(
                "Queue",
                IconName::Clock,
                Some(tid("queue-clear", clear).into_any_element()),
                cx,
            );
            panel = panel.child(head);
            if open {
                if active > 0 {
                    panel = panel.child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .pb_1()
                            .child(format!("{active} to go")),
                    );
                }
                for q in &self.queue {
                    let (ic, color, state) = match &q.state {
                        JobState::Waiting => (IconName::Clock, p.muted, "waiting".to_string()),
                        JobState::Scanning => (
                            IconName::LoaderCircle,
                            p.accent,
                            self.progress
                                .as_ref()
                                .map(|(f, m)| format!("{m} ({:.0}% of batch)", f * 100.0))
                                .unwrap_or("scanning".into()),
                        ),
                        JobState::Saving => (IconName::Save, p.accent, "saving".into()),
                        JobState::Done(_) => (IconName::CircleCheck, p.ok, "saved".into()),
                        JobState::Failed(e) => (IconName::CircleX, p.danger, e.clone()),
                        JobState::Canceled => (IconName::CircleX, p.muted, "canceled".into()),
                        JobState::Removed => (IconName::CircleX, p.muted, "removed".into()),
                    };
                    let id = q.id;
                    let action: Option<AnyElement> = match &q.state {
                        JobState::Waiting => Some(
                            tool_button(
                                ("job-remove", id as usize),
                                IconName::X,
                                "Remove from queue",
                            )
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_job(id, cx)))
                            .into_any_element(),
                        ),
                        JobState::Done(path) => {
                            let path = path.clone();
                            Some(
                                tool_button(
                                    ("job-reveal", id as usize),
                                    IconName::FolderOpen,
                                    "Show file",
                                )
                                .xsmall()
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path)))
                                .into_any_element(),
                            )
                        }
                        _ => None,
                    };
                    panel = panel.child(
                        div()
                            .h_flex()
                            .gap_1p5()
                            .py_0p5()
                            .child(icon(ic).xsmall().text_color(color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .v_flex()
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .child(format!("{}. {}", q.id, q.name)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(p.muted)
                                            .child(format!("{}  {}", state, q.detail)),
                                    ),
                            )
                            .children(action),
                    );
                }
            }
        }
        let panel = self.roll_section(panel, cx);
        let panel = self.history_section(panel, cx);
        let panel = self.sharpening_section(panel, cx);
        let panel = self.negative_section(panel, cx);
        let panel = self.dust_section(panel, cx);
        let panel = self.densitometer_section(panel, cx);
        self.info_section(panel, cx)
    }

    /// Samples and depth of what this scan will be exported as (the app exports 16-bit TIFFs).
    pub(super) fn output_format(&self) -> OutputFormat {
        OutputFormat {
            gray: self.film.is_gray(),
            bits: 16,
        }
    }

    /// What the Scan button would scan now, in one line, with why the dpi differs from the one
    /// asked for.
    pub(super) fn resolution_readout(&self) -> Readout {
        let out = self.output_format();
        let jobs = self.jobs();
        let total = batch::estimate_batch(&jobs, out);
        let mut hint = match (&self.resolution_note, self.zoom) {
            (Some(n), _) => Some((n.clone(), true)),
            (None, false) => Some((format!("Up to {:.0} dpi with zoom", batch::MAX_DPI), false)),
            (None, true) => Some((
                format!("Zoom: up to {:.0} dpi on a centered crop", batch::MAX_DPI),
                false,
            )),
        };
        if total.jobs == 0 {
            return Readout {
                line: "Nothing to scan with these settings.".into(),
                warn: false,
                hint,
                sizes: None,
            };
        }
        let dpis: Vec<f32> = jobs
            .iter()
            .filter_map(|j| j.plan.as_ref().ok().map(|p| p.dpi))
            .collect();
        let lo = dpis.iter().copied().fold(f32::MAX, f32::min);
        let hi = dpis.iter().copied().fold(0.0, f32::max);
        let dpi = if hi - lo < 1.0 {
            format!("{lo:.0} dpi")
        } else {
            format!("{lo:.0}-{hi:.0} dpi")
        };
        let what = match jobs.as_slice() {
            [job] => job.estimate(out).map_or_else(String::new, |e| {
                format!(" \u{b7} {} x {} px", e.output.0, e.output.1)
            }),
            _ => format!(" \u{b7} {} crops", total.jobs),
        };
        let line = format!(
            "{dpi}{what} \u{b7} {} \u{b7} ~{}",
            batch::format_bytes(total.bytes_3f),
            batch::format_duration(total.seconds)
        );
        let asked = match self.resolution {
            Resolution::Native => None,
            Resolution::Dpi(d) => Some(d),
        };
        let fallbacks = jobs.iter().filter(|j| j.note.is_some()).count();
        let mut warn = false;
        if fallbacks > 0 {
            // Zoom falling back explains a lower dpi too, so it comes first.
            warn = true;
            hint = Some((
                if jobs.len() == 1 {
                    format!("Crop off center: no zoom, scans at {lo:.0} dpi")
                } else {
                    format!("{fallbacks} crops off center: scanned without zoom")
                },
                true,
            ));
        } else if let Some(d) = asked.filter(|&d| lo < d - 1.0) {
            warn = true;
            let has_crops = self
                .target_preview()
                .is_some_and(|i| !self.docs[i].crops().is_empty());
            hint = Some((
                if self.zoom && !has_crops {
                    format!("Draw a crop to zoom in: scans at {lo:.0} dpi")
                } else {
                    format!("Crop too wide for {d:.0}: scans at {lo:.0} dpi")
                },
                true,
            ));
        } else if let Some(d) = asked.filter(|&d| lo > d + 1.0)
            && self.resolution_note.is_none()
        {
            hint = Some((
                format!("{d:.0} is not an optical step: scans at {lo:.0} dpi"),
                false,
            ));
        }
        Readout {
            line,
            warn,
            hint,
            sizes: Some(format!(
                "3F {}, TIFF {} {}",
                batch::format_bytes(total.bytes_3f),
                out.label(),
                batch::format_bytes(total.bytes_tiff)
            )),
        }
    }

    /// The readout under the resolution control, and size warnings.
    fn scan_readout(&self, cx: &App) -> Div {
        let p = palette(cx);
        let r = self.resolution_readout();
        let mut d = div()
            .v_flex()
            .gap_0p5()
            .pt_1p5()
            .text_xs()
            .text_color(p.muted)
            .child(tid(
                "res-readout",
                div()
                    .font_semibold()
                    .text_color(if r.warn { p.warn } else { p.fg })
                    .child(r.line),
            ))
            .when_some(r.hint, |d, (text, warn)| {
                d.child(div().when(warn, |d| d.text_color(p.warn)).child(text))
            })
            .when_some(r.sizes, |d, s| d.child(s));
        let total = batch::estimate_batch(&self.jobs(), self.output_format());
        for w in &total.warnings {
            d = d.child(div().text_color(p.warn).child(w.text()));
        }
        if let Some(w) = batch::physical_memory().and_then(|ram| total.memory_warning(ram)) {
            d = d.child(div().text_color(p.warn).child(w));
        }
        d
    }

    pub(super) fn is_preview_selected(&self) -> bool {
        self.selected.is_some_and(|i| self.docs[i].is_preview())
    }

    pub(super) fn filmstrip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut strip = div()
            .id("filmstrip")
            .h_flex()
            .h(px(128.))
            .flex_shrink_0()
            .px_2()
            .gap_2()
            .items_center()
            .overflow_x_scroll()
            .border_t_1()
            .border_color(p.border)
            .bg(p.panel);
        if self.docs.is_empty() {
            return strip.child(div().text_xs().text_color(p.muted).px_2().child("Previews and scans appear here. Click to show one; Cmd/Ctrl-click or Shift-click to pick several."));
        }
        for (i, d) in self.docs.iter().enumerate() {
            let selected = self.selected == Some(i);
            let marked = self.marked.contains(&d.id);
            let id = d.id;
            let (tag, color): (String, Hsla) = match (d.kind(), &d.save) {
                (Kind::Preview { .. }, _) => match d.crops().len() {
                    0 => ("no crops yet".into(), p.muted),
                    1 => ("1 crop".into(), p.accent),
                    n => (format!("{n} crops"), p.accent),
                },
                (_, SaveState::Saving) => ("saving...".into(), p.muted),
                (_, SaveState::Failed(_)) => ("NOT SAVED".into(), p.danger),
                (Kind::Scan { path: Some(_) }, SaveState::Saved) => ("3F saved".into(), p.ok),
                _ => ("3F".into(), p.muted),
            };
            // Inside a tray (a preview with crops) the picture gives up the tray's padding.
            let thumb_h = if d.crops().is_empty() { 78.0 } else { 70.0 };
            let thumb = match &d.rendered {
                Some(r) => div()
                    .w_full()
                    .h(px(thumb_h))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(p.viewer)
                    .child(
                        img(ImageSource::Render(r.clone()))
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Contain),
                    ),
                None => div().w_full().h(px(thumb_h)).rounded(px(4.)).bg(p.raised),
            };
            let is_preview = d.is_preview();
            // Each picture says what it is: a preview (screen only), or an output file, with
            // its type and whether it is safely written.
            let (badge_icon, badge_text, badge_bg, badge_fg) = match (d.kind(), &d.save) {
                (Kind::Preview { .. }, _) => (
                    IconName::Eye,
                    "PREVIEW".to_string(),
                    gpui_kit::black().opacity(0.7),
                    gpui_kit::white(),
                ),
                (Kind::Scan { path }, save) => {
                    let ext = path
                        .as_ref()
                        .and_then(|p| p.extension())
                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default();
                    let kind = match ext.as_str() {
                        "fff" | "3f" | "" => "3F".to_string(),
                        "tif" | "tiff" => "TIFF".to_string(),
                        e => e.to_ascii_uppercase(),
                    };
                    match save {
                        SaveState::Failed(_) => {
                            (IconName::TriangleAlert, kind, p.danger, gpui_kit::white())
                        }
                        SaveState::Saving => (
                            IconName::LoaderCircle,
                            kind,
                            gpui_kit::black().opacity(0.7),
                            gpui_kit::white(),
                        ),
                        _ if d.is_dirty() => (IconName::Save, kind, p.warn, gpui_kit::black()),
                        _ => (IconName::Check, kind, p.ok, gpui_kit::black()),
                    }
                }
            };
            let thumb = thumb.relative().child(
                div()
                    .absolute()
                    .left(px(4.))
                    .bottom(px(4.))
                    .h_flex()
                    .gap_1()
                    .px_1p5()
                    .rounded(px(4.))
                    .bg(badge_bg)
                    .text_color(badge_fg)
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(badge_icon).xsmall())
                    .child(badge_text),
            );
            let thumb = thumb.children(if d.crops().is_empty() && is_preview {
                self.job_ring(id, None, cx)
            } else {
                None
            });
            // Where the previews end and the output files begin.
            if !is_preview && i > 0 && self.docs[i - 1].is_preview() {
                strip = strip.child(
                    div()
                        .flex_shrink_0()
                        .v_flex()
                        .items_center()
                        .gap_1()
                        .h(px(104.))
                        .px_1()
                        .child(div().w(px(1.)).flex_1().bg(p.border))
                        .child(
                            icon(IconName::HardDriveDownload)
                                .small()
                                .text_color(p.muted),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.muted)
                                .child("FILES"),
                        )
                        .child(div().w(px(1.)).flex_1().bg(p.border)),
                );
            }
            let cell = div()
                .id(("doc", i))
                .relative()
                .v_flex()
                .gap_0p5()
                .w(px(148.))
                .p(px(4.))
                .rounded(px(7.))
                .cursor_pointer()
                .border_2()
                .border_color(if selected && self.crop_sel.is_none() {
                    p.accent
                } else if selected || marked {
                    p.accent.opacity(0.45)
                } else {
                    gpui_kit::transparent_black()
                })
                .when(is_preview, |d| d.bg(p.raised))
                .when(marked && !selected, |d| d.bg(p.accent_soft))
                .hover(|d| d.bg(p.hover))
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    this.click_doc(i, ev.modifiers(), cx);
                    this.sync_sliders(window, cx);
                }))
                .child(thumb)
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .text_xs()
                        .when(d.is_dirty(), |r| {
                            r.child(div().text_color(p.warn).child("\u{25CF}"))
                        })
                        .child(div().flex_1().min_w_0().truncate().child(d.name.clone())),
                )
                .child(div().text_xs().text_color(color).child(tag))
                .child(tid(
                    format_args!("doc-close-{i}"),
                    div()
                        .id(("doc-close", i))
                        .absolute()
                        .top(px(6.))
                        .right(px(6.))
                        .size(px(18.))
                        .rounded_full()
                        .bg(gpui_kit::black().opacity(0.6))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|d| d.bg(p.danger))
                        .child(icon(IconName::X).xsmall().text_color(gpui_kit::white()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_docs(vec![id], cx);
                        })),
                ));
            let cell = tid(format_args!("doc-{i}"), cell);
            if d.crops().is_empty() {
                strip = strip.child(cell);
                continue;
            }
            // A preview and the crops drawn on it share a tray: the preview first, then an
            // arrow, then its crops.
            let mut tray = div()
                .h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .p(px(3.))
                .rounded(px(10.))
                .border_1()
                .border_color(p.accent.opacity(0.3))
                .bg(p.accent.opacity(0.05))
                .child(cell)
                .child(
                    icon(IconName::ChevronRight)
                        .small()
                        .text_color(p.accent.opacity(0.7)),
                );
            for n in 0..d.crops().len() {
                tray = tray.child(self.crop_cell(i, n, cx));
            }
            strip = strip.child(tid(format_args!("doc-group-{i}"), tray));
        }
        strip
    }

    /// A filmstrip cell for crop `n` of preview `i`: the crop as it will scan, before it is
    /// scanned. Clicking shows the preview zoomed onto it.
    fn crop_cell(&self, i: usize, n: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let d = &self.docs[i];
        let c = d.crops()[n];
        let selected = self.selected == Some(i) && self.crop_sel == Some(n);
        let scanning = self
            .live
            .as_ref()
            .and_then(|l| l.on_preview)
            .is_some_and(|(doc, lc)| doc == d.id && lc == c);
        let (wcm, hcm) = d.size_cm();
        let (ow, oh) = c.output_cm((wcm, hcm));
        let turn = c.relative_to(d.orientation()).label();
        let thumb = match d.crop_thumb(n, 220) {
            Some(r) => div()
                .w_full()
                .h(px(64.))
                .rounded(px(4.))
                .overflow_hidden()
                .bg(p.viewer)
                .child(
                    img(ImageSource::Render(r))
                        .w_full()
                        .h_full()
                        .object_fit(ObjectFit::Contain),
                ),
            None => div().w_full().h(px(64.)).rounded(px(4.)).bg(p.raised),
        };
        let thumb = thumb.relative().child(
            div()
                .absolute()
                .left(px(4.))
                .top(px(4.))
                .size(px(16.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.accent)
                .text_color(p.accent_fg)
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .child(format!("{}", n + 1)),
        );
        let thumb = thumb.children(self.job_ring(d.id, Some(c), cx));
        let cell = div()
            .id(("crop-cell", i * 1000 + n))
            .relative()
            .v_flex()
            .gap_0p5()
            .w(px(108.))
            .p(px(4.))
            .rounded(px(7.))
            .cursor_pointer()
            .border_2()
            .map(|d| {
                if selected {
                    d.border_color(p.accent).bg(p.accent_soft)
                } else {
                    d.border_dashed().border_color(p.accent.opacity(0.5))
                }
            })
            .hover(|d| d.bg(p.hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.click_crop(i, n, cx);
                this.sync_sliders(window, cx);
            }))
            .child(thumb)
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .text_xs()
                    .child(icon(IconName::Crop).xsmall().text_color(p.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("Crop {}", n + 1)),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .text_color(if scanning { p.accent } else { p.muted })
                    .child(if scanning {
                        "scanning...".to_string()
                    } else if turn.is_empty() {
                        format!("{ow:.1} x {oh:.1} cm")
                    } else {
                        format!("{ow:.1} x {oh:.1} cm, {turn}")
                    }),
            )
            .child(tid(
                format_args!("crop-cell-close-{i}-{n}"),
                div()
                    .id(("crop-cell-close", i * 1000 + n))
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .size(px(18.))
                    .rounded_full()
                    .bg(gpui_kit::black().opacity(0.6))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|d| d.bg(p.danger))
                    .child(icon(IconName::X).xsmall().text_color(gpui_kit::white()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.selected != Some(i) {
                            this.select(Some(i), cx);
                        }
                        this.remove_crop(n, cx);
                    })),
            ));
        tid(format_args!("crop-cell-{i}-{n}"), cell)
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut bar = div()
            .h_flex()
            .px_3()
            .py_1()
            .gap_3()
            .text_xs()
            .border_t_1()
            .border_color(p.border)
            .bg(p.panel)
            .child(
                div()
                    .h_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .bg(if self.connected.is_some() {
                                p.ok
                            } else {
                                p.muted.opacity(0.5)
                            }),
                    )
                    .child(match &self.connected {
                        Some((n, s)) => format!("{n} {s}"),
                        None => "Not connected".to_string(),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(p.muted)
                    .child(self.status.clone()),
            );
        if let Some((f, msg)) = &self.progress {
            bar = bar
                .child(div().child(format!("{msg} {:.0}%", f * 100.0)))
                .child(
                    div()
                        .w(px(160.))
                        .h(px(6.))
                        .rounded_full()
                        .bg(p.raised)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(p.accent)
                                .w(px(160. * f.clamp(0.0, 1.0))),
                        ),
                );
        }
        bar
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::render::free_unused_images(window, cx);
        self.ensure_clip_overlays(cx);
        // The frame can change from many places (holder detection, the frame list, a profile).
        self.keep_resolution_offered();
        if std::mem::take(&mut self.pending_slider_sync) {
            self.sync_sliders(window, cx);
        }
        self.sync_roll_inputs(window, cx);
        self.library_frame(window, cx);
        // Shortcuts need focus inside the window; nothing focused (at start, or after a field
        // went away) means the workspace takes it.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        if let Some((editor, _)) = &self.editor {
            let b = self.backdrop();
            editor.clone().update(cx, |e, cx| e.set_backdrop(b, cx));
        }
        let p = palette(cx);
        let sheet = self.sheet_layer(window, cx);
        if self.regions.is_none() {
            self.regions = Some(super::regions::Regions::new(&cx.entity(), cx));
        }
        let r = self.regions.as_ref().expect("regions made above");
        let main = div()
            .h_flex()
            .flex_1()
            .min_h_0()
            .when(self.library.open, |d| d.child(r.library()))
            .when(!self.library.open && self.settings.show_left, |d| {
                d.child(r.left())
            })
            .when(!self.library.open, |d| match &self.editor {
                Some((e, _)) => d.child(div().flex_1().min_w_0().h_full().child(e.clone())),
                None => d.child(r.viewer()),
            })
            // The holder editor has its own sidebar; adjustments don't apply to it.
            .when(
                !self.library.open && self.settings.show_right && self.editor.is_none(),
                |d| d.child(r.right()),
            );
        let body = div()
            .track_focus(&self.focus)
            .key_context("Workspace")
            .relative()
            .v_flex()
            .size_full()
            .bg(p.app)
            .text_color(p.fg)
            .child(self.toolbar(cx))
            .child(main)
            .when(self.settings.show_filmstrip && !self.library.open, |d| {
                d.child(r.filmstrip())
            })
            .child(self.status_bar(cx))
            .children(sheet);
        self.action_handlers(body, cx)
    }
}
