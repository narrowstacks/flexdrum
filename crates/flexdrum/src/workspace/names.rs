//! File name presets (docs/roadmap/file-name-presets.md): the editor in Settings > Output, the
//! names batch scans and exports get, and the conflict policy applied when a file exists.
//! Templates, presets and counters are `flexdrum_imaging::naming` (shared with `flexctl`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use flexdrum_imaging::catalog::{Catalog, next_frame_no};
use flexdrum_imaging::stocks;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::prefs::config_dir;
use super::testid::tid;
use crate::batch::PlannedJob;
use crate::doc::Kind;
use crate::icons::IconName;
use crate::naming::{
    Conflict, Counters, Expansion, NameFields, NamePreset, NamePresets, Target, Template, VARS,
    engine_code, film_code, reserve, rotation_code,
};
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, segment, segmented};

/// The editor's state and each queued scan's naming facts.
#[derive(Default)]
pub(super) struct NameEditor {
    /// The preset shown in the editor.
    editing: String,
    name_input: Option<Entity<InputState>>,
    template_input: Option<Entity<InputState>>,
    seq_input: Option<Entity<InputState>>,
    /// Why the typed name was not taken.
    rename_error: Option<String>,
    /// "Replace" was picked and waits for the user to confirm.
    confirm_overwrite: bool,
    show_vars: bool,
    /// What each batch job's name is made from, kept from when the batch started; the roll,
    /// counters and time are filled in when the scan is saved.
    jobs: HashMap<u64, NameFields>,
}

fn counters_path() -> PathBuf {
    config_dir().counters()
}

impl Workspace {
    fn presets(&self) -> &NamePresets {
        &self.settings.name_presets
    }

    /// The preset shown in the editor (the scans' preset until another is picked).
    fn editing(&self) -> NamePreset {
        self.presets()
            .get(&self.names.editing)
            .unwrap_or_else(|| self.presets().scan_preset())
    }

    /// Saves after a preset change, keeping the old single-template setting in step with the
    /// scans' preset (an older Flexdrum reading this file still names scans the same way).
    fn presets_changed(&mut self, cx: &mut Context<Self>) {
        self.settings.name_template = self.presets().scan_preset().template;
        self.save_settings(cx);
    }

    /// Creates the editor's fields the first time Settings opens.
    pub(super) fn ensure_name_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.names.template_input.is_some() {
            return;
        }
        let p = self.editing();
        self.names.editing = p.name.clone();
        let make = |v: String, ph: &str, window: &mut Window, cx: &mut Context<Self>| {
            let ph = ph.to_string();
            cx.new(|cx| {
                let mut st = InputState::new(window, cx).placeholder(ph);
                st.set_value(v, window, cx);
                st
            })
        };
        let name = make(p.name.clone(), "Preset name", window, cx);
        let template = make(p.template.clone(), "{roll}_{frame_no:2}", window, cx);
        let seq = make(
            Counters::load(&counters_path()).seq.to_string(),
            "1",
            window,
            cx,
        );
        let subs = [
            cx.subscribe_in(
                &name,
                window,
                |this: &mut Self, i, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let v = i.read(cx).value().to_string();
                        this.rename_preset(&v, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &template,
                window,
                |this: &mut Self, i, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let v = i.read(cx).value().to_string();
                        let name = this.names.editing.clone();
                        if this.settings.name_presets.set_template(&name, &v) {
                            this.presets_changed(cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(&seq, window, |_: &mut Self, i, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev
                    && let Ok(n) = i.read(cx).value().trim().parse::<u64>()
                {
                    let _ = Counters::update(&counters_path(), |c| c.seq = n.max(1));
                    cx.notify();
                }
            }),
        ];
        self._subscriptions.extend(subs);
        self.names.name_input = Some(name);
        self.names.template_input = Some(template);
        self.names.seq_input = Some(seq);
    }

    /// Shows `name` in the editor.
    fn edit_preset(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.presets().get(&name) else {
            return;
        };
        self.names.editing = p.name.clone();
        self.names.rename_error = None;
        self.names.confirm_overwrite = false;
        for (input, v) in [
            (&self.names.name_input, p.name),
            (&self.names.template_input, p.template),
        ] {
            if let Some(i) = input {
                i.update(cx, |st, cx| st.set_value(v, window, cx));
            }
        }
        cx.notify();
    }

    fn rename_preset(&mut self, new: &str, cx: &mut Context<Self>) {
        let old = self.names.editing.clone();
        if new == old || NamePresets::is_built_in(&old) {
            self.names.rename_error = None;
            return cx.notify();
        }
        match self.settings.name_presets.rename(&old, new) {
            Ok(()) => {
                self.names.editing = new.trim().to_string();
                self.names.rename_error = None;
                self.presets_changed(cx);
            }
            Err(e) => {
                self.names.rename_error = Some(e);
                cx.notify();
            }
        }
    }

    fn new_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.editing().template;
        let name = self.settings.name_presets.create("New preset", &t);
        self.presets_changed(cx);
        self.edit_preset(name, window, cx);
    }

    fn duplicate_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.editing().name;
        if let Some(name) = self.settings.name_presets.duplicate(&from) {
            self.presets_changed(cx);
            self.edit_preset(name, window, cx);
        }
    }

