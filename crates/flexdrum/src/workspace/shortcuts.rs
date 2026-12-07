//! Keyboard shortcuts the user can change: the shipped bindings, the user's changes to them
//! (kept in settings.json as a diff against the defaults, so new defaults in later versions still
//! arrive), conflicts, how keys are shown, and the GPUI keymap built from them.
//!
//! Keys are stored in GPUI's platform-neutral spelling with `secondary-` for Cmd on macOS and
//! Ctrl elsewhere, so an exported set works on both.

use std::rc::Rc;

use gpui_kit::*;

/// Version of the overrides format, written into settings and exported files.
pub const KEYMAP_VERSION: u32 = 1;

/// One key combination bound to one action (an action name from `menus.rs`, without the
/// `flexdrum::` namespace).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bind {
    pub keys: String,
    pub action: String,
}

impl Bind {
    fn new(keys: &str, action: &str) -> Bind {
        Bind {
            keys: normalize(keys).unwrap_or_else(|| keys.to_string()),
            action: action.to_string(),
        }
    }
}

/// The user's changes to the shipped shortcuts.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Overrides {
    pub version: u32,
    /// Bindings the shipped set does not have.
    pub added: Vec<Bind>,
    /// Shipped bindings the user took away.
    pub removed: Vec<Bind>,
}

