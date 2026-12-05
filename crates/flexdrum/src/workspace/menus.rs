//! Actions, keyboard shortcuts and the menu bar. On macOS the menus are the native menu bar;
//! every item is also reachable from the window, so other platforms lose nothing.

use flexdrum_imaging::document::Flavor;
use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::*;

use super::{Sheet, Workspace};
use crate::session::{Command, Source};

actions!(
    flexdrum,
    [
        About,
        Preferences,
        ShowShortcuts,
        HideApp,
        HideOthers,
        ShowAll,
        Quit,
        Open,
        Save,
        SaveAs,
        SaveForFlexColor,
        ExportTiff,
        RevealOutput,
        ChooseOutput,
        CloseDocument,
        Undo,
        Redo,
        CopySettings,
        PasteSettings,
        SyncSettings,
        SelectAllDocs,
        DeleteCrop,
        ClearCrops,
        NudgeLeft,
        NudgeRight,
        NudgeUp,
        NudgeDown,
        NudgeLeftBig,
        NudgeRightBig,
        NudgeUpBig,
        NudgeDownBig,
        UseSimulator,
        FindScanners,
        Disconnect,
        Preview,
        Scan,
        Cancel,
        ToggleAutoDetect,
        NewHolder,
        ImportHolders,
        FilmPositive,
        FilmColorNeg,
        FilmBw,
        FilmBwPositive,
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
        ToggleCropLabels,
        ToggleLeftPanel,
        ToggleRightPanel,
        ToggleFilmstrip,
        Minimize,
        ZoomWindow,
        ToggleFullScreen,
    ]
);

/// The platform's command modifier: Cmd on macOS, Ctrl on Windows and Linux.
pub const MOD: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

/// Every shortcut, written with `cmd`; elsewhere `cmd` becomes Ctrl.
const SHORTCUTS: &[(&str, &str)] = &[
    ("cmd-,", "Preferences"),
    ("cmd-/", "ShowShortcuts"),
    ("cmd-o", "Open"),
    ("cmd-s", "Save"),
    ("shift-cmd-s", "SaveAs"),
    ("cmd-e", "ExportTiff"),
    ("cmd-w", "CloseDocument"),
    ("cmd-z", "Undo"),
    ("shift-cmd-z", "Redo"),
    ("shift-cmd-c", "CopySettings"),
    ("shift-cmd-v", "PasteSettings"),
    ("cmd-a", "SelectAllDocs"),
    ("backspace", "DeleteCrop"),
    ("delete", "DeleteCrop"),
    ("left", "NudgeLeft"),
    ("right", "NudgeRight"),
    ("up", "NudgeUp"),
    ("down", "NudgeDown"),
    ("shift-left", "NudgeLeftBig"),
    ("shift-right", "NudgeRightBig"),
    ("shift-up", "NudgeUpBig"),
    ("shift-down", "NudgeDownBig"),
    ("cmd-p", "Preview"),
    ("cmd-r", "Scan"),
    ("escape", "Cancel"),
    ("alt-cmd-d", "ToggleAutoDetect"),
    ("cmd-1", "FilmPositive"),
    ("cmd-2", "FilmColorNeg"),
    ("cmd-3", "FilmBw"),
    ("cmd-4", "FilmBwPositive"),
    ("alt-cmd-1", "EngineClassic"),
    ("alt-cmd-2", "EnginePrint"),
    ("alt-cmd-3", "EngineFlat"),
    ("cmd-l", "AutoAdjust"),
    ("cmd-[", "RotateLeft"),
    ("cmd-]", "RotateRight"),
    ("alt-cmd-[", "RotateAllLeft"),
    ("alt-cmd-]", "RotateAllRight"),
    ("shift-cmd-h", "FlipHorizontal"),
    ("cmd-=", "ZoomIn"),
    ("cmd-+", "ZoomIn"),
    ("cmd--", "ZoomOut"),
    ("cmd-0", "ZoomFit"),
    ("alt-cmd-0", "ZoomActual"),
    ("\\", "ToggleCompare"),
    ("alt-cmd-h", "ToggleHistogram"),
    ("j", "ToggleClipping"),
    ("alt-cmd-l", "ToggleLeftPanel"),
    ("alt-cmd-i", "ToggleRightPanel"),
    ("alt-cmd-f", "ToggleFilmstrip"),
    ("cmd-m", "Minimize"),
];

