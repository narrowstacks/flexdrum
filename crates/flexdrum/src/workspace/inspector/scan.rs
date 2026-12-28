//! Capture: resolution, crops and where scans go.

use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::batch::{self, CropLook, EngineKind, Film, Resolution};
use crate::icons::IconName;
use crate::t;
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
    /// The TIFF size (the line has the 3F size).
    pub sizes: Option<String>,
}

impl Workspace {
    /// Whether the scan settings describe a real holder: a scanner is connected or there is a
    /// preview to scan from (the one the footer's Scan button uses). Else the Scan section and
    /// the footer show no holder, resolution, size or time (issue 708).
    pub(in crate::workspace) fn scan_settings_known(&self) -> bool {
        self.connected.is_some() || self.target_preview().is_some()
    }

    /// The holder and the resolution, fixed at the top of the Scan panel: every scan needs
    /// them, so no scroll and no closed section hides them (issue 712). With no scanner and no
    /// preview they would describe a holder that nobody put in (issue 708): one line says what
    /// comes first. What is wrong with these settings shows here too. `line` ends the block when no histogram follows it.
    pub(in crate::workspace) fn scan_core(&self, line: bool, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let block = div().v_flex().flex_shrink_0().px_3().pt_3();
        let block = if self.scan_settings_known() {
            let warnings = self.scan_warnings();
            let warn = !warnings.is_empty();
            block
                .gap_1p5()
                .child(self.holder_pill(cx))
                .child(self.resolution_dropdown(warn, cx))
                .when(warn, |d| {
                    d.child(tid(
                        "scan-warnings",
                        div()
                            .v_flex()
                            .gap_0p5()
                            .text_role(TextRole::Caption, cx)
                            .numeric()
                            .text_color(p.warn)
                            .children(warnings),
                    ))
                })
        } else {
            block.child(tid(
                "scan-no-scanner",
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(crate::t!("scan-connect-first")),
            ))
        };
        block.when(line, |d| {
            d.child(div().mt_2().mb_1().h(px(1.)).bg(p.border))
        })
    }