    fn delete_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.editing().name;
        if self.settings.name_presets.delete(&name) {
            self.status = format!("Deleted the name preset \"{name}\"");
            self.presets_changed(cx);
            let next = self.presets().scan_preset().name;
            self.edit_preset(next, window, cx);
        }
    }

    /// Picks the conflict policy; Replace waits for a confirmation first.
    fn pick_conflict(&mut self, c: Conflict, confirmed: bool, cx: &mut Context<Self>) {
        let name = self.editing().name;
        if c == Conflict::Overwrite && !confirmed {
            self.names.confirm_overwrite = true;
            return cx.notify();
        }
        self.names.confirm_overwrite = false;
        if self.settings.name_presets.set_conflict(&name, c) {
            self.presets_changed(cx);
        }
        cx.notify();
    }

    fn use_preset(&mut self, for_scans: bool, cx: &mut Context<Self>) {
        let name = self.editing().name;
        let p = &mut self.settings.name_presets;
        if for_scans {
            p.scans = name;
        } else {
            p.exports = name;
        }
        self.presets_changed(cx);
    }

    // -----------------------------------------------------------------------------------------
    // Names for scans and exports
    // -----------------------------------------------------------------------------------------

    /// The current roll's frame `ahead` crops from now, as the job will get it.
    fn predicted_catalog(&self, ahead: usize) -> Option<Catalog> {
        let r = self.roll_ui.current.as_ref()?;
        let mut no = if r.next_frame.trim().is_empty() {
            "1".to_string()
        } else {
            r.next_frame.trim().to_string()
        };
        for _ in 0..ahead {
            no = next_frame_no(Some(&no));
        }
        Some(Catalog::new(r.roll.clone(), Some(no)))
    }

    /// What a planned job's name is made from (no roll, counters from the start).
    fn job_fields(&self, n: usize, job: &PlannedJob) -> NameFields {
        NameFields {
            frame: Some(self.frame.name.to_string()),
            n: Some(n as u64),
            film: Some(film_code(self.film).into()),
            engine: Some(engine_code(self.engine).into()),
            dpi: job.plan.as_ref().ok().map(|p| p.dpi),
            size: job.output_px(),
            rotation: Some(rotation_code(job.orient)),
            ..NameFields::now()
        }
    }

    /// Names planned jobs with `template` (default: the scans' preset), as they will be saved
    /// if nothing else is written first: the roll's next frame numbers, the next counters.
    pub(super) fn name_jobs(&self, jobs: &mut [PlannedJob], template: Option<&Template>) {
        let own;
        let t = match template {
            Some(t) => t,
            None => {
                own = parse_or_default(&self.presets().scan_preset().template);
                &own
            }
        };
        // Planning runs on every frame drawn: read the counters file only when they are used.
        let counters = if t.uses_counters() {
            Counters::load(&counters_path())
        } else {
            Counters::default()
        };
        let db = stocks::shared();
        for (i, job) in jobs.iter_mut().enumerate() {
            let catalog = self.predicted_catalog(i);
            let mut f = self.job_fields(i + 1, job);
            let ahead = if t.uses_counters() { i as u64 } else { 0 };
            let roll = catalog.as_ref().map(|c| c.roll.id.clone());
            f.counters = counters.values(roll.as_deref(), f.now.date(), ahead);
            f.catalog = catalog.map(|c| c.resolve(Some(&db)));
            job.name = t.expand(&f).display("");
        }
    }

    /// Keeps what job `id` (the `n`th of its batch) is named from, for when it is saved.
    pub(super) fn remember_job_name(&mut self, id: u64, n: usize, job: &PlannedJob) {
        let f = self.job_fields(n, job);
        self.names.jobs.insert(id, f);
    }

    /// What job `id`'s name is made from, as kept when its batch started.
    pub(super) fn job_name_fields(&self, id: u64) -> Option<NameFields> {
        self.names.jobs.get(&id).cloned()
    }

    /// Gives job `id` the name fields of another (a retry of it).
    pub(super) fn set_job_name_fields(&mut self, id: u64, f: NameFields) {
        self.names.jobs.insert(id, f);
    }

    /// Drops what job `id`'s name was made from (it was replaced by a retry).
    pub(super) fn forget_job_name(&mut self, id: u64) {
        self.names.jobs.remove(&id);
    }

    /// With the Skip policy, a planned job whose file already exists is not scanned.
    pub(super) fn skip_existing(&self, job: &PlannedJob) -> bool {
        let p = self.presets().scan_preset();
        p.conflict == Conflict::Skip && self.output_dir().join(format!("{}.fff", job.name)).exists()
    }

    /// Whether `p` is a file open in the window (never replaced).
    fn is_open(&self, p: &Path) -> bool {
        self.docs
            .iter()
            .any(|d| matches!(d.kind(), Kind::Scan { path: Some(q) } if q == p))
    }

    /// Reserves the file a finished scan is saved to: the scans' preset with the job's roll and
    /// frame and the counters (advanced only now that a file is written), under its policy.
    /// A file that appeared since the batch started gets a number rather than being skipped.
    pub(super) fn scan_target(
        &mut self,
        job: u64,
        planned: &str,
        catalog: Option<&Catalog>,
    ) -> std::io::Result<PathBuf> {
        let preset = self.presets().scan_preset();
        let t = parse_or_default(&preset.template);
        let known = self.names.jobs.remove(&job);
        let mut f = known.clone().unwrap_or_else(NameFields::now);
        f.now = NameFields::now().now;
        f.catalog = catalog.map(|c| c.resolve(Some(&stocks::shared())));
        let roll = catalog.map(|c| c.roll.id.clone());
        let dir = self.output_dir();
        let policy = match preset.conflict {
            Conflict::Skip => Conflict::Counter,
            c => c,
        };
        let open = |p: &Path| self.is_open(p);
        let target = Counters::update(&counters_path(), |c| {
            f.counters = c.values(roll.as_deref(), f.now.date(), 0);
            let name = match known {
                Some(_) => t.expand(&f),
                None => Expansion::plain(planned),
            };
            let r = reserve(&dir, &name, "fff", policy, &open);
            if r.is_ok() && t.uses_counters() {
                c.advance(roll.as_deref(), f.now.date());
            }
            r
        })??;
        Ok(target.path().map(Path::to_path_buf).unwrap_or_default())
    }

    /// What document `i` is named from for an export or save.
    fn doc_fields(&self, i: usize) -> NameFields {
        self.docs[i].name_fields(self.settings.export.long_edge)
    }

    /// The name document `i` exports with: the exports' preset, the counters' next values.
    pub(super) fn export_name(&self, i: usize) -> (Expansion, Conflict) {
        let p = self.presets().export_preset();
        let t = parse_or_default(&p.template);
        let mut f = self.doc_fields(i);
        let roll = f.catalog.as_ref().map(|c| c.roll_id.clone());
        f.counters = Counters::load(&counters_path()).values(roll.as_deref(), f.now.date(), 0);
        (t.expand(&f), p.conflict)
    }

    /// The folder and file name the Export and Save As dialogs suggest for document `i`.
    pub(super) fn suggested(&self, i: usize, suffix: &str, ext: &str) -> (PathBuf, String) {
        let (e, _) = self.export_name(i);
        let dir = self.output_dir().join(e.folder());
        let _ = std::fs::create_dir_all(&dir);
        (dir, format!("{}{suffix}.{ext}", e.stem()))
    }

    /// Exports the selected document straight into the output folder, named by the exports'
    /// preset and its conflict policy (no dialog).
    pub(super) fn export_to_output(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let ext = self.settings.export.format.extension();
        let p = self.presets().export_preset();
        let dir = self.output_dir();
        match self.export_target(i, ext) {
            Ok(Target::Skipped(path)) => {
                self.status = format!(
                    "Not exported: {} exists (the preset \"{}\" skips existing files)",
                    path.display(),
                    p.name
                );
                cx.notify();
            }
            Ok(t) => {
                let path = t.path().map(Path::to_path_buf).unwrap_or_default();
                self.export_to(path, cx);
            }
            Err(e) => {
                self.status = format!("Export failed: {}: {e}", dir.display());
                cx.notify();
            }
        }
    }

    /// Where document `i` exports to in the output folder with extension `ext`: named by the
    /// exports' preset and its conflict policy, counters advanced.
    pub(super) fn export_target(&self, i: usize, ext: &str) -> std::io::Result<Target> {
        let p = self.presets().export_preset();
        let t = parse_or_default(&p.template);
        let mut f = self.doc_fields(i);
        let roll = f.catalog.as_ref().map(|c| c.roll_id.clone());
        let dir = self.output_dir();
        let open = |p: &Path| self.is_open(p);
        Counters::update(&counters_path(), |c| {
            f.counters = c.values(roll.as_deref(), f.now.date(), 0);
            let r = reserve(&dir, &t.expand(&f), ext, p.conflict, &open);
            if matches!(r, Ok(Target::New(_) | Target::Replace(_))) && t.uses_counters() {
                c.advance(roll.as_deref(), f.now.date());
            }
            r
        })
        .and_then(|r| r)
    }

    // -----------------------------------------------------------------------------------------
    // The editor
    // -----------------------------------------------------------------------------------------

    /// A line of the window state for the UI test harness.
    pub(super) fn names_state(&self) -> String {
        let p = self.editing();
        let (preview, problems) = self.name_preview(&p);
        format!(
            "names: scans={} exports={} editing={} template={} conflict={} confirm={} vars={}\n\
             name preview: {}\nname problems: {}\n",
            self.presets().scans,
            self.presets().exports,
            p.name,
            p.template,
            p.conflict.id(),
            self.names.confirm_overwrite,
            self.names.show_vars,
            preview
                .iter()
                .map(|(_, n, _)| n.clone())
                .collect::<Vec<_>>()
                .join(" | "),
            problems.join(" | "),
        )
    }

    /// Example names for `p`: the next scans of the selected preview (up to three) and the
    /// selected document's export, each with a note; and the template's problems.
    fn name_preview(&self, p: &NamePreset) -> (Vec<PreviewLine>, Vec<String>) {
        let t = match Template::parse(&p.template) {
            Ok(t) => t,
            Err(errs) => return (Vec::new(), errs.iter().map(|e| e.to_string()).collect()),
        };
        let mut problems = Vec::new();
        let mut out = Vec::new();
        let mut missing: Vec<&str> = Vec::new();
        let dir = self.output_dir();
        let mut jobs = self.jobs();
        jobs.truncate(3);
        self.name_jobs(&mut jobs, Some(&t));
        let mut seen: Vec<String> = Vec::new();
        for (i, j) in jobs.iter().enumerate() {
            let name = format!("{}.fff", j.name);
            let note = if seen.contains(&name) {
                Some("same name as above: gets a number".to_string())
            } else if dir.join(&name).exists() {
                Some(exists_note(p.conflict))
            } else {
                None
            };
            seen.push(name.clone());
            out.push((if i == 0 { "Next scans" } else { "" }, name, note));
            let mut f = self.job_fields(i + 1, j);
            f.catalog = self
                .predicted_catalog(i)
                .map(|c| c.resolve(Some(&stocks::shared())));
            for m in t.expand(&f).missing {
                if !missing.contains(&m) {
                    missing.push(m);
                }
            }
        }
        if let Some(i) = self.selected.filter(|&i| !self.docs[i].is_preview()) {
            let ext = self.settings.export.format.extension();
            let e = t.expand(&self.doc_fields(i));
            let name = e.display(ext);
            let note = dir.join(&name).exists().then(|| exists_note(p.conflict));
            out.push(("Selected document", name, note));
            for m in e.missing {
                if !missing.contains(&m) {
                    missing.push(m);
                }
            }
        }
        if !missing.is_empty() {
            let list: Vec<String> = missing.iter().map(|m| format!("{{{m}}}")).collect();
            problems.push(format!(
                "No value for {}: left empty. Give a fallback, e.g. {{{}|none}}.",
                list.join(", "),
                missing[0]
            ));
        }
        (out, problems)
    }

    /// Settings > Output, File names: the presets, the editor and its live preview.
    pub(super) fn name_rows(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let editing = self.editing();
        let built_in = NamePresets::is_built_in(&editing.name);
        let presets = self.presets().clone();

        let mut list = div().h_flex().flex_wrap().gap_1();
        for (i, preset) in presets.all().into_iter().enumerate() {
            let on = preset.name == editing.name;
            let mut tags = Vec::new();
            if preset.name == presets.scans {
                tags.push("scans");
            }
            if preset.name == presets.exports {
                tags.push("exports");
            }
            let label = if tags.is_empty() {
                preset.name.clone()
            } else {
                format!("{} ({})", preset.name, tags.join(", "))
            };
            let id = SharedString::from(format!("name-preset-{i}"));
            let name = preset.name.clone();
            list = list.child(tid(
                &id,
                div()
                    .id(id.clone())
                    .px_2()
                    .py(px(3.))
                    .rounded(px(5.))
                    .border_1()
                    .text_role(TextRole::Caption, cx)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(on, |d| {
                        d.bg(p.accent)
                            .text_color(p.accent_fg)
                            .border_color(p.accent)
                    })
                    .when(!on, |d| d.border_color(p.border).hover(|d| d.bg(p.hover)))
                    .when(NamePresets::is_built_in(&preset.name), |d| d.italic())
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_preset(name.clone(), window, cx)
                    })),
            ));
        }
        let action = |id: &'static str, ic: IconName, label: &'static str, tip: &'static str| {
            button(id, ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(ic))
                .label(label)
                .tooltip(tip)
        };
        let actions = div()
            .h_flex()
            .gap_1()
            .child(tid(
                "name-new",
                action(
                    "name-new",
                    IconName::Plus,
                    "New",
                    "A new preset from this one's template",
                )
                .on_click(cx.listener(|this, _, window, cx| this.new_preset(window, cx))),
            ))
            .child(tid(
                "name-dup",
                action(
                    "name-dup",
                    IconName::Copy,
                    "Duplicate",
                    "Copy this preset to edit it",
                )
                .on_click(cx.listener(|this, _, window, cx| this.duplicate_preset(window, cx))),
            ))
            .child(tid(
                "name-delete",
                action(
                    "name-delete",
                    IconName::Trash,
                    "Delete",
                    "Delete this preset",
                )
                .disabled(built_in)
                .on_click(cx.listener(|this, _, window, cx| this.delete_preset(window, cx))),
            ))
            .child(div().flex_1())
            .child(tid(
                "name-use-scans",
                action(
                    "name-use-scans",
                    IconName::ScanLine,
                    "Use for scans",
                    "Batch scans are saved with this preset",
                )
                .disabled(presets.scans == editing.name)
                .on_click(cx.listener(|this, _, _, cx| this.use_preset(true, cx))),
            ))
            .child(tid(
                "name-use-exports",
                action(
                    "name-use-exports",
                    IconName::ImageDown,
                    "Use for exports",
                    "Exports and Save As are named with this preset",
                )
                .disabled(presets.exports == editing.name)
                .on_click(cx.listener(|this, _, _, cx| this.use_preset(false, cx))),
            ));

        let name_field = div()
            .v_flex()
            .gap_0p5()
            .when_some(self.names.name_input.clone(), |d, i| {
                d.child(tid("name-name", Input::new(&i).small().disabled(built_in)))
            })
            .when_some(self.names.rename_error.clone(), |d, e| {
                d.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.danger)
                        .child(e),
                )
            })
            .when(built_in, |d| {
                d.child(Workspace::note(
                    "Built-in presets cannot be changed: Duplicate one to edit it.",
                    cx,
                ))
            });

        let (preview, problems) = self.name_preview(&editing);
        let errors = Template::parse(&editing.template).is_err();
        let mut preview_box = div()
            .v_flex()
            .gap_0p5()
            .text_role(TextRole::Caption, cx)
            .numeric();
        if preview.is_empty() && !errors {
            preview_box = preview_box.child(
                div()
                    .text_color(p.muted)
                    .child("Select a preview or a scan to see its file name here."),
            );
        }
        for (label, name, note) in preview {
            preview_box = preview_box.child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(div().w(px(110.)).text_color(p.muted).child(label))
                    .child(div().text_color(p.fg).font_semibold().child(name))
                    .when_some(note, |d, n| d.child(div().text_color(p.warn).child(n))),
            );
        }
        for pr in problems {
            preview_box = preview_box.child(
                div()
                    .text_color(if errors { p.danger } else { p.warn })
                    .child(pr),
            );
        }

        let template_field = div()
            .v_flex()
            .gap_1()
            .when_some(self.names.template_input.clone(), |d, i| {
                d.child(tid(
                    "pref-file-names",
                    Input::new(&i).small().disabled(built_in),
                ))
            })
            .child(preview_box)
            .child(
                div()
                    .h_flex()
                    .items_start()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Workspace::note(
                        "Variables in braces; {seq:4} pads to 0042, {date:%Y%m%d} formats a date, \
                         {stock|none} gives a fallback, / makes a subfolder.",
                        cx,
                    )))
                    .child(tid(
                        "name-vars",
                        button("name-vars", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .label(if self.names.show_vars {
                                "Hide variables"
                            } else {
                                "All variables"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.names.show_vars = !this.names.show_vars;
                                cx.notify();
                            })),
                    )),
            )
            .when(self.names.show_vars, |d| d.child(vars_help(cx)));

        let mut conflict = segmented(cx);
        for c in Conflict::ALL {
            conflict = conflict.child(
                segment(
                    SharedString::from(format!("name-conflict-{}", c.id())),
                    c.label(),
                    None,
                    editing.conflict == c,
                    built_in,
                    cx,
                )
                .when(!built_in, |s| {
                    s.on_click(cx.listener(move |this, _, _, cx| this.pick_conflict(c, false, cx)))
                }),
            );
        }
        let conflict_note: AnyElement = if self.names.confirm_overwrite {
            div()
                .v_flex()
                .gap_1()
                .child(div().text_role(TextRole::Caption, cx).text_color(p.warn).child(
                    "Replace existing files with the same name? Scans and exports with this \
                     preset will overwrite them without asking again (a file open in Flexdrum is \
                     never replaced).",
                ))
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .child(tid(
                            "name-overwrite-confirm",
                            button(
                                "name-overwrite-confirm",
                                ButtonKind::Danger,
                                ButtonSize::XSmall,
                                cx,
                            )
                            .label("Replace files")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pick_conflict(Conflict::Overwrite, true, cx)
                            })),
                        ))
                        .child(tid(
                            "name-overwrite-cancel",
                            button(
                                "name-overwrite-cancel",
                                ButtonKind::Ghost,
                                ButtonSize::XSmall,
                                cx,
                            )
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.names.confirm_overwrite = false;
                                cx.notify();
                            })),
                        )),
                )
                .into_any_element()
        } else {
            Workspace::note(
                match editing.conflict {
                    Conflict::Counter => {
                        "An existing file is kept; the new one gets a number: \"name 2\"."
                    }
                    Conflict::Skip => {
                        "An existing file is kept and nothing is written: batch scans leave out \
                         crops whose file exists, exports stop."
                    }
                    Conflict::Overwrite => {
                        "An existing file is replaced (never one open in Flexdrum)."
                    }
                },
                cx,
            )
        };

        let seq = div()
            .h_flex()
            .gap_2()
            .when_some(self.names.seq_input.clone(), |d, i| {
                d.child(
                    div()
                        .w(px(90.))
                        .flex_shrink_0()
                        .child(tid("name-seq", Input::new(&i).small())),
                )
            })
            .child(div().flex_1().min_w_0().child(Workspace::note(
                "The next {seq}; {roll_seq} and {day_seq} count per roll and per day. Counters \
                 move on only when a file is written.",
                cx,
            )));

        div()
            .v_flex()
            .child(Workspace::pref_row(
                "Presets",
                div().v_flex().gap_1().child(list).child(actions),
                None,
                cx,
            ))
            .child(Workspace::pref_row("Name", name_field, None, cx))
            .child(Workspace::pref_row("Template", template_field, None, cx))
            .child(Workspace::pref_row(
                "If the file exists",
                conflict,
                Some(conflict_note),
                cx,
            ))
            .child(Workspace::pref_row("Next number", seq, None, cx))
    }
}

