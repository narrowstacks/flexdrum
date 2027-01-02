//! Actions, keyboard shortcuts and the menu bar. On macOS the menus are the native menu bar; on
//! Windows and Linux the same menus, laid out the Windows way (`for_windows`), are drawn in a row
//! above the toolbar.

use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::*;

use gpui_kit::component::GlobalState;

use super::library::Move;
use super::reset::Reset;
use super::side_panel::SidePanel;
use super::{Sheet, Workspace, shortcuts};
use crate::session::Command;

/// Declares the app's actions once: each line is `"Menu" Name label;`, in menu order, where the
/// menu is its id in [`GROUPS`](shortcuts::GROUPS) (never shown; see [`menu_title`]) and the
/// label an expression giving a `String`, usually `t!("action-...")`. It expands to GPUI's `actions!` and to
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
    crate::t!("action-engine-conversion", engine = e.label())
}

// One line per action. Menu items that open a dialog add "..." to the label (`dialog_item`).
declare_actions! {
    "Flexdrum" About crate::t!("action-about");
    "Flexdrum" CheckForUpdates crate::t!("action-check-for-updates");
    "Flexdrum" Preferences crate::t!("action-preferences");
    "Flexdrum" ToggleHelp crate::t!("action-toggle-help");
    "Flexdrum" ShowShortcuts crate::t!("action-show-shortcuts");
    "Flexdrum" ShowWelcomeGuide crate::t!("action-show-welcome-guide");
    "Flexdrum" HideApp crate::t!("action-hide-app");
    "Flexdrum" HideOthers crate::t!("action-hide-others");
    "Flexdrum" ShowAll crate::t!("action-show-all");
    "Flexdrum" Quit crate::t!("action-quit");
    "File" Open crate::t!("action-open");
    "File" ClearRecent crate::t!("action-clear-recent");
    "File" Save crate::t!("action-save");
    "File" SaveAs crate::t!("action-save-as");
    "File" SaveForFlexColor crate::t!("action-save-for-flex-color");
    "File" ExportTiff crate::t!("action-export-tiff");
    "File" ExportToOutput crate::t!("action-export-to-output");
    "File" ExportMarked crate::t!("action-export-marked");
    "File" OpenInApp crate::t!("action-open-in-app");
    "File" UpdateExport crate::t!("action-update-export");
    "File" ContactSheet crate::t!("action-contact-sheet");
    "File" ExportLut crate::t!("action-export-lut");
    "File" ChooseOutput crate::t!("action-choose-output");
    "File" RevealOutput crate::t!("action-reveal-output");
    "File" CloseDocument crate::t!("action-close-document");
    "Edit" Undo crate::t!("action-undo");
    "Edit" Redo crate::t!("action-redo");
    "Edit" CopySettings crate::t!("action-copy-settings");
    "Edit" PasteSettings crate::t!("action-paste-settings");
    "Edit" PasteSettingsSelectively crate::t!("action-paste-settings-selectively");
    "Edit" SyncSettings crate::t!("action-sync-settings");
    "Edit" SelectAllDocs crate::t!("action-select-all-docs");
    "Edit" FirstScan crate::t!("action-first-scan");
    "Edit" LastScan crate::t!("action-last-scan");
    "Edit" OpenScan crate::t!("action-open-scan");
    "Edit" SelectAllCrops crate::t!("action-select-all-crops");
    "Edit" DeleteCrop crate::t!("action-delete-crop");
    "Edit" ClearCrops crate::t!("action-clear-crops");
    "Edit" DetectFrames crate::t!("action-detect-frames");
    "Edit" AddDetectedFrames crate::t!("action-add-detected-frames");
    "Edit" NudgeLeft crate::t!("action-nudge-left");
    "Edit" NudgeRight crate::t!("action-nudge-right");
    "Edit" NudgeUp crate::t!("action-nudge-up");
    "Edit" NudgeDown crate::t!("action-nudge-down");
    "Edit" NudgeLeftBig crate::t!("action-nudge-left-big");
    "Edit" NudgeRightBig crate::t!("action-nudge-right-big");
    "Edit" NudgeUpBig crate::t!("action-nudge-up-big");
    "Edit" NudgeDownBig crate::t!("action-nudge-down-big");
    "Edit" CropScan crate::t!("action-crop-scan");
    "Edit" AcceptCrop crate::t!("action-accept-crop");
    "Edit" CycleAspect crate::t!("action-cycle-aspect");
    "Edit" SwapCropOrientation crate::t!("action-swap-crop-orientation");
    "Scanner" UseSimulator crate::t!("action-use-simulator");
    "Scanner" FindScanners crate::t!("action-find-scanners");
    "Scanner" Disconnect crate::t!("action-disconnect");
    "Scanner" Preview crate::t!("action-preview");
    "Scanner" Scan crate::t!("action-scan");
    "Scanner" PreviewAndScan crate::t!("action-preview-and-scan");
    "Scanner" Cancel crate::t!("action-cancel");
    "Scanner" ToggleAutoDetect crate::t!("action-toggle-auto-detect");
    "Scanner" ResolutionUp crate::t!("action-resolution-up");
    "Scanner" ResolutionDown crate::t!("action-resolution-down");
    "Scanner" NewHolder crate::t!("action-new-holder");
    "Scanner" ImportHolders crate::t!("action-import-holders");
    "Scanner" MakeScannerProfile crate::t!("action-make-scanner-profile");
    "Image" FilmPositive crate::t!("action-film-positive");
    "Image" FilmColorNeg crate::t!("action-film-color-neg");
    "Image" FilmBw crate::t!("action-film-bw");
    "Image" FilmBwPositive crate::t!("action-film-bw-positive");
    "Image" FilmAuto crate::t!("action-film-auto");
    "Image" EngineClassic conversion_label(EngineKind::Classic);
    "Image" EnginePrint conversion_label(EngineKind::Print);
    "Image" EngineFlat conversion_label(EngineKind::Flat);
    "Image" AutoAdjust crate::t!("action-auto-adjust");
    "Image" ResetEdits crate::t!("action-reset-edits");
    "Image" ResetCrops crate::t!("action-reset-crops");
    "Image" ResetRotation crate::t!("action-reset-rotation");
    "Image" ResetFilmType crate::t!("action-reset-film-type");
    "Image" ResetConversion crate::t!("action-reset-conversion");
    "Image" ResetDustMarks crate::t!("action-reset-dust-marks");
    "Image" ResetRollFit crate::t!("action-reset-roll-fit");
    "Image" ResetEverything crate::t!("action-reset-everything");
    "Image" PickScan crate::t!("action-pick-scan");
    "Image" RejectScan crate::t!("action-reject-scan");
    "Image" UnflagScan crate::t!("action-unflag-scan");
    "Image" RotateLeft crate::t!("action-rotate-left");
    "Image" RotateRight crate::t!("action-rotate-right");
    "Image" RotateAllLeft crate::t!("action-rotate-all-left");
    "Image" RotateAllRight crate::t!("action-rotate-all-right");
    "Image" RotateAutomatically crate::t!("action-rotate-automatically");
    "Image" FlipHorizontal crate::t!("action-flip-horizontal");
    "Image" RateNone crate::t!("action-rate-none");
    "Image" Rate1 crate::t!("action-rate", stars = 1);
    "Image" Rate2 crate::t!("action-rate", stars = 2);
    "Image" Rate3 crate::t!("action-rate", stars = 3);
    "Image" Rate4 crate::t!("action-rate", stars = 4);
    "Image" Rate5 crate::t!("action-rate", stars = 5);
    "View" ModeScan crate::t!("action-mode-scan");
    "View" ModeLibrary crate::t!("action-mode-library");
    "View" ModeEdit crate::t!("action-mode-edit");
    "View" FindTool crate::t!("action-find-tool");
    "View" ZoomIn crate::t!("action-zoom-in");
    "View" ZoomOut crate::t!("action-zoom-out");
    "View" ZoomFit crate::t!("action-zoom-fit");
    "View" ZoomActual crate::t!("action-zoom-actual");
    "View" ZoomToCrop crate::t!("action-zoom-to-crop");
    "View" NextCrop crate::t!("action-next-crop");
    "View" PreviousCrop crate::t!("action-previous-crop");
    "View" ToggleSurvey crate::t!("action-toggle-survey");
    "View" ToggleCompare crate::t!("action-toggle-compare");
    "View" ToggleHistogram crate::t!("action-toggle-histogram");
    "View" ToggleClipping crate::t!("action-toggle-clipping");
    "View" ToggleClipShadows crate::t!("action-toggle-clip-shadows");
    "View" ToggleClipHighlights crate::t!("action-toggle-clip-highlights");
    "View" ToggleFocusMap crate::t!("action-toggle-focus-map");
    "View" ToggleFocusPeaking crate::t!("action-toggle-focus-peaking");
    "View" ToggleCropLabels crate::t!("action-toggle-crop-labels");
    "View" ToggleGrid crate::t!("action-toggle-grid");
    "View" ToggleDensitometer crate::t!("viewer-densitometer");
    "View" ToggleLeftPanel crate::t!("action-toggle-left-panel");
    "View" ToggleRightPanel crate::t!("action-toggle-right-panel");
    "View" ToggleFilmstrip crate::t!("action-toggle-filmstrip");
    "View" ToggleHistory crate::t!("action-toggle-history");
    "View" HidePanels crate::t!("action-hide-panels");
    "View" NextDocument crate::t!("action-next-document");
    "View" PreviousDocument crate::t!("action-previous-document");
    "Window" Minimize crate::t!("action-minimize");
    "Window" ZoomWindow crate::t!("action-zoom-window");
    "Window" ToggleFullScreen crate::t!("action-toggle-full-screen");
    "Window" ShowMainWindow crate::t!("action-show-main-window");
}

