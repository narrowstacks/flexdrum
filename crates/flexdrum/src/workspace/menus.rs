//! Actions, keyboard shortcuts and the menu bar. On macOS the menus are the native menu bar;
//! every item is also reachable from the window, so other platforms lose nothing.

use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::*;

use super::{Sheet, Workspace, shortcuts};
use crate::session::{Command, Source};

actions!(
    flexdrum,
    [
        About,
        Preferences,
        ShowShortcuts,
        ToggleHelp,
        HideApp,
        HideOthers,
        ShowAll,
        Quit,
        Open,
        Save,
        SaveAs,
        SaveForFlexColor,
        ExportTiff,
        ExportToOutput,
        ExportMarked,
        OpenInApp,
        ExportLut,
        UpdateExport,
        RevealOutput,
        ChooseOutput,
        CloseDocument,
        Undo,
        Redo,
        CopySettings,
        PasteSettings,
        PasteSettingsSelectively,
        SyncSettings,
        SelectAllDocs,
        DeleteCrop,
        ClearCrops,
        DetectFrames,
        AddDetectedFrames,
        NudgeLeft,
        NudgeRight,
        NudgeUp,
        NudgeDown,
        NudgeLeftBig,
        NudgeRightBig,
        NudgeUpBig,
        NudgeDownBig,
        CycleAspect,
        SwapCropOrientation,
        UseSimulator,
        FindScanners,
        Disconnect,
        Preview,
        Scan,
        PreviewAndScan,
        Cancel,
        ToggleAutoDetect,
        ResolutionUp,
        ResolutionDown,
        NewHolder,
        ImportHolders,
        FilmPositive,
        FilmColorNeg,
        FilmBw,
        FilmBwPositive,
        FilmAuto,
        EngineClassic,
        EnginePrint,
        EngineFlat,
        AutoAdjust,
        RotateLeft,
        RotateRight,
        RotateAllLeft,
        RotateAllRight,
        FlipHorizontal,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        ZoomActual,
        ToggleCompare,
        ToggleHistogram,
        ToggleClipping,
        ToggleClipShadows,
        ToggleClipHighlights,
        ToggleFocusMap,
        ToggleFocusPeaking,
        ToggleCropLabels,
        ToggleGrid,
        ToggleLeftPanel,
        ToggleRightPanel,
        ToggleFilmstrip,
        NextDocument,
        PreviousDocument,
        Minimize,
        ZoomWindow,
        ToggleFullScreen,
    ]
);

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
        items: vec![MenuItem::action("Quit Flexdrum", Quit)],
        disabled: false,
    }]
}

/// An engine's menu item name ("FlexColor Conversion").
fn conversion(e: EngineKind) -> String {
    format!("{} Conversion", e.label())
}

