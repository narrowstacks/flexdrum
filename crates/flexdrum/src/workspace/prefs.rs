//! Settings kept between runs, the Preferences / About / Shortcuts sheets, and scan file names.

use std::path::PathBuf;
use std::time::Duration;

use flexdrum_imaging::dng::DngContent;
use flexdrum_imaging::document::Rounding8;
use flexdrum_imaging::export::{ExportSpec, Format, OutputSharpening};
use flexdrum_imaging::icc::{self, GrayOutput, InputProfile, OutputSpace, ProfileOrigin};
use flexdrum_imaging::workflow::{EngineKind, Film};
use flextight::calib_cache::CalPolicy;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{EffectsQuality, EffectsRate, LiveEffect, Sheet, Workspace};
use crate::icons::IconName;
use crate::naming::NamePresets;
use crate::theme::{self, Accent, Brightness, TextSize, palette, segment, segmented, tool_button};

/// Where per-user files live: holder profiles and app settings.
pub(super) fn config_dir() -> PathBuf {
    std::env::var_os("FLEXDRUM_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
            let dir = base.join("Flexdrum");
            // Settings and holder profiles from before the rename move over once.
            let old = base.join("FlexColor Rebuild");
            if !dir.exists() && old.is_dir() {
                let _ = std::fs::rename(&old, &dir);
            }
            dir
        })
}

/// The scanner input profile the user chose in Settings, copied into the config folder.
pub(super) fn user_profile_path() -> PathBuf {
    config_dir().join("Profiles").join("Scanner input.icc")
}

/// The scanner profile for exports: `$FLEXDRUM_INPUT_PROFILE`, else the user's chosen copy,
/// else the 848 profile from a FlexColor install, else Flexdrum's approximate one.
pub(super) fn load_input_profile() -> InputProfile {
    let user = user_profile_path();
    if std::env::var_os(icc::INPUT_PROFILE_ENV).is_none() && user.is_file() {
        match InputProfile::from_file(&user) {
            Ok(p) => return p,
            Err(e) => log::warn!("{}: {e}", user.display()),
        }
    }
    InputProfile::locate(&[])
}

/// Range of the idle recalibration setting, in minutes.
const IDLE_MINUTES: (u32, u32) = (1, 120);

/// Width of the label column and height of one control line in a Settings row.
const LABEL_W: f32 = 160.;
const ROW_H: f32 = 28.;

actions!(settings_sheet, [PreviousPane, NextPane]);

/// Up and Down step through the Settings sidebar while it has focus. The actions live outside the
/// `flexdrum` namespace, so the shortcut editor neither lists nor replaces them.
pub(super) fn bind_pane_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", PreviousPane, Some("SettingsPanes")),
        KeyBinding::new("down", NextPane, Some("SettingsPanes")),
    ]);
}

/// The panes of the Settings sheet, in sidebar order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SettingsPane {
    #[default]
    Appearance,
    Scanning,
    Output,
    Viewer,
    Shortcuts,
}