/// The binding of `keys` to the action called `name`, in the window's key context.
fn binding(keys: &'static str, name: &str) -> KeyBinding {
    // Plain keys (J, \\, arrows, Delete) must not fire while a text field has focus.
    let context = if keys.contains("cmd") || keys.contains("ctrl") {
        "Workspace"
    } else {
        "Workspace && !Input"
    };
    macro_rules! table {
        ($($a:ident),*) => {
            match name {
                $(stringify!($a) => KeyBinding::new(keys, $a, Some(context)),)*
                _ => unreachable!("no action {name}"),
            }
        };
    }
    table!(
        Preferences,
        ShowShortcuts,
        Open,
        Save,
        SaveAs,
        ExportTiff,
        CloseDocument,
        Undo,
        Redo,
        CopySettings,
        PasteSettings,
        SelectAllDocs,
        DeleteCrop,
        NudgeLeft,
        NudgeRight,
        NudgeUp,
        NudgeDown,
        NudgeLeftBig,
        NudgeRightBig,
        NudgeUpBig,
        NudgeDownBig,
        Preview,
        Scan,
        Cancel,
        ToggleAutoDetect,
        FilmPositive,
        FilmColorNeg,
        FilmBw,
        FilmBwPositive,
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
        ToggleLeftPanel,
        ToggleRightPanel,
        ToggleFilmstrip,
        Minimize
    )
}

/// A shortcut in this platform's spelling (bindings are parsed from `'static` strings).
fn platform_keys(keys: &str) -> &'static str {
    if cfg!(target_os = "macos") {
        Box::leak(keys.to_string().into_boxed_str())
    } else {
        Box::leak(keys.replace("cmd", "ctrl").into_boxed_str())
    }
}

/// The shortcut for an action, as shown in the shortcuts sheet (macOS symbols on a Mac).
pub(super) fn shortcut_list() -> Vec<(String, &'static str)> {
    SHORTCUTS
        .iter()
        .filter(|(_, a)| !a.starts_with("Nudge") || *a == "NudgeLeft")
        .map(|(k, a)| {
            let shown = if cfg!(target_os = "macos") {
                k.replace("shift-", "\u{21E7}")
                    .replace("alt-", "\u{2325}")
                    .replace("cmd-", "\u{2318}")
            } else {
                k.replace("cmd-", "Ctrl+")
                    .replace("shift-", "Shift+")
                    .replace("alt-", "Alt+")
            };
            let shown = if *a == "NudgeLeft" {
                "Arrows (Shift: x10)".to_string()
            } else {
                shown
                    .to_uppercase()
                    .replace("BACKSPACE", "Backspace")
                    .replace("DELETE", "Delete")
                    .replace("ESCAPE", "Esc")
            };
            (shown, *a)
        })
        .collect()
}

