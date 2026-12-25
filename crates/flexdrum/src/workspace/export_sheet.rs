//! The export sheet (File > Export..., Cmd/Ctrl E): pick a preset from the list on the left,
//! grouped by kind; change its kind, format, size and quality on the right, where only the rows
//! that apply show; save the result as a preset, then choose where to write. With several presets
//! ticked, one export writes a file for each, through the batch exports' list. The rules are in `export_draft.rs`; this file draws them.

use flexdrum_imaging::develop;
use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::export::{Format, OutputSharpening};
use flexdrum_imaging::icc::OutputSpace;
use flexdrum_library::presets::{self, ExportPreset, OutputKind};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::batch_export::ExportRun;
use super::export_draft::{self, ExportDraft, LAST_USED, Picks, SETTINGS, SizeBy};
use super::pick::{PickKind, pick_new_path, pick_path};
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::batch;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::tone::row_muted;
use crate::widgets::{
    ButtonKind, ButtonSize, SelectionExt, Unavailable, badge, button, checkbox, segment, segmented,
    select_chrome, select_content,
};

/// Formats an edited image can have.
const EDITED_FORMATS: [Format; 6] = [
    Format::Tiff,
    Format::Jpeg,
    Format::Jxl,
    Format::Png,
    Format::WebP,
    Format::Avif,
];

/// Output spaces a preset can set.
const SPACES: [OutputSpace; 4] = [
    OutputSpace::Srgb,
    OutputSpace::AdobeRgb,
    OutputSpace::ProPhoto,
    OutputSpace::DisplayP3,
];

/// Width of the preset list.
const SIDEBAR_W: f32 = 236.;

/// Quality quick picks.
const QUALITIES: [u8; 4] = [60, 75, 85, 95];

/// What a quick pick of `q` says: quality 100 is lossless in JPEG XL.
fn quality_label(f: Format, q: u8) -> String {
    if f == Format::Jxl && q >= 100 {
        t!("export-lossless")
    } else {
        q.to_string()
    }
}

/// The sheet's state: the ticked presets' drafts and the fields of the current one.
#[derive(Default)]
pub(super) struct ExportUi {
    pub picks: Option<Picks>,
    quality: Option<Entity<InputState>>,
    size_a: Option<Entity<InputState>>,
    size_b: Option<Entity<InputState>>,
    name: Option<Entity<InputState>>,
    /// The "Save as preset" field is open.
    naming: bool,
    /// The result of the last save or delete, or why it failed.
    notice: Option<String>,
    /// Where Export... starts the Save dialog: the folder and the file stem (no suffix or
    /// extension). Found once when the sheet opens; Change... sets the folder.
    dest: Option<(std::path::PathBuf, String)>,
}

#[derive(Clone, Copy)]
enum Field {
    Quality,
    SizeA,
    SizeB,
}

fn kind_id(k: OutputKind) -> &'static str {
    match k {
        OutputKind::Edited => "edited",
        OutputKind::File3F { .. } => "3f",
        OutputKind::Raw => "raw",
        OutputKind::RawNegative => "raw-negative",
    }
}

fn format_id(f: Format) -> String {
    f.extension().to_string()
}

fn space_id(o: OutputSpace) -> &'static str {
    match o {
        OutputSpace::Srgb => "srgb",
        OutputSpace::AdobeRgb => "adobe",
        OutputSpace::ProPhoto => "prophoto",
        OutputSpace::DisplayP3 => "p3",
        _ => "settings",
    }
}

/// A plain text tooltip.
fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text: SharedString = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// A test id from a preset name: "Web JPEG" is `ex-preset-web-jpeg`.
fn preset_id(name: &str) -> SharedString {
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("ex-preset-{slug}").into()
}

impl Workspace {
    /// The presets the sheet lists: Last used (when kept), Settings, the built-ins, the user's.
    pub(super) fn export_list(&self) -> Vec<ExportPreset> {
        export_draft::listed(
            &self.export_settings(),
            &self.settings.export_presets,
            self.settings.export_last_used.as_ref(),
        )
    }