impl SettingsPane {
    pub const ALL: [SettingsPane; 5] = [
        SettingsPane::Appearance,
        SettingsPane::Scanning,
        SettingsPane::Output,
        SettingsPane::Viewer,
        SettingsPane::Shortcuts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsPane::Appearance => "Appearance",
            SettingsPane::Scanning => "Scanning",
            SettingsPane::Output => "Output",
            SettingsPane::Viewer => "Viewer",
            SettingsPane::Shortcuts => "Shortcuts",
        }
    }

    /// The heading over the pane's settings.
    fn title(self) -> &'static str {
        match self {
            SettingsPane::Shortcuts => "Keyboard Shortcuts",
            p => p.label(),
        }
    }

    fn icon(self) -> IconName {
        match self {
            SettingsPane::Appearance => IconName::Palette,
            SettingsPane::Scanning => IconName::ScanLine,
            SettingsPane::Output => IconName::HardDriveDownload,
            SettingsPane::Viewer => IconName::Eye,
            SettingsPane::Shortcuts => IconName::Keyboard,
        }
    }

    /// The pane before or after this one; the ends stay put.
    pub fn step(self, by: isize) -> SettingsPane {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0) as isize;
        Self::ALL[(i + by).clamp(0, Self::ALL.len() as isize - 1) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FilmPref {
    Positive,
    ColorNegative,
    BwNegative,
    BwPositive,
}

impl FilmPref {
    pub fn film(self) -> Film {
        match self {
            FilmPref::Positive => Film::Positive,
            FilmPref::ColorNegative => Film::ColorNegative,
            FilmPref::BwNegative => Film::BwNegative,
            FilmPref::BwPositive => Film::BwPositive,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EnginePref {
    Classic,
    Print,
    Flat,
}

impl EnginePref {
    pub fn engine(self) -> EngineKind {
        match self {
            EnginePref::Classic => EngineKind::Classic,
            EnginePref::Print => EngineKind::Print,
            EnginePref::Flat => EngineKind::Flat,
        }
    }
}

/// Settings kept between runs (settings.json in the config folder). Missing fields take their
/// defaults, so older files keep working.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub auto_detect_holder: bool,
    pub brightness: Brightness,
    pub accent: Accent,
    pub text_size: TextSize,
    /// None: Pictures/Flexdrum.
    pub output_dir: Option<PathBuf>,
    /// The scans' file name template before presets; kept in step with the scans' preset.
    pub name_template: String,
    /// File name presets and which ones scans and exports use (`naming::NamePresets`).
    #[serde(default = "NamePresets::unmigrated")]
    pub name_presets: NamePresets,
    /// Deflate-compress TIFF exports (lossless; 3F files are never compressed).
    pub compress_exports: bool,
    /// Export format, depth, quality, size and output sharpening.
    pub export: ExportSpec,
    /// How 16-bit samples become 8-bit ones in 8-bit exports.
    pub export_rounding: Rounding8,
    /// Strict FlexColor 3F saves also write the binary settings tag that FlexColor versions older
    /// than 4.x read (docs/re/3f-format.md 7.3). Flexdrum 3F saves are unchanged.
    pub max_flexcolor_compat: bool,
    /// Color space of RGB TIFF exports.
    pub output_space: OutputSpace,
    /// Gray space of gray (B&W) TIFF exports.
    pub gray_output: GrayOutput,
    pub default_film: FilmPref,
    /// Conversion for negatives (positives always use FlexColor's).
    pub default_engine: EnginePref,
    pub show_left: bool,
    pub show_right: bool,
    pub show_filmstrip: bool,
    pub show_histogram: bool,
    pub show_crop_labels: bool,
    /// Show images through the export's conversion, matched to the display's profile. Off shows
    /// developed pixels unconverted, as before color management (for comparison).
    pub manage_display: bool,
    /// A display profile file chosen in Settings; None uses the screen's (sRGB off macOS).
    pub display_profile: Option<PathBuf>,
    /// Paint clipped shadows blue over the image.
    pub clip_shadows: bool,
    /// Paint clipped highlights red over the image.
    pub clip_highlights: bool,
    /// Collapsed frame groups and panel sections.
    pub collapsed: Vec<String>,
    /// Measure dark and white before every scan instead of reusing them like FlexColor.
    pub calibrate_every_scan: bool,
    /// Minutes without a scan after which the calibration is measured again.
    pub idle_minutes: u32,
    /// Write the scanner's serial number into saved 3F files (exports never carry it).
    pub include_serial: bool,
    /// The scanner firmware sheet was shown on a first launch.
    #[serde(default)]
    pub firmware_intro_seen: bool,
    /// The Info section starts collapsed once; after that the user's choice is kept.
    #[serde(default)]
    pub info_section_seen: bool,
    /// What the not-yet-scanned area shows while a scan fills in.
    pub live_effect: LiveEffect,
    /// A soft glow around the live scan line.
    pub glow_line: bool,
    /// How much animation the live scan may spend.
    #[serde(default)]
    pub effects_quality: EffectsQuality,
    /// How often the live scan effects redraw.
    #[serde(default)]
    pub effects_rate: EffectsRate,
    /// The Sharpening section starts collapsed once, like Info.
    #[serde(default)]
    pub sharpening_section_seen: bool,
    /// The Negative section (roll fit, crosstalk) starts collapsed once, like Sharpening.
    #[serde(default)]
    pub negative_section_seen: bool,
    /// The user's changes to the keyboard shortcuts.
    pub shortcuts: super::shortcuts::Overrides,
    /// The Settings pane shown last, shown again when Settings opens.
    pub settings_pane: SettingsPane,
    /// Film base kept around each detected frame, mm (negative trims into the picture).
    pub frame_margin_mm: f32,
    /// Detected frames carry their skew, so their scans come out straightened.
    pub straighten_frames: bool,
    /// The roll new scans join (its id in the config folder's Rolls), if any.
    pub current_roll: Option<String>,
    /// The inspector tab shown last.
    #[serde(default)]
    pub inspector_tab: super::inspector::InspectorTab,
    /// Sections were set once to the tabbed inspector's defaults: Adjust, Negative and
    /// Sharpening open; Output, Roll and Info collapsed. After that the user's choice is kept.
    #[serde(default)]
    pub section_defaults_v2: bool,
}

/// Simulator speeds offered in Settings (0 = instant).
pub const SIM_SPEEDS: [f32; 4] = [1.0, 4.0, 16.0, 0.0];

/// "1x", "16x", "instant".
pub fn speed_label(speed: f32) -> String {
    if speed <= 0.0 {
        "instant".into()
    } else {
        format!("{speed}x")
    }
}

impl AppSettings {
    pub fn cal_policy(&self) -> CalPolicy {
        CalPolicy {
            calibrate_every_scan: self.calibrate_every_scan,
            idle_limit: Duration::from_secs(u64::from(self.idle_minutes) * 60),
        }
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            auto_detect_holder: true,
            brightness: Brightness::Dark,
            accent: Accent::Amber,
            text_size: TextSize::Normal,
            output_dir: None,
            name_template: "{frame} {n}".into(),
            name_presets: NamePresets::default(),
            compress_exports: true,
            export: ExportSpec::default(),
            export_rounding: Rounding8::Round,
            max_flexcolor_compat: false,
            output_space: OutputSpace::default(),
            gray_output: GrayOutput::default(),
            default_film: FilmPref::ColorNegative,
            default_engine: EnginePref::Print,
            show_left: true,
            show_right: true,
            show_filmstrip: true,
            show_histogram: true,
            show_crop_labels: true,
            manage_display: true,
            display_profile: None,
            clip_shadows: false,
            clip_highlights: false,
            collapsed: vec![
                "Reflective".into(),
                "Other".into(),
                "Info".into(),
                "Sharpening".into(),
                "Negative".into(),
            ],
            calibrate_every_scan: false,
            idle_minutes: 10,
            include_serial: true,
            firmware_intro_seen: false,
            info_section_seen: true,
            live_effect: LiveEffect::default(),
            glow_line: true,
            effects_quality: EffectsQuality::default(),
            effects_rate: EffectsRate::default(),
            sharpening_section_seen: true,
            negative_section_seen: true,
            shortcuts: Default::default(),
            settings_pane: SettingsPane::default(),
            frame_margin_mm: 0.0,
            straighten_frames: true,
            current_roll: None,
            inspector_tab: Default::default(),
            section_defaults_v2: false,
        }
    }
}

impl AppSettings {
    fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> AppSettings {
        let mut s: AppSettings = std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        // A file from before presets: its template becomes the preset "Default".
        s.name_presets.migrate(&s.name_template);
        s
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config_dir());
        if let Ok(j) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(Self::path(), j);
        }
    }
}

/// Long edges offered for exports, in pixels (`None`: full size).
pub const EXPORT_SIZES: [Option<u32>; 6] = [
    None,
    Some(1600),
    Some(2048),
    Some(3000),
    Some(4096),
    Some(6000),
];

/// Export quality range and step in Settings.
const QUALITY: (u8, u8, u8) = (10, 100, 5);

/// Test id part for an export format.
fn format_id(f: Format) -> &'static str {
    match f {
        Format::Tiff => "tiff",
        Format::Jpeg => "jpeg",
        Format::Png => "png",
        Format::WebP => "webp",
        Format::Avif => "avif",
        Format::Dng => "dng",
    }
}

