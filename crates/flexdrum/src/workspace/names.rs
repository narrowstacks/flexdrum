//! File name presets (docs/roadmap/file-name-presets.md): the editor in Settings > Export, the
//! names batch scans and exports get, and the conflict policy applied when a file exists.
//! Templates, presets and counters are `flexdrum_imaging::naming` (shared with `flexctl`).

use std::path::{Path, PathBuf};

use flexdrum_imaging::catalog::{Catalog, next_frame_no};
use flexdrum_imaging::stocks;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::batch::PlannedJob;
use crate::clock::{self, Now};
use crate::doc::Kind;
use crate::icons::IconName;
use crate::naming::{
    Conflict, Counters, Expansion, NameFields, NamePreset, NamePresets, Place, Target, Template,
    VARS, film_code, peek_name, reserve, reserve_named, rotation_code,
};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, segment, segmented};
use flexdrum_library::counters_path;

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
        let name = make(p.name.clone(), &t!("export-preset-name"), window, cx);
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
        let name = self
            .settings
            .name_presets
            .create(&t!("names-new-preset-name"), &t);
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
            self.status = t!("status-names-deleted", name = name.clone());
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
    fn job_fields(&self, n: usize, job: &PlannedJob, now: Now) -> NameFields {
        NameFields {
            frame: Some(self.frame.name.to_string()),
            n: Some(n as u64),
            film: Some(film_code(self.film).into()),
            engine: Some(self.engine.code().into()),
            dpi: job.plan.as_ref().ok().map(|p| p.dpi),
            size: job.output_px(),
            rotation: Some(rotation_code(job.orient)),
            ..NameFields::new(now.naive_local())
        }
    }

    /// Names planned jobs with `template` (default: the scans' preset), as they will be saved
    /// if nothing else is written first: the roll's next frame numbers, the next counters.
    pub(super) fn name_jobs(&self, jobs: &mut [PlannedJob], template: Option<&Template>, now: Now) {
        let crops: Vec<usize> = (0..jobs.len()).collect();
        self.name_jobs_of(jobs, &crops, template, now);
    }

    /// [`Workspace::name_jobs`] for jobs that are some of the preview's crops: `crops[k]` is
    /// job `k`'s index among all the crops (its crop number), while the roll frame and the
    /// counters count only the jobs that run, so none is skipped (issue 736).
    pub(super) fn name_jobs_of(
        &self,
        jobs: &mut [PlannedJob],
        crops: &[usize],
        template: Option<&Template>,
        now: Now,
    ) {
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
            let mut f = self.job_fields(crops.get(i).copied().unwrap_or(i) + 1, job, now);
            let ahead = if t.uses_counters() { i as u64 } else { 0 };
            let roll = catalog.as_ref().map(|c| c.roll.id.clone());
            f.counters = counters.values(roll.as_deref(), f.now.date(), ahead);
            f.catalog = catalog.map(|c| c.resolve(Some(&db)));
            job.name = t.expand(&f).display("");
        }
    }

    /// Keeps what job `id` (the `n`th of its batch) is named from, for when it is saved.
    pub(super) fn remember_job_name(&mut self, id: u64, n: usize, job: &PlannedJob, now: Now) {
        let f = self.job_fields(n, job, now);
        self.job_plans.set_names(id, f);
    }

    /// Job `id` as the person sees it (issue 735): "Crop 1 (60x60-60x45 1)" while its crop is
    /// on the preview, else the file name it scans to. Never the job number, which counts on
    /// across batches.
    pub(super) fn job_label(&self, id: u64) -> String {
        let name = self
            .queue
            .iter()
            .find(|q| q.id == id)
            .map(|q| q.name.clone());
        // The place on the film identifies the crop; its look may have changed since.
        let crop = self.job_crops.get(&id).and_then(|(doc, c)| {
            let d = self.docs.iter().find(|d| d.id == *doc)?;
            let n = d
                .crops()
                .iter()
                .position(|k| crate::batch::Crop { look: c.look, ..*k } == *c)?;
            Some(n + 1)
        });
        match (crop, name) {
            (Some(crop), Some(name)) => t!("job-scan-crop", crop = crop, name = name),
            (_, Some(name)) => name,
            (_, None) => t!("viewer-scan-job", job = id),
        }
    }

    /// What job `id`'s name is made from, as kept when its batch started.
    pub(super) fn job_name_fields(&self, id: u64) -> Option<NameFields> {
        self.job_plans.names(id).cloned()
    }

    /// With the Skip policy, a planned job whose file already exists is not scanned.
    pub(super) fn skip_existing(&self, job: &PlannedJob) -> bool {
        self.skips_existing()
            && self
                .output_dir()
                .join(super::batch_start::scan_file(&job.name))
                .exists()
    }

    /// The scans' naming policy is Skip: planned jobs whose files exist do not run.
    pub(super) fn skips_existing(&self) -> bool {
        self.presets().scan_preset().conflict == Conflict::Skip
    }

    /// The 3F bytes the planned `jobs` need on disk, as the launch will count them: under Skip
    /// without the jobs whose files exist now (read from [`ExistingScans`], so a redraw does not
    /// probe each job).
    ///
    /// [`ExistingScans`]: super::batch_start::ExistingScans
    pub(super) fn bytes_to_scan(
        &self,
        jobs: &[PlannedJob],
        out: crate::batch::OutputFormat,
    ) -> u64 {
        let mut existing = self.existing_scans.borrow_mut();
        let names = self
            .skips_existing()
            .then(|| existing.names(&self.output_dir()));
        super::batch_start::plan(
            jobs.iter().collect(),
            |job| names.is_some_and(|n| n.contains(&super::batch_start::scan_file(&job.name))),
            |job| job.estimate(out).map(|e| e.bytes_3f),
        )
        .bytes_needed
    }

    /// Whether `p` is a file open in the window (never replaced).
    fn is_open(&self, p: &Path) -> bool {
        self.docs
            .iter()
            .any(|d| matches!(d.kind(), Kind::Scan { path: Some(q) } if q == p))
    }

    /// Whether `p` is a scan that no export may replace: open in the window or in the library,
    /// which exports scans that are not open.
    fn is_scan(&self, p: &Path) -> bool {
        let known = |lib: &std::sync::Arc<flexdrum_library::Library>| {
            // An answer that cannot be read counts as yes: the export gets a number.
            lib.has_file(&flexdrum_library::paths::canonical(p))
                .unwrap_or(true)
        };
        self.is_open(p) || self.library.lib.as_ref().is_some_and(known)
    }

    /// Reserves the file a finished scan is saved to: the scans' preset with the job's roll and
    /// frame and the counters (advanced only now that a file is written), under its policy.
    /// A file that appeared since the batch started gets a number rather than being skipped.
    pub(super) fn scan_target(
        &mut self,
        known: Option<NameFields>,
        planned: &str,
        catalog: Option<&Catalog>,
        now: Now,
    ) -> std::io::Result<PathBuf> {
        let preset = self.presets().scan_preset();
        let t = parse_or_default(&preset.template);
        let mut f = known
            .clone()
            .unwrap_or_else(|| NameFields::new(now.naive_local()));
        f.now = now.naive_local();
        f.catalog = catalog.map(|c| c.resolve(Some(&stocks::shared())));
        let dir = self.output_dir();
        let policy = match preset.conflict {
            Conflict::Skip => Conflict::Counter,
            c => c,
        };
        let open = |p: &Path| self.is_open(p);
        let place = Place {
            dir: &dir,
            ext: "fff",
            policy,
            protected: &open,
        };
        let plain = if known.is_some() { None } else { Some(planned) };
        let (target, _) = reserve_named(&counters_path(), &t, f, plain, &place)?;
        Ok(target.path().map(Path::to_path_buf).unwrap_or_default())
    }

    /// What document `i` is named from for an export or save.
    fn doc_fields(&self, i: usize, now: Now) -> NameFields {
        self.docs[i].name_fields(&self.settings.export, now.naive_local())
    }

    /// The name document `i` exports with: the exports' preset, the counters' next values.
    pub(super) fn export_name(&self, i: usize, now: Now) -> (Expansion, Conflict) {
        self.export_name_of(self.doc_fields(i, now))
    }

    fn export_name_of(&self, fields: NameFields) -> (Expansion, Conflict) {
        let p = self.presets().export_preset();
        let t = parse_or_default(&p.template);
        let e = peek_name(&counters_path(), &t, fields);
        (e, p.conflict)
    }

    /// The folder and file name the Export and Save As dialogs suggest for document `i`.
    pub(super) fn suggested(&self, i: usize, suffix: &str, ext: &str) -> (PathBuf, String) {
        let (dir, stem) = self.suggested_place(i);
        let _ = std::fs::create_dir_all(&dir);
        (dir, format!("{stem}{suffix}.{ext}"))
    }

    /// The folder and file stem (no suffix or extension) suggested for document `i`. Makes no
    /// folder.
    pub(super) fn suggested_place(&self, i: usize) -> (PathBuf, String) {
        let (e, _) = self.export_name(i, clock::now());
        (self.output_dir().join(e.folder()), e.stem().to_string())
    }

    /// Exports the selected document straight into the output folder, named by the exports'
    /// preset and its conflict policy (no dialog).
    pub(super) fn export_to_output(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let ext = self.settings.export.format.extension();
        let p = self.presets().export_preset();
        let dir = self.output_dir();
        match self.export_target(self.doc_fields(i, clock::now()), ext, "") {
            Ok(Target::Skipped(path)) => {
                self.tell_warning(t!(
                    "status-names-skipped",
                    path = path.display().to_string(),
                    preset = p.name.clone()
                ));
                cx.notify();
            }
            Ok(t) => {
                let path = t.path().map(Path::to_path_buf).unwrap_or_default();
                self.export_to(path, cx);
            }
            Err(e) => {
                self.tell_failed(t!(
                    "status-export-error",
                    error = format!("{}: {e}", dir.display())
                ));
                cx.notify();
            }
        }
    }

    /// Where a document named from `fields` exports to in the output folder with extension `ext`:
    /// named by the exports' preset (then `suffix`) and its conflict policy, counters advanced.
    fn export_target(
        &self,
        fields: NameFields,
        ext: &str,
        suffix: &str,
    ) -> std::io::Result<Target> {
        let p = self.presets().export_preset();
        let t = parse_or_default(&format!("{}{suffix}", p.template));
        let dir = self.output_dir();
        let open = |p: &Path| self.is_scan(p);
        let place = Place {
            dir: &dir,
            ext,
            policy: p.conflict,
            protected: &open,
        };
        reserve_named(&counters_path(), &t, fields, None, &place).map(|(t, _)| t)
    }

    /// Where a document named from `fields` exports to for each of `presets`, all with the same name but for the
    /// presets' suffixes and extensions, so the counters advance once. In `place` (a folder and
    /// a file stem) when the export sheet set one, else like [`Self::export_target`].
    pub(super) fn export_targets(
        &self,
        fields: &NameFields,
        presets: &[flexdrum_library::presets::ExportPreset],
        place: Option<&(PathBuf, String)>,
    ) -> Vec<std::io::Result<Target>> {
        let conflict = self.presets().export_preset().conflict;
        let open = |p: &Path| self.is_scan(p);
        let (dir, stem) = place.cloned().unwrap_or_else(|| {
            // The same time as the first file, for a name with the time in it.
            let (e, _) = self.export_name_of(fields.clone());
            (self.output_dir().join(e.folder()), e.stem().to_string())
        });
        let mut counted = false;
        presets
            .iter()
            .map(|p| {
                let ext = p.extension();
                let name = format!("{stem}{}", p.suffix);
                let target = if counted {
                    reserve(&dir, &Expansion::plain(&name), ext, conflict, &open)
                } else if place.is_none() {
                    self.export_target(fields.clone(), ext, &p.suffix)
                } else {
                    let set = self.presets();
                    let place = Place {
                        dir: &dir,
                        ext,
                        policy: conflict,
                        protected: &open,
                    };
                    reserve_named(
                        &counters_path(),
                        &parse_or_default(&set.export_preset().template),
                        fields.clone(),
                        Some(&name),
                        &place,
                    )
                    .map(|(t, _)| t)
                };
                counted |= matches!(target, Ok(Target::New(_) | Target::Replace(_)));
                target
            })
            .collect()
    }

    // -----------------------------------------------------------------------------------------
    // The editor
    // -----------------------------------------------------------------------------------------

    /// A line of the window state for the UI test harness.
    pub(super) fn names_state(&self) -> String {
        let p = self.editing();
        let (preview, problems) = self.name_preview(&p, clock::now());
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
    fn name_preview(&self, p: &NamePreset, now: Now) -> (Vec<PreviewLine>, Vec<String>) {
        let t = match Template::parse(&p.template) {
            Ok(t) => t,
            Err(errs) => return (Vec::new(), errs.iter().map(|e| e.to_string()).collect()),
        };
        let mut problems = Vec::new();
        let mut out = Vec::new();
        let mut missing: Vec<&str> = Vec::new();
        let dir = self.output_dir();
        let mut jobs = self.jobs_at(now);
        jobs.truncate(3);
        self.name_jobs(&mut jobs, Some(&t), now);
        let mut seen: Vec<String> = Vec::new();
        for (i, j) in jobs.iter().enumerate() {
            let name = format!("{}.fff", j.name);
            let note = if seen.contains(&name) {
                Some(t!("names-same-as-above"))
            } else if dir.join(&name).exists() {
                Some(exists_note(p.conflict))
            } else {
                None
            };
            seen.push(name.clone());
            let label = if i == 0 {
                t!("names-next-scans")
            } else {
                String::new()
            };
            out.push((label, name, note));
            let mut f = self.job_fields(i + 1, j, now);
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
            let e = t.expand(&self.doc_fields(i, now));
            let name = e.display(ext);
            let note = dir.join(&name).exists().then(|| exists_note(p.conflict));
            out.push((t!("names-selected-document"), name, note));
            for m in e.missing {
                if !missing.contains(&m) {
                    missing.push(m);
                }
            }
        }
        if !missing.is_empty() {
            let list: Vec<String> = missing.iter().map(|m| format!("{{{m}}}")).collect();
            problems.push(t!(
                "names-no-value",
                vars = list.join(", "),
                first = missing[0]
            ));
        }
        (out, problems)
    }

    /// Settings > Export, File names: the presets, the editor and its live preview.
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
                tags.push(t!("names-tag-scans"));
            }
            if preset.name == presets.exports {
                tags.push(t!("names-tag-exports"));
            }
            let label = if tags.is_empty() {
                preset.name.clone()
            } else {
                t!(
                    "names-preset-tags",
                    name = preset.name.clone(),
                    tags = tags.join(", ")
                )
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
        let action = |id: &'static str, ic: IconName, label: String, tip: String| {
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
                    t!("names-new"),
                    t!("names-new-tip"),
                )
                .on_click(cx.listener(|this, _, window, cx| this.new_preset(window, cx))),
            ))
            .child(tid(
                "name-dup",
                action(
                    "name-dup",
                    IconName::Copy,
                    t!("names-duplicate"),
                    t!("names-duplicate-tip"),
                )
                .on_click(cx.listener(|this, _, window, cx| this.duplicate_preset(window, cx))),
            ))
            .child(tid(
                "name-delete",
                action(
                    "name-delete",
                    IconName::Trash,
                    t!("names-delete"),
                    t!("names-delete-tip"),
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
                    t!("names-use-scans"),
                    t!("names-use-scans-tip"),
                )
                .disabled(presets.scans == editing.name)
                .on_click(cx.listener(|this, _, _, cx| this.use_preset(true, cx))),
            ))
            .child(tid(
                "name-use-exports",
                action(
                    "name-use-exports",
                    IconName::ImageDown,
                    t!("names-use-exports"),
                    t!("names-use-exports-tip"),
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
                d.child(Workspace::note(t!("names-built-in"), cx))
            });

        let (preview, problems) = self.name_preview(&editing, clock::now());
        let errors = Template::parse(&editing.template).is_err();
        let mut preview_box = div()
            .v_flex()
            .gap_0p5()
            .text_role(TextRole::Caption, cx)
            .numeric();
        if preview.is_empty() && !errors {
            preview_box =
                preview_box.child(div().text_color(p.muted).child(t!("names-preview-empty")));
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
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Workspace::note(t!("names-template-note"), cx)),
                    )
                    .child(tid(
                        "name-vars",
                        button("name-vars", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .label(if self.names.show_vars {
                                t!("names-hide-vars")
                            } else {
                                t!("names-all-vars")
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
                    &crate::labels::conflict(c),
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
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.warn)
                        .child(t!("names-overwrite-confirm")),
                )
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
                            .label(t!("names-replace-files"))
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
                            .label(t!("export-cancel"))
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
                    Conflict::Counter => t!("names-conflict-counter"),
                    Conflict::Skip => t!("names-conflict-skip"),
                    Conflict::Overwrite => t!("names-conflict-overwrite"),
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
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Workspace::note(t!("names-seq-note"), cx)),
            );

        div()
            .v_flex()
            .child(Workspace::pref_row(
                &t!("names-presets"),
                div().v_flex().gap_1().child(list).child(actions),
                None,
                cx,
            ))
            .child(Workspace::pref_row(&t!("names-name"), name_field, None, cx))
            .child(Workspace::pref_row(
                &t!("names-template"),
                template_field,
                None,
                cx,
            ))
            .child(Workspace::pref_row(
                &t!("names-if-exists"),
                conflict,
                Some(conflict_note),
                cx,
            ))
            .child(Workspace::pref_row(&t!("names-next-number"), seq, None, cx))
    }
}

/// One example in the editor: a label, the file name, a note (exists, duplicate).
type PreviewLine = (String, String, Option<String>);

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
        Conflict::Counter => t!("names-exists-counter"),
        Conflict::Skip => t!("names-exists-skip"),
        Conflict::Overwrite => t!("names-exists-overwrite"),
    }
}

/// A template, or FlexColor's when it has errors (the editor shows them).
fn parse_or_default(t: &str) -> Template {
    Template::parse(t).unwrap_or_else(|_| {
        Template::parse(crate::naming::FLEXCOLOR_TEMPLATE).expect("built-in template parses")
    })
}
