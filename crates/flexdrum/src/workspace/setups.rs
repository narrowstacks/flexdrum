//! Setups in the Develop tab: a searchable list of named settings (Flexdrum's own, the user's,
//! and FlexColor's imported from its install or a folder), applied to the selected pictures,
//! saved from a picture, renamed, deleted, exported, and chosen as the defaults new positive and
//! negative pictures and those of a film stock start from. The rules live in
//! `flexdrum_imaging::setups`.

use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::catalog::Catalog;
use flexdrum_imaging::paste::PasteGroups;
use flexdrum_imaging::setups::{self, Imported, Origin, Setup, SetupStore};
use flexdrum_imaging::stocks::Stock;
use flexdrum_imaging::workflow::Film;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::pick::{PickKind, files_or_folders, mixes_files_and_folders, pick_new_path, pick_paths};
use super::prefs::config_dir;
use super::setup_preview::Pointed;
use super::testid::tid;
use crate::batch::CropLook;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::tone::row_muted;
use crate::widgets::{ButtonKind, ButtonSize, SelectionExt, button, info_button};

/// At most this many setups are listed; the search narrows the rest.
const SHOWN: usize = 60;

/// The setups list's state.
pub(super) struct SetupsUi {
    store: SetupStore,
    selected: Option<String>,
    search: Option<Entity<InputState>>,
    query: String,
    /// The name field, shown while a setup is renamed (`renaming`).
    name: Option<Entity<InputState>>,
    renaming: Option<String>,
    /// The outcome of the last save, import, export or rename.
    notice: Option<String>,
    /// The list's scroll, so a wheel over the list scrolls only the list.
    scroll: ScrollHandle,
    /// The list is open above the Develop shelf. Closed at start.
    shelf_open: bool,
}

impl SetupsUi {
    /// The user's setups from the config folder.
    pub(super) fn load() -> SetupsUi {
        let (store, err) = SetupStore::load(&config_dir().setups());
        SetupsUi {
            store,
            selected: None,
            search: None,
            query: String::new(),
            name: None,
            renaming: None,
            notice: err.map(|e| t!("setups-read-failed", error = e.to_string())),
            scroll: ScrollHandle::new(),
            shelf_open: false,
        }
    }

    /// The setup chosen for a film stock.
    pub(super) fn for_stock(&self, stock: &Stock) -> Option<&Setup> {
        self.store.for_stock(stock)
    }
}

impl Workspace {
    /// The setup a new picture of `film`, on a roll of `stock`, starts from.
    pub(super) fn start_setup(&self, film: Film, stock: Option<&Stock>) -> Option<Arc<Setup>> {
        let s = self.setups.store.start_for(film, stock)?;
        Some(Arc::new(s.clone()))
    }

    /// The setup for the job `job` that is about to be queued, by its crop's film type and the
    /// stock of the roll it got. The job keeps it, so a batch does not change while it runs.
    pub(super) fn new_job_setup(&self, job: u64) -> Option<Arc<Setup>> {
        let look = (self.job_crops.get(&job)).map_or(CropLook::BATCH, |(_, c)| c.look);
        let (film, _) = look.resolve(self.batch_film, self.batch_engine);
        let catalog = self.job_plans.catalog(job);
        self.start_setup(film, catalog.and_then(|c| self.stock_of(c)))
    }

    /// The setup job `job`'s scan starts from when it does not take the preview's look.
    pub(super) fn job_setup(&self, job: u64) -> Option<Arc<Setup>> {
        let q = self.queue.iter().find(|q| q.id == job)?;
        q.again.setup.clone()
    }

    /// The setup document `i` starts from when it is made again as `film`: a preview by the
    /// current roll's stock, a scan by its own roll's.
    pub(super) fn doc_setup(&self, i: usize, film: Film) -> Option<Arc<Setup>> {
        let d = &self.docs[i];
        let stock = if d.is_preview() {
            self.roll_ui.stock()
        } else {
            d.doc().catalog().and_then(|c| self.stock_of(&c))
        };
        self.start_setup(film, stock)
    }

