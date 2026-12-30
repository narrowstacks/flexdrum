//! The right-click menu of the filmstrip's cells and of the Library's scans: the menu bar's
//! picture actions for what is under the pointer. A right click selects the cell first, as a
//! click does, so that the actions (which work on the selection) act on it; a cell of a selection
//! of several keeps the selection. The Library's rows are in `library/menu.rs`.

use std::collections::BTreeSet;

use gpui_kit::component::menu::{ContextMenu, ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::*;

use super::library::ScanTarget;
use super::menus::{self, dialog_label, label_of};
use super::testid::tid;
use super::{Kind, Mode, Workspace};
use crate::batch::Crop;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};

/// What a cell with a menu shows.
#[derive(Clone, Copy)]
pub(super) enum StripCell {
    /// An open document, by id.
    Doc(u64),
    /// Crop `.1` of the preview with id `.0`.
    Crop(u64, usize),
    /// A Library scan that is not open.
    Scan(i64),
    /// A scan in the Library's grid or in its open stack.
    Library(i64),
}

/// The selection a menu was opened on. Work in the background can select another picture while
/// the menu is open, so an item puts this back before it runs.
#[derive(Clone)]
enum Target {
    Docs(DocTarget),
    Library(ScanTarget),
}

#[derive(Clone)]
struct DocTarget {
    /// The document shown, by id.
    doc: u64,
    marked: BTreeSet<u64>,
    crop: Option<(usize, Crop)>,
}

type Act = Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// One line of the menu, or a group of them.
pub(super) enum Row {
    Item {
        id: &'static str,
        label: String,
        enabled: bool,
        /// Runs through the window's action handlers, and shows its shortcut.
        action: Option<Box<dyn Action>>,
        /// Runs in place of the action.
        act: Option<Act>,
    },
    Separator,
    /// A submenu: its name, and what makes its rows.
    Submenu(String, fn(Option<i64>) -> Vec<Row>, Option<i64>),
}

/// An action of the menu bar, under its name there.
pub(super) fn action(id: &'static str, a: impl Action) -> Row {
    Row::Item {
        id,
        label: label_of(&a).to_string(),
        enabled: true,
        action: Some(Box::new(a)),
        act: None,
    }
}

/// [`action`] for one that opens a dialog or sheet.
fn dialog(id: &'static str, a: impl Action) -> Row {
    let mut row = action(id, a);
    if let Row::Item { label, .. } = &mut row {
        *label = dialog_label(label.as_str());
    }
    row
}

