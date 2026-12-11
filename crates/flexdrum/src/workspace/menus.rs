//! Actions, keyboard shortcuts and the menu bar. On macOS the menus are the native menu bar; on
//! Windows and Linux the same menus, laid out the Windows way (`for_windows`), are drawn in a row
//! above the toolbar.

use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::*;

use gpui_kit::component::GlobalState;

use super::{Sheet, Workspace, shortcuts};
use crate::session::{Command, Source};

/// Declares the app's actions once: each line is `"Menu" Name label;`, in menu order, where the
/// label is a literal or an expression giving a `String`. It expands to GPUI's `actions!` and to
/// [`ACTIONS`], which the shortcut editor and the menus read.
macro_rules! declare_actions {
    ($($group:literal $name:ident $label:expr;)*) => {
        actions!(flexdrum, [$($name),*]);

        /// Every action that can have a shortcut: (menu, action, label), in menu order.
        pub static ACTIONS: std::sync::LazyLock<Vec<(&str, &str, String)>> =
            std::sync::LazyLock::new(|| vec![$(($group, stringify!($name), String::from($label))),*]);
    };
}

/// An engine's action label, from its name in the UI ("FlexColor Conversion").
fn conversion_label(e: EngineKind) -> String {
    format!("{} Conversion", e.label())
}

// One line per action. Menu items that open a dialog add "..." to the label (`dialog_item`).
declare_actions! {
    "Flexdrum" About "About Flexdrum";
    "Flexdrum" CheckForUpdates "Check for Updates";
    "Flexdrum" Preferences "Settings";
    "Flexdrum" ToggleHelp "Flexdrum Help";
    "Flexdrum" ShowShortcuts "Keyboard Shortcuts";
    "Flexdrum" HideApp "Hide Flexdrum";
    "Flexdrum" HideOthers "Hide Others";
    "Flexdrum" ShowAll "Show All";
    "Flexdrum" Quit "Quit Flexdrum";
    "File" Open "Open";
    "File" Save "Save";
    "File" SaveAs "Save As 3F";
    "File" SaveForFlexColor "Save for FlexColor 4.8";
    "File" ExportTiff "Export";
    "File" ExportToOutput "Export to Output Folder";
    "File" ExportMarked "Export Marked";
    "File" OpenInApp "Open in App";
    "File" UpdateExport "Update Export";
    "File" ExportLut "Export Look as LUT";
    "File" ChooseOutput "Choose Output Folder";
    "File" RevealOutput "Show Output Folder";
    "File" CloseDocument "Close";
    "Edit" Undo "Undo";
    "Edit" Redo "Redo";
    "Edit" CopySettings "Copy Adjustments";
    "Edit" PasteSettings "Paste Adjustments";
    "Edit" PasteSettingsSelectively "Paste Adjustments Selectively";
    "Edit" SyncSettings "Apply Adjustments to Selected";
    "Edit" SelectAllDocs "Select All Documents";
    "Edit" DeleteCrop "Delete Crop";
    "Edit" ClearCrops "Remove All Crops";
    "Edit" DetectFrames "Detect Frames";
    "Edit" AddDetectedFrames "Add Detected Frames";
    "Edit" NudgeLeft "Move Crop Left";
    "Edit" NudgeRight "Move Crop Right";
    "Edit" NudgeUp "Move Crop Up";
    "Edit" NudgeDown "Move Crop Down";
    "Edit" NudgeLeftBig "Move Crop Left x10";
    "Edit" NudgeRightBig "Move Crop Right x10";
    "Edit" NudgeUpBig "Move Crop Up x10";
    "Edit" NudgeDownBig "Move Crop Down x10";
    "Edit" CycleAspect "Next Crop Aspect";
    "Edit" SwapCropOrientation "Swap Crop Orientation";
    "Scanner" UseSimulator "Use Simulator";
    "Scanner" FindScanners "Find Scanners";
    "Scanner" Disconnect "Disconnect";
    "Scanner" Preview "Preview";
    "Scanner" Scan "Scan";
    "Scanner" PreviewAndScan "Preview and Scan";
    "Scanner" Cancel "Cancel";
    "Scanner" ToggleAutoDetect "Detect Holder Automatically";
    "Scanner" ResolutionUp "Higher Resolution";
    "Scanner" ResolutionDown "Lower Resolution";
    "Scanner" NewHolder "New Holder from Selected Frame";
    "Scanner" ImportHolders "Import FlexColor Holders";
    "Image" FilmPositive "Positive";
    "Image" FilmColorNeg "Color Negative";
    "Image" FilmBw "B&W Negative";
    "Image" FilmBwPositive "B&W Positive";
    "Image" FilmAuto "Film Type Auto";
    "Image" EngineClassic conversion_label(EngineKind::Classic);
    "Image" EnginePrint conversion_label(EngineKind::Print);
    "Image" EngineFlat conversion_label(EngineKind::Flat);
    "Image" AutoAdjust "Auto Adjust";
    "Image" RotateLeft "Rotate Left";
    "Image" RotateRight "Rotate Right";
    "Image" RotateAllLeft "Rotate All Crops Left";
    "Image" RotateAllRight "Rotate All Crops Right";
    "Image" FlipHorizontal "Flip Horizontal";
    "View" ZoomIn "Zoom In";
    "View" ZoomOut "Zoom Out";
    "View" ZoomFit "Fit in Window";
    "View" ZoomActual "Actual Pixels";
    "View" ToggleCompare "Before / After";
    "View" ToggleHistogram "Histogram";
    "View" ToggleClipping "Clipping Overlays";
    "View" ToggleClipShadows "Clipped Shadows";
    "View" ToggleClipHighlights "Clipped Highlights";
    "View" ToggleFocusMap "Focus Map";
    "View" ToggleFocusPeaking "Focus Peaking in the Loupe";
    "View" ToggleCropLabels "Crop Details";
    "View" ToggleGrid "Grid";
    "View" ToggleLeftPanel "Holder List";
    "View" ToggleRightPanel "Adjustments Panel";
    "View" ToggleFilmstrip "Filmstrip";
    "View" NextDocument "Next Document";
    "View" PreviousDocument "Previous Document";
    "Window" Minimize "Minimize";
    "Window" ZoomWindow "Zoom";
    "Window" ToggleFullScreen "Enter Full Screen";
}

