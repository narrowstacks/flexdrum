//! The Contact sheet section of the Library view (docs/roadmap/contact-sheet-export.md): the
//! scans the Library shows (a roll, or whatever the search and filters match) exported as a
//! PDF or JPEG contact sheet, color managed to the export output space.

use flexdrum_imaging::contact_sheet::{Layout, Paper, SheetFormat, SheetOptions};
use flexdrum_imaging::icc::OutputSpace;
use flexdrum_library::Filter;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::pick::pick_new_path;
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{
    ButtonKind, ButtonSize, button, section_header, segment, segmented, tool_button,
};

/// Columns a custom grid starts with and its range.
const CUSTOM_COLUMNS: u32 = 5;
const COLUMNS: (u32, u32) = (1, 12);

/// The section's choices, for this session.
pub(super) struct SheetUi {
    opts: SheetOptions,
    format: SheetFormat,
    /// Columns of the custom grid, kept while a preset is chosen.
    columns: u32,
}

impl Default for SheetUi {
    fn default() -> Self {
        SheetUi {
            opts: SheetOptions::default(),
            format: SheetFormat::Pdf,
            columns: CUSTOM_COLUMNS,
        }
    }
}

impl SheetUi {
    /// The section's part of the UI test state.
    pub(super) fn state(&self) -> String {
        format!(
            "sheet: layout={:?} paper={:?} landscape={} format={:?}\n",
            self.opts.layout, self.opts.paper, self.opts.landscape, self.format
        )
    }
}

impl Workspace {
    fn sheet(&mut self, f: impl FnOnce(&mut SheetUi), cx: &mut Context<Self>) {
        f(&mut self.library.sheet);
        cx.notify();
    }

    fn step_columns(&mut self, by: i32, cx: &mut Context<Self>) {
        self.sheet(
            |s| {
                s.columns =
                    (s.columns as i32 + by).clamp(COLUMNS.0 as i32, COLUMNS.1 as i32) as u32;
                s.opts.layout = Layout::Custom {
                    columns: s.columns,
                    rows: None,
                };
            },
            cx,
        );
    }

    /// The name the sheet is suggested under: the roll's label, else "Contact sheet".
    fn sheet_name(&self) -> String {
        let ui = &self.library;
        let roll = ui.filter.roll.as_ref().and_then(|id| {
            ui.rolls
                .iter()
                .find(|(r, _, _)| r == id)
                .map(|(_, label, _)| if label.trim().is_empty() { id } else { label })
        });
        match roll {
            Some(r) => t!("contact-file-roll", roll = r.as_str()),
            None => t!("contact-file"),
        }
    }

    /// Asks where to save the sheet of the scans the Library shows.
    pub(super) fn choose_contact_sheet(&mut self, cx: &mut Context<Self>) {
        let name = format!(
            "{}.{}",
            self.sheet_name(),
            self.library.sheet.format.extension()
        );
        let dir = self.output_dir();
        pick_new_path(cx, &dir, Some(&name), |w, path, cx| {
            w.export_contact_sheet(path, cx)
        });
    }