/// What the Format row says about the chosen format.
fn format_note(f: Format) -> &'static str {
    match f {
        Format::Tiff => "Lossless, any size; written in bands to keep memory low.",
        Format::Jpeg => "8-bit, for sharing and the web. At most 65535 pixels a side.",
        Format::Png => "Lossless, 8 or 16-bit.",
        Format::WebP => {
            "8-bit, for the web. At most 16383 pixels a side; gray images are written as RGB."
        }
        Format::Avif => {
            "For the web; always sRGB (whatever the color space below), gray images as RGB. \
             Slow to encode."
        }
        Format::Dng => {
            "Linear DNG for raw editors: the scan's own data with color matrices from the scanner \
             profile. Not resized, sharpened or converted."
        }
    }
}

/// Test id part for an output space.
fn space_id(o: OutputSpace) -> &'static str {
    match o {
        OutputSpace::Unconverted => "none",
        OutputSpace::Srgb => "srgb",
        OutputSpace::AdobeRgb => "adobe",
        OutputSpace::ProPhoto => "prophoto",
        OutputSpace::DisplayP3 => "p3",
    }
}

fn gray_id(g: GrayOutput) -> &'static str {
    match g {
        GrayOutput::Unconverted => "none",
        GrayOutput::Gamma18 => "18",
        GrayOutput::Gamma22 => "22",
        GrayOutput::Srgb => "srgb",
    }
}