fn item(name: &str, a: impl Action) -> MenuItem {
    MenuItem::action(name.to_string(), a)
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
    pub(super) fn refresh_menus(&self, cx: &App) {
        let s = &self.settings;
        let doc = self.selected.is_some();
        let preview = self.selected.is_some_and(|i| self.docs[i].is_preview());
        let connected = self.connected.is_some();
        let app = Menu {
            name: "Flexdrum".into(),
            items: vec![
                item("About Flexdrum", About),
                MenuItem::separator(),
                item("Settings...", Preferences),
                item("Keyboard Shortcuts", ShowShortcuts),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                item("Hide Flexdrum", HideApp),
                item("Hide Others", HideOthers),
                item("Show All", ShowAll),
                MenuItem::separator(),
                item("Quit Flexdrum", Quit),
            ],
            disabled: false,
        };
        let file = Menu {
            name: "File".into(),
            items: vec![
                item("Open...", Open),
                MenuItem::separator(),
                item("Save", Save).disabled(!doc),
                item("Save As 3F...", SaveAs).disabled(!doc),
                item("Save for FlexColor 4.8...", SaveForFlexColor).disabled(!doc),
                item("Export...", ExportTiff).disabled(!doc),
                item("Export to Output Folder", ExportToOutput).disabled(!doc),
                item("Export Marked...", ExportMarked).disabled(self.export_docs().is_empty()),
                item("Update Export", UpdateExport).disabled(!self.has_linked_export()),
                item("Export Look as LUT...", ExportLut).disabled(!doc),
                item("Open in App", OpenInApp).disabled(self.openable_file().is_none()),
                MenuItem::separator(),
                item("Choose Output Folder...", ChooseOutput),
                item("Show Output Folder", RevealOutput),
                MenuItem::separator(),
                item("Close", CloseDocument).disabled(self.marked.is_empty()),
            ],
            disabled: false,
        };
        let edit = Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", Undo, OsAction::Undo).disabled(!doc),
                MenuItem::os_action("Redo", Redo, OsAction::Redo).disabled(!doc),
                MenuItem::separator(),
                item("Copy Adjustments", CopySettings).disabled(!doc),
                item("Paste Adjustments", PasteSettings)
                    .disabled(self.clipboard.is_none() || self.marked.is_empty()),
                item("Paste Adjustments Selectively...", PasteSettingsSelectively)
                    .disabled(self.clipboard.is_none() || self.marked.is_empty()),
                item("Apply Adjustments to Selected", SyncSettings).disabled(self.marked.len() < 2),
                MenuItem::separator(),
                item("Select All Documents", SelectAllDocs).disabled(self.docs.is_empty()),
                item("Delete Crop", DeleteCrop).disabled(self.crop_sel.is_none()),
                item("Remove All Crops", ClearCrops).disabled(!preview),
                item("Detect Frames", DetectFrames).disabled(!preview),
                item("Add Detected Frames", AddDetectedFrames).disabled(!preview),
                item("Next Crop Aspect", CycleAspect),
                item("Swap Crop Orientation", SwapCropOrientation),
            ],
            disabled: false,
        };
        let scanner = Menu {
            name: "Scanner".into(),
            items: vec![
                item("Use Simulator", UseSimulator).disabled(connected),
                item("Find Scanners", FindScanners).disabled(connected),
                item("Disconnect", Disconnect).disabled(!connected),
                MenuItem::separator(),
                item("Preview", Preview).disabled(!self.can_scan()),
                item(&self.scan_label(), Scan).disabled(!self.can_scan()),
                item("Preview and Scan", PreviewAndScan).disabled(!self.can_scan()),
                item("Cancel", Cancel).disabled(!self.busy),
                MenuItem::separator(),
                item("Higher Resolution", ResolutionUp),
                item("Lower Resolution", ResolutionDown),
                MenuItem::separator(),
                item("Detect Holder Automatically", ToggleAutoDetect).checked(s.auto_detect_holder),
                MenuItem::separator(),
                item("New Holder from Selected Frame", NewHolder),
                item("Import FlexColor Holders...", ImportHolders),
            ],
            disabled: false,
        };
        let image = Menu {
            name: "Image".into(),
            items: vec![
                item("Positive", FilmPositive)
                    .checked(self.film == Film::Positive)
                    .disabled(!doc),
                item("Color Negative", FilmColorNeg)
                    .checked(self.film == Film::ColorNegative)
                    .disabled(!doc),
                item("B&W Negative", FilmBw)
                    .checked(self.film == Film::BwNegative)
                    .disabled(!doc),
                item("B&W Positive", FilmBwPositive)
                    .checked(self.film == Film::BwPositive)
                    .disabled(!doc),
                item("Film Type Auto", FilmAuto)
                    .checked(self.film_auto)
                    .disabled(!doc),
                MenuItem::separator(),
                item(&conversion(EngineKind::Classic), EngineClassic)
                    .checked(self.engine == EngineKind::Classic)
                    .disabled(!doc),
                item(&conversion(EngineKind::Print), EnginePrint)
                    .checked(self.engine == EngineKind::Print)
                    .disabled(!doc),
                item(&conversion(EngineKind::Flat), EngineFlat)
                    .checked(self.engine == EngineKind::Flat)
                    .disabled(!doc),
                MenuItem::separator(),
                item("Auto Adjust", AutoAdjust).disabled(!doc),
                MenuItem::separator(),
                item("Rotate Left", RotateLeft).disabled(!doc),
                item("Rotate Right", RotateRight).disabled(!doc),
                item("Rotate All Crops Left", RotateAllLeft).disabled(!doc),
                item("Rotate All Crops Right", RotateAllRight).disabled(!doc),
                item("Flip Horizontal", FlipHorizontal).disabled(!doc),
            ],
            disabled: false,
        };
        let view = Menu {
            name: "View".into(),
            items: vec![
                item("Zoom In", ZoomIn).disabled(!doc),
                item("Zoom Out", ZoomOut).disabled(!doc),
                item("Fit in Window", ZoomFit).disabled(!doc),
                item("Actual Pixels", ZoomActual).disabled(!doc),
                MenuItem::separator(),
                item("Before / After", ToggleCompare)
                    .checked(self.compare.is_some())
                    .disabled(!doc),
                item("Histogram", ToggleHistogram).checked(s.show_histogram),
                item("Clipped Shadows", ToggleClipShadows).checked(s.clip_shadows),
                item("Clipped Highlights", ToggleClipHighlights).checked(s.clip_highlights),
                item("Focus Map", ToggleFocusMap)
                    .checked(self.focus_ui.map)
                    .disabled(!doc),
                item("Focus Peaking in the Loupe", ToggleFocusPeaking)
                    .checked(self.focus_ui.peaking),
                item("Crop Details", ToggleCropLabels).checked(s.show_crop_labels),
                item("Grid", ToggleGrid).checked(s.show_grid).disabled(!doc),
                MenuItem::separator(),
                item("Holder List", ToggleLeftPanel).checked(self.holder_open),
                item("Adjustments Panel", ToggleRightPanel).checked(s.show_right),
                item("Filmstrip", ToggleFilmstrip).checked(s.show_filmstrip),
                MenuItem::separator(),
                item("Next Document", NextDocument).disabled(self.docs.is_empty()),
                item("Previous Document", PreviousDocument).disabled(self.docs.is_empty()),
            ],
            disabled: false,
        };
        let window = Menu {
            name: "Window".into(),
            items: vec![
                item("Minimize", Minimize),
                item("Zoom", ZoomWindow),
                MenuItem::separator(),
                item("Enter Full Screen", ToggleFullScreen),
            ],
            disabled: false,
        };
        let help = Menu {
            name: "Help".into(),
            items: vec![
                item("Flexdrum Help", ToggleHelp).checked(self.help.is_open()),
                item("Keyboard Shortcuts", ShowShortcuts),
            ],
            disabled: false,
        };
        cx.set_menus(vec![app, file, edit, scanner, image, view, window, help]);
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
        let d = on!(d, ExportTiff, |this, window, cx| this.export_selected(cx));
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