/// The platform's command modifier: Cmd on macOS, Ctrl on Windows and Linux.
pub const MOD: &str = if crate::platform::MAC { "cmd" } else { "ctrl" };

/// Installs the shortcuts (the shipped set with the user's changes from settings) and the
/// app-wide action handlers.
pub fn bind_keys(cx: &mut App) {
    let overrides = super::AppSettings::load().shortcuts;
    super::prefs::bind_pane_keys(cx);
    shortcuts::install(&shortcuts::effective(&overrides), cx);
    cx.on_action(|_: &Quit, cx| super::tasks::request_quit(cx));
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
}

/// The default menus, before a window exists.
pub fn menus() -> Vec<Menu> {
    vec![Menu {
        name: "Flexdrum".into(),
        items: vec![menu_item(Quit)],
        disabled: false,
    }]
}

fn item(name: &str, a: impl Action) -> MenuItem {
    MenuItem::action(name.to_string(), a)
}

/// The action's label from [`ACTIONS`].
fn label_of(a: &dyn Action) -> &'static str {
    shortcuts::label(a.name().trim_start_matches("flexdrum::"))
}

/// A menu item named by its action's label.
fn menu_item(a: impl Action) -> MenuItem {
    MenuItem::action(label_of(&a), a)
}

/// A menu item that opens a dialog or sheet: its label with the platform's "...".
fn dialog_item(a: impl Action) -> MenuItem {
    MenuItem::action(format!("{}...", label_of(&a)), a)
}

/// The macOS menus laid out the Windows way: no application menu; Settings ends Edit, Exit
/// ends File, and Check for Updates and About end Help. Hide, Show All and Services have no
/// Windows equivalent and are dropped.
fn for_windows(mut menus: Vec<Menu>) -> Vec<Menu> {
    let mut app = menus.remove(0).items;
    let mut take = |a: &dyn Action| {
        let i = app.iter().position(
            |it| matches!(it, MenuItem::Action { action, .. } if action.name() == a.name()),
        )?;
        Some(app.remove(i))
    };
    let (mut about, mut updates, mut prefs) =
        (take(&About), take(&CheckForUpdates), take(&Preferences));
    let mut exit = take(&Quit).map(|it| renamed(it, "Exit"));
    for m in &mut menus {
        let tail = match m.name.as_ref() {
            "File" => vec![exit.take()],
            "Edit" => vec![prefs.take()],
            "Help" => vec![updates.take(), Some(MenuItem::separator()), about.take()],
            "Window" => {
                for it in &mut m.items {
                    if let MenuItem::Action { action, name, .. } = it {
                        if action.name() == ZoomWindow.name() {
                            *name = "Maximize".into();
                        } else if action.name() == ToggleFullScreen.name() {
                            *name = "Full Screen".into();
                        }
                    }
                }
                vec![]
            }
            _ => vec![],
        };
        let tail: Vec<MenuItem> = tail.into_iter().flatten().collect();
        if !tail.is_empty() {
            m.items.push(MenuItem::separator());
            m.items.extend(tail);
        }
    }
    menus
}