/// The platform's command modifier: Cmd on macOS, Ctrl on Windows and Linux.
pub const MOD: &str = if crate::platform::MAC { "cmd" } else { "ctrl" };

/// Installs the shortcuts (the shipped set with the user's changes from settings) and the
/// app-wide action handlers.
pub fn bind_keys(cx: &mut App) {
    let overrides = super::AppSettings::load().shortcuts;
    super::prefs::bind_pane_keys(cx);
    super::help_panel::bind_help_keys(cx);
    crate::widgets::bind_rail_keys(cx);
    shortcuts::install(&shortcuts::effective(&overrides), cx);
    cx.on_action(|_: &Quit, cx| super::tasks::request_quit(cx));
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &ShowMainWindow, cx| super::show_main_window(cx));
}

/// The default menus, before a window exists and after the user closed it (macOS).
pub fn menus() -> Vec<Menu> {
    vec![
        menu("Flexdrum", vec![menu_item(Quit)]).1,
        menu("Window", vec![menu_item(ShowMainWindow)]).1,
    ]
}

/// A menu's title from its id in [`GROUPS`](shortcuts::GROUPS) ("File"). Ids are English and
/// never shown; rules match on them, not on the title.
pub fn menu_title(id: &str) -> String {
    match id {
        "Flexdrum" => crate::t!("menu-app"),
        "File" => crate::t!("menu-file"),
        "Edit" => crate::t!("menu-edit"),
        "Scanner" => crate::t!("menu-scanner"),
        "Image" => crate::t!("menu-image"),
        "View" => crate::t!("menu-view"),
        "Window" => crate::t!("menu-window"),
        "Help" => crate::t!("menu-help"),
        other => other.to_string(),
    }
}