    /// File > Export...: the export sheet for the selected document, from the last preset used,
    /// or from the last used settings when those were not a preset as it is.
    pub(super) fn open_export_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        self.ensure_export_inputs(window, cx);
        let list = self.export_list();
        let p = presets::find(&list, &self.settings.export_last).unwrap_or(&list[0]);
        self.ex.picks = Some(Picks::restore(p, &self.settings.export_also, &list));
        self.ex.naming = false;
        self.ex.notice = None;
        self.ex.dest = self.selected.map(|i| self.suggested_place(i));
        self.sync_export_inputs(window, cx);
        self.open_sheet(Sheet::Export, window, cx);
    }

    fn ensure_export_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ex.quality.is_some() {
            return;
        }
        let mut field = |f: Field, window: &mut Window, cx: &mut Context<Self>| {
            let input = cx.new(|cx| InputState::new(window, cx));
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this: &mut Self, input, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        let v = input.read(cx).value().to_string();
                        this.export_field_changed(f, &v, cx);
                    }
                },
            );
            self._subscriptions.push(sub);
            input
        };
        let quality = field(Field::Quality, window, cx);
        let size_a = field(Field::SizeA, window, cx);
        let size_b = field(Field::SizeB, window, cx);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("export-preset-name")));
        let sub = cx.subscribe_in(
            &name,
            window,
            |this: &mut Self, input, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let v = input.read(cx).value().to_string();
                    this.save_export_preset(&v, cx);
                }
            },
        );
        self._subscriptions.push(sub);
        self.ex.quality = Some(quality);
        self.ex.size_a = Some(size_a);
        self.ex.size_b = Some(size_b);
        self.ex.name = Some(name);
    }

    /// Fills the fields from the draft, after anything but typing changed it.
    fn sync_export_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.export_draft() else {
            return;
        };
        let (a, b) = d.size_text();
        let q = d.spec().quality().to_string();
        for (input, v) in [
            (self.ex.quality.clone(), q),
            (self.ex.size_a.clone(), a),
            (self.ex.size_b.clone(), b),
        ] {
            if let Some(input) = input
                && input.read(cx).value().as_ref() != v
            {
                input.update(cx, |st, cx| st.set_value(v.clone(), window, cx));
            }
        }
    }

    fn export_field_changed(&mut self, f: Field, text: &str, cx: &mut Context<Self>) {
        let Some(picks) = &mut self.ex.picks else {
            return;
        };
        let d = picks.current_mut();
        let changed = match f {
            Field::Quality => d.set_quality(text),
            Field::SizeA => d.set_size_value(text, false),
            Field::SizeB => d.set_size_value(text, true),
        };
        if changed {
            cx.notify();
        }
    }

    /// The draft the sheet shows.
    fn export_draft(&self) -> Option<&ExportDraft> {
        self.ex.picks.as_ref().map(Picks::current)
    }

    /// Changes the draft with `f`, then refills the fields.
    fn edit_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ExportDraft, (usize, usize)),
    ) {
        let size = self.export_scan_size();
        if let Some(picks) = &mut self.ex.picks {
            f(picks.current_mut(), size);
        }
        self.ex.notice = None;
        self.sync_export_inputs(window, cx);
        cx.notify();
    }

    /// The pixel size that the selected document exports at.
    fn export_scan_size(&self) -> (usize, usize) {
        self.selected
            .and_then(|i| self.docs.get(i))
            .map(|d| develop::oriented_size(d.doc().scan_size(), &d.setting()))
            .unwrap_or((1, 1))
    }

    /// Changes the ticks with `f`, which gets the listed preset `name` and the list, then
    /// refills the fields from the current preset.
    fn change_picks(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Picks, &ExportPreset, &[ExportPreset]),
    ) {
        let list = self.export_list();
        if let (Some(p), Some(picks)) = (presets::find(&list, name), &mut self.ex.picks) {
            f(picks, p, &list);
            self.ex.notice = None;
            self.sync_export_inputs(window, cx);
            cx.notify();
        }
    }

    /// Saves the draft as the user's preset `name`.
    fn save_export_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(d) = self.export_draft() else {
            return;
        };
        let preset = d.preset.clone();
        match export_draft::save_user(&mut self.settings.export_presets, &preset, name) {
            Ok(()) => {
                let name = name.trim().to_string();
                if let Some(picks) = &mut self.ex.picks {
                    picks.saved(&ExportPreset {
                        name: name.clone(),
                        ..preset
                    });
                }
                self.ex.naming = false;
                self.ex.notice = Some(t!("export-preset-saved", name = name.clone()));
                self.save_settings(cx);
            }
            Err(e) => self.ex.notice = Some(e),
        }
        cx.notify();
    }

    fn delete_export_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.export_draft().map(|d| d.from.clone()) else {
            return;
        };
        if export_draft::delete_user(&mut self.settings.export_presets, &name) {
            if self.settings.export_last.eq_ignore_ascii_case(&name) {
                self.settings.export_last.clear();
            }
            self.save_settings(cx);
            self.change_picks(SETTINGS, window, cx, |picks, p, _| picks.deleted(p));
            self.ex.notice = Some(t!("export-preset-deleted", name = name));
        }
    }

    /// Change...: asks for the folder Export... starts in.
    fn change_export_folder(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Folders,
            &t!("export-dest-prompt"),
            |w, dir, cx| {
                if let Some((d, _)) = w.ex.dest.as_mut() {
                    *d = dir;
                    cx.notify();
                }
            },
        );
    }

    /// Export...: closes the sheet and asks where to write the draft's file. With several presets
    /// ticked, their files go straight to the folder shown.
    fn export_from_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(i), Some(picks)) = (self.selected, self.ex.picks.clone()) else {
            return;
        };
        let list = self.export_list();
        let (last, last_used) = picks.remember(&list);
        let also = picks.also(&list);
        let s = &self.settings;
        if last != s.export_last || last_used != s.export_last_used || also != s.export_also {
            self.settings.export_last = last;
            self.settings.export_also = also;
            self.settings.export_last_used = last_used;
            self.save_settings(cx);
        }
        if picks.several() {
            let place = self.ex.dest.clone().or(Some(self.suggested_place(i)));
            let run = ExportRun {
                docs: vec![self.docs[i].id],
                presets: picks.to_write(),
                place,
                trash: false,
            };
            self.close_sheet(window, cx);
            self.queue_exports(run, cx);
            return;
        }
        let d = picks.current().clone();
        let (dir, name) = match self.ex.dest.clone() {
            Some((dir, stem)) => {
                let _ = std::fs::create_dir_all(&dir);
                (dir, export_draft::file_name(&stem, &d))
            }
            None => self.suggested(i, &d.preset.suffix, d.extension()),
        };
        self.close_sheet(window, cx);
        pick_new_path(cx, &dir, Some(&name), move |w, path, cx| {
            w.export_draft_to(&d, path, cx)
        });
    }

    /// Writes the selected document as `d` says to `path`: a 3F is saved, the rest exported
    /// through the one export path.
    pub(super) fn export_draft_to(
        &mut self,
        d: &ExportDraft,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.selected else { return };
        match (d.kind(), d.preset.spec()) {
            (OutputKind::File3F { flexcolor }, _) => {
                let flavor = if flexcolor {
                    Flavor::FlexColor
                } else {
                    Flavor::Flexdrum
                };
                self.save_doc_to(i, flavor, path, cx);
            }
            (_, Some(spec)) => {
                let opts = self.export_options_for(&d.settings(&self.export_settings()));
                self.run_export(i, path, spec, opts, cx);
            }
            (_, None) => {}
        }
    }

    /// A line of the window state for the UI test harness.
    pub(super) fn export_sheet_state(&self) -> String {
        let Some(picks) = &self.ex.picks else {
            return String::new();
        };
        let d = picks.current();
        let (w, h) = self.export_scan_size();
        let dest = self.ex.dest.as_ref().map(|(dir, stem)| {
            dir.join(export_draft::file_name(stem, d))
                .display()
                .to_string()
        });
        format!(
            "export sheet: preset={} changed={} kind={} size_by={:?} result={} presets={}\n\
             export dest: {} bytes={:?}\n\
             export files: {}\n",
            d.from,
            d.changed(&self.export_list()),
            d.kind().label(),
            d.size_by(),
            d.summary(w, h),
            self.settings.export_presets.len(),
            dest.unwrap_or_default(),
            d.size_uncompressed(w, h),
            self.export_files().join(" | "),
        )
    }

    /// The name of each file the sheet writes.
    fn export_files(&self) -> Vec<String> {
        let (Some(picks), Some((_, stem))) = (&self.ex.picks, &self.ex.dest) else {
            return Vec::new();
        };
        picks
            .to_write()
            .iter()
            .map(|p| format!("{stem}{}.{}", p.suffix, p.extension()))
            .collect()
    }

    /// One row: a label, its control, and an optional caption under the control.
    fn ex_row(label: &str, control: impl IntoElement, cx: &App) -> Div {
        Self::pref_row(label, control, None, cx)
    }

    /// A popup of `items` (test id, label, value) that changes the draft with `apply`: for lists
    /// too long for a segmented row (format, size, color space).
    fn ex_select<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        lead: IconName,
        items: Vec<(SharedString, SharedString, T)>,
        current: T,
        apply: fn(&mut ExportDraft, T, (usize, usize)),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = items
            .iter()
            .find(|(_, _, v)| *v == current)
            .map_or(String::new(), |(_, l, _)| l.to_string());
        let this = cx.entity().downgrade();
        let trigger = select_chrome(
            button(id, ButtonKind::Ghost, ButtonSize::Small, cx),
            false,
            cx,
        )
        .child(select_content(lead, false, label, cx))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            menu = menu.min_w(px(180.));
            for (item_id, name, v) in items.clone() {
                let this = this.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        let p = palette(cx);
                        tid(
                            item_id.clone(),
                            div().text_role_with(TextRole::Body, &p).child(name.clone()),
                        )
                    })
                    .checked(v == current)
                    .on_click(move |_, window, cx| {
                        this.update(cx, |this, cx| {
                            this.edit_draft(window, cx, |d, size| apply(d, v, size))
                        })
                        .ok();
                    }),
                );
            }
            menu
        });
        tid(id, div().w(px(180.)).child(trigger)).into_any_element()
    }

    /// The export sheet: the presets on the left, grouped by kind; the chosen one's settings on
    /// the right, only the rows its kind and format use; the result and the buttons under them.
    pub(in crate::workspace) fn export_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(picks) = self.ex.picks.clone() else {
            return div();
        };
        let d = picks.current().clone();
        let several = picks.several();
        let list = self.export_list();
        let (w, h) = self.export_scan_size();
        let changed = d.changed(&list);

        // The preset's name, and whether it was changed.
        let from = d.from.clone();
        let head = div()
            .h_flex()
            .gap_2()
            .pb_1()
            .child(
                div()
                    .text_role(TextRole::Title, cx)
                    .child(export_draft::shown_name(&d.from)),
            )
            .when(changed, |b| {
                b.child(tid(
                    "ex-changed",
                    badge(
                        t!("export-badge-changed"),
                        p.accent.opacity(0.14),
                        p.accent_text,
                        cx,
                    ),
                ))
                .child(tid(
                    "ex-revert",
                    button("ex-revert", ButtonKind::Ghost, ButtonSize::Small, cx)
                        .label(t!("export-revert"))
                        .tooltip(if from == LAST_USED {
                            t!("export-revert-last-used-tip")
                        } else {
                            t!("export-revert-tip")
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.change_picks(&from, window, cx, |picks, p, _| picks.revert(p))
                        })),
                ))
            });

        // What kind of file.
        let mut kinds = segmented(cx);
        for k in OutputKind::ALL {
            // A 3F goes alone, so it is no choice while other presets are ticked too.
            let off = several && !export_draft::combines(k);
            let id = SharedString::from(format!("ex-kind-{}", kind_id(k)));
            kinds = kinds.child(tid(
                id.clone(),
                segment(
                    id,
                    &crate::labels::output_kind(k),
                    None,
                    d.kind().same_kind(k),
                    off,
                    cx,
                )
                .tooltip(tip(if off {
                    t!("export-3f-alone")
                } else {
                    crate::labels::output_kind_tip(k)
                }))
                .when(!off, |s| {
                    s.on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_draft(window, cx, |d, _| d.set_kind(k))
                    }))
                }),
            ));
        }

        let mut body =
            div()
                .v_flex()
                .gap_2()
                .child(head)
                .child(Self::ex_row(&t!("export-kind"), kinds, cx));

        body = match d.kind() {
            OutputKind::Edited => body.child(self.edited_rows(&d, cx)),
            OutputKind::File3F { flexcolor } => {
                let mut flavor = segmented(cx);
                for (fc, label, id) in [
                    (false, t!("export-3f-flexdrum"), "ex-3f-flexdrum"),
                    (true, t!("export-3f-flexcolor"), "ex-3f-flexcolor"),
                ] {
                    flavor = flavor.child(tid(
                        id,
                        segment(id, &label, None, flexcolor == fc, false, cx).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.edit_draft(window, cx, |d, _| {
                                    d.preset.kind = OutputKind::File3F { flexcolor: fc };
                                    d.preset.suffix = if fc {
                                        " (FlexColor)".into()
                                    } else {
                                        String::new()
                                    };
                                })
                            }),
                        ),
                    ));
                }
                let note = if flexcolor {
                    t!("export-3f-flexcolor-note")
                } else {
                    t!("export-3f-flexdrum-note")
                };
                body.child(Self::ex_row(
                    &t!("export-3f-type"),
                    div().w(px(280.)).child(flavor),
                    cx,
                ))
                .child(Self::ex_row("", Self::note(note, cx), cx))
            }
            OutputKind::Raw | OutputKind::RawNegative => {
                let mut file = segmented(cx);
                for (tiff, label, id, tip_text) in [
                    (
                        false,
                        t!("export-raw-dng"),
                        "ex-raw-dng",
                        t!("export-raw-dng-tip"),
                    ),
                    (
                        true,
                        t!("export-raw-tiff"),
                        "ex-raw-tiff",
                        t!("export-raw-tiff-tip"),
                    ),
                ] {
                    file = file.child(tid(
                        id,
                        segment(id, &label, None, d.raw_tiff() == tiff, false, cx)
                            .tooltip(tip(tip_text))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_draft(window, cx, |d, _| d.set_raw_tiff(tiff))
                            })),
                    ));
                }
                let note = if d.kind() == OutputKind::Raw {
                    t!("export-raw-note")
                } else {
                    t!("export-raw-negative-note")
                };
                body.child(Self::ex_row(
                    &t!("export-file-type"),
                    div().w(px(240.)).child(file),
                    cx,
                ))
                .child(Self::ex_row("", Self::note(note, cx), cx))
            }
        };
        body = body.when_some(self.ex.notice.clone(), |b, t| b.child(Self::note(t, cx)));

        // The result, and the buttons.
        let problem = picks.drafts().iter().find_map(|d| d.problem(w, h));
        let files = self.export_files();
        // Where the Save dialog opens, on a full-width line so the file name has room.
        let dest = self.ex.dest.clone().map(|(dir, stem)| {
            let folder = export_draft::short_dir(&dir, dirs::home_dir().as_deref());
            let (text, full) = if several {
                let count = files.len();
                (
                    t!("export-dest-several", count = count, folder = folder),
                    dir.clone(),
                )
            } else {
                let file = export_draft::file_name(&stem, &d);
                let full = dir.join(&file);
                (t!("export-dest", folder = folder, file = file), full)
            };
            div()
                .flex_shrink_0()
                .h_flex()
                .min_w_0()
                .gap_2()
                .px_5()
                .pt_2()
                .border_t_1()
                .border_color(p.border)
                .child(tid(
                    "ex-dest",
                    div()
                        .id("ex-dest")
                        .flex_1()
                        .min_w_0()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .truncate()
                        .tooltip(tip(full.display().to_string()))
                        .child(text),
                ))
                .child(tid(
                    "ex-dest-change",
                    button("ex-dest-change", ButtonKind::Ghost, ButtonSize::Small, cx)
                        .label(t!("export-dest-change"))
                        .tooltip(if several {
                            t!("export-dest-change-several-tip")
                        } else {
                            t!("export-dest-change-tip")
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.change_export_folder(cx))),
                ))
        });
        // One file's result, or a line for each file.
        let line = || div().text_role(TextRole::Body, cx).numeric();
        let result = if several {
            div()
                .id("ex-files")
                .v_flex()
                .max_h(px(96.))
                .overflow_y_scroll()
                .children(picks.drafts().iter().zip(&files).map(|(d, file)| {
                    div()
                        .flex_shrink_0()
                        .h_flex()
                        .gap_2()
                        .child(line().min_w_0().truncate().child(file.clone()))
                        .child(
                            line()
                                .flex_shrink_0()
                                .text_color(p.muted)
                                .child(d.summary(w, h)),
                        )
                }))
                .into_any_element()
        } else {
            line().child(d.summary(w, h)).into_any_element()
        };
        let bytes = d.size_uncompressed(w, h).filter(|_| !several);
        let footer = div()
            .flex_shrink_0()
            .h_flex()
            .items_end()
            .gap_2()
            .px_5()
            .py_3()
            .when(dest.is_none(), |f| f.border_t_1().border_color(p.border))
            // The list of files gets the full width, with the buttons under it.
            .when(several, |f| f.flex_wrap().justify_end())
            .child(
                div()
                    .map(|b| if several { b.w_full() } else { b.flex_1() })
                    .min_w_0()
                    .v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(t!("export-result")),
                    )
                    .child(tid("ex-result", result))
                    .when_some(bytes, |b, n| {
                        b.child(tid(
                            "ex-bytes",
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .numeric()
                                .child(t!("export-size-bound", size = batch::format_bytes(n))),
                        ))
                    })
                    .when_some(problem.clone(), |b, t| {
                        b.child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.danger)
                                .child(t),
                        )
                    }),
            )
            .child(tid(
                "ex-cancel",
                button("ex-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                    .label(t!("export-cancel"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_sheet(window, cx))),
            ))
            .child(tid(
                "ex-export",
                button("ex-export", ButtonKind::Primary, ButtonSize::Small, cx)
                    .label(if several {
                        let count = picks.drafts().len();
                        t!("batch-start", count = count)
                    } else {
                        t!("export-export")
                    })
                    .unavailable(problem.is_some())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.export_from_sheet(window, cx)),
                    ),
            ));

        let content = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .v_flex()
            .child(
                div()
                    .id("ex-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .pt_4()
                    .pb_4()
                    .child(body),
            )
            .children(dest)
            .child(footer);
        div()
            .flex_1()
            .min_h_0()
            .h_flex()
            .items_start()
            .child(self.export_presets(&picks, &list, cx))
            .child(content)
    }

    /// The preset list: one row per preset under its kind's heading, each with what it writes and
    /// a checkbox to export with it too (not for a 3F, which goes alone);
    /// under it, Save as Preset and, for one of the user's own, Delete Preset.
    fn export_presets(&self, picks: &Picks, list: &[ExportPreset], cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let d = picks.current();
        let user = self
            .settings
            .export_presets
            .iter()
            .any(|q| q.name.eq_ignore_ascii_case(&d.from));
        let mut rows = div()
            .id("ex-presets")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .v_flex()
            .gap_0p5()
            .p_2();
        for (group, items) in export_draft::grouped(list, &self.settings.export_presets) {
            rows = rows.child(
                div()
                    .px_2()
                    .pt_2()
                    .pb_0p5()
                    .text_role(TextRole::Caption, cx)
                    .font_semibold()
                    .text_color(p.muted)
                    .child(group.label().to_uppercase()),
            );
            for pr in items {
                let selected = pr.name == d.from;
                let id = preset_id(&pr.name);
                let name = pr.name.clone();
                let changed = picks.get(&pr.name).is_some_and(|d| d.changed(list));
                let what = if changed {
                    t!("export-changed-not-saved")
                } else {
                    crate::labels::preset_summary(&pr)
                };
                let tick_id = SharedString::from(format!("{id}-tick"));
                let tick = export_draft::combines(pr.kind).then(|| {
                    let name = pr.name.clone();
                    tid(
                        tick_id.clone(),
                        checkbox(tick_id)
                            .tooltip(t!("export-preset-tick-tip"))
                            .checked(picks.has(&pr.name))
                            .on_click(cx.listener(move |this, _: &bool, window, cx| {
                                this.change_picks(&name, window, cx, Picks::toggle)
                            })),
                    )
                });
                let text = tid(
                    id.clone(),
                    div()
                        .id(id)
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .pr_2()
                        .py_1()
                        .when(pr.name == LAST_USED, |r| {
                            r.tooltip(tip(t!("export-preset-last-used-tip")))
                        })
                        .child(
                            div()
                                .text_role(TextRole::Body, cx)
                                .text_color(p.fg)
                                .when(selected, |t| t.font_semibold())
                                .truncate()
                                .child(export_draft::shown_name(&pr.name)),
                        )
                        .child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(if changed {
                                    p.accent_text
                                } else {
                                    row_muted(&p)
                                })
                                .text_ellipsis()
                                .line_clamp(2)
                                .child(what),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.change_picks(&name, window, cx, Picks::show)
                        })),
                );
                rows = rows.child(
                    div()
                        .h_flex()
                        .items_start()
                        .rounded(px(6.))
                        .selected_row(selected, cx)
                        .when(!selected, |r| r.cursor_pointer().hover(|r| r.bg(p.hover)))
                        .child(
                            div()
                                .w(px(28.))
                                .flex_shrink_0()
                                .pl_2()
                                .pt_1p5()
                                .children(tick),
                        )
                        .child(text),
                );
            }
        }

        // Save as preset, and delete one of the user's.
        let mut actions = div()
            .flex_shrink_0()
            .v_flex()
            .gap_1()
            .p_2()
            .border_t_1()
            .border_color(p.border);
        if self.ex.naming
            && let Some(name) = &self.ex.name
        {
            actions = actions.child(
                div()
                    .h_flex()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tid("ex-name", Input::new(name).xsmall())),
                    )
                    .child(tid(
                        "ex-name-ok",
                        button("ex-name-ok", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(t!("export-save"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let v = this
                                    .ex
                                    .name
                                    .as_ref()
                                    .map(|n| n.read(cx).value().to_string())
                                    .unwrap_or_default();
                                this.save_export_preset(&v, cx);
                            })),
                    )),
            );
        }
        actions =
            actions
                .child(tid(
                    "ex-save-preset",
                    button(
                        "ex-save-preset",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(t!("export-save-preset"))
                    .tooltip(t!("export-save-preset-tip"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ex.naming = true;
                        this.ex.notice = None;
                        if let Some(n) = this.ex.name.clone() {
                            n.update(cx, |st, cx| st.focus(window, cx));
                        }
                        cx.notify();
                    })),
                ))
                .when(user, |b| {
                    b.child(tid(
                        "ex-delete-preset",
                        button("ex-delete-preset", ButtonKind::Ghost, ButtonSize::Small, cx)
                            .label(t!("export-delete-preset"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.delete_export_preset(window, cx)
                            })),
                    ))
                });

        div()
            .w(px(SIDEBAR_W))
            .h_full()
            .flex_shrink_0()
            .v_flex()
            .bg(p.app)
            .border_r_1()
            .border_color(p.border)
            .child(rows)
            .child(actions)
    }

    /// Format, depth, quality, size, sharpening and color of an edited image: popups for the
    /// long lists, and only the rows the format uses.
    fn edited_rows(&self, d: &ExportDraft, cx: &mut Context<Self>) -> Div {
        let spec = d.spec().clone();
        let format = self.ex_select(
            "ex-format",
            IconName::Image,
            EDITED_FORMATS
                .into_iter()
                .map(|f| {
                    (
                        format!("ex-format-{}", format_id(f)).into(),
                        f.label().into(),
                        f,
                    )
                })
                .collect(),
            spec.format,
            |d, f, _| d.set_format(f),
            cx,
        );
        let mut rows = div()
            .v_flex()
            .gap_1()
            .child(Self::ex_row(&t!("export-format"), format, cx));

        if spec.format.bit_depths().len() > 1 {
            let mut bits = segmented(cx);
            for b in spec.format.bit_depths().iter().copied() {
                let id = SharedString::from(format!("ex-bits-{b}"));
                bits = bits.child(tid(
                    id.clone(),
                    segment(
                        id,
                        &t!("export-bits", bits = b),
                        None,
                        spec.bits() == b,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_draft(window, cx, |d, _| d.preset.spec.bits = b)
                    })),
                ));
            }
            rows = rows.child(Self::ex_row(
                &t!("export-bit-depth"),
                div().w(px(180.)).child(bits),
                cx,
            ));
        }

        if spec.format.has_quality()
            && let Some(q) = &self.ex.quality
        {
            let mut picks = segmented(cx);
            let picks_for: Vec<u8> = if spec.format == Format::Jxl {
                vec![75, 85, 95, 100]
            } else {
                QUALITIES.to_vec()
            };
            for v in picks_for {
                let id = SharedString::from(format!("ex-quality-{v}"));
                picks = picks.child(tid(
                    id.clone(),
                    segment(
                        id,
                        &quality_label(spec.format, v),
                        None,
                        spec.quality() == v,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_draft(window, cx, |d, _| d.preset.spec.quality = v)
                    })),
                ));
            }
            rows = rows.child(Self::ex_row(
                &t!("export-quality"),
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(56.))
                            .child(tid("ex-quality", Input::new(q).xsmall())),
                    )
                    .child(div().flex_1().child(picks)),
                cx,
            ));
        }

        // Size: how, then the numbers on the same row.
        let by = d.size_by();
        let size = self.ex_select(
            "ex-size",
            IconName::Maximize,
            SizeBy::ALL
                .into_iter()
                .map(|m| (format!("ex-size-{}", m.key()).into(), m.label().into(), m))
                .collect(),
            by,
            |d, m, (w, h)| d.set_size_by(m, w, h),
            cx,
        );
        let mut size_row = div().h_flex().gap_2().child(size);
        if by != SizeBy::Full
            && let (Some(a), Some(b)) = (&self.ex.size_a, &self.ex.size_b)
        {
            let unit = |t: &'static str| {
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(palette(cx).muted)
                    .child(t)
            };
            size_row = size_row.child(
                div()
                    .w(px(72.))
                    .child(tid("ex-size-a", Input::new(a).xsmall())),
            );
            size_row = if by == SizeBy::Fit {
                size_row
                    .child(unit("x"))
                    .child(
                        div()
                            .w(px(72.))
                            .child(tid("ex-size-b", Input::new(b).xsmall())),
                    )
                    .child(unit("px"))
            } else if by == SizeBy::Percent {
                size_row.child(unit("%"))
            } else {
                size_row.child(unit("px"))
            };
        }
        rows = rows.child(Self::pref_row(
            &t!("export-size"),
            size_row,
            Some(Self::note(by.tooltip(), cx)),
            cx,
        ));

        let mut sharpen = segmented(cx);
        for s in OutputSharpening::ALL {
            let id = SharedString::from(format!("ex-sharpen-{}", s.label().to_lowercase()));
            sharpen = sharpen.child(tid(
                id.clone(),
                segment(
                    id,
                    &crate::labels::output_sharpening(s),
                    None,
                    spec.sharpening == s,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_draft(window, cx, |d, _| d.preset.spec.sharpening = s)
                })),
            ));
        }
        rows = rows.child(Self::ex_row(
            &t!("export-sharpening"),
            div().w(px(320.)).child(sharpen),
            cx,
        ));

        // AVIF is always sRGB: no choice to offer.
        if spec.format.srgb_only() {
            return rows.child(Self::ex_row(
                &t!("export-color-space"),
                Self::note(t!("export-avif-srgb"), cx),
                cx,
            ));
        }
        let space = self.ex_select(
            "ex-space",
            IconName::Palette,
            std::iter::once((
                SharedString::from("ex-space-settings"),
                SharedString::from(t!("export-space-settings")),
                None,
            ))
            .chain(SPACES.into_iter().map(|o| {
                (
                    SharedString::from(format!("ex-space-{}", space_id(o))),
                    crate::labels::output_space(o).into(),
                    Some(o),
                )
            }))
            .collect(),
            d.preset.space,
            |d, o, _| d.preset.space = o,
            cx,
        );
        rows.child(Self::ex_row(&t!("export-color-space"), space, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::preset_id;

    #[test]
    fn preset_ids_are_slugs() {
        assert_eq!(preset_id("Web JPEG").as_ref(), "ex-preset-web-jpeg");
        assert_eq!(preset_id("FlexColor 3F").as_ref(), "ex-preset-flexcolor-3f");
    }
}