pub fn bind_keys(cx: &mut App) {
    let mut bindings: Vec<KeyBinding> = SHORTCUTS
        .iter()
        .map(|(k, a)| binding(platform_keys(k), a))
        .collect();
    bindings.push(KeyBinding::new(platform_keys("cmd-q"), Quit, None));
    if cfg!(target_os = "macos") {
        bindings.push(KeyBinding::new("cmd-h", HideApp, None));
        bindings.push(KeyBinding::new("alt-cmd-h", HideOthers, None));
        bindings.push(KeyBinding::new(
            "ctrl-cmd-f",
            ToggleFullScreen,
            Some("Workspace"),
        ));
    } else {
        bindings.push(KeyBinding::new("f11", ToggleFullScreen, Some("Workspace")));
    }
    cx.bind_keys(bindings);
    cx.on_action(|_: &Quit, cx| cx.quit());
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
        let pos = self.film.is_positive();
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
                item("Export TIFF...", ExportTiff).disabled(!doc),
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
                item("Apply Adjustments to Selected", SyncSettings).disabled(self.marked.len() < 2),
                MenuItem::separator(),
                item("Select All Documents", SelectAllDocs).disabled(self.docs.is_empty()),
                item("Delete Crop", DeleteCrop).disabled(self.crop_sel.is_none()),
                item("Remove All Crops", ClearCrops).disabled(!preview),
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
                item("Cancel", Cancel).disabled(!self.busy),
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
                MenuItem::separator(),
                item("FlexColor Conversion", EngineClassic)
                    .checked(self.engine == EngineKind::Classic)
                    .disabled(!doc),
                item("Print Conversion", EnginePrint)
                    .checked(self.engine == EngineKind::Print)
                    .disabled(!doc || pos),
                item("Flat Conversion", EngineFlat)
                    .checked(self.engine == EngineKind::Flat)
                    .disabled(!doc || pos),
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
                item("Crop Details", ToggleCropLabels).checked(s.show_crop_labels),
                MenuItem::separator(),
                item("Frames Panel", ToggleLeftPanel).checked(s.show_left),
                item("Adjustments Panel", ToggleRightPanel).checked(s.show_right),
                item("Filmstrip", ToggleFilmstrip).checked(s.show_filmstrip),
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
            items: vec![item("Keyboard Shortcuts", ShowShortcuts)],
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
        let d = on!(d, Open, |this, window, cx| this.open_files(cx));
        let d = on!(d, Save, |this, window, cx| this.save(cx));
        let d = on!(d, SaveAs, |this, window, cx| this
            .save_selected(Flavor::Flexdrum, cx));
        let d = on!(d, SaveForFlexColor, |this, window, cx| this
            .save_selected(Flavor::FlexColor, cx));
        let d = on!(d, ExportTiff, |this, window, cx| this.export_selected(cx));
        let d = on!(d, RevealOutput, |this, window, cx| this.reveal_output(cx));
        let d = on!(d, ChooseOutput, |this, window, cx| this
            .choose_output_dir(cx));
        let d = on!(d, CloseDocument, |this, window, cx| this.close_marked(cx));
        let d = on!(d, Undo, |this, window, cx| this.undo(cx));
        let d = on!(d, Redo, |this, window, cx| this.redo(cx));
        let d = on!(d, CopySettings, |this, window, cx| this.copy_settings(cx));
        let d = on!(d, PasteSettings, |this, window, cx| this.paste_settings(cx));
        let d = on!(d, SyncSettings, |this, window, cx| this.sync_marked(cx));
        let d = on!(d, SelectAllDocs, |this, window, cx| this
            .select_all_docs(cx));
        let d = on!(d, DeleteCrop, |this, window, cx| this.delete_crop(cx));
        let d = on!(d, ClearCrops, |this, window, cx| this.clear_crops(cx));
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
        let d = on!(d, Cancel, |this, window, cx| this.cancel(cx));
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
        let d = on!(d, EngineClassic, |this, window, cx| this
            .set_engine(EngineKind::Classic, cx));
        let d = on!(d, EnginePrint, |this, window, cx| this
            .set_engine(EngineKind::Print, cx));
        let d = on!(d, EngineFlat, |this, window, cx| this
            .set_engine(EngineKind::Flat, cx));
        let d = on!(d, AutoAdjust, |this, window, cx| this.refit(cx));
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
        let d = on!(d, ToggleCompare, |this, window, cx| this.toggle_compare(cx));
        let d = on!(d, ToggleHistogram, |this, window, cx| {
            this.settings.show_histogram = !this.settings.show_histogram;
            this.save_settings(cx)
        });
        let d = on!(d, ToggleClipping, |this, window, cx| {
            this.toggle_clipping(None, cx)
        });
        let d = on!(d, ToggleClipShadows, |this, window, cx| this
            .toggle_clipping(Some(false), cx));
        let d = on!(d, ToggleClipHighlights, |this, window, cx| this
            .toggle_clipping(Some(true), cx));
        let d = on!(d, ToggleCropLabels, |this, window, cx| {
            this.settings.show_crop_labels = !this.settings.show_crop_labels;
            this.save_settings(cx)
        });
        let d = on!(d, ToggleLeftPanel, |this, window, cx| {
            this.settings.show_left = !this.settings.show_left;
            this.save_settings(cx)
        });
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