impl Workspace {
    /// Asks for an ICC file, checks it, and keeps a copy as the scanner profile.
    fn choose_input_profile(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use profile".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |w, cx| {
                w.status = match w.use_input_profile(&path) {
                    Ok(name) => format!("Scanner profile: {name}"),
                    Err(e) => format!("Could not use {}: {e}", path.display()),
                };
                w.view_color_changed(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Copies a valid input profile into the config folder and uses it.
    pub(super) fn use_input_profile(&mut self, path: &std::path::Path) -> Result<String, String> {
        InputProfile::from_file(path).map_err(|e| e.to_string())?;
        let dest = user_profile_path();
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::copy(path, &dest).map_err(|e| e.to_string())?;
        let p = InputProfile::from_file(&dest).map_err(|e| e.to_string())?;
        let name = p.name().to_string();
        self.input_profile = std::sync::Arc::new(p);
        Ok(name)
    }

    fn forget_input_profile(&mut self, cx: &mut Context<Self>) {
        let _ = std::fs::remove_file(user_profile_path());
        self.input_profile = std::sync::Arc::new(load_input_profile());
        self.status = format!("Scanner profile: {}", self.input_profile.name());
        self.view_color_changed(cx);
        cx.notify();
    }

    /// Asks for a monitor profile and shows images in it from now on.
    fn choose_display_profile(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use profile".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |w, cx| {
                w.status = match w.use_display_profile(&path) {
                    Ok(name) => format!("Display profile: {name}"),
                    Err(e) => format!("Could not use {}: {e}", path.display()),
                };
                w.save_settings(cx);
            });
        })
        .detach();
    }

    /// Uses a valid display profile file (kept where it is: calibration software updates it in
    /// place).
    pub(super) fn use_display_profile(&mut self, path: &std::path::Path) -> Result<String, String> {
        let p = icc::DisplayProfile::from_file(path).map_err(|e| e.to_string())?;
        let name = p.name().to_string();
        self.settings.display_profile = Some(path.into());
        if self.display_origin != crate::display::DisplayOrigin::Env {
            self.display = std::sync::Arc::new(p);
            self.display_origin = crate::display::DisplayOrigin::File(path.into());
        }
        Ok(name)
    }

    /// Back to the screen's own profile (sRGB off macOS).
    fn forget_display_profile(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.settings.display_profile = None;
        self.refresh_display(window, cx);
        self.status = format!("Display profile: {}", self.display.name());
        self.save_settings(cx);
    }

    pub(super) fn open_sheet(&mut self, sheet: Sheet, window: &mut Window, cx: &mut Context<Self>) {
        if sheet == Sheet::Preferences {
            self.ensure_name_inputs(window, cx);
        }
        if sheet == Sheet::Preferences {
            self.open_key_editor(window, cx);
            // The sidebar takes the keys, so Up and Down move between panes at once.
            window.focus(&self.pane_focus, cx);
        }
        self.sheet = Some(sheet);
        cx.notify();
    }

    pub(super) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet = None;
        self.open_key_editor(window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Shows another Settings pane and remembers it for the next time Settings opens.
    fn show_pane(&mut self, pane: SettingsPane, cx: &mut Context<Self>) {
        if self.settings.settings_pane == pane {
            return;
        }
        self.settings.settings_pane = pane;
        // Keys being recorded belong to a row that is no longer shown.
        self.stop_recording(cx);
        self.settings.save();
        cx.notify();
    }

    fn set_look(&mut self, b: Brightness, a: Accent, t: TextSize, cx: &mut Context<Self>) {
        self.settings.brightness = b;
        self.settings.accent = a;
        self.settings.text_size = t;
        theme::apply(b, a, t, cx);
        self.save_settings(cx);
    }

    /// The sheet over the window, if one is open.
    pub(super) fn sheet_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sheet = self.sheet?;
        let p = palette(cx);
        let scrolled = |body: Div| {
            div()
                .id("sheet-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_4()
                .pb_4()
                .child(body)
                .into_any_element()
        };
        let (title, body, width) = match sheet {
            Sheet::Preferences => (
                "Settings",
                self.preferences(window, cx).into_any_element(),
                780.,
            ),
            Sheet::About => ("About", scrolled(self.about(cx)), 420.),
            Sheet::Firmware => ("Scanner Firmware", scrolled(self.firmware_sheet(cx)), 540.),
            Sheet::Shortcuts => (
                "Keyboard Shortcuts",
                scrolled(self.shortcuts_sheet(cx)),
                600.,
            ),
        };
        let card = div()
            .id("sheet-card")
            .v_flex()
            .w(px(width))
            // Settings keeps one size, so switching panes does not make it jump.
            .when(sheet == Sheet::Preferences, |d| d.h(px(580.)))
            .max_h(relative(0.88))
            .rounded(px(10.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(p.border)
                    .child(div().text_sm().font_semibold().child(title))
                    .child(tid(
                        "sheet-close",
                        tool_button("sheet-close", IconName::X, "Close (Esc)").on_click(
                            cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                        ),
                    )),
            )
            .child(body);
        Some(
            div()
                .id("sheet-scrim")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                )
                // Esc closes the sheet even while one of its text fields has focus, but not when
                // it only stopped a shortcut recording (GPUI still calls this listener then).
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" && !this.recorder_took_last_key() {
                        cx.stop_propagation();
                        this.close_sheet(window, cx);
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }

    /// One setting: a right-aligned label, the control beside it, an optional note below the
    /// control. The label lines up with the control's first line whatever the control's height.
    pub(super) fn pref_row(
        label: &str,
        control: impl IntoElement,
        note: Option<AnyElement>,
        cx: &App,
    ) -> Div {
        let p = palette(cx);
        div()
            .h_flex()
            .items_start()
            .gap_3()
            .py_1()
            .child(
                div()
                    .w(px(LABEL_W))
                    .h(px(ROW_H))
                    .flex_shrink_0()
                    .h_flex()
                    .justify_end()
                    .text_sm()
                    .text_color(p.muted)
                    .child(label.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .min_h(px(ROW_H))
                            .v_flex()
                            .justify_center()
                            .child(control),
                    )
                    .children(note),
            )
    }

    /// Muted help text under a control.
    pub(super) fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
        div()
            .text_xs()
            .text_color(palette(cx).muted)
            .child(text.into())
            .into_any_element()
    }

    /// Controls stacked under one label, one per line.
    fn stack(items: impl IntoIterator<Item = AnyElement>) -> Div {
        div().v_flex().children(
            items
                .into_iter()
                .map(|i| div().h(px(ROW_H)).h_flex().child(i)),
        )
    }

    /// A small heading over a group of rows in a pane.
    pub(super) fn pref_group(title: &str, cx: &App) -> Div {
        div()
            .pt_4()
            .pb_1()
            .text_xs()
            .font_semibold()
            .text_color(palette(cx).muted)
            .child(title.to_uppercase())
    }

    /// A checkbox that flips one setting and saves.
    fn pref_check(
        id: &'static str,
        label: &'static str,
        on: bool,
        f: fn(&mut AppSettings),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        tid(
            id,
            Checkbox::new(id)
                .label(label)
                .checked(on)
                .on_click(cx.listener(move |this, _: &bool, _, cx| {
                    f(&mut this.settings);
                    this.save_settings(cx);
                })),
        )
        .into_any_element()
    }

    /// Settings: the pane list on the left, the chosen pane on the right.
    fn preferences(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let current = self.settings.settings_pane;

        let mut sidebar = div()
            .id("pref-panes")
            .track_focus(&self.pane_focus)
            .key_context("SettingsPanes")
            .on_action(cx.listener(|this, _: &PreviousPane, _, cx| {
                this.show_pane(this.settings.settings_pane.step(-1), cx)
            }))
            .on_action(cx.listener(|this, _: &NextPane, _, cx| {
                this.show_pane(this.settings.settings_pane.step(1), cx)
            }))
            .w(px(176.))
            .h_full()
            .flex_shrink_0()
            .v_flex()
            .gap_0p5()
            .p_2()
            .bg(p.app)
            .border_r_1()
            .border_color(p.border);
        for pane in SettingsPane::ALL {
            let selected = pane == current;
            let id = SharedString::from(format!("pref-pane-{}", pane.label().to_lowercase()));
            sidebar = sidebar.child(tid(
                &id,
                div()
                    .id(id.clone())
                    .h_flex()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded(px(6.))
                    .text_sm()
                    .map(|d| {
                        if selected {
                            d.bg(p.accent).text_color(p.accent_fg)
                        } else {
                            d.text_color(p.fg).cursor_pointer().hover(|d| d.bg(p.hover))
                        }
                    })
                    .child(theme::icon(pane.icon()).small())
                    .child(pane.label())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.pane_focus, cx);
                        this.show_pane(pane, cx);
                    })),
            ));
        }

        let (fixed, body) = match current {
            SettingsPane::Appearance => (None, self.appearance_pane(cx)),
            SettingsPane::Scanning => (None, self.scanning_pane(cx)),
            SettingsPane::Output => (None, self.output_pane(cx)),
            SettingsPane::Viewer => (None, self.viewer_pane(cx)),
            SettingsPane::Shortcuts => (Some(self.shortcut_toolbar(cx)), self.shortcut_list(cx)),
        };
        let content = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .v_flex()
            .child(
                div()
                    .flex_shrink_0()
                    .px_5()
                    .pt_4()
                    .child(div().text_base().font_semibold().child(current.title()))
                    .children(fixed.map(|f| div().pt_2().child(f))),
            )
            .child(
                // Each pane keeps its own scroll position.
                div()
                    .id(SharedString::from(format!(
                        "pref-body-{}",
                        current.label().to_lowercase()
                    )))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .pb_5()
                    .child(body),
            );
        div()
            .flex_1()
            .min_h_0()
            .h_flex()
            .items_start()
            .child(sidebar)
            .child(content)
    }

    fn appearance_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = &self.settings;

        let mut bright = segmented(cx);
        for b in Brightness::ALL {
            bright = bright.child(
                segment(
                    SharedString::from(format!("pref-bright-{}", b.label())),
                    b.label(),
                    None,
                    s.brightness == b,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let st = &this.settings;
                    let (a, t) = (st.accent, st.text_size);
                    this.set_look(b, a, t, cx)
                })),
            );
        }
        let mut accents = div().h_flex().gap_2();
        for a in Accent::ALL {
            let selected = s.accent == a;
            accents = accents.child(tid(
                format_args!("pref-accent-{}", a.label()),
                div()
                    .id(SharedString::from(format!("pref-accent-{}", a.label())))
                    .size(px(22.))
                    .rounded_full()
                    .bg(rgb(a.rgb()))
                    .border_2()
                    .border_color(if selected { p.fg } else { p.panel })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let st = &this.settings;
                        let (b, t) = (st.brightness, st.text_size);
                        this.set_look(b, a, t, cx)
                    })),
            ));
        }
        accents = accents.child(
            div()
                .pl_1()
                .text_xs()
                .text_color(p.muted)
                .child(s.accent.label()),
        );
        let mut text = segmented(cx);
        for t in TextSize::ALL {
            text = text.child(
                segment(
                    SharedString::from(format!("pref-text-{}", t.label())),
                    t.label(),
                    None,
                    s.text_size == t,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let st = &this.settings;
                    let (b, a) = (st.brightness, st.accent);
                    this.set_look(b, a, t, cx)
                })),
            );
        }

        div()
            .v_flex()
            .pt_2()
            .child(Self::pref_row("Interface", bright, None, cx))
            .child(Self::pref_row("Accent color", accents, None, cx))
            .child(Self::pref_row("Text size", text, None, cx))
    }

    fn scanning_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.settings.clone();

        let mut film = segmented(cx);
        for (label, f) in [
            ("Positive", FilmPref::Positive),
            ("Color neg", FilmPref::ColorNegative),
            ("B&W neg", FilmPref::BwNegative),
            ("B&W pos", FilmPref::BwPositive),
        ] {
            film = film.child(
                segment(
                    SharedString::from(format!("pref-film-{label}")),
                    label,
                    None,
                    s.default_film == f,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.default_film = f;
                    this.save_settings(cx)
                })),
            );
        }
        let mut engine = segmented(cx);
        for (label, e) in [
            ("FlexColor", EnginePref::Classic),
            ("Print", EnginePref::Print),
            ("Flat", EnginePref::Flat),
        ] {
            engine = engine.child(
                segment(
                    SharedString::from(format!("pref-engine-{label}")),
                    label,
                    None,
                    s.default_engine == e,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.default_engine = e;
                    this.save_settings(cx)
                })),
            );
        }
        let mut sim_speed = segmented(cx);
        let current = self.sim_speed();
        for v in SIM_SPEEDS {
            let label = speed_label(v);
            sim_speed = sim_speed.child(
                segment(
                    SharedString::from(format!("pref-sim-{label}")),
                    if v == 0.0 { "Instant" } else { &label },
                    None,
                    current == v,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_sim_speed(v, cx))),
            );
        }

        div()
            .v_flex()
            .child(Self::pref_group("New documents", cx))
            .child(Self::pref_row(
                "Holder",
                Self::pref_check(
                    "pref-detect",
                    "Detect the holder automatically",
                    s.auto_detect_holder,
                    |s| s.auto_detect_holder = !s.auto_detect_holder,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row("Film type", film, None, cx))
            .child(Self::pref_row(
                "Negative conversion",
                engine,
                Some(Self::note(
                    "Positives always use FlexColor's conversion.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("Calibration", cx))
            .child(Self::pref_row(
                "Every scan",
                Self::pref_check(
                    "pref-cal-every",
                    "Calibrate before every scan",
                    s.calibrate_every_scan,
                    |s| s.calibrate_every_scan = !s.calibrate_every_scan,
                    cx,
                ),
                Some(Self::note(
                    "Off: reuse the last calibration, like FlexColor.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Recalibrate after idle",
                self.idle_stepper(cx),
                None,
                cx,
            ))
            .child(Self::pref_group("Saved files", cx))
            .child(Self::pref_row(
                "3F files",
                Self::pref_check(
                    "pref-serial",
                    "Include the scanner's serial number",
                    s.include_serial,
                    |s| s.include_serial = !s.include_serial,
                    cx,
                ),
                Some(Self::note("Exported TIFFs never carry it.", cx)),
                cx,
            ))
            .when(self.simulated, |d| {
                d.child(Self::pref_group("Simulator", cx))
                    .child(Self::pref_row("Speed", sim_speed, None, cx))
            })
            .child(Self::pref_group("Frame detection", cx))
            .child(Self::pref_row(
                "Keep film base",
                self.margin_stepper(cx),
                Some(Self::note(
                    "Around each detected frame; below zero trims into the picture.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Skew",
                Self::pref_check(
                    "pref-straighten",
                    "Straighten skewed frames",
                    s.straighten_frames,
                    |s| s.straighten_frames = !s.straighten_frames,
                    cx,
                ),
                Some(Self::note(
                    "Flexdrum 3F and TIFF files come out straight; Save for FlexColor keeps the unturned box.",
                    cx,
                )),
                cx,
            ))
            .child(self.firmware_prefs(cx))
    }

    fn output_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = self.settings.clone();

        let mut space = segmented(cx);
        for o in OutputSpace::ALL {
            space = space.child(
                segment(
                    SharedString::from(format!("pref-space-{}", space_id(o))),
                    o.label(),
                    None,
                    s.output_space == o,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.output_space = o;
                    this.save_settings(cx)
                })),
            );
        }
        let mut gray_space = segmented(cx);
        for g in GrayOutput::ALL {
            gray_space = gray_space.child(
                segment(
                    SharedString::from(format!("pref-gray-{}", gray_id(g))),
                    g.label(),
                    None,
                    s.gray_output == g,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.gray_output = g;
                    this.save_settings(cx)
                })),
            );
        }

        let spec = s.export.clone();
        let mut format = segmented(cx);
        for f in Format::ALL {
            format = format.child(
                segment(
                    SharedString::from(format!("pref-format-{}", format_id(f))),
                    f.label(),
                    None,
                    spec.format == f,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.format = f;
                    this.save_settings(cx)
                })),
            );
        }
        let mut bits = segmented(cx);
        for b in spec.format.bit_depths().iter().copied() {
            bits = bits.child(
                segment(
                    SharedString::from(format!("pref-bits-{b}")),
                    &format!("{b}-bit"),
                    None,
                    spec.bits() == b,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.bits = b;
                    this.save_settings(cx)
                })),
            );
        }
        let mut size = segmented(cx);
        for e in EXPORT_SIZES {
            let (id, label) = match e {
                None => ("full".to_string(), "Full size".to_string()),
                Some(px) => (px.to_string(), px.to_string()),
            };
            size = size.child(
                segment(
                    SharedString::from(format!("pref-size-{id}")),
                    &label,
                    None,
                    spec.long_edge == e,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.long_edge = e;
                    this.save_settings(cx)
                })),
            );
        }
        let mut out_sharpen = segmented(cx);
        for o in OutputSharpening::ALL {
            out_sharpen = out_sharpen.child(
                segment(
                    SharedString::from(format!("pref-out-sharpen-{}", o.label().to_lowercase())),
                    o.label(),
                    None,
                    spec.sharpening == o,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.sharpening = o;
                    this.save_settings(cx)
                })),
            );
        }
        let mut rounding = segmented(cx);
        for (r, label) in [(Rounding8::Round, "Round"), (Rounding8::Dither, "Dither")] {
            rounding = rounding.child(
                segment(
                    SharedString::from(format!("pref-rounding-{}", label.to_lowercase())),
                    label,
                    None,
                    s.export_rounding == r,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export_rounding = r;
                    this.save_settings(cx)
                })),
            );
        }
        let mut dng_content = segmented(cx);
        for (c, id, label) in [
            (DngContent::Scan, "scan", "Scan"),
            (DngContent::LinearPositive, "positive", "Linear positive"),
        ] {
            dng_content = dng_content.child(
                segment(
                    SharedString::from(format!("pref-dng-{id}")),
                    label,
                    None,
                    spec.dng_content == c,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.dng_content = c;
                    this.save_settings(cx)
                })),
            );
        }
        let rendered = spec.format.is_rendered();
        let eight_bit = rendered && spec.bits() == 8;

        let profile = self.input_profile.clone();
        let user_copy = profile.origin() == &ProfileOrigin::File(user_profile_path());
        let profile_note = match profile.origin() {
            ProfileOrigin::Approximate => {
                "FlexColor's Flextight X1 848 & 646 profile was not found, so the FlexColor engine's \
                 exports use Flexdrum's approximate profile. Choose the profile from your FlexColor \
                 install for the scanner's real colors."
                    .to_string()
            }
            ProfileOrigin::File(p) if user_copy => format!("Your copy, in {}", p.display()),
            ProfileOrigin::File(p) => format!("From {}", p.display()),
        };
        let profile_row = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(profile.name().to_string()),
            )
            .child(tid(
                "pref-choose-profile",
                tool_button(
                    "pref-choose-profile",
                    IconName::FolderOpen,
                    "Choose scanner profile...",
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_input_profile(cx))),
            ))
            .when(user_copy, |d| {
                d.child(tid(
                    "pref-forget-profile",
                    tool_button(
                        "pref-forget-profile",
                        IconName::RotateCcw,
                        "Stop using this profile",
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.forget_input_profile(cx))),
                ))
            });
        let profile_note = div()
            .text_xs()
            .text_color(if profile.is_approximate() {
                p.warn
            } else {
                p.muted
            })
            .child(profile_note)
            .into_any_element();

        let out = self.output_dir();
        let env_dir = std::env::var_os("FLEXDRUM_OUTPUT_DIR").is_some();
        let folder = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(out.display().to_string()),
            )
            .child(tid(
                "pref-choose-dir",
                tool_button("pref-choose-dir", IconName::FolderCog, "Choose folder...")
                    .on_click(cx.listener(|this, _, _, cx| this.choose_output_dir(cx))),
            ))
            .child(tid(
                "pref-reveal-dir",
                tool_button(
                    "pref-reveal-dir",
                    IconName::FolderOpen,
                    "Show in file browser",
                )
                .on_click(cx.listener(|this, _, _, cx| this.reveal_output(cx))),
            ));
        let folder_note = env_dir.then(|| {
            div()
                .text_xs()
                .text_color(p.warn)
                .child("FLEXDRUM_OUTPUT_DIR is set and overrides this folder.")
                .into_any_element()
        });
        div()
            .v_flex()
            .child(Self::pref_group("Files", cx))
            .child(Self::pref_row("Folder", folder, folder_note, cx))
            .child(Self::pref_row(
                "3F files",
                Self::pref_check(
                    "pref-max-compat",
                    "Maximum FlexColor compatibility",
                    s.max_flexcolor_compat,
                    |s| s.max_flexcolor_compat = !s.max_flexcolor_compat,
                    cx,
                ),
                Some(Self::note(
                    "Also write binary settings for FlexColor versions older than 4.x \
                     (FlexColor 3F saves only).",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("File names", cx))
            .child(self.name_rows(cx))
            .child(Self::pref_group("Export", cx))
            .child(Self::pref_row(
                "Format",
                format,
                Some(Self::note(format_note(spec.format), cx)),
                cx,
            ))
            .when(spec.format == Format::Dng, |d| {
                d.child(Self::pref_row(
                    "Negatives",
                    dng_content,
                    Some(Self::note(
                        "Scan: the raw negative, to invert in the raw editor. Linear positive: \
                         the Print or Flat engine's inversion before its tone curve. Slides are \
                         always the scan.",
                        cx,
                    )),
                    cx,
                ))
            })
            .when(spec.format.bit_depths().len() > 1, |d| {
                d.child(Self::pref_row("Bit depth", bits, None, cx))
            })
            .when(spec.format.has_quality(), |d| {
                d.child(Self::pref_row(
                    "Quality",
                    self.quality_stepper(cx),
                    None,
                    cx,
                ))
            })
            .when(eight_bit, |d| {
                d.child(Self::pref_row(
                    "8-bit samples",
                    rounding,
                    Some(Self::note(
                        "Dither adds a fine fixed pattern that hides banding in smooth skies.",
                        cx,
                    )),
                    cx,
                ))
            })
            .when(rendered, |d| {
                d.child(Self::pref_row(
                    "Long edge",
                    size,
                    Some(Self::note(
                        "Resized in linear light; smaller images are never enlarged.",
                        cx,
                    )),
                    cx,
                ))
                .child(Self::pref_row(
                    "Output sharpening",
                    out_sharpen,
                    Some(Self::note(
                        "For the export's own size, after resizing; separate from the image's \
                         sharpening.",
                        cx,
                    )),
                    cx,
                ))
            })
            .when(spec.format == Format::Tiff, |d| {
                d.child(Self::pref_row(
                    "TIFF compression",
                    Self::pref_check(
                        "pref-compress",
                        "Compress exports (lossless Deflate)",
                        s.compress_exports,
                        |s| s.compress_exports = !s.compress_exports,
                        cx,
                    ),
                    None,
                    cx,
                ))
            })
            .child(Self::pref_row(
                "Location",
                Self::pref_check(
                    "pref-gps",
                    "Write GPS coordinates",
                    spec.gps,
                    |s| s.export.gps = !s.export.gps,
                    cx,
                ),
                Some(Self::note(
                    "Roll and frame details go into every export; coordinates only with this on.                      Place names are always written.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("Color", cx))
            .child(Self::pref_row(
                "Color space",
                space,
                Some(Self::note(
                    "Exports are converted and carry the profile. The FlexColor engine starts \
                     from the scanner profile; Print and Flat start from sRGB.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row("Gray images", gray_space, None, cx))
            .child(Self::pref_row(
                "Scanner profile",
                profile_row,
                Some(profile_note),
                cx,
            ))
    }

    fn viewer_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.settings.clone();

        let mut live_effect = segmented(cx);
        for e in LiveEffect::ALL {
            live_effect = live_effect.child(
                segment(
                    SharedString::from(format!("pref-live-{}", e.label())),
                    e.label(),
                    None,
                    s.live_effect == e,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.live_effect = e;
                    this.save_settings(cx);
                    this.ensure_live_ticker(cx);
                })),
            );
        }
        let mut quality = segmented(cx);
        for q in EffectsQuality::ALL {
            quality = quality.child(
                segment(
                    SharedString::from(format!("pref-fx-{}", q.label())),
                    q.label(),
                    None,
                    s.effects_quality == q,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.effects_quality = q;
                    // A fresh choice gets a fresh chance at full effects.
                    this.fx_throttled = false;
                    this.save_settings(cx);
                    this.ensure_live_ticker(cx);
                    cx.notify();
                })),
            );
        }
        let mut rate = segmented(cx);
        for r in EffectsRate::ALL {
            rate = rate.child(
                segment(
                    SharedString::from(format!("pref-fps-{}", r.label().to_lowercase())),
                    r.label(),
                    None,
                    s.effects_rate == r,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.effects_rate = r;
                    this.save_settings(cx);
                    this.ensure_live_ticker(cx);
                    cx.notify();
                })),
            );
        }
        let rate_hint = format!(
            "Auto: 60 fps with full effects, 30 with light. Native: this screen's {} Hz.",
            self.native_fps
        );

        let p = palette(cx);
        let chosen = s.display_profile.is_some();
        let display_row = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(self.display.name().to_string()),
            )
            .child(tid(
                "pref-choose-display",
                tool_button(
                    "pref-choose-display",
                    IconName::FolderOpen,
                    "Choose display profile...",
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_display_profile(cx))),
            ))
            .when(chosen, |d| {
                d.child(tid(
                    "pref-forget-display",
                    tool_button(
                        "pref-forget-display",
                        IconName::RotateCcw,
                        "Use the screen's profile",
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.forget_display_profile(window, cx)),
                    ),
                ))
            });
        let display_note = div()
            .text_xs()
            .text_color(p.muted)
            .child(format!(
                "{}. {}",
                capitalize(&self.display_origin.label()),
                if cfg!(target_os = "macos") {
                    "Follows the window to another screen."
                } else {
                    "Choose your monitor's profile if it is not close to sRGB."
                }
            ))
            .into_any_element();

        div()
            .v_flex()
            .child(Self::pref_group("Color", cx))
            .child(Self::pref_row(
                "Color management",
                Self::pref_check(
                    "pref-manage-display",
                    "Show images as they export, matched to the display",
                    s.manage_display,
                    |s| s.manage_display = !s.manage_display,
                    cx,
                ),
                Some(Self::note(
                    "Through the export's color space (Settings > Output) and the display \
                     profile. Off shows the developed pixels unconverted, for comparison. The \
                     histogram always shows the export's values.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Display profile",
                display_row,
                Some(display_note),
                cx,
            ))
            .child(Self::pref_group("Image", cx))
            .child(Self::pref_row(
                "Histogram",
                Self::pref_check(
                    "pref-hist",
                    "Show the histogram",
                    s.show_histogram,
                    |s| s.show_histogram = !s.show_histogram,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Clipping",
                Self::stack([
                    Self::pref_check(
                        "pref-clip-lo",
                        "Show clipped shadows in blue",
                        s.clip_shadows,
                        |s| s.clip_shadows = !s.clip_shadows,
                        cx,
                    ),
                    Self::pref_check(
                        "pref-clip-hi",
                        "Show clipped highlights in red",
                        s.clip_highlights,
                        |s| s.clip_highlights = !s.clip_highlights,
                        cx,
                    ),
                ]),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Crop",
                Self::pref_check(
                    "pref-labels",
                    "Show size and resolution",
                    s.show_crop_labels,
                    |s| s.show_crop_labels = !s.show_crop_labels,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group("Panels", cx))
            .child(Self::pref_row(
                "Show",
                Self::stack([
                    Self::pref_check(
                        "pref-right",
                        "Adjustments",
                        s.show_right,
                        |s| s.show_right = !s.show_right,
                        cx,
                    ),
                    Self::pref_check(
                        "pref-strip",
                        "Filmstrip",
                        s.show_filmstrip,
                        |s| s.show_filmstrip = !s.show_filmstrip,
                        cx,
                    ),
                ]),
                None,
                cx,
            ))
            .child(Self::pref_group("Live scan", cx))
            .child(Self::pref_row("Unscanned area", live_effect, None, cx))
            .child(Self::pref_row("Effects quality", quality, None, cx))
            .child(Self::pref_row(
                "Frame rate",
                rate,
                Some(Self::note(rate_hint, cx)),
                cx,
            ))
            .child(Self::pref_row(
                "Scan line",
                Self::pref_check(
                    "pref-glow",
                    "Glow around the scan line",
                    s.glow_line,
                    |s| s.glow_line = !s.glow_line,
                    cx,
                ),
                None,
                cx,
            ))
    }

    /// Minus and plus around the idle limit in minutes.
    fn idle_stepper(&self, cx: &mut Context<Self>) -> Div {
        let minutes = self.settings.idle_minutes;
        div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-idle-less",
                tool_button("pref-idle-less", IconName::Minus, "Shorter")
                    .disabled(minutes <= IDLE_MINUTES.0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_idle(-1, cx))),
            ))
            .child(
                div()
                    .w(px(64.))
                    .text_sm()
                    .text_center()
                    .child(format!("{minutes} min")),
            )
            .child(tid(
                "pref-idle-more",
                tool_button("pref-idle-more", IconName::Plus, "Longer")
                    .disabled(minutes >= IDLE_MINUTES.1)
                    .on_click(cx.listener(|this, _, _, cx| this.step_idle(1, cx))),
            ))
    }

    fn quality_stepper(&self, cx: &mut Context<Self>) -> Div {
        let q = self.settings.export.quality();
        div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-quality-less",
                tool_button("pref-quality-less", IconName::Minus, "Lower quality")
                    .disabled(q <= QUALITY.0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_quality(-1, cx))),
            ))
            .child(
                div()
                    .w(px(64.))
                    .text_sm()
                    .text_center()
                    .child(q.to_string()),
            )
            .child(tid(
                "pref-quality-more",
                tool_button("pref-quality-more", IconName::Plus, "Higher quality")
                    .disabled(q >= QUALITY.1)
                    .on_click(cx.listener(|this, _, _, cx| this.step_quality(1, cx))),
            ))
    }

    fn step_quality(&mut self, by: i32, cx: &mut Context<Self>) {
        let (lo, hi, step) = QUALITY;
        let q = i32::from(self.settings.export.quality()) + by * i32::from(step);
        self.settings.export.quality = q.clamp(i32::from(lo), i32::from(hi)) as u8;
        self.save_settings(cx);
    }

    fn step_idle(&mut self, by: i32, cx: &mut Context<Self>) {
        let m = self.settings.idle_minutes as i32 + by;
        self.settings.idle_minutes = m.clamp(IDLE_MINUTES.0 as i32, IDLE_MINUTES.1 as i32) as u32;
        self.save_settings(cx);
    }

    fn about(&self, cx: &App) -> Div {
        let p = palette(cx);
        div()
            .v_flex()
            .items_center()
            .gap_2()
            .pt_4()
            .child(div().size(px(56.)).rounded(px(14.)).bg(p.accent).flex().items_center().justify_center().child(theme::icon(IconName::Aperture).size(px(32.)).text_color(p.accent_fg)))
            .child(div().text_lg().font_semibold().child("Flexdrum"))
            .child(div().text_xs().text_color(p.muted).child(format!("Version {}", env!("CARGO_PKG_VERSION"))))
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(p.muted)
                    .child("Scanning and film conversion for Flextight scanners. An independent rebuild, not made or endorsed by Hasselblad."),
            )
            // GPL-3.0 section 0 "Appropriate Legal Notices" for an interactive program.
            .child(
                div()
                    .text_xs()
                    .text_center()
                    .text_color(p.muted)
                    .child("Free software under the GNU General Public License, version 3 or later. It comes with no warranty."),
            )
            // jpeg-encoder's IJG license asks for this notice.
            .child(
                div()
                    .text_xs()
                    .text_center()
                    .text_color(p.muted)
                    .child("JPEG export is based in part on the work of the Independent JPEG Group."),
            )
    }
}