impl Default for Overrides {
    fn default() -> Self {
        Overrides {
            version: KEYMAP_VERSION,
            added: Vec::new(),
            removed: Vec::new(),
        }
    }
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

/// Every action that can have a shortcut: (menu, action, label), in menu order.
pub const ACTIONS: &[(&str, &str, &str)] = &[
    ("Flexdrum", "About", "About Flexdrum"),
    ("Flexdrum", "Preferences", "Settings"),
    ("Flexdrum", "ToggleHelp", "Flexdrum Help"),
    ("Flexdrum", "ShowShortcuts", "Keyboard Shortcuts"),
    ("Flexdrum", "HideApp", "Hide Flexdrum"),
    ("Flexdrum", "HideOthers", "Hide Others"),
    ("Flexdrum", "ShowAll", "Show All"),
    ("Flexdrum", "Quit", "Quit Flexdrum"),
    ("File", "Open", "Open"),
    ("File", "Save", "Save"),
    ("File", "SaveAs", "Save As 3F"),
    ("File", "SaveForFlexColor", "Save for FlexColor 4.8"),
    ("File", "ExportTiff", "Export"),
    ("File", "ExportToOutput", "Export to Output Folder"),
    ("File", "ExportMarked", "Export Marked"),
    ("File", "OpenInApp", "Open in App"),
    ("File", "UpdateExport", "Update Export"),
    ("File", "ExportLut", "Export Look as LUT"),
    ("File", "ChooseOutput", "Choose Output Folder"),
    ("File", "RevealOutput", "Show Output Folder"),
    ("File", "CloseDocument", "Close"),
    ("Edit", "Undo", "Undo"),
    ("Edit", "Redo", "Redo"),
    ("Edit", "CopySettings", "Copy Adjustments"),
    ("Edit", "PasteSettings", "Paste Adjustments"),
    (
        "Edit",
        "PasteSettingsSelectively",
        "Paste Adjustments Selectively",
    ),
    ("Edit", "SyncSettings", "Apply Adjustments to Selected"),
    ("Edit", "SelectAllDocs", "Select All Documents"),
    ("Edit", "DeleteCrop", "Delete Crop"),
    ("Edit", "ClearCrops", "Remove All Crops"),
    ("Edit", "DetectFrames", "Detect Frames"),
    ("Edit", "AddDetectedFrames", "Add Detected Frames"),
    ("Edit", "NudgeLeft", "Move Crop Left"),
    ("Edit", "NudgeRight", "Move Crop Right"),
    ("Edit", "NudgeUp", "Move Crop Up"),
    ("Edit", "NudgeDown", "Move Crop Down"),
    ("Edit", "NudgeLeftBig", "Move Crop Left x10"),
    ("Edit", "NudgeRightBig", "Move Crop Right x10"),
    ("Edit", "NudgeUpBig", "Move Crop Up x10"),
    ("Edit", "NudgeDownBig", "Move Crop Down x10"),
    ("Edit", "CycleAspect", "Next Crop Aspect"),
    ("Edit", "SwapCropOrientation", "Swap Crop Orientation"),
    ("Scanner", "UseSimulator", "Use Simulator"),
    ("Scanner", "FindScanners", "Find Scanners"),
    ("Scanner", "Disconnect", "Disconnect"),
    ("Scanner", "Preview", "Preview"),
    ("Scanner", "Scan", "Scan"),
    ("Scanner", "PreviewAndScan", "Preview and Scan"),
    ("Scanner", "Cancel", "Cancel"),
    ("Scanner", "ToggleAutoDetect", "Detect Holder Automatically"),
    ("Scanner", "ResolutionUp", "Higher Resolution"),
    ("Scanner", "ResolutionDown", "Lower Resolution"),
    ("Scanner", "NewHolder", "New Holder from Selected Frame"),
    ("Scanner", "ImportHolders", "Import FlexColor Holders"),
    ("Image", "FilmPositive", "Positive"),
    ("Image", "FilmColorNeg", "Color Negative"),
    ("Image", "FilmBw", "B&W Negative"),
    ("Image", "FilmBwPositive", "B&W Positive"),
    ("Image", "FilmAuto", "Film Type Auto"),
    ("Image", "EngineClassic", "FlexColor Conversion"),
    ("Image", "EnginePrint", "Print Conversion"),
    ("Image", "EngineFlat", "Flat Conversion"),
    ("Image", "AutoAdjust", "Auto Adjust"),
    ("Image", "RotateLeft", "Rotate Left"),
    ("Image", "RotateRight", "Rotate Right"),
    ("Image", "RotateAllLeft", "Rotate All Crops Left"),
    ("Image", "RotateAllRight", "Rotate All Crops Right"),
    ("Image", "FlipHorizontal", "Flip Horizontal"),
    ("View", "ZoomIn", "Zoom In"),
    ("View", "ZoomOut", "Zoom Out"),
    ("View", "ZoomFit", "Fit in Window"),
    ("View", "ZoomActual", "Actual Pixels"),
    ("View", "ToggleCompare", "Before / After"),
    ("View", "ToggleHistogram", "Histogram"),
    ("View", "ToggleClipping", "Clipping Overlays"),
    ("View", "ToggleClipShadows", "Clipped Shadows"),
    ("View", "ToggleClipHighlights", "Clipped Highlights"),
    ("View", "ToggleFocusMap", "Focus Map"),
    ("View", "ToggleFocusPeaking", "Focus Peaking in the Loupe"),
    ("View", "ToggleCropLabels", "Crop Details"),
    ("View", "ToggleGrid", "Grid"),
    ("View", "ToggleLeftPanel", "Frames Panel"),
    ("View", "ToggleRightPanel", "Adjustments Panel"),
    ("View", "ToggleFilmstrip", "Filmstrip"),
    ("View", "NextDocument", "Next Document"),
    ("View", "PreviousDocument", "Previous Document"),
    ("Window", "Minimize", "Minimize"),
    ("Window", "ZoomWindow", "Zoom"),
    ("Window", "ToggleFullScreen", "Enter Full Screen"),
];

/// Menus in the order the editor lists them.
pub const GROUPS: &[&str] = &[
    "Flexdrum", "File", "Edit", "Scanner", "Image", "View", "Window",
];

/// Actions that work everywhere in the app, not only in the window's key context.
const GLOBAL: &[&str] = &["Quit", "HideApp", "HideOthers", "ShowAll"];

/// The shipped shortcuts on every platform.
const DEFAULTS: &[(&str, &str)] = &[
    ("secondary-,", "Preferences"),
    ("secondary-/", "ShowShortcuts"),
    ("f1", "ToggleHelp"),
    ("secondary-q", "Quit"),
    ("secondary-o", "Open"),
    ("secondary-s", "Save"),
    ("shift-secondary-s", "SaveAs"),
    ("secondary-e", "ExportTiff"),
    ("alt-secondary-e", "ExportToOutput"),
    ("shift-secondary-e", "ExportMarked"),
    ("secondary-w", "CloseDocument"),
    ("secondary-z", "Undo"),
    ("shift-secondary-z", "Redo"),
    ("shift-secondary-c", "CopySettings"),
    ("shift-secondary-v", "PasteSettings"),
    ("alt-shift-secondary-v", "PasteSettingsSelectively"),
    ("secondary-a", "SelectAllDocs"),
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
    ("a", "CycleAspect"),
    ("x", "SwapCropOrientation"),
    ("shift-secondary-d", "DetectFrames"),
    ("secondary-p", "Preview"),
    ("secondary-r", "Scan"),
    ("shift-secondary-r", "PreviewAndScan"),
    ("escape", "Cancel"),
    ("alt-secondary-d", "ToggleAutoDetect"),
    ("alt-secondary-up", "ResolutionUp"),
    ("alt-secondary-down", "ResolutionDown"),
    ("secondary-1", "FilmPositive"),
    ("secondary-2", "FilmColorNeg"),
    ("secondary-3", "FilmBw"),
    ("secondary-4", "FilmBwPositive"),
    ("secondary-5", "FilmAuto"),
    ("alt-secondary-1", "EngineClassic"),
    ("alt-secondary-2", "EnginePrint"),
    ("alt-secondary-3", "EngineFlat"),
    ("secondary-l", "AutoAdjust"),
    ("secondary-[", "RotateLeft"),
    ("secondary-]", "RotateRight"),
    ("alt-secondary-[", "RotateAllLeft"),
    ("alt-secondary-]", "RotateAllRight"),
    ("shift-secondary-h", "FlipHorizontal"),
    ("secondary-=", "ZoomIn"),
    ("secondary-+", "ZoomIn"),
    ("secondary--", "ZoomOut"),
    ("secondary-0", "ZoomFit"),
    ("alt-secondary-0", "ZoomActual"),
    ("\\", "ToggleCompare"),
    ("alt-secondary-h", "ToggleHistogram"),
    ("secondary-'", "ToggleGrid"),
    ("j", "ToggleClipping"),
    ("f", "ToggleFocusMap"),
    ("alt-secondary-l", "ToggleLeftPanel"),
    ("alt-secondary-i", "ToggleRightPanel"),
    ("alt-secondary-f", "ToggleFilmstrip"),
    ("secondary-right", "NextDocument"),
    ("secondary-left", "PreviousDocument"),
    ("secondary-m", "Minimize"),
];

/// Shipped bindings that later versions replaced: (old keys, action, current keys). A saved
/// change that took the old binding away also takes the replacement away, so a user who moved or
/// cleared the action does not get the new default next to their own.
const RENAMED: &[(&str, &str, &str)] = &[("alt-secondary-h", "HideOthers", "ctrl-alt-secondary-h")];

/// Whether the user took the shipped binding `d` away, directly or as its earlier spelling.
fn is_removed(o: &Overrides, d: &Bind) -> bool {
    o.removed.contains(d)
        || RENAMED.iter().any(|(old, action, new)| {
            *action == d.action
                && normalize(new).as_deref() == Some(d.keys.as_str())
                && o.removed
                    .iter()
                    .any(|b| b.action == d.action && normalize(old).as_deref() == Some(&b.keys))
        })
}

/// The shipped shortcuts for this platform.
pub fn defaults() -> Vec<Bind> {
    let mut out: Vec<Bind> = DEFAULTS.iter().map(|(k, a)| Bind::new(k, a)).collect();
    if cfg!(target_os = "macos") {
        out.push(Bind::new("secondary-h", "HideApp"));
        out.push(Bind::new("ctrl-alt-secondary-h", "HideOthers"));
        out.push(Bind::new("ctrl-secondary-f", "ToggleFullScreen"));
    } else {
        out.push(Bind::new("f11", "ToggleFullScreen"));
    }
    out
}

pub fn is_action(name: &str) -> bool {
    ACTIONS.iter().any(|(_, a, _)| *a == name)
}

/// The action's label, or its name when it is not in [`ACTIONS`].
pub fn label(action: &str) -> &str {
    ACTIONS
        .iter()
        .find(|(_, a, _)| *a == action)
        .map_or(action, |(_, _, l)| l)
}

/// The defaults with the user's changes applied. Unknown actions and unreadable keys are skipped.
/// An added binding takes the place of a removed default of the same action, so a replaced
/// shortcut keeps its position (the menu shows an action's first binding).
pub fn effective(o: &Overrides) -> Vec<Bind> {
    let mut added: Vec<Option<Bind>> = o
        .added
        .iter()
        .filter(|b| is_action(&b.action))
        .filter_map(|b| {
            Some(Bind {
                keys: normalize(&b.keys)?,
                action: b.action.clone(),
            })
        })
        .map(Some)
        .collect();
    let mut out: Vec<Bind> = Vec::new();
    for d in defaults() {
        if !is_removed(o, &d) {
            out.push(d);
        } else if let Some(b) = added
            .iter_mut()
            .find(|a| a.as_ref().is_some_and(|a| a.action == d.action))
            .and_then(Option::take)
            .filter(|b| !out.contains(b))
        {
            out.push(b);
        }
    }
    for b in added.into_iter().flatten() {
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// The overrides that turn the defaults into `binds`.
pub fn diff(binds: &[Bind]) -> Overrides {
    let defaults = defaults();
    Overrides {
        version: KEYMAP_VERSION,
        added: binds
            .iter()
            .filter(|b| !defaults.contains(b))
            .cloned()
            .collect(),
        removed: defaults
            .iter()
            .filter(|b| !binds.contains(b))
            .cloned()
            .collect(),
    }
}

/// The keys bound to `action`, in binding order (the menu shows the first).
pub fn keys_for<'a>(binds: &'a [Bind], action: &str) -> Vec<&'a str> {
    binds
        .iter()
        .filter(|b| b.action == action)
        .map(|b| b.keys.as_str())
        .collect()
}

/// Other actions bound to `keys`.
pub fn conflicts<'a>(binds: &'a [Bind], keys: &str, action: &str) -> Vec<&'a str> {
    let mut out: Vec<&str> = binds
        .iter()
        .filter(|b| b.keys == keys && b.action != action)
        .map(|b| b.action.as_str())
        .collect();
    out.dedup();
    out
}