/// A menu with its id, titled by [`menu_title`].
fn menu(id: &'static str, items: Vec<MenuItem>) -> (&'static str, Menu) {
    let name = menu_title(id).into();
    (
        id,
        Menu {
            name,
            items,
            disabled: false,
        },
    )
}

fn item(name: &str, a: impl Action) -> MenuItem {
    MenuItem::action(name.to_string(), a)
}

/// The action's label from [`ACTIONS`].
pub(super) fn label_of(a: &dyn Action) -> &'static str {
    shortcuts::label(a.name().trim_start_matches("flexdrum::"))
}

/// A menu item named by its action's label.
fn menu_item(a: impl Action) -> MenuItem {
    MenuItem::action(label_of(&a), a)
}

/// The label of an item that opens a dialog or sheet: with the platform's "...".
pub(super) fn dialog_label(label: &str) -> String {
    crate::t!("menu-dialog-item", label = label)
}

/// A menu item that opens a dialog or sheet.
fn dialog_item(a: impl Action) -> MenuItem {
    MenuItem::action(dialog_label(label_of(&a)), a)
}

/// The macOS menus laid out the Windows way: no application menu; Settings ends Edit, Exit
/// ends File, and Check for Updates and About end Help. Hide, Show All and Services have no
/// Windows equivalent and are dropped.
fn for_windows(mut menus: Vec<(&'static str, Menu)>) -> Vec<Menu> {
    let mut app = menus.remove(0).1.items;
    let mut take = |a: &dyn Action| {
        let i = app.iter().position(
            |it| matches!(it, MenuItem::Action { action, .. } if action.name() == a.name()),
        )?;
        Some(app.remove(i))
    };
    let (mut about, mut updates, mut prefs) =
        (take(&About), take(&CheckForUpdates), take(&Preferences));
    let mut exit = take(&Quit).map(|it| renamed(it, &crate::t!("menu-exit")));
    for (id, m) in &mut menus {
        let tail = match *id {
            "File" => vec![exit.take()],
            "Edit" => vec![prefs.take()],
            "Help" => vec![updates.take(), Some(MenuItem::separator()), about.take()],
            "Window" => {
                for it in &mut m.items {
                    if let MenuItem::Action { action, name, .. } = it {
                        if action.name() == ZoomWindow.name() {
                            *name = crate::t!("menu-maximize").into();
                        } else if action.name() == ToggleFullScreen.name() {
                            *name = crate::t!("menu-full-screen").into();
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
    menus.into_iter().map(|(_, m)| m).collect()
}

/// The item with another name.
fn renamed(mut item: MenuItem, to: &str) -> MenuItem {
    if let MenuItem::Action { name, .. } = &mut item {
        *name = to.to_string().into();
    }
    item
}

/// How a menu command shows.
#[derive(Clone, Copy)]
pub(super) struct CommandState {
    pub disabled: bool,
    pub checked: bool,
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

    /// The window's menus, each with its id. Checkmarks and disabled items follow the window's
    /// state.
    fn menu_tree(&self) -> Vec<(&'static str, Menu)> {
        let s = &self.settings;
        let doc = self.selected.is_some();
        let has_crops = self
            .selected
            .is_some_and(|i| !self.docs[i].crops().is_empty());
        let preview = self.selected.is_some_and(|i| self.docs[i].is_preview());
        let connected = self.connected.is_some();
        let app = menu(
            "Flexdrum",
            vec![
                menu_item(About),
                dialog_item(CheckForUpdates).disabled(!self.updates_available()),
                MenuItem::separator(),
                dialog_item(Preferences),
                menu_item(ShowShortcuts),
                MenuItem::separator(),
                MenuItem::os_submenu(crate::t!("menu-services"), SystemMenuType::Services),
                MenuItem::separator(),
                menu_item(HideApp),
                menu_item(HideOthers),
                menu_item(ShowAll),
                MenuItem::separator(),
                menu_item(Quit),
            ],
        );
        let file = menu(
            "File",
            vec![
                dialog_item(Open),
                MenuItem::submenu(self.open_recent_menu()),
                MenuItem::separator(),
                menu_item(Save).disabled(!doc),
                dialog_item(SaveAs).disabled(!doc),
                dialog_item(SaveForFlexColor).disabled(!doc),
                dialog_item(ExportTiff).disabled(!doc),
                menu_item(ExportToOutput).disabled(!doc),
                dialog_item(ExportMarked).disabled(self.export_docs().is_empty()),
                menu_item(UpdateExport).disabled(!self.has_linked_export()),
                dialog_item(ExportLut).disabled(!doc),
                dialog_item(ContactSheet).disabled(!self.has_library()),
                menu_item(OpenInApp).disabled(self.openable_file().is_none()),
                MenuItem::separator(),
                dialog_item(ChooseOutput),
                menu_item(RevealOutput),
                MenuItem::separator(),
                menu_item(CloseDocument).disabled(self.marked.is_empty()),
            ],
        );
        let edit = menu(
            "Edit",
            vec![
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
                menu_item(SelectAllDocs).disabled(self.docs.is_empty() && !self.in_library()),
                // Crops change only in Scan (issue 720).
                menu_item(SelectAllCrops).disabled(self.picked_crops().is_empty()),
                // The Delete key also takes the densitometer's selected point.
                menu_item(DeleteCrop).disabled(
                    !self.spot_selected() && (self.crop_sel.is_none() || !self.crops_editable()),
                ),
                menu_item(ClearCrops).disabled(!preview || !self.crops_editable()),
                menu_item(DetectFrames).disabled(!preview || !self.crops_editable()),
                menu_item(AddDetectedFrames).disabled(!preview || !self.crops_editable()),
                menu_item(CropScan)
                    .checked(self.cropping())
                    .disabled(!self.can_crop_scan()),
                menu_item(CycleAspect),
                menu_item(SwapCropOrientation),
            ],
        );
        let scanner = menu(
            "Scanner",
            vec![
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
                menu_item(ToggleAutoDetect)
                    .checked(self.detects_holder())
                    .disabled(!self.model().reads_holder_code()),
                MenuItem::separator(),
                menu_item(NewHolder),
                dialog_item(ImportHolders),
                MenuItem::separator(),
                menu_item(MakeScannerProfile)
                    .checked(self.target_on())
                    .disabled(!self.can_make_profile()),
            ],
        );
        let image = menu(
            "Image",
            vec![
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
                MenuItem::submenu(Menu {
                    name: crate::t!("adjust-reset").into(),
                    items: vec![
                        menu_item(ResetEdits),
                        MenuItem::separator(),
                        menu_item(ResetCrops),
                        menu_item(ResetRotation),
                        menu_item(ResetFilmType),
                        menu_item(ResetConversion),
                        menu_item(ResetDustMarks),
                        menu_item(ResetRollFit),
                        MenuItem::separator(),
                        menu_item(ResetEverything),
                    ],
                    disabled: !doc || self.in_library(),
                }),
                MenuItem::separator(),
                // Library only, as their keys (P, X, U) are; elsewhere they do nothing.
                menu_item(PickScan),
                menu_item(RejectScan),
                menu_item(UnflagScan),
                MenuItem::separator(),
                menu_item(RotateLeft).disabled(!doc),
                menu_item(RotateRight).disabled(!doc),
                menu_item(RotateAllLeft).disabled(!doc),
                menu_item(RotateAllRight).disabled(!doc),
                menu_item(FlipHorizontal).disabled(!doc),
                menu_item(RotateAutomatically).disabled(!doc || self.in_library()),
                MenuItem::separator(),
                MenuItem::submenu(Menu {
                    name: crate::t!("menu-rating").into(),
                    items: vec![
                        menu_item(RateNone),
                        menu_item(Rate1),
                        menu_item(Rate2),
                        menu_item(Rate3),
                        menu_item(Rate4),
                        menu_item(Rate5),
                    ],
                    // Always on: what it rates follows the mode and the selection, which change
                    // without a menu refresh; with nothing to rate it does nothing.
                    disabled: false,
                }),
            ],
        );
        let view = menu(
            "View",
            vec![
                menu_item(ModeScan).checked(self.mode() == super::Mode::Scan),
                menu_item(ModeLibrary).checked(self.mode() == super::Mode::Library),
                menu_item(ModeEdit).checked(self.mode() == super::Mode::Edit),
                MenuItem::separator(),
                menu_item(FindTool).disabled(self.editor.is_some()),
                MenuItem::separator(),
                menu_item(ZoomIn).disabled(!doc && !self.in_library()),
                menu_item(ZoomOut).disabled(!doc && !self.in_library()),
                menu_item(ZoomFit).disabled(!doc),
                menu_item(ZoomActual).disabled(!doc),
                menu_item(ZoomToCrop)
                    .checked(self.crop_zoom.is_some())
                    .disabled(!has_crops),
                menu_item(NextCrop).disabled(!has_crops),
                menu_item(PreviousCrop).disabled(!has_crops),
                MenuItem::separator(),
                menu_item(ToggleSurvey)
                    .checked(self.in_survey())
                    .disabled(!self.survey_offered()),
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
                menu_item(ToggleDensitometer)
                    .checked(self.dens.on)
                    .disabled(!doc),
                MenuItem::separator(),
                menu_item(ToggleLeftPanel)
                    .checked(self.holder_open)
                    .disabled(!self.scan_settings_known()),
                menu_item(ToggleRightPanel).checked(s.show_right),
                menu_item(ToggleFilmstrip).checked(s.show_filmstrip),
                menu_item(ToggleHistory)
                    .checked(self.side_shown() == Some(SidePanel::History))
                    .disabled(!self.mode().shows_history()),
                menu_item(HidePanels).checked(s.hidden_panels.is_some()),
                MenuItem::separator(),
                menu_item(NextDocument).disabled(self.docs.is_empty()),
                menu_item(PreviousDocument).disabled(self.docs.is_empty()),
            ],
        );
        let mut window_items = vec![
            menu_item(Minimize),
            menu_item(ZoomWindow),
            MenuItem::separator(),
            menu_item(ToggleFullScreen),
        ];
        // macOS keeps the app running with no window; Windows and Linux quit instead.
        if self.menu_bar.is_none() {
            window_items.extend([MenuItem::separator(), menu_item(ShowMainWindow)]);
        }
        let window = menu("Window", window_items);
        let help = menu(
            "Help",
            vec![
                menu_item(ToggleHelp).checked(self.help.is_open()),
                menu_item(ShowShortcuts),
                dialog_item(ShowWelcomeGuide),
            ],
        );
        vec![app, file, edit, scanner, image, view, window, help]
    }

    /// Calls `f` with each command of the menus: its menu's title, its name there, the action,
    /// and its state now.
    pub(super) fn each_command(&self, mut f: impl FnMut(&str, &str, &dyn Action, CommandState)) {
        fn walk(m: &Menu, off: bool, f: &mut impl FnMut(&str, &str, &dyn Action, CommandState)) {
            let off = off || m.disabled;
            for it in &m.items {
                match it {
                    MenuItem::Submenu(m) => walk(m, off, f),
                    MenuItem::Action {
                        name,
                        action,
                        disabled,
                        checked,
                        ..
                    } => {
                        let state = CommandState {
                            disabled: off || *disabled,
                            checked: *checked,
                        };
                        f(&m.name, name, action.as_ref(), state)
                    }
                    _ => {}
                }
            }
        }
        for m in &self.shown_menus() {
            walk(m, false, &mut f);
        }
    }

    /// The menus as this platform lays them out.
    fn shown_menus(&self) -> Vec<Menu> {
        let menus = self.menu_tree();
        match &self.menu_bar {
            None => menus.into_iter().map(|(_, m)| m).collect(),
            // Windows and Linux: the workspace draws the menus above its toolbar.
            Some(_) => for_windows(menus),
        }
    }

    /// Rebuilds the menu bar so checkmarks and disabled items follow the window's state.
    pub(super) fn refresh_menus(&self, cx: &mut App) {
        let menus = self.shown_menus();
        match &self.menu_bar {
            None => cx.set_menus(menus),
            Some(bar) => {
                GlobalState::global_mut(cx)
                    .set_app_menus(menus.into_iter().map(Menu::owned).collect());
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
        let d = on!(d, ShowShortcuts, |this, window, cx| this
            .open_shortcuts_sheet(window, cx));
        let d = on!(d, ToggleHelp, |this, window, cx| this
            .toggle_help(window, cx));
        let d = on!(d, ShowWelcomeGuide, |this, window, cx| this
            .open_setup(window, cx));
        let d = on!(d, Open, |this, window, cx| this.open_files(cx));
        let d = on!(d, ClearRecent, |this, window, cx| this.clear_recent(cx));
        let d = d.on_action(
            cx.listener(|this, a: &super::recent::OpenRecentFile, _, cx| {
                this.open_recent(a.path.clone(), cx)
            }),
        );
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
        let d = on!(d, ContactSheet, |this, window, cx| this
            .open_contact_sheet(window, cx));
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
        let d = on!(d, SelectAllDocs, |this, window, cx| if !this.in_library() {
            this.select_all_docs(cx)
        } else if !this.in_survey() {
            this.select_all_scans(cx)
        });
        let d = on!(d, FirstScan, |this, window, cx| if !this.in_survey() {
            this.move_library_selection(Move::First, false, cx);
        });
        let d = on!(d, LastScan, |this, window, cx| if !this.in_survey() {
            this.move_library_selection(Move::Last, false, cx);
        });
        let d = on!(d, OpenScan, |this, window, cx| this
            .open_library_selection(cx));
        let d = on!(d, SelectAllCrops, |this, window, cx| this
            .select_all_crops(cx));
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
        let d = on!(d, UseSimulator, |this, window, cx| this.connect_simulator());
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
            // Then the message details card, unless a scan runs: Esc stops that first.
            if this.sheet.is_none() && !this.busy && this.close_details(cx) {
                return;
            }
            let had_sheet = this.sheet.is_some();
            // The panel over the picture, unless Esc ends something in front of it or stops a
            // scan.
            if !had_sheet
                && !this.busy
                && this.gesture.is_none()
                && !this.bending()
                && !this.cropping()
                && this.close_side(window, cx)
            {
                return;
            }
            this.cancel(cx);
            // Focus may have been inside the sheet; give it back to the window.
            if had_sheet && this.sheet.is_none() {
                this.close_sheet(window, cx);
            }
        });
        let d = on!(d, ToggleAutoDetect, |this, window, cx| this
            .toggle_auto_detect(cx));
        let d = on!(d, MakeScannerProfile, |this, window, cx| this
            .toggle_target(cx));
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
        let d = on!(d, ResetEdits, |this, window, cx| this
            .reset(Reset::Edits, cx));
        let d = on!(d, ResetCrops, |this, window, cx| this
            .reset(Reset::Crops, cx));
        let d = on!(d, ResetRotation, |this, window, cx| this
            .reset(Reset::Rotation, cx));
        let d = on!(d, ResetFilmType, |this, window, cx| this
            .reset(Reset::Film, cx));
        let d = on!(d, ResetConversion, |this, window, cx| this
            .reset(Reset::Conversion, cx));
        let d = on!(d, ResetDustMarks, |this, window, cx| this
            .reset(Reset::DustMarks, cx));
        let d = on!(d, ResetRollFit, |this, window, cx| this
            .reset(Reset::RollFit, cx));
        let d = on!(d, ResetEverything, |this, window, cx| this
            .reset(Reset::Everything, cx));
        let d = on!(d, PickScan, |this, window, cx| this
            .flag_library_scan(flexdrum_library::Flag::Picked, cx));
        let d = on!(d, RejectScan, |this, window, cx| this
            .flag_library_scan(flexdrum_library::Flag::Rejected, cx));
        let d = on!(d, UnflagScan, |this, window, cx| this
            .flag_library_scan(flexdrum_library::Flag::None, cx));
        let d = on!(d, RotateLeft, |this, window, cx| this.orient(-1, false, cx));
        let d = on!(d, RotateRight, |this, window, cx| this.orient(1, false, cx));
        let d = on!(d, RotateAllLeft, |this, window, cx| this.orient_all(-1, cx));
        let d = on!(d, RotateAllRight, |this, window, cx| this.orient_all(1, cx));
        let d = on!(d, RotateAutomatically, |this, window, cx| this
            .rotate_automatically(cx));
        let d = on!(d, FlipHorizontal, |this, window, cx| this
            .orient(0, true, cx));
        // In the Library, the zoom keys change the size of the grid's cells (issue 756).
        let d = on!(d, ZoomIn, |this, window, cx| if this.in_library() {
            this.step_library_cell(1, cx)
        } else {
            this.zoom_by(2f32.sqrt(), None, cx)
        });
        let d = on!(d, ZoomOut, |this, window, cx| if this.in_library() {
            this.step_library_cell(-1, cx)
        } else {
            this.zoom_by(1.0 / 2f32.sqrt(), None, cx)
        });
        let d = on!(d, ZoomFit, |this, window, cx| this.zoom_fit(cx));
        let d = on!(d, ZoomActual, |this, window, cx| this.zoom_actual(cx));
        let d = on!(d, ZoomToCrop, |this, window, cx| this.toggle_crop_zoom(cx));
        let d = on!(d, NextCrop, |this, window, cx| this.step_crop(true, cx));
        let d = on!(d, PreviousCrop, |this, window, cx| this
            .step_crop(false, cx));
        let d = on!(d, ResolutionUp, |this, window, cx| this
            .step_resolution(true, cx));
        let d = on!(d, ResolutionDown, |this, window, cx| this
            .step_resolution(false, cx));
        let d = on!(d, CropScan, |this, window, cx| this.toggle_cropping(cx));
        let d = on!(d, AcceptCrop, |this, window, cx| if !this.accept_crop(cx) {
            cx.propagate()
        });
        let d = on!(d, CycleAspect, |this, window, cx| this.cycle_aspect(cx));
        let d = on!(d, RateNone, |this, window, cx| this.rate_selection(0, cx));
        let d = on!(d, Rate1, |this, window, cx| this.rate_selection(1, cx));
        let d = on!(d, Rate2, |this, window, cx| this.rate_selection(2, cx));
        let d = on!(d, Rate3, |this, window, cx| this.rate_selection(3, cx));
        let d = on!(d, Rate4, |this, window, cx| this.rate_selection(4, cx));
        let d = on!(d, Rate5, |this, window, cx| this.rate_selection(5, cx));
        let d = on!(d, SwapCropOrientation, |this, window, cx| this
            .swap_crop_orientation(cx));
        let d = on!(d, NextDocument, |this, window, cx| this
            .step_document(true, window, cx));
        let d = on!(d, PreviousDocument, |this, window, cx| this
            .step_document(false, window, cx));
        let d = on!(d, ModeScan, |this, window, cx| this
            .set_mode(super::Mode::Scan, cx));
        let d = on!(d, ModeLibrary, |this, window, cx| this
            .set_mode(super::Mode::Library, cx));
        let d = on!(d, ModeEdit, |this, window, cx| this
            .set_mode(super::Mode::Edit, cx));
        let d = on!(d, FindTool, |this, window, cx| this.toggle_find(window, cx));
        let d = on!(d, ToggleSurvey, |this, window, cx| this.toggle_survey(cx));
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
        let d = on!(d, ToggleDensitometer, |this, window, cx| {
            if this.selected.is_some() && this.mode().shows_viewer() {
                this.toggle_densitometer(cx)
            }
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
        let d = on!(d, ToggleHistory, |this, window, cx| this.toggle_side(
            SidePanel::History,
            window,
            cx
        ));
        // Tab's binding is active only while nothing else has the focus (`shortcuts::context`).
        let d = on!(d, HidePanels, |this, window, cx| this
            .toggle_hidden_panels(window, cx));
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
        for_windows, menu, menu_item, shortcuts,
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
        let mac = vec![
            menu(
                "Flexdrum",
                vec![
                    menu_item(About),
                    dialog_item(CheckForUpdates),
                    dialog_item(Preferences),
                    MenuItem::os_submenu(crate::t!("menu-services"), SystemMenuType::Services),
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