    /// Exports every scan matching the Library's filter (not only the ones shown) to `path`, in
    /// the background, with progress where the Library shows imports.
    pub fn export_contact_sheet(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let Some(lib) = self.library.lib.clone() else {
            return;
        };
        let filter = Filter {
            limit: None,
            ..self.library.filter.clone()
        };
        let format = self.library.sheet.format;
        let mut opts = self.library.sheet.opts.clone();
        opts.space = match self.settings.output_space {
            OutputSpace::Unconverted => OutputSpace::Srgb,
            s => s,
        };
        let input = Some(self.input_profile.clone());
        let performance = self.settings.performance;
        let (tx, rx) = async_channel::unbounded::<String>();
        self.library.busy = Some(t!("contact-busy"));
        self.status = t!("contact-making");
        cx.notify();
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                if this
                    .update(cx, |w, cx| {
                        w.library.busy = Some(msg);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // The user need not wait for it: in the background under Reduced threads.
                    performance.long_job(|| {
                        let rows = lib.scans(&filter)?;
                        if rows.is_empty() {
                            return Err(flexdrum_library::Error::Other("no scans to show".into()));
                        }
                        lib.export_contact_sheet(&rows, &path, format, &opts, input, &mut |d, t| {
                            let _ = tx.try_send(t!("contact-progress", done = d, total = t));
                        })
                    })
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.library.busy = None;
                w.status = match result {
                    Ok(r) => {
                        let files = r
                            .files
                            .iter()
                            .map(|f| f.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let mut s = t!("contact-done", count = r.frames, files = files);
                        if !r.from_thumbnails.is_empty() {
                            let count = r.from_thumbnails.len();
                            s += &t!("contact-from-thumbnails", count = count);
                        }
                        if !r.skipped.is_empty() {
                            let count = r.skipped.len();
                            s += &t!("contact-left-out", count = count);
                        }
                        s
                    }
                    Err(e) => t!("contact-failed", error = e.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// The Contact sheet section of the Library sidebar.
    pub(super) fn contact_sheet_section(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let ui = &self.library;
        let s = &ui.sheet;
        let mut section = div().v_flex().gap_1p5().child(section_header(
            "lib-sheet",
            &t!("contact-title"),
            Some(IconName::Frame),
            None,
            cx,
        ));
        let what = match &ui.filter.roll {
            Some(_) => t!("contact-scope", scope = "roll", count = ui.total),
            None if ui.filter == Filter::default() => {
                t!("contact-scope", scope = "all", count = ui.total)
            }
            None => t!("contact-scope", scope = "match", count = ui.total),
        };
        section = section.child(
            div()
                .text_role(TextRole::Caption, cx)
                .numeric()
                .text_color(p.muted)
                .child(what),
        );

        let mut layouts = segmented(cx);
        let custom = matches!(s.opts.layout, Layout::Custom { .. });
        for (id, label, layout) in [
            (
                "lib-sheet-35",
                t!("contact-layout-35"),
                Some(Layout::Strip35),
            ),
            (
                "lib-sheet-120",
                t!("contact-layout-120"),
                Some(Layout::Medium120),
            ),
            ("lib-sheet-custom", t!("contact-layout-custom"), None),
        ] {
            let on = match layout {
                Some(l) => s.opts.layout == l,
                None => custom,
            };
            layouts = layouts.child(segment(id, &label, None, on, false, cx).on_click(
                cx.listener(move |this, _, _, cx| match layout {
                    Some(l) => this.sheet(|s| s.opts.layout = l, cx),
                    None => this.step_columns(0, cx),
                }),
            ));
        }
        section = section.child(layouts);
        if custom {
            let n = s.columns;
            section = section.child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(tid(
                        "lib-sheet-cols-less",
                        tool_button(
                            "lib-sheet-cols-less",
                            IconName::Minus,
                            t!("contact-fewer-columns"),
                        )
                        .disabled(n <= COLUMNS.0)
                        .on_click(cx.listener(|this, _, _, cx| this.step_columns(-1, cx))),
                    ))
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .numeric()
                            .child(t!("contact-columns", count = n)),
                    )
                    .child(tid(
                        "lib-sheet-cols-more",
                        tool_button(
                            "lib-sheet-cols-more",
                            IconName::Plus,
                            t!("contact-more-columns"),
                        )
                        .disabled(n >= COLUMNS.1)
                        .on_click(cx.listener(|this, _, _, cx| this.step_columns(1, cx))),
                    )),
            );
        }

        let mut papers = segmented(cx);
        for (id, label, paper) in [
            ("lib-sheet-a4", t!("contact-paper-a4"), Paper::A4),
            (
                "lib-sheet-letter",
                t!("contact-paper-letter"),
                Paper::Letter,
            ),
            ("lib-sheet-a3", t!("contact-paper-a3"), Paper::A3),
            ("lib-sheet-fit", t!("contact-paper-fit"), Paper::Fit),
        ] {
            papers = papers.child(
                segment(id, &label, None, s.opts.paper == paper, false, cx).on_click(
                    cx.listener(move |this, _, _, cx| this.sheet(|s| s.opts.paper = paper, cx)),
                ),
            );
        }
        section = section.child(papers);

        let mut orient = segmented(cx);
        let fit = s.opts.paper == Paper::Fit;
        for (id, label, landscape) in [
            ("lib-sheet-portrait", t!("contact-portrait"), false),
            ("lib-sheet-landscape", t!("contact-landscape"), true),
        ] {
            orient = orient.child(
                segment(
                    id,
                    &label,
                    None,
                    !fit && s.opts.landscape == landscape,
                    fit,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sheet(|s| s.opts.landscape = landscape, cx)
                })),
            );
        }
        section = section.child(orient);

        let mut formats = segmented(cx);
        for (id, format) in [
            ("lib-sheet-pdf", SheetFormat::Pdf),
            ("lib-sheet-jpeg", SheetFormat::Jpeg),
        ] {
            formats = formats.child(
                segment(id, format.label(), None, s.format == format, false, cx).on_click(
                    cx.listener(move |this, _, _, cx| this.sheet(|s| s.format = format, cx)),
                ),
            );
        }
        section = section.child(formats);

        section.child(
            div().pt_1().child(tid(
                "lib-sheet-export",
                button(
                    "lib-sheet-export",
                    ButtonKind::Secondary,
                    ButtonSize::XSmall,
                    cx,
                )
                .icon(icon(IconName::ImageDown))
                .label(t!("contact-export"))
                .tooltip(t!("contact-export-tip"))
                .disabled(ui.busy.is_some() || ui.total == 0)
                .on_click(cx.listener(|this, _, _, cx| this.choose_contact_sheet(cx))),
            )),
        )
    }
}