/// Binds `keys` to `action`, in place of `replacing` when given, and takes `keys` away from
/// every other action.
pub fn assign(binds: &mut Vec<Bind>, action: &str, replacing: Option<&str>, keys: &str) {
    binds.retain(|b| b.keys != keys || b.action == action);
    if binds.iter().any(|b| b.keys == keys && b.action == action) {
        // Already bound: only drop the one it replaces.
        if let Some(old) = replacing.filter(|o| *o != keys) {
            binds.retain(|b| !(b.keys == old && b.action == action));
        }
        return;
    }
    let new = Bind {
        keys: keys.to_string(),
        action: action.to_string(),
    };
    match replacing.and_then(|old| {
        binds
            .iter()
            .position(|b| b.keys == old && b.action == action)
    }) {
        Some(i) => binds[i] = new,
        None => binds.push(new),
    }
}

/// Takes `keys` away from `action`.
pub fn unassign(binds: &mut Vec<Bind>, action: &str, keys: &str) {
    binds.retain(|b| !(b.keys == keys && b.action == action));
}

/// Overrides with every change to `action` undone.
pub fn reset_action(o: &Overrides, action: &str) -> Overrides {
    Overrides {
        version: KEYMAP_VERSION,
        added: o
            .added
            .iter()
            .filter(|b| b.action != action)
            .cloned()
            .collect(),
        removed: o
            .removed
            .iter()
            .filter(|b| b.action != action)
            .cloned()
            .collect(),
    }
}