/// "from x" to "From x".
fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::AppSettings;
    use flextight::calib_cache::CalPolicy;
    use std::time::Duration;

    #[test]
    fn scanner_prefs_default_to_flexcolor_behavior_and_round_trip() {
        let d = AppSettings::default();
        assert!(!d.calibrate_every_scan && d.include_serial);
        assert_eq!(d.cal_policy(), CalPolicy::default());
        let mut s = d;
        s.calibrate_every_scan = true;
        s.idle_minutes = 25;
        s.include_serial = false;
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(back.calibrate_every_scan && !back.include_serial);
        assert_eq!(back.cal_policy().idle_limit, Duration::from_secs(25 * 60));
    }

    #[test]
    fn max_flexcolor_compat_is_off_by_default_and_persists() {
        let d = AppSettings::default();
        assert!(!d.max_flexcolor_compat);
        let mut s = d;
        s.max_flexcolor_compat = true;
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(back.max_flexcolor_compat);
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": []}"#).unwrap();
        assert!(!old.max_flexcolor_compat);
    }

    #[test]
    fn export_choices_default_to_16_bit_tiff_and_persist() {
        use flexdrum_imaging::document::Rounding8;
        use flexdrum_imaging::export::{Format, OutputSharpening};
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": []}"#).unwrap();
        assert_eq!(old.export.format, Format::Tiff);
        assert_eq!(old.export.bits(), 16);
        assert_eq!(old.export_rounding, Rounding8::Round);
        let mut s = AppSettings::default();
        s.export.format = Format::WebP;
        s.export.quality = 75;
        s.export.long_edge = Some(2048);
        s.export.sharpening = OutputSharpening::High;
        s.export_rounding = Rounding8::Dither;
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.export, s.export);
        assert_eq!(back.export_rounding, Rounding8::Dither);
    }

    #[test]
    fn old_settings_files_get_scanner_defaults_and_a_collapsed_info_section_once() {
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": ["Other"]}"#).unwrap();
        assert!(!old.calibrate_every_scan && old.include_serial);
        assert_eq!(old.idle_minutes, 10);
        assert!(!old.info_section_seen && !old.sharpening_section_seen);
    }

    #[test]
    fn an_old_name_template_becomes_the_default_preset_scans_use() {
        let mut old: AppSettings =
            serde_json::from_str(r#"{"name_template": "{frame}-{n}-{dpi}"}"#).unwrap();
        assert_eq!(old.name_presets.version, 0);
        old.name_presets.migrate(&old.name_template);
        let p = old.name_presets.scan_preset();
        assert_eq!(
            (p.name.as_str(), p.template.as_str()),
            ("Default", "{frame}-{n}-{dpi}")
        );
        // Saved and read again, nothing changes.
        let again: AppSettings =
            serde_json::from_slice(&serde_json::to_vec(&old).unwrap()).unwrap();
        assert_eq!(again.name_presets, old.name_presets);
        // A new install names scans FlexColor's way.
        assert_eq!(
            AppSettings::default().name_presets.scan_preset().template,
            "{frame} {n}"
        );
    }

    #[test]
    fn settings_pane_persists_old_files_open_on_appearance_and_steps_stop_at_the_ends() {
        use super::SettingsPane;
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": ["Other"]}"#).unwrap();
        assert_eq!(old.settings_pane, SettingsPane::Appearance);
        let s = AppSettings {
            settings_pane: SettingsPane::Output,
            ..Default::default()
        };
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.settings_pane, SettingsPane::Output);
        assert_eq!(SettingsPane::Output.step(1), SettingsPane::Viewer);
        assert_eq!(SettingsPane::Appearance.step(-1), SettingsPane::Appearance);
        assert_eq!(SettingsPane::Shortcuts.step(1), SettingsPane::Shortcuts);
    }

    #[test]
    fn shortcut_changes_persist_in_the_settings_file_and_old_files_get_the_defaults() {
        use super::super::shortcuts::{assign, defaults, diff, effective, keys_for};
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": ["Other"]}"#).unwrap();
        assert!(old.shortcuts.is_empty());
        let mut binds = defaults();
        assign(&mut binds, "Scan", Some("secondary-r"), "secondary-k");
        let s = AppSettings {
            shortcuts: diff(&binds),
            ..Default::default()
        };
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.shortcuts, s.shortcuts);
        assert_eq!(
            keys_for(&effective(&back.shortcuts), "Scan"),
            vec!["secondary-k"]
        );
    }
}