    /// The scan options used less than the holder and the resolution (`scan_core`): the size
    /// that they give, the size limit, zoom, autofocus and the test scans.
    pub(in crate::workspace) fn scan_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let model = self.model();
        let (head, open) = self.header("Scan", IconName::ScanLine, None, cx);
        panel = panel.child(head);
        if open {
            // The saved settings show also with no scanner; the size and time need one.
            panel = panel
                .child(self.size_limit_dropdown(cx))
                .when(self.scan_settings_known(), |d| {
                    d.child(self.scan_readout(cx))
                })
                // Some models cannot zoom to a crop, and some have no autofocus.
                .when(model.zooms_to_crop(), |d| {
                    d.child(
                        div().pt_1p5().child(tid(
                            "zoom",
                            checkbox("zoom")
                                .label(crate::t!("scan-zoom-lens"))
                                .checked(self.zoom)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.set_zoom(*checked, cx)
                                })),
                        )),
                    )
                })
                .when(model.has_autofocus(), |d| {
                    d.child(
                        div().pt_1().child(tid(
                            "autofocus",
                            checkbox("autofocus")
                                .label(crate::t!("scan-autofocus"))
                                .checked(self.settings.autofocus)
                                .tooltip(crate::t!("scan-autofocus-tooltip"))
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.settings.autofocus = *checked;
                                    this.save_settings(cx)
                                })),
                        )),
                    )
                });
            // Framed buttons, so they read as actions and not as labels (issue 713).
            panel = panel.child(
                div()
                    .pt_1p5()
                    .h_flex()
                    .gap_1()
                    .when(model.has_autofocus(), |d| {
                        d.child(self.check_focus_button(cx))
                    })
                    .child(self.scan_detail_button(cx)),
            );
            panel = panel.child(
                div().pt_1().child(tid(
                    "preview-and-scan",
                    button(
                        "preview-and-scan",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .w_full()
                    .icon(icon(IconName::ScanLine))
                    .label(crate::t!("scan-preview-and-scan"))
                    .tooltip(super::tip_with_reason(
                        shortcuts::with_hint(
                            &crate::t!("scan-preview-and-scan-tooltip"),
                            "PreviewAndScan",
                            cx,
                        ),
                        self.scan_unavailable(false),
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
            None => crate::t!("scan-size-limit-none"),
            Some(mb) => crate::t!(
                "scan-size-limit",
                size = batch::format_bytes(u64::from(mb) * 1_000_000)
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
                    None => crate::t!("scan-size-limit-off"),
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
            crate::t!(
                "crop-look-as-batch",
                choice = super::super::film_name(self.film)
            ),
            None,
        ))
        .chain(
            FILMS
                .iter()
                .map(|&(k, f)| (k, super::super::film_name(f), Some(f))),
        )
        .collect();
        let engines: Vec<(&'static str, String, Option<EngineKind>)> = std::iter::once((
            "batch",
            crate::t!(
                "crop-look-as-batch",
                choice = crate::labels::engine(self.engine)
            ),
            None,
        ))
        .chain(EngineKind::ALL.map(|e| (e.code(), crate::labels::engine(e), Some(e))))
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
                        .child({
                            let crop = n + 1;
                            t!("crop-look-title", crop = crop)
                        }),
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
    fn resolution_dropdown(&self, warn: bool, cx: &mut Context<Self>) -> AnyElement {
        let native = self.native_dpi();
        let current = self.resolution;
        let (fixed, percent) =
            batch::resolution_menu(native, self.zooms(), self.model().max_dpi(), current);
        let label = match current {
            Resolution::Native => crate::t!("resolution-native", dpi = native.round()),
            Resolution::Dpi(d) => crate::t!("resolution-dpi", dpi = d.round()),
            Resolution::Percent(p) => crate::t!("resolution-percent", percent = p),
        };
        let this = cx.entity().downgrade();
        let trigger = select_chrome(
            button("res-dropdown", ButtonKind::Ghost, ButtonSize::Small, cx),
            false,
            cx,
        )
        .child(select_content(
            IconName::ScanLine,
            warn,
            crate::t!("resolution-button", resolution = label),
            cx,
        ))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            // Scrolls inside the window when the holder offers many rows.
            menu = menu
                .min_w(px(220.))
                .max_h(px(360.))
                .scrollable(true)
                .label(t!("resolution-group-fixed"));
            for (k, c) in fixed.iter().chain(&percent).enumerate() {
                if k == fixed.len() {
                    menu = menu.separator().label(t!("resolution-group-percent"));
                }
                let (id, meaning) = match c.resolution {
                    Resolution::Native => ("res-Native".to_string(), t!("resolution-note-native")),
                    Resolution::Dpi(d) if d > native && !c.enabled => {
                        (format!("res-{d:.0}"), t!("resolution-note-needs-zoom"))
                    }
                    Resolution::Dpi(d) if d > native => {
                        (format!("res-{d:.0}"), t!("resolution-note-optical-zoom"))
                    }
                    Resolution::Dpi(d) => (format!("res-{d:.0}"), String::new()),
                    // The heading says these are a percent of native.
                    Resolution::Percent(p) => (format!("res-pct-{p}"), String::new()),
                };
                let name = match c.resolution {
                    Resolution::Percent(p) => {
                        t!(
                            "resolution-percent-choice",
                            percent = p,
                            dpi = c.dpi.round()
                        )
                    }
                    _ => t!("resolution-dpi", dpi = c.dpi.round()),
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
                                        .child(meaning.clone()),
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
        let jobs = self.scan_jobs();
        let total = self.batch_estimate(&jobs, out);
        let model = self.model();
        let mut hint = match (&self.resolution_note, self.zoom) {
            (Some(n), _) => Some((n.clone(), true)),
            (None, _) if !model.zooms_to_crop() => None,
            (None, false) => Some((t!("readout-zoom-off", dpi = model.max_dpi().round()), false)),
            (None, true) => Some((t!("readout-zoom-on", dpi = model.max_dpi().round()), false)),
        };
        if total.jobs == 0 {
            return Readout {
                line: t!("readout-nothing"),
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
            t!("resolution-dpi", dpi = lo.round())
        } else {
            t!("resolution-dpi-range", low = lo.round(), high = hi.round())
        };
        let size = batch::format_bytes(total.bytes_3f);
        let time = batch::format_duration(total.seconds);
        let line = match jobs.as_slice() {
            [job] => match job.estimate(out) {
                Some(e) => t!(
                    "readout-one",
                    dpi = dpi,
                    width = e.output.0,
                    height = e.output.1,
                    size = size,
                    time = time
                ),
                None => t!("readout-one-unknown", dpi = dpi, size = size, time = time),
            },
            _ => t!(
                "readout-many",
                dpi = dpi,
                count = total.jobs,
                size = size,
                time = time
            ),
        };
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
                    t!("readout-off-center-one", dpi = lo.round())
                } else {
                    t!("readout-off-center-many", count = fallbacks)
                },
                true,
            ));
        } else if over > 0 {
            warn = true;
            hint = Some((
                if jobs.len() == 1 {
                    t!("readout-over-limit-one", dpi = lo.round())
                } else {
                    t!("readout-over-limit-many", count = over)
                },
                true,
            ));
        } else if limited > 0 {
            hint = Some((
                if jobs.len() == 1 {
                    t!("readout-lowered-one", dpi = lo.round())
                } else {
                    t!("readout-lowered-many", count = limited)
                },
                false,
            ));
        } else if let Some(d) = asked.filter(|&d| lo < d - 1.0) {
            warn = true;
            let has_crops = self
                .target_preview()
                .is_some_and(|i| !self.docs[i].crops().is_empty());
            hint = Some((
                if self.zooms() && !has_crops {
                    t!("readout-draw-crop", dpi = lo.round())
                } else {
                    t!("readout-crop-too-wide", asked = d.round(), dpi = lo.round())
                },
                true,
            ));
        } else if let Some(d) = asked.filter(|&d| lo > d + 1.0)
            && self.resolution_note.is_none()
        {
            hint = Some((
                t!("readout-not-optical", asked = d.round(), dpi = lo.round()),
                false,
            ));
        }
        // No room for it on the output disk outweighs every other hint.
        if let Some(free) = self.disk_short_for(self.bytes_to_scan(&jobs, out)) {
            warn = true;
            hint = Some((
                t!("readout-disk-short", free = batch::format_bytes(free)),
                true,
            ));
        }
        Readout {
            line: break_at_separators(&line),
            warn,
            hint,
            sizes: Some(t!(
                "readout-tiff-size",
                depth = out.label(),
                size = batch::format_bytes(total.bytes_tiff)
            )),
        }
    }

    /// The readout under the resolution control, and size warnings.
    pub(in crate::workspace) fn scan_readout(&self, cx: &App) -> Div {
        let p = palette(cx);
        let r = self.resolution_readout();
        div()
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
            // A warning shows at the top of the panel instead (`scan_warnings`).
            .when_some(r.hint.filter(|h| !h.1), |d, (text, _)| d.child(text))
            .when_some(r.sizes, |d, s| d.child(s))
    }

    /// What is wrong with the scan settings, or what Flexdrum changed in them by itself.
    fn scan_warnings(&self) -> Vec<String> {
        let hint = self.resolution_readout().hint.filter(|h| h.1).map(|h| h.0);
        let total = batch::estimate_batch(&self.scan_jobs(), self.output_format());
        hint.into_iter()
            .chain(total.warnings.iter().map(|w| w.text()))
            .chain(total.memory_warning(self.budget))
            .collect()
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
                Some(t!("crops-help").into()),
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
                            &aspect_label(label),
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
                        &t!("crops-landscape"),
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
                        &t!("crops-portrait"),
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
                                shortcuts::with_hint(
                                    &t!("crops-rotate-all-left"),
                                    "RotateAllLeft",
                                    cx,
                                ),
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
                                    &t!("crops-rotate-all-right"),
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
                if let Some(row) = self.use_last_crops_row(cx) {
                    panel = panel.child(row);
                }
                // Crops picked with Shift-click (issue 787): how many Scan scans, and a button
                // to scan all of them again.
                let picked = self.picked_crops();
                if !picked.is_empty() {
                    panel = panel.child(
                        div()
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .pt_1()
                            .child(tid(
                                "crops-picked",
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_role(TextRole::Caption, cx)
                                    .text_color(p.muted)
                                    .child(t!(
                                        "crops-picked",
                                        count = picked.len(),
                                        total = crops.len()
                                    )),
                            ))
                            .child(tid(
                                "crops-select-all",
                                button(
                                    "crops-select-all",
                                    ButtonKind::Ghost,
                                    ButtonSize::XSmall,
                                    cx,
                                )
                                .label(t!("crops-select-all"))
                                .tooltip(shortcuts::with_hint(
                                    &t!("action-select-all-crops"),
                                    "SelectAllCrops",
                                    cx,
                                ))
                                .on_click(cx.listener(|this, _, _, cx| this.select_all_crops(cx))),
                            )),
                    );
                }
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
                                        let turn = crate::labels::orient(c.orient);
                                        let own = [
                                            c.look.film.map(short_film),
                                            c.look.engine.map(crate::labels::engine),
                                        ]
                                        .into_iter()
                                        .flatten()
                                        .collect::<Vec<_>>()
                                        .join(", ");
                                        let tenth = |v: f32| crate::i18n::decimal(v.into(), 1);
                                        let (crop, x, y) =
                                            (n + 1, tenth(c.x * wcm), tenth(c.y * hcm));
                                        let place = t!(
                                            "crop-row-place",
                                            crop = crop,
                                            width = tenth(ow),
                                            height = tenth(oh),
                                            x = x,
                                            y = y
                                        );
                                        format!(
                                            "{place}{}{}{}",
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
                                                        &t!("crop-rotate-left"),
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
                                                        &t!("crop-rotate-right"),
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
                                                    t!("crop-remove"),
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
                                t!("output-choose-folder"),
                            )
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| this.choose_output_dir(cx))),
                        ))
                        .child(tid(
                            "out-reveal",
                            tool_button("out-reveal", IconName::Eye, t!("output-show-folder"))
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
fn short_film(f: Film) -> String {
    match f {
        Film::Positive => t!("film-short-positive"),
        Film::ColorNegative => t!("film-short-color-negative"),
        Film::BwNegative => t!("film-short-bw-negative"),
        Film::BwPositive => t!("film-short-bw-positive"),
    }
}

/// An aspect preset's name: ratios show as they are, Free and Frame are words.
pub(in crate::workspace) fn aspect_label(id: &str) -> String {
    match id {
        "Free" => t!("aspect-free"),
        "Frame" => t!("aspect-frame"),
        ratio => ratio.to_string(),
    }
}

/// The readout line with non-breaking spaces inside each value, so it wraps only at the "·"
/// between values and never splits "6 min 25 s" (issue 716).
fn break_at_separators(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let beside_dot = (i > 0 && chars[i - 1] == '·') || chars.get(i + 1) == Some(&'·');
            if c == ' ' && !beside_dot { '\u{a0}' } else { c }
        })
        .collect()
}

#[cfg(test)]
mod readout_tests {
    #[test]
    fn readout_breaks_only_between_values() {
        let line = super::break_at_separators("3200 dpi · 7992 x 14364 px · about 6 min 25 s");
        let parts: Vec<&str> = line.split(' ').collect();
        assert_eq!(
            parts,
            [
                "3200\u{a0}dpi",
                "·",
                "7992\u{a0}x\u{a0}14364\u{a0}px",
                "·",
                "about\u{a0}6\u{a0}min\u{a0}25\u{a0}s"
            ]
        );
    }
}