/// Whether the user changed `action`'s shortcuts.
pub fn is_changed(o: &Overrides, action: &str) -> bool {
    o.added.iter().chain(&o.removed).any(|b| b.action == action)
}

/// How many actions the user changed.
pub fn changed_actions(o: &Overrides) -> usize {
    let mut names: Vec<&str> = o
        .added
        .iter()
        .chain(&o.removed)
        .map(|b| b.action.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    names.len()
}

/// An exported shortcut set, ready to write to a file.
pub fn export(o: &Overrides) -> String {
    serde_json::to_string_pretty(o).unwrap_or_default()
}

/// Reads an exported set. Bindings for actions this version does not have, or with keys it
/// cannot read, are left out; their actions are returned so the user can be told.
pub fn import(json: &str) -> Result<(Overrides, Vec<String>), String> {
    let o: Overrides = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut skipped = Vec::new();
    let mut keep = |binds: Vec<Bind>| -> Vec<Bind> {
        binds
            .into_iter()
            .filter_map(|b| match normalize(&b.keys) {
                Some(keys) if is_action(&b.action) => Some(Bind {
                    keys,
                    action: b.action,
                }),
                _ => {
                    if !skipped.contains(&b.action) {
                        skipped.push(b.action);
                    }
                    None
                }
            })
            .collect()
    };
    let added = keep(o.added);
    let removed = keep(o.removed);
    Ok((
        Overrides {
            version: KEYMAP_VERSION,
            added,
            removed,
        },
        skipped,
    ))
}

const MODIFIER_KEYS: &[&str] = &["shift", "control", "alt", "platform", "function"];

/// Splits `keys` into its modifier words and its key.
fn split(keys: &str) -> Option<(Vec<&str>, &str)> {
    let keys = keys.trim();
    if keys.is_empty() || keys.contains(char::is_whitespace) {
        return None;
    }
    // A trailing "-" is the minus key: "secondary--", or "-" alone.
    let (mods, key) = if keys == "-" {
        ("", "-")
    } else if let Some(m) = keys.strip_suffix("--") {
        (m, "-")
    } else {
        match keys.rsplit_once('-') {
            Some((m, k)) => (m, k),
            None => ("", keys),
        }
    };
    if key.is_empty() {
        return None;
    }
    let mods = if mods.is_empty() {
        Vec::new()
    } else {
        mods.split('-').collect()
    };
    Some((mods, key))
}

/// Keys in one canonical spelling: modifiers in the order ctrl, alt, shift, super, secondary, fn;
/// Cmd on macOS and Ctrl elsewhere become `secondary`. None when the keys cannot be read.
pub fn normalize(keys: &str) -> Option<String> {
    let mac = cfg!(target_os = "macos");
    let (mods, key) = split(keys)?;
    let (mut ctrl, mut alt, mut shift, mut sup, mut sec, mut func) =
        (false, false, false, false, false, false);
    for m in mods {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" if mac => ctrl = true,
            "ctrl" | "control" => sec = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "cmd" | "super" | "win" | "platform" if mac => sec = true,
            "cmd" | "super" | "win" | "platform" => sup = true,
            "secondary" => sec = true,
            "fn" => func = true,
            _ => return None,
        }
    }
    let mut key = key.to_string();
    if key.len() == 1 && key.as_bytes()[0].is_ascii_uppercase() {
        shift = true;
    }
    key.make_ascii_lowercase();
    if MODIFIER_KEYS.contains(&key.as_str()) {
        return None;
    }
    let mut out = String::new();
    for (on, word) in [
        (ctrl, "ctrl-"),
        (alt, "alt-"),
        (shift, "shift-"),
        (sup, "super-"),
        (sec, "secondary-"),
        (func, "fn-"),
    ] {
        if on {
            out.push_str(word);
        }
    }
    out.push_str(&key);
    Some(out)
}