/// One example in the editor: a label, the file name, a note (exists, duplicate).
type PreviewLine = (&'static str, String, Option<String>);

/// The variable list shown under the template.
fn vars_help(cx: &App) -> Div {
    let p = palette(cx);
    let mut d = div()
        .id("name-vars-list")
        .v_flex()
        .gap_0p5()
        .p_2()
        .rounded(px(6.))
        .bg(p.app)
        .border_1()
        .border_color(p.border)
        .text_role(TextRole::Caption, cx);
    let mut group = "";
    for v in VARS {
        if v.group != group {
            group = v.group;
            d = d.child(
                div()
                    .pt_1()
                    .font_semibold()
                    .text_color(p.muted)
                    .child(group.to_uppercase()),
            );
        }
        d = d.child(
            div()
                .h_flex()
                .gap_2()
                .child(
                    div()
                        .w(px(100.))
                        .text_color(p.fg)
                        .child(format!("{{{}}}", v.name)),
                )
                .child(div().text_color(p.muted).child(v.help)),
        );
    }
    div().child(d)
}

fn exists_note(c: Conflict) -> String {
    match c {
        Conflict::Counter => "exists: the new file gets a number",
        Conflict::Skip => "exists: skipped",
        Conflict::Overwrite => "exists: replaced",
    }
    .into()
}

/// A template, or FlexColor's when it has errors (the editor shows them).
fn parse_or_default(t: &str) -> Template {
    Template::parse(t).unwrap_or_else(|_| {
        Template::parse(crate::naming::FLEXCOLOR_TEMPLATE).expect("built-in template parses")
    })
}