    fn stock_of(&self, c: &Catalog) -> Option<&Stock> {
        self.roll_ui.stocks.find(c.roll.stock.as_deref()?)
    }

    /// Creates the search and name fields once (they need the window).
    pub(super) fn setups_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.setups.search.is_some() {
            return;
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("setups-search")));
        let sub = cx.subscribe(&search, |this: &mut Self, input, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                this.setups.query = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        self._subscriptions.push(sub);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("setups-name")));
        let sub = cx.subscribe_in(
            &name,
            window,
            |this: &mut Self, input, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let v = input.read(cx).value().to_string();
                    this.finish_rename(&v, cx);
                    window.focus(&this.focus, cx);
                }
            },
        );
        self._subscriptions.push(sub);
        self.setups.search = Some(search);
        self.setups.name = Some(name);
    }

    fn save_setups(&mut self) {
        if let Err(e) = self.setups.store.save(&config_dir().setups()) {
            self.setups.notice = Some(t!("setups-save-failed", error = e.to_string()));
        }
    }

    /// Applies a setup to the selected documents, one undo step each.
    pub(super) fn apply_setup(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(setup) = self.setups.store.get(id).cloned() else {
            return;
        };
        let mut n = 0;
        for i in self.apply_targets() {
            let label = t!("setups-step", name = setup.name.clone());
            let s = setup.apply(&self.docs[i].setting());
            if self.docs[i].set_setting_labelled(s, label) {
                self.ensure_render(i, cx);
                n += 1;
            }
        }
        self.status = if n == 0 {
            t!("status-preset-no-change", name = setup.name.clone())
        } else {
            t!("status-setup-applied", name = setup.name.clone(), count = n)
        };
        // Its preview stays up, without "not applied", until the picture's own render lands.
        self.ensure_setup_preview(cx);
        self.looks_applied(cx);
    }

    /// Saves the selected picture's look as a new setup and starts renaming it.
    fn save_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let name = self.setup_source_name(i);
        let id = self
            .setups
            .store
            .add(&name, self.docs[i].setting(), PasteGroups::look());
        self.name_saved_setup(id, window, cx);
    }

    /// Saves the selected picture's curves alone as a new setup, and shows it in the setups list
    /// to name it.
    pub(super) fn save_curves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let name = t!("setups-curves-name", name = self.setup_source_name(i));
        let setting = self.docs[i].setting();
        let id = self.setups.store.add_curves(&name, &setting);
        // An earlier search could hide it.
        if let Some(search) = self.setups.search.clone() {
            search.update(cx, |st, cx| st.set_value("", window, cx));
        }
        self.setups.query.clear();
        self.setups.shelf_open = true;
        self.name_saved_setup(id, window, cx);
    }

    /// What a setup saved from document `i` is named after: a preview's frame, not "Preview
    /// <frame>".
    fn setup_source_name(&self, i: usize) -> String {
        match self.docs[i].kind() {
            crate::doc::Kind::Preview { frame, .. } => frame.name.to_string(),
            _ => self.docs[i].name.clone(),
        }
    }

    /// Keeps the setup just added, selects it and starts its rename.
    fn name_saved_setup(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.save_setups();
        let name = self.setups.store.get(&id).map(|s| s.name.clone());
        self.setups.notice = name.map(|n| t!("setups-saved", name = n));
        self.setups.selected = Some(id.clone());
        self.start_rename(&id, window, cx);
    }

    fn start_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.setups.store.get(id) else {
            return;
        };
        if s.is_built_in() {
            return;
        }
        let v = s.name.clone();
        if let Some(input) = &self.setups.name {
            input.update(cx, |st, cx| st.set_value(v, window, cx));
        }
        self.setups.renaming = Some(id.to_string());
        cx.notify();
    }

    fn finish_rename(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(id) = self.setups.renaming.take() else {
            return;
        };
        match self.setups.store.rename(&id, name) {
            Ok(()) => {
                self.save_setups();
                self.setups.notice = Some(t!("setups-renamed", name = name.trim()));
            }
            Err(e) => {
                self.setups.notice = Some(e);
                self.setups.renaming = Some(id);
            }
        }
        cx.notify();
    }

    fn delete_setup(&mut self, id: &str, cx: &mut Context<Self>) {
        let name = self.setups.store.get(id).map(|s| s.name.clone());
        if self.setups.store.delete(id) {
            self.save_setups();
            self.setups.selected = None;
            self.setups.renaming = None;
            self.setups.notice = name.map(|n| t!("setups-deleted", name = n));
        }
        cx.notify();
    }

    /// Makes the setup the default for new previews of positive (or negative) film, or stops it
    /// being one.
    fn toggle_default(&mut self, id: &str, negative: bool, cx: &mut Context<Self>) {
        let store = &mut self.setups.store;
        let current = if negative {
            &store.default_negative
        } else {
            &store.default_positive
        };
        let on = current.as_deref() != Some(id);
        store.set_default(negative, on.then_some(id));
        self.save_setups();
        cx.notify();
    }

    /// Makes the setup the one new pictures of the current roll's stock start from, or stops it
    /// being that.
    fn toggle_stock_setup(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(stock) = self.roll_ui.stock() else {
            return;
        };
        let store = &mut self.setups.store;
        let on = store.for_stock(stock).is_none_or(|s| s.id != id);
        store.set_for_stock(stock, on.then_some(id));
        self.save_setups();
        cx.notify();
    }

    fn import_found(&mut self, found: Imported, from: &str, cx: &mut Context<Self>) {
        let n = found.setups.len();
        let skipped = found.skipped.len();
        if let Some((p, e)) = found.skipped.first() {
            log::warn!("setup import: {}: {e}", p.display());
        }
        let new = self.setups.store.import(found.setups);
        self.save_setups();
        let mut notice = if n == 0 {
            t!("setups-none-found", from = from)
        } else {
            t!("setups-imported", count = n, from = from, new = new)
        };
        if skipped > 0 {
            notice = t!("setups-skipped", notice = notice, skipped = skipped);
        }
        self.setups.notice = Some(notice);
        cx.notify();
    }

    /// Imports FlexColor's setups from its install on this computer.
    fn import_flexcolor_setups(&mut self, cx: &mut Context<Self>) {
        if setups::flexcolor_dirs().is_empty() {
            self.setups.notice = Some(t!("setups-flexcolor-missing"));
            cx.notify();
            return;
        }
        let found = setups::read_flexcolor();
        self.import_found(found, &t!("setups-from-flexcolor-name"), cx);
    }

    /// Imports setup files or folders of them.
    fn choose_setup_import(&mut self, kind: PickKind, cx: &mut Context<Self>) {
        pick_paths(cx, kind, &t!("library-import-button"), |w, paths, cx| {
            let mut found = Imported::default();
            for p in &paths {
                let f = setups::read_path(p);
                found.setups.extend(f.setups);
                found.skipped.extend(f.skipped);
            }
            let from = match paths.as_slice() {
                [one] => one
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                more => t!("setups-items", count = more.len()),
            };
            w.import_found(found, &from, cx);
        });
    }

    /// Writes a setup as a FlexColor setup file.
    fn export_setup(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(setup) = self.setups.store.get(id).cloned() else {
            return;
        };
        let dir = dirs::document_dir().unwrap_or_else(|| self.output_dir());
        let name = setup.file_name();
        pick_new_path(cx, &dir, Some(&name), move |w, path, cx| {
            let write = |b: Vec<u8>| {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&path, b)
            };
            let result = setup
                .to_file()
                .map_err(|e| e.to_string())
                .and_then(|b| write(b).map_err(|e| e.to_string()));
            w.setups.notice = Some(match result {
                Ok(()) => t!("setups-exported", path = path.display().to_string()),
                Err(e) => t!(
                    "setups-export-failed",
                    path = path.display().to_string(),
                    error = e
                ),
            });
            cx.notify();
        });
    }

    // ---- drawing ---------------------------------------------------------------------------

    /// Whether the setups list is open above the Develop shelf.
    pub(in crate::workspace) fn setups_shelf_open(&self) -> bool {
        self.setups.shelf_open
    }

    pub(super) fn setup(&self, id: &str) -> Option<&Setup> {
        self.setups.store.get(id)
    }

    pub(in crate::workspace) fn close_setups_shelf(&mut self) {
        self.setups.shelf_open = false;
        self.end_setup_preview();
    }

    pub(in crate::workspace) fn toggle_setups_shelf(&mut self, cx: &mut Context<Self>) {
        self.setups.shelf_open = !self.setups.shelf_open;
        self.end_setup_preview();
        cx.notify();
    }

    /// The setups, shown in place of the Develop tools while Setups in the shelf is on: a title
    /// row with Save and the info card, the search, the list, the selected setup's actions and
    /// the imports.
    pub(in crate::workspace) fn setups_shelf_list(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let save = button("setup-save", ButtonKind::Ghost, ButtonSize::XSmall, cx)
            .icon(icon(IconName::BookmarkPlus))
            .label(t!("export-save"))
            .tooltip(t!("setups-save-tip"))
            .disabled(self.selected.is_none())
            .on_click(cx.listener(|this, _, window, cx| this.save_setup(window, cx)));
        panel = panel.child(
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .text_role(TextRole::Header, cx)
                        .child(t!("section-setups")),
                )
                .child(tid(
                    "help-Setups",
                    info_button(
                        "help-card-Setups",
                        &t!("section-setups"),
                        SharedString::from(t!("setups-help")),
                        crate::help::for_element("section-setups").map(|t| t.id),
                        cx,
                    ),
                ))
                .child(tid("setup-save", save)),
        );
        let p = palette(cx);
        let ui = &self.setups;
        if let Some(search) = &ui.search {
            panel = panel.child(
                div().pb_1().child(tid(
                    "setup-search",
                    Input::new(search)
                        .xsmall()
                        .cleanable(true)
                        .prefix(icon(IconName::Search).xsmall()),
                )),
            );
        }
        let found = ui.store.search(&ui.query);
        let mut list = div().v_flex().gap(px(1.));
        let mut folder: Option<&str> = None;
        for s in found.iter().take(SHOWN) {
            if folder != Some(s.folder.as_str()) {
                folder = Some(&s.folder);
                let label = if s.folder.is_empty() {
                    t!("setups-mine")
                } else {
                    s.folder.clone()
                };
                list = list.child(
                    div()
                        .pt_1()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .truncate()
                        .child(label),
                );
            }
            list = list.child(self.setup_row(s, cx));
        }
        if found.len() > SHOWN {
            list = list.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child({
                        let more = found.len() - SHOWN;
                        t!("setups-more", count = more)
                    }),
            );
        }
        if found.is_empty() {
            list = list.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("setups-no-match")),
            );
        }
        let scroll = ui.scroll.clone();
        panel = panel.child(tid(
            "setup-list",
            div()
                .id("setup-list")
                .flex_shrink_0()
                .max_h(px(260.))
                .overflow_y_scroll()
                .track_scroll(&ui.scroll)
                .on_scroll(move |e, window, cx| {
                    if keeps_wheel(&scroll, e, window) {
                        cx.stop_propagation();
                    }
                })
                .child(list),
        ));
        if let Some(sel) = ui.selected.as_deref().and_then(|id| ui.store.get(id)) {
            panel = panel.child(self.setup_actions(sel, cx));
        }
        panel = panel.child(
            div()
                .h_flex()
                .gap_1()
                .pt_1()
                .child(tid(
                    "setup-import-flexcolor",
                    button(
                        "setup-import-flexcolor",
                        ButtonKind::Ghost,
                        ButtonSize::XSmall,
                        cx,
                    )
                    .icon(icon(IconName::HardDriveDownload))
                    .label(t!("setups-from-flexcolor"))
                    .tooltip(t!("setups-from-flexcolor-tip"))
                    .on_click(cx.listener(|this, _, _, cx| this.import_flexcolor_setups(cx))),
                ))
                .child(tid(
                    "setup-import",
                    button("setup-import", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::FolderInput))
                        .label(t!("library-import"))
                        .tooltip(if mixes_files_and_folders(cx) {
                            t!("setups-import-tip")
                        } else {
                            t!("setups-import-files-tip")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_setup_import(files_or_folders(cx), cx)
                        })),
                ))
                .when(!mixes_files_and_folders(cx), |d| {
                    d.child(tid(
                        "setup-import-folder",
                        button(
                            "setup-import-folder",
                            ButtonKind::Ghost,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .icon(icon(IconName::Folder))
                        .tooltip(t!("setups-import-folder-tip"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.choose_setup_import(PickKind::Folders, cx)
                        })),
                    ))
                }),
        );
        if let Some(n) = &ui.notice {
            panel = panel.child(tid(
                "setup-notice",
                div()
                    .pt_1()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(n.clone()),
            ));
        }
        panel
    }

    /// Shows the setup on the picture while the pointer is on an element.
    fn points_at_setup(
        &self,
        id: &str,
        apply: bool,
        cx: &mut Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static + use<> {
        let at = Pointed {
            id: id.to_string(),
            apply,
        };
        let this = cx.entity().downgrade();
        move |over, _, cx| {
            let _ = this.update(cx, |w, cx| w.point_at_setup(&at, *over, cx));
        }
    }

    /// One setup: its name, its default marks, and what it sets on hover, there and in the
    /// viewer. A click selects it; a double click applies it.
    fn setup_row(&self, s: &Setup, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let ui = &self.setups;
        let selected = ui.selected.as_deref() == Some(s.id.as_str());
        let mut marks = String::new();
        if ui.store.default_positive.as_deref() == Some(s.id.as_str()) {
            marks.push('+');
        }
        if ui.store.default_negative.as_deref() == Some(s.id.as_str()) {
            marks.push('-');
        }
        if let Some(stock) = self.roll_ui.stock()
            && ui.store.for_stock(stock).is_some_and(|f| f.id == s.id)
        {
            if !marks.is_empty() {
                marks.push(' ');
            }
            marks.push_str(stock_mark(stock));
        }
        let summary = SharedString::from(crate::labels::setup_summary(s));
        let id = s.id.clone();
        let row = row_id(&s.id);
        tid(
            &row,
            div()
                .id(SharedString::from(row.clone()))
                .h_flex()
                .gap_2()
                .px_2()
                .py(px(2.))
                .rounded(px(4.))
                .text_role(TextRole::Caption, cx)
                .selected_row(selected, cx)
                .when(!selected, |d| d.cursor_pointer().hover(|d| d.bg(p.hover)))
                .child(div().flex_1().min_w_0().truncate().child(s.name.clone()))
                .when(!marks.is_empty(), |d| {
                    d.child(
                        div()
                            .font_semibold()
                            .text_color(row_muted(&p))
                            .child(marks.clone()),
                    )
                })
                .tooltip(move |window, cx| Tooltip::new(summary.clone()).build(window, cx))
                .on_hover(self.points_at_setup(&s.id, false, cx))
                .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                    if e.click_count() > 1 {
                        this.apply_setup(&id, cx);
                    }
                    if this.setups.selected.as_deref() != Some(id.as_str()) {
                        this.setups.renaming = None;
                    }
                    this.setups.selected = Some(id.clone());
                    cx.notify();
                })),
        )
    }

    /// What can be done with the selected setup.
    fn setup_actions(&self, s: &Setup, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let ui = &self.setups;
        let stored = !s.is_built_in();
        let is_pos = ui.store.default_positive.as_deref() == Some(s.id.as_str());
        let is_neg = ui.store.default_negative.as_deref() == Some(s.id.as_str());
        let targets = self.apply_targets().len();
        let origin = match s.origin {
            Origin::BuiltIn => t!("setups-origin-built-in"),
            Origin::Mine => t!("setups-origin-mine"),
            Origin::FlexColor => t!("setups-origin-flexcolor"),
        };
        let id = s.id.clone();
        let mut box_ = div()
            .v_flex()
            .gap_1()
            .mt_1()
            .p_2()
            .rounded(px(6.))
            .bg(p.accent_soft)
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .font_semibold()
                    .truncate()
                    .child(s.name.clone()),
            )
            .child(tid(
                "setup-summary",
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!(
                        "setups-summary",
                        origin = origin,
                        summary = crate::labels::setup_summary(s)
                    )),
            ));
        if let Some(note) = self
            .selected
            .and_then(|i| crate::labels::setup_ignored(s, &self.docs[i].setting()))
        {
            box_ = box_.child(tid(
                "setup-ignored",
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.warn)
                    .child(note),
            ));
        }
        if ui.renaming.as_deref() == Some(s.id.as_str())
            && let Some(input) = &ui.name
        {
            box_ = box_.child(
                div()
                    .h_flex()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .child(tid("setup-name", Input::new(input).xsmall())),
                    )
                    .child(tid(
                        "setup-rename-ok",
                        button(
                            "setup-rename-ok",
                            ButtonKind::Secondary,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .label(t!("setups-ok"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let v = this
                                .setups
                                .name
                                .as_ref()
                                .map(|i| i.read(cx).value().to_string())
                                .unwrap_or_default();
                            this.finish_rename(&v, cx);
                            window.focus(&this.focus, cx);
                        })),
                    )),
            );
        }
        let apply_label = if targets > 1 {
            t!("setups-apply-to", count = targets)
        } else {
            t!("setups-apply")
        };
        let row1 = div()
            .h_flex()
            .flex_wrap()
            .gap_1()
            .child(
                div()
                    .id("setup-apply-hover")
                    .on_hover(self.points_at_setup(&s.id, true, cx))
                    .child(tid(
                        "setup-apply",
                        button("setup-apply", ButtonKind::Primary, ButtonSize::XSmall, cx)
                            .label(apply_label)
                            .tooltip(t!("setups-apply-tip"))
                            .disabled(targets == 0)
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, _, cx| this.apply_setup(&id, cx))
                            }),
                    )),
            )
            .child(tid(
                "setup-default-pos",
                button(
                    "setup-default-pos",
                    ButtonKind::Ghost,
                    ButtonSize::XSmall,
                    cx,
                )
                .label(if is_pos {
                    t!("setups-default-positive-on")
                } else {
                    t!("setups-default-positive")
                })
                .tooltip(if is_pos {
                    t!("setups-default-positive-on-tip")
                } else {
                    t!("setups-default-positive-tip")
                })
                .on_click({
                    let id = id.clone();
                    cx.listener(move |this, _, _, cx| this.toggle_default(&id, false, cx))
                }),
            ))
            .child(tid(
                "setup-default-neg",
                button(
                    "setup-default-neg",
                    ButtonKind::Ghost,
                    ButtonSize::XSmall,
                    cx,
                )
                .label(if is_neg {
                    t!("setups-default-negative-on")
                } else {
                    t!("setups-default-negative")
                })
                .tooltip(if is_neg {
                    t!("setups-default-negative-on-tip")
                } else {
                    t!("setups-default-negative-tip")
                })
                .on_click({
                    let id = id.clone();
                    cx.listener(move |this, _, _, cx| this.toggle_default(&id, true, cx))
                }),
            ))
            .children(self.roll_ui.stock().map(|stock| {
                let on = ui.store.for_stock(stock).is_some_and(|f| f.id == s.id);
                let name = stock.name.clone();
                let id = id.clone();
                tid(
                    "setup-default-stock",
                    button(
                        "setup-default-stock",
                        ButtonKind::Ghost,
                        ButtonSize::XSmall,
                        cx,
                    )
                    .label(if on {
                        t!("setups-default-stock-on", stock = stock_mark(stock))
                    } else {
                        stock_mark(stock).to_string()
                    })
                    .tooltip(if on {
                        t!("setups-default-stock-on-tip", stock = name)
                    } else {
                        t!("setups-default-stock-tip", stock = name)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_stock_setup(&id, cx))),
                )
            }));
        let row2 = div()
            .h_flex()
            .flex_wrap()
            .gap_1()
            .child(tid(
                "setup-rename",
                button("setup-rename", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .label(t!("setups-rename"))
                    .disabled(!stored)
                    .on_click({
                        let id = id.clone();
                        cx.listener(move |this, _, window, cx| this.start_rename(&id, window, cx))
                    }),
            ))
            .child(tid(
                "setup-export",
                button("setup-export", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .label(t!("export-export"))
                    .tooltip(t!("setups-export-tip"))
                    .on_click({
                        let id = id.clone();
                        cx.listener(move |this, _, _, cx| this.export_setup(&id, cx))
                    }),
            ))
            .child(tid(
                "setup-delete",
                button("setup-delete", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::Trash))
                    .label(t!("names-delete"))
                    .disabled(!stored)
                    .on_click(cx.listener(move |this, _, _, cx| this.delete_setup(&id, cx))),
            ));
        box_.child(row1).child(row2)
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn setups_state(&self) -> String {
        let ui = &self.setups;
        let shown: Vec<&str> = ui
            .store
            .search(&ui.query)
            .iter()
            .take(SHOWN)
            .filter(|s| s.origin != Origin::BuiltIn)
            .map(|s| s.name.as_str())
            .collect();
        format!(
            "setups: stored={} selected={} renaming={} default+={} default-={} stock={} query={:?} \
             shown_stored=[{}] list_scroll={}\nsetup notice: {}\nsetup look: {}\n",
            ui.store.setups.len(),
            ui.selected.as_deref().unwrap_or("-"),
            ui.renaming.as_deref().unwrap_or("-"),
            ui.store.default_positive.as_deref().unwrap_or("-"),
            ui.store.default_negative.as_deref().unwrap_or("-"),
            (self.roll_ui.stock())
                .and_then(|s| ui.store.for_stock(s))
                .map_or("-", |s| s.id.as_str()),
            ui.query,
            shown.join(", "),
            f32::from(-ui.scroll.offset().y).round() as i32,
            ui.notice.as_deref().unwrap_or("-"),
            self.selected.map_or("-".into(), |i| {
                let c = self.docs[i].setting().correction;
                format!(
                    "saturation={} contrast={} brightness={} curves={}",
                    c.saturation.unwrap_or(0),
                    c.contrast.unwrap_or(0),
                    c.brightness.unwrap_or(0),
                    c.gradations
                        .as_ref()
                        .and_then(|g| g.first())
                        .map_or(0, |g| g.points.len()),
                )
            }),
        )
    }
}