/// The canonical keys of a pressed keystroke; None for a modifier on its own.
pub fn from_keystroke(k: &Keystroke) -> Option<String> {
    let m = k.modifiers;
    let mut s = String::new();
    for (on, word) in [
        (m.control, "ctrl-"),
        (m.alt, "alt-"),
        (m.shift, "shift-"),
        (m.platform, "cmd-"),
        (m.function, "fn-"),
    ] {
        if on {
            s.push_str(word);
        }
    }
    s.push_str(&k.key);
    normalize(&s)
}

/// Keys that work without a command modifier also type text, so they are off while a field has
/// focus.
pub fn is_plain(keys: &str) -> bool {
    let Some((mods, key)) = split(keys) else {
        return false;
    };
    let function_key =
        key.len() > 1 && key.starts_with('f') && key[1..].chars().all(|c| c.is_ascii_digit());
    !function_key
        && !mods
            .iter()
            .any(|m| matches!(*m, "ctrl" | "secondary" | "super" | "cmd"))
}

/// The key context a binding of `keys` to `action` is active in.
pub fn context(action: &str, keys: &str) -> Option<&'static str> {
    if GLOBAL.contains(&action) {
        None
    } else if is_plain(keys) {
        Some("Workspace && !Input")
    } else {
        Some("Workspace")
    }
}

/// Why `keys` may never reach the app, when the system keeps it for itself.
pub fn reserved(keys: &str) -> Option<&'static str> {
    let mac = cfg!(target_os = "macos");
    if mac {
        match keys {
            "secondary-tab" | "shift-secondary-tab" => Some("macOS switches apps with it"),
            "secondary-space" | "ctrl-space" | "alt-secondary-space" => {
                Some("macOS uses it for Spotlight or input sources")
            }
            "shift-secondary-3" | "shift-secondary-4" | "shift-secondary-5" => {
                Some("macOS takes screenshots with it")
            }
            "alt-secondary-escape" => Some("macOS opens Force Quit with it"),
            "ctrl-secondary-q" => Some("macOS locks the screen with it"),
            "secondary-`" | "shift-secondary-`" => Some("macOS cycles windows with it"),
            _ => None,
        }
    } else {
        match keys {
            "alt-f4" => Some("the system closes windows with it"),
            "alt-tab" | "shift-alt-tab" => Some("the system switches windows with it"),
            "alt-secondary-delete" => Some("the system keeps it"),
            _ if keys.contains("super-") => Some("the system keeps Windows key combinations"),
            _ => None,
        }
    }
}