pub(super) fn act(
    id: &'static str,
    label: String,
    f: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> Row {
    Row::Item {
        id,
        label,
        enabled: true,
        action: None,
        act: Some(Box::new(f)),
    }
}

impl Row {
    pub(super) fn enabled(mut self, on: bool) -> Self {
        if let Self::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }

    /// The Rating submenu for the selection.
    pub(super) fn rating() -> Self {
        Self::Submenu(t!("menu-rating"), rating_rows, None)
    }
}

impl Workspace {
    /// Gives a cell of the filmstrip or the Library its right-click menu.
    pub(super) fn with_strip_menu<E>(
        &self,
        cell: E,
        of: StripCell,
        cx: &Context<Self>,
    ) -> ContextMenu<E>
    where
        E: InteractiveElement + ParentElement + Styled,
    {
        let this = cx.weak_entity();
        cell.context_menu(move |menu, window, cx| {
            let Ok((rows, target)) = this.update(cx, |w, cx| {
                if let StripCell::Library(_) = of {
                    // As a click does: the keys go to the grid, not on to the search field.
                    window.focus(&w.focus, cx);
                }
                let rows = w.strip_menu_rows(of, cx);
                w.sync_sliders(window, cx);
                let target = match of {
                    StripCell::Scan(_) => None,
                    StripCell::Library(_) => w.library_menu_target().map(Target::Library),
                    _ => w.menu_target().map(Target::Docs),
                };
                (rows, target)
            }) else {
                return menu;
            };
            let to = (this.clone(), target);
            rows.into_iter()
                .fold(menu, |menu, row| add(menu, row, &to, window, cx))
        })
        // The click that closes the menu must not also start a crop on the picture.
        .occlude(true)
    }

    /// Selects the cell and lists what can be done with it. Empty when it is gone.
    fn strip_menu_rows(&mut self, of: StripCell, cx: &mut Context<Self>) -> Vec<Row> {
        let index = |w: &Self, id| w.docs.iter().position(|d| d.id == id);
        match of {
            StripCell::Doc(id) => index(self, id).map(|i| {
                self.select_for_menu(i, cx);
                self.doc_rows(i)
            }),
            StripCell::Crop(id, n) => index(self, id)
                .filter(|&i| n < self.docs[i].crops().len())
                .map(|i| {
                    if self.selected != Some(i) || self.crop_sel != Some(n) {
                        self.click_crop(i, n, cx);
                    }
                    self.crop_rows()
                }),
            StripCell::Scan(scan) => self.scan_rows(scan),
            StripCell::Library(scan) => self.library_menu_rows(scan, cx),
        }
        .unwrap_or_default()
    }

    /// Selects document `i` itself (not a crop on it). In a selection of several it becomes the
    /// document shown and the others stay selected. One already shown keeps its zoom. The
    /// filmstrip does not scroll: the menu shows only while its cell is under the pointer.
    fn select_for_menu(&mut self, i: usize, cx: &mut Context<Self>) {
        self.close_survey(cx);
        // Scan hides opened files, which can still be selected: the menu leaves them alone.
        let shown: BTreeSet<u64> = (0..self.docs.len())
            .filter(|&k| self.in_strip(k))
            .map(|k| self.docs[k].id)
            .collect();
        self.marked.retain(|id| shown.contains(id));
        let several = self.marked.len() > 1 && self.marked.contains(&self.docs[i].id);
        if !several {
            if self.selected != Some(i) || self.marked.len() > 1 || self.crop_sel.is_some() {
                self.selected = Some(i);
                self.marked.clear();
                self.show_doc(cx);
            }
        } else if self.selected != Some(i) {
            self.selected = Some(i);
            self.show_doc(cx);
        }
    }

    fn menu_target(&self) -> Option<DocTarget> {
        let d = &self.docs[self.selected?];
        Some(DocTarget {
            doc: d.id,
            marked: self.marked.clone(),
            crop: self.crop_sel.and_then(|n| Some((n, *d.crops().get(n)?))),
        })
    }

    /// Selects `t` again if something else was selected since. False when its picture or crop
    /// is gone.
    fn select_target(&mut self, t: &Target, cx: &mut Context<Self>) -> bool {
        match t {
            Target::Docs(t) => self.select_docs(t, cx),
            Target::Library(t) => self.select_scans(t, cx),
        }
    }

    fn select_docs(&mut self, t: &DocTarget, cx: &mut Context<Self>) -> bool {
        let Some(i) = self.docs.iter().position(|d| d.id == t.doc) else {
            return false;
        };
        if t.crop
            .is_some_and(|(n, c)| self.docs[i].crops().get(n) != Some(&c))
        {
            return false;
        }
        let open: BTreeSet<u64> = self.docs.iter().map(|d| d.id).collect();
        let marked: BTreeSet<u64> = t.marked.intersection(&open).copied().collect();
        let crop = t.crop.map(|(n, _)| n);
        if self.selected != Some(i) || self.marked != marked || self.crop_sel != crop {
            self.close_survey(cx);
            self.selected = Some(i);
            self.marked = marked;
            self.show_doc(cx);
            self.crop_sel = crop;
        }
        true
    }

    fn doc_rows(&self, i: usize) -> Vec<Row> {
        let d = &self.docs[i];
        let several = self.marked.len() > 1;
        // With several selected the shortcut turns only the document shown, so it is not here.
        let turn = |id, a: Box<dyn Action>, turns, mirror| Row::Item {
            id,
            label: label_of(&*a).to_string(),
            enabled: true,
            action: (!several).then_some(a),
            act: Some(Box::new(move |w, _, cx| w.orient_marked(turns, mirror, cx))),
        };
        let can_paste = self.clipboard.is_some();
        let mut rows = vec![
            turn("strip-rotate-left", Box::new(menus::RotateLeft), -1, false),
            turn("strip-rotate-right", Box::new(menus::RotateRight), 1, false),
            turn("strip-flip", Box::new(menus::FlipHorizontal), 0, true),
            Row::Separator,
            action("strip-copy", menus::CopySettings),
            action("strip-paste", menus::PasteSettings).enabled(can_paste),
            dialog("strip-paste-some", menus::PasteSettingsSelectively).enabled(can_paste),
        ];
        if several {
            rows.push(action("strip-sync", menus::SyncSettings));
        }
        rows.push(Row::Submenu(t!("adjust-reset"), reset_rows, None));
        rows.push(Row::Separator);
        if several {
            rows.push(
                dialog("strip-export-marked", menus::ExportMarked)
                    .enabled(!self.export_docs().is_empty()),
            );
        } else {
            rows.push(dialog("strip-export", menus::ExportTiff));
            rows.push(action("strip-export-output", menus::ExportToOutput));
            rows.push(
                action("strip-open-in-app", menus::OpenInApp)
                    .enabled(self.openable_file().is_some()),
            );
            if let Kind::Scan { path: Some(p) } = d.kind() {
                let p = p.clone();
                rows.push(act(
                    "strip-reveal",
                    crate::i18n::reveal_label(),
                    move |_, _, cx| cx.reveal_path(&p),
                ));
            }
        }
        // Only Edit rates the pictures of the filmstrip, and only the Library's.
        if self.mode() == Mode::Edit && !self.rating_targets().is_empty() {
            rows.extend([Row::Separator, Row::rating()]);
        }
        rows.extend([Row::Separator, action("strip-close", menus::CloseDocument)]);
        rows
    }

    fn crop_rows(&self) -> Vec<Row> {
        vec![
            action("strip-rotate-left", menus::RotateLeft),
            action("strip-rotate-right", menus::RotateRight),
            action("strip-flip", menus::FlipHorizontal),
            Row::Separator,
            action("strip-rotate-all-left", menus::RotateAllLeft),
            action("strip-rotate-all-right", menus::RotateAllRight),
            Row::Separator,
            action("strip-delete-crop", menus::DeleteCrop).enabled(self.crops_editable()),
        ]
    }

    /// A scan that is not open has no settings in the window to copy, turn or export: Open
    /// comes first.
    fn scan_rows(&self, scan: i64) -> Option<Vec<Row>> {
        let path = self
            .strip_scans()
            .into_iter()
            .find(|r| r.id == scan)?
            .path
            .clone();
        let shown = path.display().to_string();
        Some(vec![
            act("strip-open", t!("strip-open"), move |w, _, cx| {
                w.library_open(scan, cx)
            }),
            Row::Separator,
            Row::Submenu(t!("menu-rating"), rating_rows, Some(scan)),
            Row::Separator,
            act(
                "strip-reveal",
                crate::i18n::reveal_label(),
                move |_, _, cx| cx.reveal_path(&path),
            ),
            act(
                "strip-copy-path",
                t!("library-copy-path"),
                move |w, _, cx| w.copy_path(shown.clone(), cx),
            ),
        ])
    }

    /// Rotates (quarter turns, clockwise) or flips every selected document, one undo step each.
    fn orient_marked(&mut self, turns: i64, mirror: bool, cx: &mut Context<Self>) {
        for i in 0..self.docs.len() {
            if self.selected != Some(i) && self.marked.contains(&self.docs[i].id) {
                self.docs[i].rotate(turns, mirror);
                self.docs[i].before = None;
                self.ensure_render(i, cx);
            }
        }
        self.orient_doc(turns, mirror, cx);
    }
}

/// Adds `row` to the menu.
fn add(
    menu: PopupMenu,
    row: Row,
    to: &(WeakEntity<Workspace>, Option<Target>),
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    match row {
        Row::Separator => menu.separator(),
        Row::Item {
            id,
            label,
            enabled,
            action,
            act,
        } => {
            let text = label.clone();
            let mut item = PopupMenuItem::element(move |_, cx| {
                let p = palette(cx);
                tid(
                    id,
                    div()
                        .flex_1()
                        .pr_4()
                        .text_role_with(TextRole::Body, &p)
                        .child(text.clone()),
                )
            })
            .accessibility_label(label)
            .disabled(!enabled);
            if let Some(a) = &action {
                item = item.action(a.boxed_clone());
            }
            let (this, target) = to.clone();
            menu.item(item.on_click(move |_, window, cx| {
                let run = this.update(cx, |w, cx| {
                    let there = target.as_ref().is_none_or(|t| w.select_target(t, cx));
                    if let (true, Some(act)) = (there, &act) {
                        act(w, window, cx);
                    }
                    there && act.is_none()
                });
                if let (Ok(true), Some(a)) = (run, &action) {
                    window.dispatch_action(a.boxed_clone(), cx);
                }
            }))
        }
        Row::Submenu(label, rows, scan) => {
            let to = to.clone();
            menu.submenu(label, window, cx, move |menu, window, cx| {
                rows(scan)
                    .into_iter()
                    .fold(menu, |menu, row| add(menu, row, &to, window, cx))
            })
        }
    }
}

/// The ratings of the selection, or of one Library scan that is not open.
fn rating_rows(scan: Option<i64>) -> Vec<Row> {
    let rows = [
        action("strip-rate-0", menus::RateNone),
        action("strip-rate-1", menus::Rate1),
        action("strip-rate-2", menus::Rate2),
        action("strip-rate-3", menus::Rate3),
        action("strip-rate-4", menus::Rate4),
        action("strip-rate-5", menus::Rate5),
    ];
    let Some(scan) = scan else {
        return rows.into();
    };
    (0u8..)
        .zip(rows)
        .map(|(stars, mut row)| {
            if let Row::Item { action, act, .. } = &mut row {
                // The action would rate the selection.
                *action = None;
                *act = Some(Box::new(move |w, _, cx| {
                    w.rate_library_scan(scan, stars, cx)
                }));
            }
            row
        })
        .collect()
}

/// The resets, as Image > Reset has them.
fn reset_rows(_: Option<i64>) -> Vec<Row> {
    vec![
        action("strip-reset-edits", menus::ResetEdits),
        Row::Separator,
        action("strip-reset-crops", menus::ResetCrops),
        action("strip-reset-rotation", menus::ResetRotation),
        action("strip-reset-film", menus::ResetFilmType),
        action("strip-reset-conversion", menus::ResetConversion),
        action("strip-reset-dust", menus::ResetDustMarks),
        action("strip-reset-roll", menus::ResetRollFit),
        Row::Separator,
        action("strip-reset-everything", menus::ResetEverything),
    ]
}
