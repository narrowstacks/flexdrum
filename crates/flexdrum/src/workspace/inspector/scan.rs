//! Capture: resolution, crops and where scans go.

use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::batch::{self, CropLook, EngineKind, Film, Resolution};
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{
    ButtonKind, ButtonSize, SelectionExt, Unavailable, button, checkbox, segment, segmented,
    select_chrome, select_content, tool_button,
};
use crate::workspace::shortcuts;
use crate::workspace::testid::tid;
use crate::workspace::{Aspect, Workspace};

/// Size limits offered for one 3F, MB; None for no limit.
const SIZE_LIMITS_MB: [Option<u32>; 7] = [
    None,
    Some(100),
    Some(250),
    Some(500),
    Some(1000),
    Some(2000),
    Some(4000),
];

/// The line under the resolution control: what a scan makes now, and a hint or warning.
pub(in crate::workspace) struct Readout {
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
    /// The holder, resolution and zoom.
    pub(in crate::workspace) fn scan_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // Scan settings, kept near the top so the resolution is always in view.
        let (head, open) = self.header("Scan", IconName::ScanLine, None, cx);
        panel = panel.child(head);
        if open {
            panel = panel.child(div().pb_1p5().child(self.holder_pill(cx)));
            let res = self.resolution_dropdown(cx);
            panel = panel
                .child(res)
                .child(self.size_limit_dropdown(cx))
                .child(self.scan_readout(cx))
                .child(
                    div().pt_1p5().child(tid(
                        "zoom",
                        checkbox("zoom")
                            .label("Zoom lens to crop (true resolution)")
                            .checked(self.zoom)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.set_zoom(*checked, cx)
                            })),
                    )),
                )
                .child(
                    div().pt_1().child(tid(
                        "autofocus",
                        checkbox("autofocus")
                            .label("Autofocus before each scan")
                            .checked(self.settings.autofocus)
                            .tooltip(
                                "Sweeps the focus on the crop's most detailed line, as FlexColor's \
                                 auto focus on final scan. Adds a few seconds per scan. Not yet \
                                 checked on a real 848.",
                            )
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.settings.autofocus = *checked;
                                this.save_settings(cx)
                            })),
                    )),
                );
            panel = panel.child(div().pt_1p5().child(self.check_focus_button(cx)));
            panel = panel.child(div().pt_1().child(self.scan_detail_button(cx)));
            panel = panel.child(
                div().pt_1().child(tid(
                    "preview-and-scan",
                    button("preview-and-scan", ButtonKind::Ghost, ButtonSize::Small, cx)
                        .icon(icon(IconName::ScanLine))
                        .label("Preview and scan")
                        .tooltip(shortcuts::with_hint(
                            "Preview, then scan the crops at once: for holder after holder",
                            "PreviewAndScan",
                            cx,
                        ))
                        .unavailable(!self.can_scan())
                        .on_click(cx.listener(|this, _, _, cx| this.preview_and_scan(cx))),
                )),
            );
        }
        panel
    }

    /// The largest 3F a scan may write: Off or a size in MB (FlexColor's Scan 3F size limit).
    fn size_limit_dropdown(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.batch.size_limit_mb;
        let label = match current {
            None => "No size limit".to_string(),
            Some(mb) => format!(
                "Size limit: {}",
                batch::format_bytes(u64::from(mb) * 1_000_000)
            ),
        };
        let this = cx.entity().downgrade();
        let trigger = select_chrome(
            button("size-limit", ButtonKind::Ghost, ButtonSize::Small, cx),
            false,
            cx,
        )
        .child(select_content(
            IconName::HardDriveDownload,
            false,
            label,
            cx,
        ))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            menu = menu.min_w(px(200.));
            for limit in SIZE_LIMITS_MB {
                let name = match limit {
                    None => "No limit".to_string(),
                    Some(mb) => batch::format_bytes(u64::from(mb) * 1_000_000),
                };
                let id = format!("size-limit-{}", limit.unwrap_or(0));
                let this = this.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        let p = palette(cx);
                        tid(
                            id.clone(),
                            div()
                                .text_role_with(TextRole::Body, &p)
                                .numeric()
                                .child(name.clone()),
                        )
                    })
                    .checked(current == limit)
                    .on_click(move |_, _, cx| {
                        this.update(cx, |this, cx| {
                            this.settings.batch.size_limit_mb = limit;
                            this.save_settings(cx);
                        })
                        .ok();
                    }),
                );
            }
            menu
        });
        tid("size-limit", div().child(trigger)).into_any_element()
    }

    /// The selected crop's own film type and conversion: two dropdowns, "As batch" first.
    fn crop_look_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let n = self.crop_sel?;
        let i = self.selected?;
        let look = self.docs[i].crops().get(n)?.look;
        let films: Vec<(&'static str, String, Option<Film>)> = std::iter::once((
            "batch",
            format!("As batch ({})", super::super::film_name(self.film)),
            None,
        ))
        .chain(
            FILMS
                .iter()
                .map(|&(k, f)| (k, super::super::film_name(f).to_string(), Some(f))),
        )
        .collect();
        let engines: Vec<(&'static str, String, Option<EngineKind>)> =
            std::iter::once(("batch", format!("As batch ({})", self.engine.label()), None))
                .chain(EngineKind::ALL.map(|e| (e.code(), e.label().to_string(), Some(e))))
                .collect();
        let film_label = films
            .iter()
            .find(|(_, _, f)| *f == look.film)
            .map(|(_, l, _)| l.clone())
            .unwrap_or_default();
        let engine_label = engines
            .iter()
            .find(|(_, _, e)| *e == look.engine)
            .map(|(_, l, _)| l.clone())
            .unwrap_or_default();
        let this = cx.entity().downgrade();
        let film_menu = {
            let this = this.clone();
            select_chrome(
                button("crop-film", ButtonKind::Ghost, ButtonSize::Small, cx),
                false,
                cx,
            )
            .child(select_content(IconName::Film, false, film_label, cx))
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                menu = menu.min_w(px(200.));
                for (key, name, film) in films.clone() {
                    let this = this.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            let p = palette(cx);
                            tid(
                                format!("crop-film-{key}"),
                                div().text_role_with(TextRole::Body, &p).child(name.clone()),
                            )
                        })
                        .checked(look.film == film)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |this, cx| {
                                this.set_crop_look(n, CropLook { film, ..look }, cx)
                            })
                            .ok();
                        }),
                    );
                }
                menu
            })
        };
        let engine_menu = select_chrome(
            button("crop-engine", ButtonKind::Ghost, ButtonSize::Small, cx),
            false,
            cx,
        )
        .child(select_content(IconName::Layers, false, engine_label, cx))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            menu = menu.min_w(px(200.));
            for (key, name, engine) in engines.clone() {
                let this = this.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        let p = palette(cx);
                        tid(
                            format!("crop-engine-{key}"),
                            div().text_role_with(TextRole::Body, &p).child(name.clone()),
                        )
                    })
                    .checked(look.engine == engine)
                    .on_click(move |_, _, cx| {
                        this.update(cx, |this, cx| {
                            this.set_crop_look(n, CropLook { engine, ..look }, cx)
                        })
                        .ok();
                    }),
                );
            }
            menu
        });
        let p = palette(cx);
        Some(
            div()
                .v_flex()
                .mt_1()
                .gap_0p5()
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(format!("Crop {} develops as", n + 1)),
                )
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .child(tid("crop-film", div().flex_1().min_w_0().child(film_menu)))
                        .child(tid(
                            "crop-engine",
                            div().flex_1().min_w_0().child(engine_menu),
                        )),
                ),
        )
    }

    /// The resolution as a dropdown like the holder's: the current dpi on the button, every
    /// choice in the menu with what it means. Above native needs zoom, so those are disabled
    /// without it.
    fn resolution_dropdown(&self, cx: &mut Context<Self>) -> AnyElement {
        let native = self.native_dpi();
        let mut choices = batch::resolution_choices(native, self.zoom);
        choices.sort_by(|a, b| a.dpi.total_cmp(&b.dpi));
        let current = self.resolution;
        let label = match current {
            Resolution::Native => format!("{native:.0} dpi (native)"),
            Resolution::Dpi(d) => format!("{d:.0} dpi"),
            Resolution::Percent(p) => format!("{p} % of native"),
        };
        let this = cx.entity().downgrade();
        let trigger = select_chrome(
            button("res-dropdown", ButtonKind::Ghost, ButtonSize::Small, cx),
            false,
            cx,
        )
        .child(select_content(
            IconName::ScanLine,
            false,
            format!("Resolution: {label}"),
            cx,
        ))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            menu = menu.min_w(px(220.));
            for c in &choices {
                let (id, meaning) = match c.resolution {
                    Resolution::Native => ("res-Native".to_string(), "native"),
                    Resolution::Dpi(d) if d > native && !c.enabled => {
                        (format!("res-{d:.0}"), "needs Zoom lens")
                    }
                    Resolution::Dpi(d) if d > native => (format!("res-{d:.0}"), "optical zoom"),
                    Resolution::Dpi(d) => (format!("res-{d:.0}"), "lower"),
                    Resolution::Percent(p) => (format!("res-pct-{p}"), "of native"),
                };
                let name = match c.resolution {
                    Resolution::Percent(p) => format!("{p} %  ({:.0} dpi)", c.dpi),
                    _ => format!("{:.0} dpi", c.dpi),
                };
                let r = c.resolution;
                let this = this.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        let p = palette(cx);
                        tid(
                            id.clone(),
                            div()
                                .h_flex()
                                .w_full()
                                .justify_between()
                                .gap_3()
                                .numeric()
                                .child(div().text_role_with(TextRole::Body, &p).child(name.clone()))
                                .child(
                                    div()
                                        .text_role_with(TextRole::Caption, &p)
                                        .text_color(p.muted)
                                        .child(meaning),
                                ),
                        )
                    })
                    .checked(current == r)
                    .disabled(!c.enabled)
                    .on_click(move |_, _, cx| {
                        this.update(cx, |this, cx| this.set_resolution(r, cx)).ok();
                    }),
                );
            }
            menu
        });
        tid("res-dropdown", div().child(trigger)).into_any_element()
    }

    /// What the Scan button would scan now, in one line, with why the dpi differs from the one
    /// asked for.
    pub(in crate::workspace) fn resolution_readout(&self) -> Readout {
        let out = self.output_format();
        let jobs = self.jobs();
        let total = self.batch_estimate(&jobs, out);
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
            Resolution::Native | Resolution::Percent(_) => None,
            Resolution::Dpi(d) => Some(d),
        };
        let limited = jobs.iter().filter(|j| j.limited).count();
        let over = self.settings.batch.max_bytes().map_or(0, |max| {
            jobs.iter()
                .filter(|j| j.estimate(out).is_some_and(|e| e.bytes_3f > max))
                .count()
        });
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
        } else if over > 0 {
            warn = true;
            hint = Some((
                if jobs.len() == 1 {
                    format!("Over the size limit even at {lo:.0} dpi, the lowest step")
                } else {
                    format!("{over} crops over the size limit even at the lowest step")
                },
                true,
            ));
        } else if limited > 0 {
            hint = Some((
                if jobs.len() == 1 {
                    format!("Lowered to {lo:.0} dpi to fit the size limit")
                } else {
                    format!("{limited} crops lowered to fit the size limit")
                },
                false,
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
        // No room for it on the output disk outweighs every other hint.
        if let Some(free) = self.disk_short_for(total.bytes_3f) {
            warn = true;
            hint = Some((
                format!(
                    "Not enough disk space: {} free on the output disk",
                    batch::format_bytes(free)
                ),
                true,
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
    pub(in crate::workspace) fn scan_readout(&self, cx: &App) -> Div {
        let p = palette(cx);
        let r = self.resolution_readout();
        let mut d = div()
            .v_flex()
            .gap_0p5()
            .pt_1p5()
            .text_role(TextRole::Caption, cx)
            .numeric()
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
        if let Some(w) = total.memory_warning(self.budget) {
            d = d.child(div().text_color(p.warn).child(w));
        }
        d
    }

    /// Aspect, orientation and the crop list of the selected preview.
    pub(in crate::workspace) fn crops_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        if self.is_preview_selected() {
            let (head, open) = self.header_with_help(
                "Crops",
                IconName::Crop,
                Some(
                    "Drag on the preview to add crops. Without crops the whole frame is scanned."
                        .into(),
                ),
                None,
                cx,
            );
            panel = panel.child(head);
            if open {
                // Nine presets: three rows of three in one control.
                let mut aspects = segmented(cx).flex_wrap();
                for (label, a) in Aspect::PRESETS {
                    aspects = aspects.child(
                        segment(
                            SharedString::from(format!("aspect-{label}")),
                            label,
                            None,
                            self.aspect == a,
                            a == Aspect::Frame && self.frame_aspect().is_none(),
                            cx,
                        )
                        .min_w(px(80.))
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
                                shortcuts::with_hint("Rotate all crops left", "RotateAllLeft", cx),
                            )
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.orient_all(-1, cx))),
                        ))
                        .child(tid(
                            "crops-rotate-right",
                            tool_button(
                                "crops-rotate-right",
                                IconName::RotateCwSquare,
                                shortcuts::with_hint(
                                    "Rotate all crops right",
                                    "RotateAllRight",
                                    cx,
                                ),
                            )
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.orient_all(1, cx))),
                        ));
                }
                let aspects = div().v_flex().child(aspects).child(orient_row);
                panel = panel.child(aspects).child(self.detect_row(cx));
                if !crops.is_empty() {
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
                                    .text_role(TextRole::Caption, cx)
                                    .numeric()
                                    .cursor_pointer()
                                    .selected_row(sel, cx)
                                    .when(!sel, |d| d.hover(|d| d.bg(p.hover)))
                                    .child(div().flex_1().min_w_0().truncate().child({
                                        // Size as the scan comes out, place on the film.
                                        let (ow, oh) = c.output_cm((wcm, hcm));
                                        let turn = c.orient.label();
                                        let own = [
                                            c.look.film.map(short_film),
                                            c.look.engine.map(EngineKind::label),
                                        ]
                                        .into_iter()
                                        .flatten()
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                        format!(
                                            "{}   {ow:.1} x {oh:.1} cm   at {:.1}, {:.1}{}{}{}",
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
                                            },
                                            if own.is_empty() {
                                                String::new()
                                            } else {
                                                format!("   {own}")
                                            }
                                        )
                                    }))
                                    .child(
                                        div()
                                            .h_flex()
                                            .flex_shrink_0()
                                            .child(tid(
                                                format_args!("crop-rotl-{n}"),
                                                tool_button(
                                                    ("crop-rotl", n),
                                                    IconName::RotateCcw,
                                                    shortcuts::with_hint(
                                                        "Rotate this crop's scan left",
                                                        "RotateLeft",
                                                        cx,
                                                    ),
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
                                                    shortcuts::with_hint(
                                                        "Rotate this crop's scan right",
                                                        "RotateRight",
                                                        cx,
                                                    ),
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
                    if let Some(rows) = self.crop_entry_rows(cx) {
                        panel = panel.child(rows);
                    }
                    if let Some(row) = self.crop_look_row(cx) {
                        panel = panel.child(row);
                    }
                }
            }
        }
        panel
    }

    /// Where scans go.
    pub(in crate::workspace) fn output_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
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
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_role(TextRole::Caption, cx)
                                .child(folder),
                        )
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
        panel
    }
}

/// Film types a crop can take, with their test id keys.
const FILMS: [(&str, Film); 4] = [
    ("positive", Film::Positive),
    ("negative", Film::ColorNegative),
    ("bw-negative", Film::BwNegative),
    ("bw-positive", Film::BwPositive),
];

/// The film type as the Develop tab's segments name it.
fn short_film(f: Film) -> &'static str {
    match f {
        Film::Positive => "Positive",
        Film::ColorNegative => "Color neg",
        Film::BwNegative => "B&W neg",
        Film::BwPositive => "B&W pos",
    }
}