/// Keys as shown to people: macOS symbols on a Mac, "Ctrl+Shift+S" elsewhere.
pub fn display(keys: &str) -> String {
    let Some((mods, key)) = split(keys) else {
        return keys.to_string();
    };
    let mac = cfg!(target_os = "macos");
    let key = match key {
        "left" if mac => "\u{2190}".to_string(),
        "right" if mac => "\u{2192}".to_string(),
        "up" if mac => "\u{2191}".to_string(),
        "down" if mac => "\u{2193}".to_string(),
        "backspace" if mac => "\u{232B}".to_string(),
        "delete" if mac => "\u{2326}".to_string(),
        "enter" if mac => "\u{21A9}".to_string(),
        "tab" if mac => "\u{21E5}".to_string(),
        "escape" => "Esc".to_string(),
        "space" => "Space".to_string(),
        "pageup" => "Page Up".to_string(),
        "pagedown" => "Page Down".to_string(),
        k if k.len() == 1 => k.to_uppercase(),
        k => {
            let mut c = k.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default()
        }
    };
    let has = |m: &str| mods.contains(&m);
    if mac {
        let mut s = String::new();
        for (m, sym) in [
            ("ctrl", "\u{2303}"),
            ("alt", "\u{2325}"),
            ("shift", "\u{21E7}"),
            ("secondary", "\u{2318}"),
            ("fn", "fn "),
        ] {
            if has(m) {
                s.push_str(sym);
            }
        }
        s + &key
    } else {
        let mut parts: Vec<&str> = Vec::new();
        for (m, name) in [
            ("secondary", "Ctrl"),
            ("alt", "Alt"),
            ("shift", "Shift"),
            ("super", "Win"),
            ("fn", "Fn"),
        ] {
            if has(m) {
                parts.push(name);
            }
        }
        let mut s = parts.join("+");
        if !s.is_empty() {
            s.push('+');
        }
        s + &key
    }
}

/// The GPUI binding for `b`; None when the action or keys do not parse.
fn key_binding(b: &Bind, cx: &App) -> Option<KeyBinding> {
    let action = cx
        .build_action(&format!("flexdrum::{}", b.action), None)
        .ok()?;
    let predicate = match context(&b.action, &b.keys) {
        Some(c) => Some(Rc::new(KeyBindingContextPredicate::parse(c).ok()?)),
        None => None,
    };
    KeyBinding::load(&b.keys, action, predicate, false, None, cx).ok()
}

/// Replaces the app's shortcuts with `binds`, keeping the bindings the UI components bring.
/// Native menus pick the new keys up the next time they are built.
pub fn install(binds: &[Bind], cx: &mut App) {
    let keep: Vec<KeyBinding> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|b| !b.action().name().starts_with("flexdrum::"))
        .cloned()
        .collect();
    let ours: Vec<KeyBinding> = binds
        .iter()
        .filter_map(|b| {
            let kb = key_binding(b, cx);
            if kb.is_none() {
                log::warn!("cannot bind {} to {}", b.keys, b.action);
            }
            kb
        })
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(keep.into_iter().chain(ours));
    cx.set_global(Hints(binds.to_vec()));
}

/// The effective binds as of the last [`install`], for tooltips to read while rendering.
struct Hints(Vec<Bind>);

impl Global for Hints {}

/// The command modifier as named in gesture hints such as "Cmd + scroll".
pub const MOD_NAME: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};

/// The first shortcut bound to `action` in `binds`, as shown to people.
fn hint_in(binds: &[Bind], action: &str) -> Option<String> {
    keys_for(binds, action).first().map(|k| display(k))
}

/// `label` followed by the action's shortcut in parentheses, or alone when it has none.
fn label_in(binds: &[Bind], label: &str, action: &str) -> String {
    match hint_in(binds, action) {
        Some(h) => format!("{label} ({h})"),
        None => label.to_string(),
    }
}

/// The action's current shortcut as shown to people, or its menu name when it has none, so
/// sentences such as "Undo brings it back" still read.
pub fn shortcut_hint(action: &str, cx: &App) -> String {
    cx.try_global::<Hints>()
        .and_then(|h| hint_in(&h.0, action))
        .unwrap_or_else(|| {
            ACTIONS
                .iter()
                .find(|(_, a, _)| *a == action)
                .map_or(action, |(_, _, label)| label)
                .to_string()
        })
}

