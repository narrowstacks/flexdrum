//! Keyboard shortcuts the user can change: the shipped bindings, the user's changes to them
//! (kept in settings.json as a diff against the defaults, so new defaults in later versions still
//! arrive), conflicts, how keys are shown, and the GPUI keymap built from them.
//!
//! Keys are stored in GPUI's platform-neutral spelling with `secondary-` for Cmd on macOS and
//! Ctrl elsewhere, so an exported set works on both.

use std::rc::Rc;

use gpui_kit::*;

use crate::t;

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
    fn new_for(keys: &str, action: &str, mac: bool) -> Bind {
        Bind {
            keys: normalize_for(keys, mac).unwrap_or_else(|| keys.to_string()),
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

pub use super::menus::ACTIONS;

/// Menus in the order the editor lists them.
pub const GROUPS: &[&str] = &[
    "Flexdrum", "File", "Edit", "Scanner", "Image", "View", "Window",
];

/// Actions that work everywhere in the app, not only in the window's key context.
const GLOBAL: &[&str] = &["Quit", "HideApp", "HideOthers", "ShowAll", "ShowMainWindow"];

/// Actions that work only in Library, and actions that never do: a key can do one of each, as
/// X rejects in Library and turns the crop in Scan and Edit (#757).
const LIBRARY_ONLY: &[&str] = &[
    "PickScan",
    "RejectScan",
    "UnflagScan",
    "FirstScan",
    "LastScan",
    "OpenScan",
];
const NOT_IN_LIBRARY: &[&str] = &["SwapCropOrientation", "AcceptCrop"];

/// Where `action` works: Some(true) only in Library, Some(false) never there, None everywhere.
fn library_scope(action: &str) -> Option<bool> {
    if LIBRARY_ONLY.contains(&action) {
        Some(true)
    } else if NOT_IN_LIBRARY.contains(&action) {
        Some(false)
    } else {
        None
    }
}

/// Whether `a` and `b` never work in the same place, so one key may do both.
fn apart(a: &str, b: &str) -> bool {
    matches!((library_scope(a), library_scope(b)), (Some(x), Some(y)) if x != y)
}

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
    ("shift-secondary-a", "SelectAllCrops"),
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
    ("c", "CropScan"),
    ("enter", "AcceptCrop"),
    ("a", "CycleAspect"),
    ("x", "SwapCropOrientation"),
    ("p", "PickScan"),
    ("x", "RejectScan"),
    ("u", "UnflagScan"),
    ("home", "FirstScan"),
    ("end", "LastScan"),
    ("enter", "OpenScan"),
    ("shift-secondary-d", "DetectFrames"),
    ("secondary-p", "Preview"),
    ("secondary-r", "Scan"),
    ("shift-secondary-r", "PreviewAndScan"),
    ("escape", "Cancel"),
    ("alt-secondary-d", "ToggleAutoDetect"),
    ("alt-secondary-up", "ResolutionUp"),
    ("alt-secondary-down", "ResolutionDown"),
    ("secondary-1", "ModeScan"),
    ("secondary-2", "ModeLibrary"),
    ("secondary-3", "ModeEdit"),
    ("alt-secondary-1", "EngineClassic"),
    ("alt-secondary-2", "EnginePrint"),
    ("alt-secondary-3", "EngineFlat"),
    ("secondary-l", "AutoAdjust"),
    ("secondary-[", "RotateLeft"),
    ("secondary-]", "RotateRight"),
    ("alt-secondary-[", "RotateAllLeft"),
    ("alt-secondary-]", "RotateAllRight"),
    ("shift-secondary-h", "FlipHorizontal"),
    ("secondary-k", "FindTool"),
    ("secondary-=", "ZoomIn"),
    ("secondary-+", "ZoomIn"),
    ("secondary--", "ZoomOut"),
    ("secondary-0", "ZoomFit"),
    ("alt-secondary-0", "ZoomActual"),
    ("z", "ZoomToCrop"),
    ("]", "NextCrop"),
    ("[", "PreviousCrop"),
    ("n", "ToggleSurvey"),
    ("\\", "ToggleCompare"),
    ("alt-secondary-h", "ToggleHistogram"),
    ("secondary-'", "ToggleGrid"),
    ("j", "ToggleClipping"),
    ("0", "RateNone"),
    ("1", "Rate1"),
    ("2", "Rate2"),
    ("3", "Rate3"),
    ("4", "Rate4"),
    ("5", "Rate5"),
    ("f", "ToggleFocusMap"),
    ("d", "ToggleDensitometer"),
    ("alt-secondary-l", "ToggleLeftPanel"),
    ("alt-secondary-i", "ToggleRightPanel"),
    ("alt-secondary-f", "ToggleFilmstrip"),
    ("tab", "HidePanels"),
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
    defaults_for(crate::platform::MAC)
}

/// The shipped shortcuts for macOS (`mac`) or for Windows and Linux.
pub fn defaults_for(mac: bool) -> Vec<Bind> {
    let bind = |k: &str, a: &str| Bind::new_for(k, a, mac);
    let mut out: Vec<Bind> = DEFAULTS.iter().map(|(k, a)| bind(k, a)).collect();
    // Film types: Ctrl+Cmd on macOS, Ctrl+Shift elsewhere (Cmd/Ctrl+1 to 3 switch modes).
    let film = if mac {
        "ctrl-secondary-"
    } else {
        "shift-secondary-"
    };
    for (n, a) in [
        ("1", "FilmPositive"),
        ("2", "FilmColorNeg"),
        ("3", "FilmBw"),
        ("4", "FilmBwPositive"),
        ("5", "FilmAuto"),
    ] {
        out.push(bind(&format!("{film}{n}"), a));
    }
    if mac {
        out.push(bind("secondary-h", "HideApp"));
        out.push(bind("ctrl-alt-secondary-h", "HideOthers"));
        out.push(bind("ctrl-secondary-f", "ToggleFullScreen"));
    } else {
        out.push(bind("f11", "ToggleFullScreen"));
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
        .map_or(action, |(_, _, l)| l.as_str())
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
    // A default that is new since the user saved their keys can land on a key they gave to
    // another action: their binding wins, so one key never does two things.
    let user: Vec<Bind> = added.iter().flatten().cloned().collect();
    let taken = |d: &Bind| {
        user.iter()
            .any(|a| a.keys == d.keys && a.action != d.action && !apart(&a.action, &d.action))
    };
    let mut out: Vec<Bind> = Vec::new();
    for d in defaults() {
        if !is_removed(o, &d) && !taken(&d) {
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
        .filter(|b| b.keys == keys && b.action != action && !apart(&b.action, action))
        .map(|b| b.action.as_str())
        .collect();
    out.dedup();
    out
}

/// Binds `keys` to `action`, in place of `replacing` when given, and takes `keys` away from
/// every other action.
pub fn assign(binds: &mut Vec<Bind>, action: &str, replacing: Option<&str>, keys: &str) {
    binds.retain(|b| b.keys != keys || b.action == action || apart(&b.action, action));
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
    normalize_for(keys, crate::platform::MAC)
}

/// [`normalize`] as a Mac (`mac`) or a Windows or Linux computer reads the keys.
pub(in crate::workspace) fn normalize_for(keys: &str, mac: bool) -> Option<String> {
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
        return None;
    }
    // A plain key (Tab) hides the panels only while no field or control has the focus; the
    // menu item works always (issue 758).
    if action == "HidePanels" && is_plain(keys) {
        return Some("Workspace && Idle && !Input");
    }
    // Enter on a button that has the focus clicks the button.
    if action == "OpenScan" && is_plain(keys) {
        return Some("Workspace && Library && Idle && !Input");
    }
    // A slider keeps the focus after a click, and Enter does nothing on it.
    if action == "AcceptCrop" && is_plain(keys) {
        return Some(
            "(Workspace && !Library && Idle && !Input) || ((Workspace && !Library) > Slider)",
        );
    }
    Some(match (is_plain(keys), library_scope(action)) {
        (true, None) => "Workspace && !Input",
        (false, None) => "Workspace",
        (true, Some(true)) => "Workspace && Library && !Input",
        (false, Some(true)) => "Workspace && Library",
        (true, Some(false)) => "Workspace && !Library && !Input",
        (false, Some(false)) => "Workspace && !Library",
    })
}

/// Why `keys` may never reach the app, when the system keeps it for itself.
pub fn reserved(keys: &str) -> Option<String> {
    let mac = crate::platform::MAC;
    let why = if mac {
        match keys {
            "secondary-tab" | "shift-secondary-tab" => "mac-switch-apps",
            "secondary-space" | "ctrl-space" | "alt-secondary-space" => "mac-spotlight",
            "shift-secondary-3" | "shift-secondary-4" | "shift-secondary-5" => "mac-screenshots",
            "alt-secondary-escape" => "mac-force-quit",
            "ctrl-secondary-q" => "mac-lock",
            "secondary-`" | "shift-secondary-`" => "mac-cycle-windows",
            _ => return None,
        }
    } else {
        match keys {
            "alt-f4" => "close-windows",
            "alt-tab" | "shift-alt-tab" => "switch-windows",
            "alt-secondary-delete" => "system",
            _ if keys.contains("super-") => "windows-key",
            _ => return None,
        }
    };
    Some(t!("shortcut-reserved", why = why))
}

/// Keys as shown to people: macOS symbols on a Mac, "Ctrl+Shift+S" elsewhere.
pub fn display(keys: &str) -> String {
    display_for(keys, crate::platform::MAC)
}

/// Keys as a Mac (`mac`) or a Windows or Linux computer shows them, for the help topic that
/// lists both.
pub fn display_for(keys: &str, mac: bool) -> String {
    let Some((mods, key)) = split(keys) else {
        return keys.to_string();
    };
    let key = match key {
        "left" if mac => "\u{2190}".to_string(),
        "right" if mac => "\u{2192}".to_string(),
        "up" if mac => "\u{2191}".to_string(),
        "down" if mac => "\u{2193}".to_string(),
        "backspace" if mac => "\u{232B}".to_string(),
        "delete" if mac => "\u{2326}".to_string(),
        "enter" if mac => "\u{21A9}".to_string(),
        "tab" if mac => "\u{21E5}".to_string(),
        "escape" => t!("key-escape"),
        "space" => t!("key-space"),
        "pageup" => t!("key-page-up"),
        "pagedown" => t!("key-page-down"),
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
        let mut parts: Vec<String> = Vec::new();
        for (m, name) in [
            ("secondary", "ctrl"),
            ("alt", "alt"),
            ("shift", "shift"),
            ("super", "win"),
            ("fn", "fn"),
        ] {
            if has(m) {
                parts.push(t!("key-modifier", key = name));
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
pub const MOD_NAME: &str = if crate::platform::MAC { "Cmd" } else { "Ctrl" };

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
        .unwrap_or_else(|| label(action).to_string())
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
        Bind::new_for(keys, action, crate::platform::MAC)
    }

    #[test]
    fn every_action_has_a_group_and_a_unique_name() {
        let mut names: Vec<&str> = ACTIONS.iter().map(|(_, a, _)| *a).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ACTIONS.len());
        for (g, a, _) in ACTIONS.iter() {
            assert!(GROUPS.contains(g), "{a} is in unknown menu {g}");
        }
    }

    #[test]
    fn every_default_names_an_action() {
        for b in defaults() {
            assert!(is_action(&b.action), "{}", b.action);
            assert_eq!(normalize(&b.keys).as_deref(), Some(b.keys.as_str()));
        }
    }

    #[test]
    fn enter_opens_a_scan_in_library_and_accepts_the_crop_elsewhere() {
        assert_eq!(
            context("AcceptCrop", "enter"),
            Some("(Workspace && !Library && Idle && !Input) || ((Workspace && !Library) > Slider)")
        );
        let binds = defaults();
        assert!(conflicts(&binds, "enter", "OpenScan").is_empty());
        assert!(conflicts(&binds, "enter", "AcceptCrop").is_empty());
    }

    #[test]
    fn x_rejects_in_library_and_turns_the_crop_elsewhere() {
        assert_eq!(
            context("RejectScan", "x"),
            Some("Workspace && Library && !Input")
        );
        assert_eq!(
            context("SwapCropOrientation", "x"),
            Some("Workspace && !Library && !Input")
        );
        let mut binds = defaults();
        assert!(conflicts(&binds, "x", "RejectScan").is_empty());
        // A key that works everywhere still takes X from both.
        assert_eq!(
            conflicts(&binds, "x", "ToggleGrid"),
            vec!["SwapCropOrientation", "RejectScan"]
        );
        // Giving X to Pick takes it from Reject (both Library), not from the crop.
        assign(&mut binds, "PickScan", Some("p"), "x");
        assert!(
            binds
                .iter()
                .any(|b| b.keys == "x" && b.action == "SwapCropOrientation")
        );
        assert!(
            !binds
                .iter()
                .any(|b| b.keys == "x" && b.action == "RejectScan")
        );
    }

    #[test]
    fn a_new_default_does_not_take_a_key_the_user_gave_away() {
        // Saved before P flagged a scan: the user had put P on the grid.
        let o = Overrides {
            version: KEYMAP_VERSION,
            added: vec![Bind {
                keys: "p".into(),
                action: "ToggleGrid".into(),
            }],
            removed: Vec::new(),
        };
        let binds = effective(&o);
        assert!(
            binds
                .iter()
                .any(|b| b.keys == "p" && b.action == "ToggleGrid")
        );
        assert!(
            !binds
                .iter()
                .any(|b| b.keys == "p" && b.action == "PickScan")
        );
        assert!(conflicts(&binds, "p", "ToggleGrid").is_empty());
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

    #[test]
    fn hide_others_moved_off_the_histogram_key_and_old_overrides_survive() {
        if !crate::platform::MAC {
            return;
        }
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
        let platform = if crate::platform::MAC {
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
        if crate::platform::MAC {
            assert!(reserved("secondary-space").is_some());
            assert!(reserved("secondary-o").is_none());
        } else {
            assert!(reserved("alt-f4").is_some());
        }
    }

    #[test]
    fn keys_display_with_platform_symbols() {
        if crate::platform::MAC {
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