/// How a stock shows on its setup's row and button: its abbreviation, else its name.
fn stock_mark(s: &Stock) -> &str {
    if s.short.is_empty() {
        &s.name
    } else {
        &s.short
    }
}

/// The test id of a setup's row: its id in lower case, with dashes for anything else than
/// letters and digits ("setup-flexcolor-standard-rgb-test").
fn row_id(id: &str) -> String {
    let slug: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("setup-{slug}")
}

/// Whether a wheel event over the setups list stays in the list: while the list can still
/// move that way, the Develop panel around it does not scroll too. At the top or the bottom of
/// the list, the wheel scrolls the panel. GPUI has already added the event to the list's offset
/// (unclamped) when the element's own wheel listeners run, so the offset before it is `y - dy`.
fn keeps_wheel(scroll: &ScrollHandle, e: &ScrollEvent, window: &Window) -> bool {
    let max = scroll.max_offset().y;
    if max <= px(0.) {
        return false;
    }
    let dy = e.delta.pixel_delta(window.line_height()).y;
    // The offset runs from 0 (top) to -max (bottom); a positive delta scrolls up.
    let before = (scroll.offset().y - dy).clamp(-max, px(0.));
    (dy > px(0.) && before < px(0.)) || (dy < px(0.) && before > -max)
}
