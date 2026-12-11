//! The export sheet (File > Export..., Cmd/Ctrl E): pick a preset, see what kind of file it
//! writes, change format, size and quality, save the result as a preset, then choose where to
//! write. The rules are in `export_draft.rs`; this file draws them.

use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::export::{Format, OutputSharpening};
use flexdrum_imaging::icc::OutputSpace;
use flexdrum_library::presets::{self, ExportPreset, OutputKind};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::export_draft::{self, ExportDraft, SETTINGS, SizeBy};
use super::pick::pick_new_path;
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, segment, segmented};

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

/// Quality quick picks.
const QUALITIES: [u8; 4] = [60, 75, 85, 95];

/// What a quick pick of `q` says: quality 100 is lossless in JPEG XL.
fn quality_label(f: Format, q: u8) -> String {
    if f == Format::Jxl && q >= 100 {
        "Lossless".into()
    } else {
        q.to_string()
    }
}

/// The sheet's state: the draft and its fields.
#[derive(Default)]
pub(super) struct ExportUi {
    pub draft: Option<ExportDraft>,
    quality: Option<Entity<InputState>>,
    size_a: Option<Entity<InputState>>,
    size_b: Option<Entity<InputState>>,
    name: Option<Entity<InputState>>,
    /// The "Save as preset" field is open.
    naming: bool,
    /// The result of the last save or delete, or why it failed.
    notice: Option<String>,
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
fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text).build(window, cx)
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
    /// The presets the sheet lists: Settings, the built-ins, the user's.
    pub(super) fn export_list(&self) -> Vec<ExportPreset> {
        export_draft::listed(&self.export_settings(), &self.settings.export_presets)
    }

    /// File > Export...: the export sheet for the selected document, from the last preset used.
    pub(super) fn open_export_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        self.ensure_export_inputs(window, cx);
        let list = self.export_list();
        let p = presets::find(&list, &self.settings.export_last).unwrap_or(&list[0]);
        self.ex.draft = Some(ExportDraft::of(p));
        self.ex.naming = false;
        self.ex.notice = None;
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
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Preset name"));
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
        let Some(d) = &self.ex.draft else { return };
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
        let Some(d) = &mut self.ex.draft else { return };
        let changed = match f {
            Field::Quality => d.set_quality(text),
            Field::SizeA => d.set_size_value(text, false),
            Field::SizeB => d.set_size_value(text, true),
        };
        if changed {
            cx.notify();
        }
    }

    /// Changes the draft with `f`, then refills the fields.
    fn edit_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ExportDraft, (usize, usize)),
    ) {
        let size = self.export_scan_size();
        if let Some(d) = &mut self.ex.draft {
            f(d, size);
        }
        self.ex.notice = None;
        self.sync_export_inputs(window, cx);
        cx.notify();
    }

    /// The pixel size of the selected document's image.
    fn export_scan_size(&self) -> (usize, usize) {
        self.selected
            .and_then(|i| self.docs.get(i))
            .map(|d| (d.doc().image.width(), d.doc().image.height()))
            .unwrap_or((1, 1))
    }

    fn pick_export_preset(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.export_list();
        if let Some(p) = presets::find(&list, name) {
            self.ex.draft = Some(ExportDraft::of(p));
            self.ex.notice = None;
            self.sync_export_inputs(window, cx);
            cx.notify();
        }
    }

    /// Saves the draft as the user's preset `name`.
    fn save_export_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(d) = &self.ex.draft else { return };
        let preset = d.preset.clone();
        match export_draft::save_user(&mut self.settings.export_presets, &preset, name) {
            Ok(()) => {
                let name = name.trim().to_string();
                self.ex.draft = Some(ExportDraft::of(&ExportPreset {
                    name: name.clone(),
                    ..preset
                }));
                self.ex.naming = false;
                self.ex.notice = Some(format!("Saved preset {name}."));
                self.save_settings(cx);
            }
            Err(e) => self.ex.notice = Some(e),
        }
        cx.notify();
    }

    fn delete_export_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.ex.draft.as_ref().map(|d| d.from.clone()) else {
            return;
        };
        if export_draft::delete_user(&mut self.settings.export_presets, &name) {
            if self.settings.export_last.eq_ignore_ascii_case(&name) {
                self.settings.export_last.clear();
            }
            self.save_settings(cx);
            self.pick_export_preset(SETTINGS, window, cx);
            self.ex.notice = Some(format!("Deleted preset {name}."));
        }
    }

    /// Export...: closes the sheet and asks where to write the draft's file.
    fn export_from_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(i), Some(d)) = (self.selected, self.ex.draft.clone()) else {
            return;
        };
        let list = self.export_list();
        if !d.changed(&list) {
            self.settings.export_last = d.from.clone();
            self.save_settings(cx);
        }
        let (dir, name) = self.suggested(i, &d.preset.suffix, d.extension());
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
        let Some(d) = &self.ex.draft else {
            return String::new();
        };
        let (w, h) = self.export_scan_size();
        format!(
            "export sheet: preset={} changed={} kind={} size_by={:?} result={} presets={}\n",
            d.from,
            d.changed(&self.export_list()),
            d.kind().label(),
            d.size_by(),
            d.summary(w, h),
            self.settings.export_presets.len(),
        )
    }

    /// One row: a label, its control, and an optional caption under the control.
    fn ex_row(label: &str, control: impl IntoElement, cx: &App) -> Div {
        Self::pref_row(label, control, None, cx)
    }

    /// The export sheet.
    pub(in crate::workspace) fn export_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(d) = self.ex.draft.clone() else {
            return div();
        };
        let list = self.export_list();
        let (w, h) = self.export_scan_size();
        let changed = d.changed(&list);
        let user = !export_draft::name_problem(&d.from).is_some()
            && self
                .settings
                .export_presets
                .iter()
                .any(|q| q.name.eq_ignore_ascii_case(&d.from));

        // Presets, as wrapping chips.
        let mut chips = div().flex().flex_wrap().gap_1();
        for pr in &list {
            let name = pr.name.clone();
            let label = if pr.name.eq_ignore_ascii_case(&d.from) && changed {
                format!("{} (changed)", pr.name)
            } else {
                pr.name.clone()
            };
            chips = chips.child(tid(
                preset_id(&pr.name),
                div().min_w(px(96.)).child(
                    segment(
                        preset_id(&pr.name),
                        &label,
                        None,
                        pr.name == d.from,
                        false,
                        cx,
                    )
                    .tooltip(tip(pr.kind.tooltip()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_export_preset(&name, window, cx)
                    })),
                ),
            ));
        }

        // What kind of file.
        let mut kinds = segmented(cx);
        for k in OutputKind::ALL {
            let id = SharedString::from(format!("ex-kind-{}", kind_id(k)));
            kinds = kinds.child(tid(
                id.clone(),
                segment(id, k.label(), None, d.kind().same_kind(k), false, cx)
                    .tooltip(tip(k.tooltip()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_draft(window, cx, |d, _| d.set_kind(k))
                    })),
            ));
        }

        let mut body = div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(Self::ex_row("Preset", chips, cx))
            .child(Self::ex_row("Kind", kinds, cx));

        body = match d.kind() {
            OutputKind::Edited => body.child(self.edited_rows(&d, cx)),
            OutputKind::File3F { flexcolor } => {
                let mut flavor = segmented(cx);
                for (fc, label, id) in [
                    (false, "Flexdrum 3F", "ex-3f-flexdrum"),
                    (true, "FlexColor 3F", "ex-3f-flexcolor"),
                ] {
                    flavor = flavor.child(tid(
                        id,
                        segment(id, label, None, flexcolor == fc, false, cx)
                            .tooltip(tip(if fc {
                                "FlexColor 4.8 can open this file."
                            } else {
                                "Keeps all Flexdrum settings."
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_draft(window, cx, |d, _| {
                                    d.preset.kind = OutputKind::File3F { flexcolor: fc };
                                    d.preset.suffix = if fc {
                                        " (FlexColor)".into()
                                    } else {
                                        String::new()
                                    };
                                })
                            })),
                    ));
                }
                body.child(Self::ex_row("Type", flavor, cx))
            }
            OutputKind::Raw | OutputKind::RawNegative => {
                let mut file = segmented(cx);
                for (tiff, label, id, tip_text) in [
                    (
                        false,
                        "DNG",
                        "ex-raw-dng",
                        "A linear DNG with the scanner's color matrices.",
                    ),
                    (
                        true,
                        "Linear TIFF",
                        "ex-raw-tiff",
                        "A 16-bit linear TIFF. Use it in tools that do not read DNG.",
                    ),
                ] {
                    file = file.child(tid(
                        id,
                        segment(id, label, None, d.raw_tiff() == tiff, false, cx)
                            .tooltip(tip(tip_text))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_draft(window, cx, |d, _| d.set_raw_tiff(tiff))
                            })),
                    ));
                }
                let note = if d.kind() == OutputKind::Raw {
                    "Flexdrum inverts a negative into a linear positive. Slides are as scanned. \
                     No size, sharpening or color conversion."
                } else {
                    "The negative as scanned. Flexdrum does not invert it. Use this file in \
                     Negative Lab Pro or a raw editor."
                };
                body.child(Self::ex_row("File type", file, cx))
                    .child(Self::note(note, cx))
            }
        };

        let problem = d.problem(w, h);
        body = body
            .child(
                div()
                    .text_role(TextRole::Body, cx)
                    .child(format!("Result: {}", d.summary(w, h))),
            )
            .when_some(problem.clone(), |b, t| {
                b.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.danger)
                        .child(t),
                )
            });

        // Save as preset.
        if self.ex.naming
            && let Some(name) = &self.ex.name
        {
            body = body.child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .child(tid("ex-name", Input::new(name).xsmall())),
                    )
                    .child(tid(
                        "ex-name-ok",
                        button("ex-name-ok", ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label("Save")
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
        body = body.when_some(self.ex.notice.clone(), |b, t| b.child(Self::note(t, cx)));

        body.child(
            div()
                .h_flex()
                .gap_2()
                .pt_2()
                .child(tid(
                    "ex-save-preset",
                    button(
                        "ex-save-preset",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label("Save as Preset...")
                    .tooltip("Keep these choices as a preset with a name.")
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
                        button(
                            "ex-delete-preset",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .label("Delete Preset")
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.delete_export_preset(window, cx)
                            }),
                        ),
                    ))
                })
                .child(div().flex_1())
                .child(tid(
                    "ex-cancel",
                    button("ex-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| this.close_sheet(window, cx))),
                ))
                .child(tid(
                    "ex-export",
                    button("ex-export", ButtonKind::Primary, ButtonSize::Small, cx)
                        .label("Export...")
                        .unavailable(problem.is_some())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.export_from_sheet(window, cx)),
                        ),
                )),
        )
    }

    /// Format, depth, quality, size, sharpening and color of an edited image.
    fn edited_rows(&self, d: &ExportDraft, cx: &mut Context<Self>) -> Div {
        let spec = d.spec().clone();
        let mut format = segmented(cx);
        for f in EDITED_FORMATS {
            let id = SharedString::from(format!("ex-format-{}", format_id(f)));
            format = format.child(tid(
                id.clone(),
                segment(id, f.label(), None, spec.format == f, false, cx).on_click(cx.listener(
                    move |this, _, window, cx| this.edit_draft(window, cx, |d, _| d.set_format(f)),
                )),
            ));
        }
        let mut rows = div()
            .v_flex()
            .gap_1()
            .child(Self::ex_row("Format", format, cx));

        if spec.format.bit_depths().len() > 1 {
            let mut bits = segmented(cx);
            for b in spec.format.bit_depths().iter().copied() {
                let id = SharedString::from(format!("ex-bits-{b}"));
                bits = bits.child(tid(
                    id.clone(),
                    segment(id, &format!("{b}-bit"), None, spec.bits() == b, false, cx).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.edit_draft(window, cx, |d, _| d.preset.spec.bits = b)
                        }),
                    ),
                ));
            }
            rows = rows.child(Self::ex_row("Bit depth", bits, cx));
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
                "Quality",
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

        // Size.
        let by = d.size_by();
        let mut size = segmented(cx);
        for m in SizeBy::ALL {
            let id = SharedString::from(format!("ex-size-{}", m.key()));
            size = size.child(tid(
                id.clone(),
                segment(id, m.label(), None, by == m, false, cx)
                    .tooltip(tip(m.tooltip()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_draft(window, cx, |d, (w, h)| d.set_size_by(m, w, h))
                    })),
            ));
        }
        rows = rows.child(Self::ex_row("Size", size, cx));
        if by != SizeBy::Full
            && let (Some(a), Some(b)) = (&self.ex.size_a, &self.ex.size_b)
        {
            let unit = |t: &'static str| {
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(palette(cx).muted)
                    .child(t)
            };
            let mut fields = div().h_flex().gap_2().child(
                div()
                    .w(px(80.))
                    .child(tid("ex-size-a", Input::new(a).xsmall())),
            );
            fields = if by == SizeBy::Fit {
                fields
                    .child(unit("x"))
                    .child(
                        div()
                            .w(px(80.))
                            .child(tid("ex-size-b", Input::new(b).xsmall())),
                    )
                    .child(unit("px"))
            } else if by == SizeBy::Percent {
                fields.child(unit("%"))
            } else {
                fields.child(unit("px"))
            };
            let label = match by {
                SizeBy::Fit => "Width x height",
                SizeBy::Percent => "Percent",
                _ => "Pixels",
            };
            rows = rows.child(Self::ex_row(label, fields, cx));
        }

        let mut sharpen = segmented(cx);
        for s in OutputSharpening::ALL {
            let id = SharedString::from(format!("ex-sharpen-{}", s.label().to_lowercase()));
            sharpen = sharpen.child(tid(
                id.clone(),
                segment(id, s.label(), None, spec.sharpening == s, false, cx).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.edit_draft(window, cx, |d, _| d.preset.spec.sharpening = s)
                    }),
                ),
            ));
        }
        rows = rows.child(Self::ex_row("Sharpening", sharpen, cx));

        let mut space = segmented(cx);
        let current = d.preset.space;
        for o in SPACES.into_iter().map(Some).chain([None]) {
            let label = o.map_or("Settings", |o| o.label());
            let id = SharedString::from(format!("ex-space-{}", o.map_or("settings", space_id)));
            space = space.child(tid(
                id.clone(),
                segment(
                    id,
                    label,
                    None,
                    current == o,
                    spec.format.srgb_only() && o.is_some() && o != Some(OutputSpace::Srgb),
                    cx,
                )
                .when(o.is_none(), |s| {
                    s.tooltip(tip("Use the color space in Settings > Output."))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_draft(window, cx, |d, _| d.preset.space = o)
                })),
            ));
        }
        rows.child(Self::ex_row("Color space", space, cx))
            .when(spec.format.srgb_only(), |r| {
                r.child(Self::note("AVIF is always sRGB.", cx))
            })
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