/// The item with another name.
fn renamed(mut item: MenuItem, to: &str) -> MenuItem {
    if let MenuItem::Action { name, .. } = &mut item {
        *name = to.to_string().into();
    }
    item
}

impl Workspace {
    /// J (None) turns both overlays on, or both off when either is showing; `Some(true)` toggles
    /// highlights alone, `Some(false)` shadows alone.
    pub(super) fn toggle_clipping(&mut self, which: Option<bool>, cx: &mut Context<Self>) {
        let s = &mut self.settings;
        match which {
            None => {
                let on = !(s.clip_shadows || s.clip_highlights);
                s.clip_shadows = on;
                s.clip_highlights = on;
            }
            Some(true) => s.clip_highlights = !s.clip_highlights,
            Some(false) => s.clip_shadows = !s.clip_shadows,
        }
        self.save_settings(cx);
    }

    /// Rebuilds the menu bar so checkmarks and disabled items follow the window's state.
    pub(super) fn refresh_menus(&self, cx: &mut App) {
        let s = &self.settings;
        let doc = self.selected.is_some();
        let preview = self.selected.is_some_and(|i| self.docs[i].is_preview());
        let connected = self.connected.is_some();
        let app = Menu {
            name: "Flexdrum".into(),
            items: vec![
                menu_item(About),
                dialog_item(CheckForUpdates).disabled(!self.updates_available()),
                MenuItem::separator(),
                dialog_item(Preferences),
                menu_item(ShowShortcuts),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                menu_item(HideApp),
                menu_item(HideOthers),
                menu_item(ShowAll),
                MenuItem::separator(),
                menu_item(Quit),
            ],
            disabled: false,
        };
        let file = Menu {
            name: "File".into(),
            items: vec![
                dialog_item(Open),
                MenuItem::separator(),
                menu_item(Save).disabled(!doc),
                dialog_item(SaveAs).disabled(!doc),
                dialog_item(SaveForFlexColor).disabled(!doc),
                dialog_item(ExportTiff).disabled(!doc),
                menu_item(ExportToOutput).disabled(!doc),
                dialog_item(ExportMarked).disabled(self.export_docs().is_empty()),
                menu_item(UpdateExport).disabled(!self.has_linked_export()),
                dialog_item(ExportLut).disabled(!doc),
                menu_item(OpenInApp).disabled(self.openable_file().is_none()),
                MenuItem::separator(),
                dialog_item(ChooseOutput),
                menu_item(RevealOutput),
                MenuItem::separator(),
                menu_item(CloseDocument).disabled(self.marked.is_empty()),
            ],
            disabled: false,
        };
        let edit = Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action(label_of(&Undo), Undo, OsAction::Undo).disabled(!doc),
                MenuItem::os_action(label_of(&Redo), Redo, OsAction::Redo).disabled(!doc),
                MenuItem::separator(),
                menu_item(CopySettings).disabled(!doc),
                menu_item(PasteSettings)
                    .disabled(self.clipboard.is_none() || self.marked.is_empty()),
                dialog_item(PasteSettingsSelectively)
                    .disabled(self.clipboard.is_none() || self.marked.is_empty()),
                menu_item(SyncSettings).disabled(self.marked.len() < 2),
                MenuItem::separator(),
                menu_item(SelectAllDocs).disabled(self.docs.is_empty()),
                menu_item(DeleteCrop).disabled(self.crop_sel.is_none()),
                menu_item(ClearCrops).disabled(!preview),
                menu_item(DetectFrames).disabled(!preview),
                menu_item(AddDetectedFrames).disabled(!preview),
                menu_item(CycleAspect),
                menu_item(SwapCropOrientation),
            ],
            disabled: false,
        };
        let scanner = Menu {
            name: "Scanner".into(),
            items: vec![
                menu_item(UseSimulator).disabled(connected),
                menu_item(FindScanners).disabled(connected),
                menu_item(Disconnect).disabled(!connected),
                MenuItem::separator(),
                menu_item(Preview).disabled(!self.can_scan()),
                item(&self.scan_label(), Scan).disabled(!self.can_scan()),
                menu_item(PreviewAndScan).disabled(!self.can_scan()),
                menu_item(Cancel).disabled(!self.busy),
                MenuItem::separator(),
                menu_item(ResolutionUp),
                menu_item(ResolutionDown),
                MenuItem::separator(),
                menu_item(ToggleAutoDetect).checked(s.auto_detect_holder),
                MenuItem::separator(),
                menu_item(NewHolder),
                dialog_item(ImportHolders),
            ],
            disabled: false,
        };
        let image = Menu {
            name: "Image".into(),
            items: vec![
                menu_item(FilmPositive)
                    .checked(self.film == Film::Positive)
                    .disabled(!doc),
                menu_item(FilmColorNeg)
                    .checked(self.film == Film::ColorNegative)
                    .disabled(!doc),
                menu_item(FilmBw)
                    .checked(self.film == Film::BwNegative)
                    .disabled(!doc),
                menu_item(FilmBwPositive)
                    .checked(self.film == Film::BwPositive)
                    .disabled(!doc),
                menu_item(FilmAuto).checked(self.film_auto).disabled(!doc),
                MenuItem::separator(),
                menu_item(EngineClassic)
                    .checked(self.engine == EngineKind::Classic)
                    .disabled(!doc),
                menu_item(EnginePrint)
                    .checked(self.engine == EngineKind::Print)
                    .disabled(!doc),
                menu_item(EngineFlat)
                    .checked(self.engine == EngineKind::Flat)
                    .disabled(!doc),
                MenuItem::separator(),
                menu_item(AutoAdjust).disabled(!doc),
                MenuItem::separator(),
                menu_item(RotateLeft).disabled(!doc),
                menu_item(RotateRight).disabled(!doc),
                menu_item(RotateAllLeft).disabled(!doc),
                menu_item(RotateAllRight).disabled(!doc),
                menu_item(FlipHorizontal).disabled(!doc),
            ],
            disabled: false,
        };
        let view = Menu {
            name: "View".into(),
            items: vec![
                menu_item(ZoomIn).disabled(!doc),
                menu_item(ZoomOut).disabled(!doc),
                menu_item(ZoomFit).disabled(!doc),
                menu_item(ZoomActual).disabled(!doc),
                MenuItem::separator(),
                menu_item(ToggleCompare)
                    .checked(self.compare.is_some())
                    .disabled(!doc),
                menu_item(ToggleHistogram).checked(s.show_histogram),
                menu_item(ToggleClipShadows).checked(s.clip_shadows),
                menu_item(ToggleClipHighlights).checked(s.clip_highlights),
                menu_item(ToggleFocusMap)
                    .checked(self.focus_ui.map)
                    .disabled(!doc),
                menu_item(ToggleFocusPeaking).checked(self.focus_ui.peaking),
                menu_item(ToggleCropLabels).checked(s.show_crop_labels),
                menu_item(ToggleGrid).checked(s.show_grid).disabled(!doc),
                MenuItem::separator(),
                menu_item(ToggleLeftPanel).checked(self.holder_open),
                menu_item(ToggleRightPanel).checked(s.show_right),
                menu_item(ToggleFilmstrip).checked(s.show_filmstrip),
                MenuItem::separator(),
                menu_item(NextDocument).disabled(self.docs.is_empty()),
                menu_item(PreviousDocument).disabled(self.docs.is_empty()),
            ],
            disabled: false,
        };
        let window = Menu {
            name: "Window".into(),
            items: vec![
                menu_item(Minimize),
                menu_item(ZoomWindow),
                MenuItem::separator(),
                menu_item(ToggleFullScreen),
            ],
            disabled: false,
        };
        let help = Menu {
            name: "Help".into(),
            items: vec![
                menu_item(ToggleHelp).checked(self.help.is_open()),
                menu_item(ShowShortcuts),
            ],
            disabled: false,
        };
        let menus = vec![app, file, edit, scanner, image, view, window, help];
        match &self.menu_bar {
            None => cx.set_menus(menus),
            // Windows and Linux: the workspace draws the menus above its toolbar.
            Some(bar) => {
                GlobalState::global_mut(cx)
                    .set_app_menus(for_windows(menus).into_iter().map(Menu::owned).collect());
                bar.update(cx, |bar, cx| bar.reload(cx));
            }
        }
    }

    /// Hooks every window action up to the workspace.
    #[allow(unused_variables)]
    pub(super) fn action_handlers(&self, d: Div, cx: &mut Context<Self>) -> Div {
        macro_rules! on {
            ($d:ident, $a:ty, |$this:ident, $window:ident, $cx:ident| $body:expr) => {
                $d.on_action(cx.listener(|$this, _: &$a, $window, $cx| {
                    $body;
                }))
            };
        }
        let d = on!(d, About, |this, window, cx| this.open_sheet(
            Sheet::About,
            window,
            cx
        ));
        let d = on!(d, CheckForUpdates, |this, window, cx| this
            .check_for_updates(true, cx));
        let d = on!(d, Preferences, |this, window, cx| this.open_sheet(
            Sheet::Preferences,
            window,
            cx
        ));
        let d = on!(d, ShowShortcuts, |this, window, cx| this.open_sheet(
            Sheet::Shortcuts,
            window,
            cx
        ));
        let d = on!(d, ToggleHelp, |this, window, cx| this.toggle_help(cx));
        let d = on!(d, Open, |this, window, cx| this.open_files(cx));
        let d = on!(d, Save, |this, window, cx| this.save(cx));
        let d = on!(d, SaveAs, |this, window, cx| this
            .save_selected(Flavor::Flexdrum, cx));
        let d = on!(d, SaveForFlexColor, |this, window, cx| this
            .save_selected(Flavor::FlexColor, cx));
        let d = on!(d, ExportTiff, |this, window, cx| this
            .export_selected(window, cx));
        let d = on!(d, ExportMarked, |this, window, cx| this
            .open_batch_export(window, cx));
        let d = on!(d, ExportToOutput, |this, window, cx| this
            .export_to_output(cx));
        let d = on!(d, UpdateExport, |this, window, cx| this.update_export(cx));
        let d = on!(d, ExportLut, |this, window, cx| this
            .export_lut_selected(cx));
        let d = on!(d, RevealOutput, |this, window, cx| this.reveal_output(cx));
        let d = on!(d, ChooseOutput, |this, window, cx| this
            .choose_output_dir(cx));
        let d = on!(d, CloseDocument, |this, window, cx| this
            .close_marked(window, cx));
        let d = on!(d, Undo, |this, window, cx| this.undo(cx));
        let d = on!(d, Redo, |this, window, cx| this.redo(cx));
        let d = on!(d, CopySettings, |this, window, cx| this.copy_settings(cx));
        let d = on!(d, PasteSettings, |this, window, cx| this.paste_settings(cx));
        let d = on!(d, PasteSettingsSelectively, |this, window, cx| this
            .open_paste_sheet(window, cx));
        let d = on!(d, SyncSettings, |this, window, cx| this.sync_marked(cx));
        let d = on!(d, SelectAllDocs, |this, window, cx| this
            .select_all_docs(cx));
        let d = on!(d, DeleteCrop, |this, window, cx| this.delete_crop(cx));
        let d = on!(d, ClearCrops, |this, window, cx| this.clear_crops(cx));
        let d = on!(d, DetectFrames, |this, window, cx| this
            .detect_frames(false, cx));
        let d = on!(d, AddDetectedFrames, |this, window, cx| this
            .detect_frames(true, cx));
        let d = on!(d, NudgeLeft, |this, window, cx| this.nudge(-1.0, 0.0, cx));
        let d = on!(d, NudgeRight, |this, window, cx| this.nudge(1.0, 0.0, cx));
        let d = on!(d, NudgeUp, |this, window, cx| this.nudge(0.0, -1.0, cx));
        let d = on!(d, NudgeDown, |this, window, cx| this.nudge(0.0, 1.0, cx));
        let d = on!(d, NudgeLeftBig, |this, window, cx| this
            .nudge(-10.0, 0.0, cx));
        let d = on!(d, NudgeRightBig, |this, window, cx| this
            .nudge(10.0, 0.0, cx));
        let d = on!(d, NudgeUpBig, |this, window, cx| this.nudge(0.0, -10.0, cx));
        let d = on!(d, NudgeDownBig, |this, window, cx| this
            .nudge(0.0, 10.0, cx));
        let d = on!(d, UseSimulator, |this, window, cx| this
            .session
            .send(Command::Connect(Source::Simulator)));
        let d = on!(d, FindScanners, |this, window, cx| this.find_scanners(cx));
        let d = on!(d, Disconnect, |this, window, cx| this
            .session
            .send(Command::Disconnect));
        let d = on!(d, Preview, |this, window, cx| if this.can_scan() {
            this.start_preview(cx)
        });
        let d = on!(d, Scan, |this, window, cx| if this.can_scan() {
            this.start_scan(cx)
        });
        let d = on!(d, PreviewAndScan, |this, window, cx| this
            .preview_and_scan(cx));
        let d = on!(d, Cancel, |this, window, cx| {
            // Esc closes the holder list first, before it cancels anything else.
            if this.holder_open {
                this.toggle_holder_list(cx);
                return;
            }
            let had_sheet = this.sheet.is_some();
            this.cancel(cx);
            // Focus may have been inside the sheet; give it back to the window.
            if had_sheet && this.sheet.is_none() {
                this.close_sheet(window, cx);
            }
        });
        let d = on!(d, ToggleAutoDetect, |this, window, cx| this
            .toggle_auto_detect(cx));
        let d = on!(d, NewHolder, |this, window, cx| this.new_holder(window, cx));
        let d = on!(d, ImportHolders, |this, window, cx| this.import_holders(cx));
        let d = on!(d, FilmPositive, |this, window, cx| this
            .set_film(Film::Positive, cx));
        let d = on!(d, FilmColorNeg, |this, window, cx| this
            .set_film(Film::ColorNegative, cx));
        let d = on!(d, FilmBw, |this, window, cx| this
            .set_film(Film::BwNegative, cx));
        let d = on!(d, FilmBwPositive, |this, window, cx| this
            .set_film(Film::BwPositive, cx));
        let d = on!(d, FilmAuto, |this, window, cx| this
            .set_film_auto(!this.film_auto, cx));
        let d = on!(d, EngineClassic, |this, window, cx| this
            .set_engine(EngineKind::Classic, cx));
        let d = on!(d, EnginePrint, |this, window, cx| this
            .set_engine(EngineKind::Print, cx));
        let d = on!(d, EngineFlat, |this, window, cx| this
            .set_engine(EngineKind::Flat, cx));
        let d = on!(d, AutoAdjust, |this, window, cx| this.auto_adjust(cx));
        let d = on!(d, RotateLeft, |this, window, cx| this.orient(-1, false, cx));
        let d = on!(d, RotateRight, |this, window, cx| this.orient(1, false, cx));
        let d = on!(d, RotateAllLeft, |this, window, cx| this.orient_all(-1, cx));
        let d = on!(d, RotateAllRight, |this, window, cx| this.orient_all(1, cx));
        let d = on!(d, FlipHorizontal, |this, window, cx| this
            .orient(0, true, cx));
        let d = on!(d, ZoomIn, |this, window, cx| this.zoom_by(
            2f32.sqrt(),
            None,
            cx
        ));
        let d = on!(d, ZoomOut, |this, window, cx| this.zoom_by(
            1.0 / 2f32.sqrt(),
            None,
            cx
        ));
        let d = on!(d, ZoomFit, |this, window, cx| this.zoom_fit(cx));
        let d = on!(d, ZoomActual, |this, window, cx| this.zoom_actual(cx));
        let d = on!(d, ResolutionUp, |this, window, cx| this
            .step_resolution(true, cx));
        let d = on!(d, ResolutionDown, |this, window, cx| this
            .step_resolution(false, cx));
        let d = on!(d, CycleAspect, |this, window, cx| this.cycle_aspect(cx));
        let d = on!(d, SwapCropOrientation, |this, window, cx| this
            .swap_crop_orientation(cx));
        let d = on!(d, NextDocument, |this, window, cx| this
            .step_document(true, window, cx));
        let d = on!(d, PreviousDocument, |this, window, cx| this
            .step_document(false, window, cx));
        let d = on!(d, ToggleCompare, |this, window, cx| this.toggle_compare(cx));
        let d = on!(d, ToggleHistogram, |this, window, cx| this
            .toggle_histogram(cx));
        let d = on!(d, ToggleClipping, |this, window, cx| {
            this.toggle_clipping(None, cx)
        });
        let d = on!(d, ToggleClipShadows, |this, window, cx| this
            .toggle_clipping(Some(false), cx));
        let d = on!(d, ToggleClipHighlights, |this, window, cx| this
            .toggle_clipping(Some(true), cx));
        let d = on!(d, ToggleFocusMap, |this, window, cx| this
            .toggle_focus_map(cx));
        let d = on!(d, ToggleFocusPeaking, |this, window, cx| this
            .toggle_focus_peaking(cx));
        let d = on!(d, ToggleCropLabels, |this, window, cx| {
            this.settings.show_crop_labels = !this.settings.show_crop_labels;
            this.save_settings(cx)
        });
        let d = on!(d, ToggleGrid, |this, window, cx| {
            this.settings.show_grid = !this.settings.show_grid;
            this.save_settings(cx)
        });
        let d = on!(d, OpenInApp, |this, window, cx| this
            .open_selected_in_app(cx));
        let d = on!(d, ToggleLeftPanel, |this, window, cx| this
            .toggle_holder_list(cx));
        let d = on!(d, ToggleRightPanel, |this, window, cx| {
            this.settings.show_right = !this.settings.show_right;
            this.save_settings(cx)
        });
        let d = on!(d, ToggleFilmstrip, |this, window, cx| {
            this.settings.show_filmstrip = !this.settings.show_filmstrip;
            this.save_settings(cx)
        });
        let d = on!(d, Minimize, |this, window, cx| window.minimize_window());
        let d = on!(d, ZoomWindow, |this, window, cx| window.zoom_window());
        on!(d, ToggleFullScreen, |this, window, cx| window
            .toggle_fullscreen())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        About, CheckForUpdates, EngineClassic, EngineFlat, EngineKind, EnginePrint, HideApp, Open,
        Preferences, Quit, ToggleFullScreen, ToggleHelp, Undo, ZoomWindow, dialog_item,
        for_windows, menu_item, shortcuts,
    };
    use gpui_kit::{Menu, MenuItem, SystemMenuType};

    fn names(m: &Menu) -> Vec<String> {
        m.items
            .iter()
            .map(|it| match it {
                MenuItem::Action { name, .. } => name.to_string(),
                MenuItem::Separator => "-".into(),
                _ => "?".into(),
            })
            .collect()
    }

    #[test]
    fn windows_menus_have_no_app_menu_and_move_its_items() {
        let menu = |name: &str, items| Menu {
            name: name.to_string().into(),
            items,
            disabled: false,
        };
        let mac = vec![
            menu(
                "Flexdrum",
                vec![
                    menu_item(About),
                    dialog_item(CheckForUpdates),
                    dialog_item(Preferences),
                    MenuItem::os_submenu("Services", SystemMenuType::Services),
                    menu_item(HideApp),
                    menu_item(Quit),
                ],
            ),
            menu("File", vec![dialog_item(Open)]),
            menu("Edit", vec![menu_item(Undo)]),
            menu(
                "Window",
                vec![menu_item(ZoomWindow), menu_item(ToggleFullScreen)],
            ),
            menu("Help", vec![menu_item(ToggleHelp)]),
        ];
        let win = for_windows(mac);
        let got: Vec<_> = win.iter().map(|m| (m.name.to_string(), names(m))).collect();
        let want = [
            ("File", vec!["Open...", "-", "Exit"]),
            ("Edit", vec!["Undo", "-", "Settings..."]),
            ("Window", vec!["Maximize", "Full Screen"]),
            (
                "Help",
                vec![
                    "Flexdrum Help",
                    "-",
                    "Check for Updates...",
                    "-",
                    "About Flexdrum",
                ],
            ),
        ];
        let want: Vec<_> = want
            .iter()
            .map(|(n, i)| {
                (
                    n.to_string(),
                    i.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn engine_items_are_named_as_the_shortcut_table_names_them() {
        let items = [
            (EngineKind::Classic, menu_item(EngineClassic)),
            (EngineKind::Print, menu_item(EnginePrint)),
            (EngineKind::Flat, menu_item(EngineFlat)),
        ];
        for (e, item) in items {
            let MenuItem::Action { name, action, .. } = item else {
                panic!("{e:?} is not an action item");
            };
            let row = shortcuts::label(action.name().trim_start_matches("flexdrum::"));
            assert_eq!(name.as_ref(), row);
            assert_eq!(row, format!("{} Conversion", e.label()));
        }
    }
}