/// A tooltip: `label` plus the action's current shortcut, e.g. "Save 3F (\u{2318}S)".
pub fn with_hint(label: &str, action: &str, cx: &App) -> String {
    match cx.try_global::<Hints>() {
        Some(h) => label_in(&h.0, label, action),
        None => label.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ACTIONS, Bind, GROUPS, KEYMAP_VERSION, Overrides, assign, changed_actions, conflicts,
        context, defaults, diff, display, effective, export, import, is_action, is_changed,
        keys_for, label_in, normalize, reserved, reset_action, unassign,
    };

    fn bind(keys: &str, action: &str) -> Bind {
        Bind::new(keys, action)
    }

    #[test]
    fn every_action_is_listed_once_and_every_default_names_one() {
        let src = include_str!("menus.rs");
        let start = src.find("actions!(").unwrap();
        let block = &src[start..start + src[start..].find(");").unwrap()];
        let list = &block[block.find('[').unwrap() + 1..block.find(']').unwrap()];
        let declared: Vec<&str> = list
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(declared.len(), ACTIONS.len());
        for a in &declared {
            assert!(is_action(a), "{a} missing from ACTIONS");
        }
        for (g, _, _) in ACTIONS {
            assert!(GROUPS.contains(g));
        }
        for b in defaults() {
            assert!(is_action(&b.action), "{}", b.action);
            assert_eq!(normalize(&b.keys).as_deref(), Some(b.keys.as_str()));
        }
    }

    #[test]
    fn shipped_defaults_have_no_conflicts() {
        let binds = defaults();
        for b in &binds {
            assert!(
                conflicts(&binds, &b.keys, &b.action).is_empty(),
                "{} is bound to {} and {:?}",
                b.keys,
                b.action,
                conflicts(&binds, &b.keys, &b.action)
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn hide_others_moved_off_the_histogram_key_and_old_overrides_survive() {
        let binds = defaults();
        assert_eq!(keys_for(&binds, "HideOthers"), vec!["ctrl-alt-secondary-h"]);
        assert_eq!(keys_for(&binds, "ToggleHistogram"), vec!["alt-secondary-h"]);
        // Saved by an older version: the user moved Hide Others to another key.
        let old = Overrides {
            version: KEYMAP_VERSION,
            added: vec![bind("alt-secondary-x", "HideOthers")],
            removed: vec![Bind {
                keys: "alt-secondary-h".into(),
                action: "HideOthers".into(),
            }],
        };
        let e = effective(&old);
        assert_eq!(keys_for(&e, "HideOthers"), vec!["alt-secondary-x"]);
        // Saved by an older version: the user cleared Hide Others.
        let cleared = Overrides {
            removed: old.removed.clone(),
            ..Overrides::default()
        };
        assert!(keys_for(&effective(&cleared), "HideOthers").is_empty());
        // Untouched settings pick up the new key.
        assert_eq!(
            keys_for(&effective(&Overrides::default()), "HideOthers"),
            vec!["ctrl-alt-secondary-h"]
        );
    }

    #[test]
    fn keys_normalize_to_one_spelling() {
        assert_eq!(
            normalize("shift-secondary-s").as_deref(),
            Some("shift-secondary-s")
        );
        assert_eq!(
            normalize("secondary-shift-S").as_deref(),
            Some("shift-secondary-s")
        );
        assert_eq!(normalize("secondary--").as_deref(), Some("secondary--"));
        assert_eq!(normalize("-").as_deref(), Some("-"));
        assert_eq!(
            normalize("alt-secondary-[").as_deref(),
            Some("alt-secondary-[")
        );
        assert_eq!(normalize("J").as_deref(), Some("shift-j"));
        assert_eq!(normalize("secondary-shift"), None);
        assert_eq!(normalize("hyper-x"), None);
        assert_eq!(normalize(""), None);
        let platform = if cfg!(target_os = "macos") {
            "cmd-o"
        } else {
            "ctrl-o"
        };
        assert_eq!(normalize(platform).as_deref(), Some("secondary-o"));
    }

    #[test]
    fn overrides_merge_with_the_defaults_and_diff_back() {
        let none = Overrides::default();
        assert_eq!(effective(&none), defaults());
        assert!(diff(&defaults()).is_empty());

        let mut binds = defaults();
        assign(
            &mut binds,
            "ToggleFilmstrip",
            Some("alt-secondary-f"),
            "alt-secondary-g",
        );
        let o = diff(&binds);
        assert_eq!(o.added, vec![bind("alt-secondary-g", "ToggleFilmstrip")]);
        assert_eq!(o.removed, vec![bind("alt-secondary-f", "ToggleFilmstrip")]);
        let back = effective(&o);
        assert_eq!(keys_for(&back, "ToggleFilmstrip"), vec!["alt-secondary-g"]);
        // The replacement keeps its place, so the menu still shows it first.
        assert_eq!(
            back.iter().position(|b| b.action == "ToggleFilmstrip"),
            defaults()
                .iter()
                .position(|b| b.action == "ToggleFilmstrip"),
        );
        assert_eq!(back.len(), defaults().len());
        // A default added in a later version still arrives: overrides only name what changed.
        assert!(keys_for(&back, "Open").contains(&"secondary-o"));
    }

    #[test]
    fn assigning_taken_keys_moves_them_and_reset_restores_the_shipped_set() {
        let mut binds = defaults();
        assert_eq!(conflicts(&binds, "secondary-o", "Save"), vec!["Open"]);
        assert!(conflicts(&binds, "secondary-o", "Open").is_empty());
        assign(&mut binds, "Save", None, "secondary-o");
        assert!(keys_for(&binds, "Open").is_empty());
        assert_eq!(keys_for(&binds, "Save"), vec!["secondary-s", "secondary-o"]);
        unassign(&mut binds, "Save", "secondary-s");
        let o = diff(&binds);
        assert!(is_changed(&o, "Save") && is_changed(&o, "Open"));
        assert!(!is_changed(&o, "Scan"));
        assert_eq!(changed_actions(&o), 2);
        let o = reset_action(&o, "Save");
        assert!(!is_changed(&o, "Save"));
        // Open still lost its keys, so Save's default is back without a clash.
        let binds = effective(&o);
        assert_eq!(keys_for(&binds, "Save"), vec!["secondary-s"]);
        let o = reset_action(&o, "Open");
        assert!(o.is_empty());
        assert_eq!(effective(&o), defaults());
    }

    #[test]
    fn assigning_keys_the_action_already_has_changes_nothing_else() {
        let mut binds = defaults();
        assign(&mut binds, "DeleteCrop", Some("delete"), "backspace");
        assert_eq!(keys_for(&binds, "DeleteCrop"), vec!["backspace"]);
        let mut binds = defaults();
        assign(&mut binds, "Open", None, "secondary-o");
        assert_eq!(binds, defaults());
    }

    #[test]
    fn import_reads_old_files_and_skips_unknown_actions() {
        let mut binds = defaults();
        assign(&mut binds, "Scan", Some("secondary-r"), "secondary-k");
        let o = diff(&binds);
        let (back, skipped) = import(&export(&o)).unwrap();
        assert_eq!(back, o);
        assert!(skipped.is_empty());

        // No version (written before versioning), an action this build lacks, unreadable keys.
        let old = r#"{"added": [
            {"keys": "cmd-k", "action": "Scan"},
            {"keys": "secondary-u", "action": "Teleport"},
            {"keys": "hyper-x", "action": "Open"}
        ], "removed": [{"keys": "secondary-r", "action": "Scan"}]}"#;
        let (o, skipped) = import(old.replace("cmd-k", "secondary-k").as_str()).unwrap();
        assert_eq!(o.version, KEYMAP_VERSION);
        assert_eq!(o.added, vec![bind("secondary-k", "Scan")]);
        assert_eq!(skipped, vec!["Teleport".to_string(), "Open".to_string()]);
        assert_eq!(keys_for(&effective(&o), "Scan"), vec!["secondary-k"]);
        assert!(import("not json").is_err());
    }

    #[test]
    fn plain_keys_stay_out_of_text_fields_and_system_keys_are_flagged() {
        assert_eq!(context("ToggleClipping", "j"), Some("Workspace && !Input"));
        assert_eq!(
            context("NudgeLeftBig", "shift-left"),
            Some("Workspace && !Input")
        );
        assert_eq!(context("Open", "secondary-o"), Some("Workspace"));
        assert_eq!(context("ToggleFullScreen", "f11"), Some("Workspace"));
        assert_eq!(context("Quit", "secondary-q"), None);
        if cfg!(target_os = "macos") {
            assert!(reserved("secondary-space").is_some());
            assert!(reserved("secondary-o").is_none());
        } else {
            assert!(reserved("alt-f4").is_some());
        }
    }

    #[test]
    fn keys_display_with_platform_symbols() {
        if cfg!(target_os = "macos") {
            assert_eq!(display("shift-secondary-s"), "\u{21E7}\u{2318}S");
            assert_eq!(display("alt-secondary-["), "\u{2325}\u{2318}[");
            assert_eq!(display("ctrl-secondary-f"), "\u{2303}\u{2318}F");
            assert_eq!(display("secondary--"), "\u{2318}-");
            assert_eq!(display("shift-left"), "\u{21E7}\u{2190}");
        } else {
            assert_eq!(display("shift-secondary-s"), "Ctrl+Shift+S");
            assert_eq!(display("f11"), "F11");
        }
        assert_eq!(display("escape"), "Esc");
        assert_eq!(display("j"), "J");
    }

    #[test]
    fn tooltips_follow_a_remapped_shortcut() {
        let before = label_in(&effective(&Overrides::default()), "Save 3F", "Save");
        assert_eq!(before, format!("Save 3F ({})", display("secondary-s")));
        let o = Overrides {
            version: KEYMAP_VERSION,
            added: vec![bind("alt-secondary-k", "Save")],
            removed: vec![bind("secondary-s", "Save")],
        };
        let after = label_in(&effective(&o), "Save 3F", "Save");
        assert_eq!(after, format!("Save 3F ({})", display("alt-secondary-k")));
        assert_ne!(before, after);
    }

    #[test]
    fn an_unbound_action_has_a_bare_tooltip() {
        let o = Overrides {
            version: KEYMAP_VERSION,
            added: vec![],
            removed: vec![bind("secondary-s", "Save")],
        };
        assert_eq!(label_in(&effective(&o), "Save 3F", "Save"), "Save 3F");
    }
}
