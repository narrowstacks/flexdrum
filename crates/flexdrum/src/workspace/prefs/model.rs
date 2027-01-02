//! Settings kept between runs: what they are, their defaults, and where they are stored.

use std::path::PathBuf;
use std::time::Duration;

use flexdrum_imaging::document::Rounding8;
use flexdrum_imaging::export::ExportSpec;
use flexdrum_imaging::icc::{self, GrayOutput, InputProfile, OutputSpace, ViewAccuracy};
use flexdrum_imaging::workflow::EngineKind;
use flexdrum_library::ConfigDir;
use flextight::calib_cache::CalPolicy;

use crate::icons::IconName;
use crate::naming::NamePresets;
use crate::theme::{Accent, Brightness, Style, TextSize, ViewerSurround};
use crate::units::Units;
use crate::workspace::{EffectsQuality, EffectsRate, LiveEffect};

/// Where per-user files live: holder profiles and app settings.
pub(in crate::workspace) fn config_dir() -> ConfigDir {
    ConfigDir::resolve()
}

/// The scanner input profile the user chose in Settings, copied into the config folder.
pub(in crate::workspace) fn user_profile_path() -> PathBuf {
    config_dir().input_profile()
}

/// The scanner profile for exports: `$FLEXDRUM_INPUT_PROFILE`, else the user's chosen copy,
/// else the 848 profile from a FlexColor install, else Flexdrum's approximate one.
pub(in crate::workspace) fn load_input_profile() -> InputProfile {
    let user = user_profile_path();
    if std::env::var_os(icc::INPUT_PROFILE_ENV).is_none() && user.is_file() {
        match InputProfile::from_file(&user) {
            Ok(p) => return p,
            Err(e) => log::warn!("{}: {e}", user.display()),
        }
    }
    InputProfile::locate(&[])
}

/// The panes of the Settings sheet, in sidebar order: the workflow first (connect, scan, view,
/// color, export), then the rest. Older settings files name the panes of the first layout; serde
/// reads those names as the pane that holds most of their settings now.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum SettingsPane {
    #[default]
    Connect,
    #[serde(alias = "Scanning")]
    Scan,
    #[serde(alias = "Viewer")]
    View,
    Color,
    #[serde(alias = "Output")]
    Export,
    #[serde(alias = "Scanner")]
    ScannerCare,
    #[serde(alias = "Appearance", alias = "Performance")]
    Application,
    Notifications,
    Shortcuts,
    Developer,
}

impl SettingsPane {
    pub const ALL: [SettingsPane; 10] = [
        SettingsPane::Connect,
        SettingsPane::Scan,
        SettingsPane::View,
        SettingsPane::Color,
        SettingsPane::Export,
        SettingsPane::ScannerCare,
        SettingsPane::Application,
        SettingsPane::Notifications,
        SettingsPane::Shortcuts,
        SettingsPane::Developer,
    ];

    /// Stable English name for test ids; never shown.
    pub fn key(self) -> &'static str {
        match self {
            SettingsPane::Connect => "Connect",
            SettingsPane::Scan => "Scan",
            SettingsPane::View => "View",
            SettingsPane::Color => "Color",
            SettingsPane::Export => "Export",
            SettingsPane::ScannerCare => "ScannerCare",
            SettingsPane::Application => "Application",
            SettingsPane::Notifications => "Notifications",
            SettingsPane::Shortcuts => "Shortcuts",
            SettingsPane::Developer => "Developer",
        }
    }

    /// The pane's name in the list.
    pub fn label(self) -> String {
        match self {
            SettingsPane::Connect => crate::t!("prefs-pane-connect"),
            SettingsPane::Scan => crate::t!("prefs-pane-scan"),
            SettingsPane::View => crate::t!("prefs-pane-view"),
            SettingsPane::Color => crate::t!("prefs-pane-color"),
            SettingsPane::Export => crate::t!("prefs-pane-export"),
            SettingsPane::ScannerCare => crate::t!("prefs-pane-scanner-care"),
            SettingsPane::Application => crate::t!("prefs-pane-application"),
            SettingsPane::Notifications => crate::t!("prefs-pane-notifications"),
            SettingsPane::Shortcuts => crate::t!("prefs-pane-shortcuts"),
            SettingsPane::Developer => crate::t!("prefs-pane-developer"),
        }
    }

    /// The heading over the pane's settings.
    pub(super) fn title(self) -> String {
        match self {
            SettingsPane::Shortcuts => crate::t!("prefs-pane-shortcuts-title"),
            p => p.label(),
        }
    }

    /// The sidebar heading that starts a section at this pane, if one does.
    pub(super) fn section(self) -> Option<String> {
        match self {
            SettingsPane::Connect => Some(crate::t!("prefs-section-workflow")),
            SettingsPane::ScannerCare => Some(crate::t!("prefs-section-other")),
            _ => None,
        }
    }

    pub(super) fn icon(self) -> IconName {
        match self {
            SettingsPane::Connect => IconName::Cable,
            SettingsPane::Scan => IconName::ScanLine,
            SettingsPane::View => IconName::Eye,
            SettingsPane::Color => IconName::Contrast,
            SettingsPane::Export => IconName::ImageDown,
            SettingsPane::ScannerCare => IconName::ChartColumn,
            SettingsPane::Application => IconName::Palette,
            SettingsPane::Notifications => IconName::Bell,
            SettingsPane::Shortcuts => IconName::Keyboard,
            SettingsPane::Developer => IconName::Bug,
        }
    }

    /// The pane before or after this one; the ends stay put.
    pub fn step(self, by: isize) -> SettingsPane {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0) as isize;
        Self::ALL[(i + by).clamp(0, Self::ALL.len() as isize - 1) as usize]
    }
}

/// A scanner host the person saved (#549): a name and location of their own, the address, and
/// the secret, which lives in the OS credential store (see `secrets`), never in settings.json.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SavedScanner {
    /// Stays the same for the life of the entry: it keys the secret in the credential store.
    pub id: u32,
    /// The person's own name for it; empty shows the host's own name, then the address.
    pub name: String,
    /// Free text, for example "Darkroom".
    pub location: String,
    /// host or host:port.
    pub address: String,
    /// The name the host announced when it paired, so a found host still matches the entry
    /// after its address changes (DHCP).
    pub host_name: String,
    /// The [`flextight::model::Model::key`] of its scanner at the last connection; empty when not
    /// known. An older host does not announce its scanner.
    pub model: String,
    /// Connect wakes the host when it sleeps (Wake on LAN).
    pub wake: bool,
    /// The hardware address that wakes it, as the host said at the last connection; empty when not
    /// known.
    pub mac: String,
    /// The secret, filled from the credential store when the app starts.
    #[serde(skip)]
    pub secret: String,
}

impl SavedScanner {
    /// The entry now names another computer, perhaps with another scanner.
    pub fn forget_host(&mut self) {
        self.model.clear();
        self.mac.clear();
    }

    /// The name to show: the person's own, else the host's, else the address.
    pub fn display_name(&self) -> &str {
        [&self.name, &self.host_name, &self.address]
            .into_iter()
            .map(|s| s.trim())
            .find(|s| !s.is_empty())
            .unwrap_or("")
    }
}

impl std::fmt::Debug for SavedScanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "SavedScanner({} {:?} {})",
            self.id, self.name, self.address
        )
    }
}

/// The scanner hosts the person saved, and the one used last.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub scanners: Vec<SavedScanner>,
    /// The id of the scanner used last: the default Connect button and the status line. 0 for
    /// none.
    pub current: u32,
    /// The one host address an older settings.json held, kept only until the start moves it
    /// into `scanners`.
    #[serde(rename = "address", skip_serializing_if = "String::is_empty")]
    pub legacy_address: String,
    /// A plain-text secret read from an older settings.json, kept only until the credential
    /// store takes it over (or for good if the store refuses it, so it is not lost).
    #[serde(rename = "secret", skip_serializing_if = "String::is_empty")]
    pub legacy_secret: String,
}

impl std::fmt::Debug for NetworkSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "NetworkSettings({:?}, current {})",
            self.scanners, self.current
        )
    }
}

/// Settings kept between runs (settings.json in the config folder). Missing fields take their
/// defaults, so older files keep working.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Look for a new version once a day (Sparkle, WinSparkle, or our own check on Linux).
    pub check_updates: bool,
    /// When our own update check last got an answer (Unix seconds); Linux only.
    pub update_checked_at: Option<i64>,
    /// The update that the last check found, for the badge in the status bar.
    pub update_found: Option<crate::updates::Found>,
    pub auto_detect_holder: bool,
    /// Read the holder before each job of a batch and stop if it changed. Off: FlexColor does
    /// not re-identify the holder between batch items.
    pub check_holder: bool,
    /// Sweep the focus before each scan (FlexColor's "Enable auto focus on final scan"). On:
    /// on a real 848 it was sharper or equal on 11 of 11 frames (#558). Settings saved before
    /// that keep their value.
    pub autofocus: bool,
    pub brightness: Brightness,
    /// The System theme: Dark or Light as the OS is. New installs start on it; settings saved
    /// before it existed keep their theme (a missing key reads false).
    #[serde(default)]
    pub follow_system: bool,
    pub accent: Accent,
    pub text_size: TextSize,
    /// A user theme by name (Settings > Application); None uses `brightness`.
    pub user_theme: Option<String>,
    pub viewer_surround: ViewerSurround,
    /// Rich or Flat (Settings > Application > Style).
    pub style: Style,
    /// None: Pictures/Flexdrum.
    pub output_dir: Option<PathBuf>,
    /// The scans' file name template before presets; kept in step with the scans' preset.
    pub name_template: String,
    /// File name presets and which ones scans and exports use (`naming::NamePresets`).
    #[serde(default = "NamePresets::unmigrated")]
    pub name_presets: NamePresets,
    /// Deflate-compress TIFF exports (lossless; 3F files are never compressed).
    pub compress_exports: bool,
    /// Exports remember their source scan and setting, so they can be opened and updated in
    /// Flexdrum again (round-trip editing). Off by default; links already in files keep working.
    pub link_exports: bool,
    /// Export format, depth, quality, size and output sharpening.
    pub export: ExportSpec,
    /// How the export size is chosen: its fields in `export` are kept in step (`SizeMode`).
    pub size_mode: SizeMode,
    /// Print size mode: the long edge in mm and the pixels per inch it is printed at.
    pub print_long_mm: f32,
    pub print_ppi: u32,
    /// Application that exports open in (a bundle on macOS, a program elsewhere); None uses the
    /// file's default application.
    pub open_with: Option<PathBuf>,
    /// Open each export in `open_with` (or the default application) when it is written.
    pub open_after_export: bool,
    /// How 16-bit samples become 8-bit ones in 8-bit exports.
    pub export_rounding: Rounding8,
    /// Strict FlexColor 3F saves also write the binary settings tag that FlexColor versions older
    /// than 4.x read (docs/re/3f-format.md 7.3). Flexdrum 3F saves are unchanged.
    pub max_flexcolor_compat: bool,
    /// Color space of RGB TIFF exports.
    pub output_space: OutputSpace,
    /// Gray space of gray (B&W) TIFF exports.
    pub gray_output: GrayOutput,
    /// The photo engine that new previews and scans start with. None is Automatic: Print for
    /// negatives, FlexColor for slides.
    pub photo_engine: Option<EngineKind>,
    pub show_left: bool,
    pub show_right: bool,
    /// Help opens in a window of its own, not docked beside the inspector.
    pub help_window: bool,
    /// Help was open when the app last closed: it opens again at the next start.
    pub help_open: bool,
    pub show_filmstrip: bool,
    pub show_histogram: bool,
    /// Edit shows the full histogram, not the slim strip.
    #[serde(default)]
    pub histogram_full: bool,
    /// The width of the inspector's controls. A small window shows less of it.
    #[serde(default = "inspector_width")]
    pub inspector_width: f32,
    pub show_crop_labels: bool,
    /// Show the preview of a film strip lying down, first frame on the left (issue 751).
    pub strip_across: bool,
    /// Unit of the crop place and size fields, the grid spacing and print sizes.
    pub units: Units,
    /// The UI language as a locale ("de", "pt-BR"); None follows the system. Read once at
    /// startup (`i18n::init`), so a change applies after a restart.
    pub language: Option<String>,
    /// Draw a grid over the image to check straightness.
    pub show_grid: bool,
    /// Which of `units::grid_choices_mm` (or the pixel choices) the grid is spaced at.
    pub grid_spacing: usize,
    /// Show images through the export's conversion, matched to the display's profile. Off shows
    /// developed pixels unconverted, as before color management (for comparison).
    pub manage_display: bool,
    /// Table size of the viewer's one-pass transform to the display (exports are unaffected).
    pub view_accuracy: ViewAccuracy,
    /// Size cap of the cache folder (scans' views and focus maps), GB.
    #[serde(default = "default_cache_gb")]
    pub cache_gb: u32,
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
    /// A scanner on another machine (Settings > Connect > Network scanner).
    pub network: NetworkSettings,
    /// The Flextights the person plans to use, as `Model::key`s in the order chosen. Empty until
    /// they answer; see `workspace/scanner_models.rs`.
    pub scanners: Vec<String>,
    /// The Flextights the app selected in `scanners` because they were plugged in, or saw there.
    /// Each is selected for the person once: one they take out again stays out.
    #[serde(default)]
    pub scanners_found: Vec<String>,
    /// The ones in `scanners` that the app only guessed: an older scanner tells its model once it
    /// connects, and the connection corrects them.
    #[serde(default)]
    pub scanners_guessed: Vec<String>,
    /// Linux: the person hid the toolbar's reminder to set up scanner access.
    #[serde(default)]
    pub scanner_access_hidden: bool,
    /// The user went through the start of the welcome guide, or an earlier version showed the
    /// guide or the firmware sheet on a first launch.
    #[serde(default)]
    pub firmware_intro_seen: bool,
    /// The user agreed to the beta notice at the start of the welcome guide.
    pub beta_notice_agreed: bool,
    /// The user hid the Dust section's offer of the AI detector. Settings still has it.
    pub ai_dust_notice_hidden: bool,
    /// Turn new scans upright, when automatic rotation is downloaded.
    pub auto_rotate: bool,
    /// The user hid Edit's offer of automatic rotation. Settings still has it.
    pub auto_rotate_notice_hidden: bool,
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
    /// The Output levels section starts collapsed once, like Sharpening.
    #[serde(default)]
    pub output_levels_section_seen: bool,
    /// The user's changes to the keyboard shortcuts.
    pub shortcuts: crate::workspace::shortcuts::Overrides,
    /// The Settings pane shown last, shown again when Settings opens.
    pub settings_pane: SettingsPane,
    /// Film base kept around each detected frame, mm (negative trims into the picture).
    pub frame_margin_mm: f32,
    /// Detected frames carry their skew, so their scans come out straightened.
    pub straighten_frames: bool,
    /// Auto Adjust runs on each crop drawn on a preview (FlexColor's "Auto after new crop").
    #[serde(default)]
    pub auto_on_new_crop: bool,
    /// Saved neutrals to apply to other pictures (FlexColor's neutralization presets).
    #[serde(default)]
    pub neutral_presets: Vec<NeutralPreset>,
    /// The roll new scans join (its id in the config folder's Rolls), if any.
    pub current_roll: Option<String>,
    /// The last batch scanned onto the current roll: a batch that differs starts a new roll.
    #[serde(default)]
    pub roll_batch: Option<crate::workspace::roll_break::RollBatch>,
    /// Animations play (Settings > Application). Off, the app draws as with the system's
    /// reduced motion.
    #[serde(default = "yes")]
    pub animations: bool,
    /// The mode shown last (Scan, Library, Edit).
    #[serde(default)]
    pub mode: crate::workspace::Mode,
    /// The inspector tab shown last.
    #[serde(default)]
    pub inspector_tab: crate::workspace::inspector::InspectorTab,
    /// Before the rail, Edit showed a group of tools ("Tone"): read from an older file only.
    #[serde(default, skip_serializing)]
    pub develop_group: Option<String>,
    /// The tools of Edit that are open.
    #[serde(default)]
    pub open_tools: crate::workspace::tools::OpenTools,
    /// The named sets of open tools.
    #[serde(default)]
    pub tool_sets: crate::workspace::tools::ToolSets,
    /// The cards of `open_tools` show; Hide Panels hides them.
    #[serde(default = "yes")]
    pub show_cards: bool,
    /// File > Open Recent: the 3F files last opened or saved, newest first (issue 754).
    #[serde(default)]
    pub recent_files: Vec<std::path::PathBuf>,
    /// The Library grid's cell size, a step of `library::cell_size::SIZES` (issue 756).
    #[serde(default = "crate::workspace::library_cell_default")]
    pub library_cell: usize,
    /// The order of the scans in the Library (issue 592).
    #[serde(default)]
    pub library_sort: flexdrum_library::Sort,
    /// The panels that Tab hid, to show again with the next Tab, also after a restart
    /// (issue 758). None while nothing is hidden.
    #[serde(default)]
    pub hidden_panels: Option<crate::workspace::hide_panels::Panels>,
    /// Sections were set once to the tabbed inspector's defaults: Adjust, Negative and
    /// Sharpening open; Output, Roll and Info collapsed. After that the user's choice is kept.
    #[serde(default)]
    pub section_defaults_v2: bool,
    /// The Info tab's Scan details section was opened once (issue 726), so the tab does not
    /// open with every section collapsed. After that the user's choice is kept.
    #[serde(default)]
    pub section_defaults_v3: bool,
    /// The histogram started as one line in Scan once (issue 712). After that the user's choice
    /// is kept.
    #[serde(default)]
    pub section_defaults_v4: bool,
    /// What to tell the user about an unattended batch (Settings > Notifications).
    #[serde(default)]
    pub notify: NotifySettings,
    /// Debugging and bug-report aids (Settings > Developer).
    #[serde(default)]
    pub dev: DevSettings,
    /// Settings > Scanner care: what the statistics show, and cleaning reminders.
    #[serde(default)]
    pub stats: StatsSettings,
    /// Unattended raw scanning and batch export (Scan 3F and Batch Save in FlexColor).
    #[serde(default)]
    pub batch: BatchSettings,
    /// The performance profile and the knobs it sets (Settings > Application).
    #[serde(default)]
    pub performance: crate::performance::Performance,
    /// The user's own export presets (`flexdrum_library::presets`; `flexctl` reads them too).
    #[serde(default)]
    pub export_presets: Vec<flexdrum_library::presets::ExportPreset>,
    /// The preset the export sheet used last; empty starts from Settings.
    #[serde(default)]
    pub export_last: String,
    /// The presets ticked beside `export_last`, for several files in one export.
    #[serde(default)]
    pub export_also: Vec<String>,
    /// The settings of the last export that used no preset as it is ("Last used" in the
    /// export sheet). Not a preset: `flexctl` does not list it.
    #[serde(default)]
    pub export_last_used: Option<flexdrum_library::presets::ExportPreset>,
}

/// Settings > Scanner care. Reminders are off until the user sets one.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct StatsSettings {
    pub period: flexdrum_library::stats::Period,
    /// What the breakdown groups by.
    pub by: flexdrum_library::stats::Dimension,
    /// Count the simulator's passes too (they are always recorded, flagged).
    pub include_simulator: bool,
    /// Remind to clean the drum and glass every this many scans; 0 is off.
    pub clean_every_scans: u32,
    /// And every this many days; 0 is off.
    pub clean_every_days: u32,
}

impl Default for StatsSettings {
    fn default() -> Self {
        StatsSettings {
            period: flexdrum_library::stats::Period::Month,
            by: flexdrum_library::stats::Dimension::Resolution,
            include_simulator: false,
            clean_every_scans: 0,
            clean_every_days: 0,
        }
    }
}

/// A saved neutral (FlexColor's neutralization preset, made from the shown picture): the classic
/// engine's neutral point (8-bit, the Gray key) or the Print and Flat engines' balance offsets.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NeutralPreset {
    pub name: String,
    /// Made with the classic engine (a neutral point) rather than Print or Flat (a balance).
    pub classic: bool,
    pub values: [f32; 3],
}

/// Scan 3F and batch export choices, kept between sessions.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BatchSettings {
    /// Run Detect Frames on every new preview (Settings > Scan).
    pub detect_after_preview: bool,
    /// Fit each negative scan on its own instead of one roll fit over a batch's scans (#319).
    pub fit_each_scan_alone: bool,
    /// Largest 3F a scan may write, MB (decimal); None for no limit.
    pub size_limit_mb: Option<u32>,
    /// The export preset a batch export uses (`flexdrum_library::presets`); empty follows
    /// `export_preset`.
    pub preset: String,
    /// More presets the batch uses beside `preset`, for several files from each scan.
    pub also: Vec<String>,
    /// What a batch export wrote before presets, read from old settings files.
    pub export_preset: crate::workspace::batch_export::LegacyBatchPreset,
}

impl BatchSettings {
    /// The size limit in bytes.
    pub fn max_bytes(&self) -> Option<u64> {
        self.size_limit_mb.map(|mb| u64::from(mb) * 1_000_000)
    }
}

/// How much the performance overlay shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PerfOverlay {
    #[default]
    Off,
    /// Frame rate and frame time.
    Fps,
    /// And a graph of the last frames' times.
    Graph,
    /// And the work behind them: tiles, images, memory, jobs.
    Full,
}

impl PerfOverlay {
    pub const ALL: [PerfOverlay; 4] = [
        PerfOverlay::Off,
        PerfOverlay::Fps,
        PerfOverlay::Graph,
        PerfOverlay::Full,
    ];

    /// Stable English name for test ids; never shown.
    pub fn key(self) -> &'static str {
        match self {
            PerfOverlay::Off => "Off",
            PerfOverlay::Fps => "FPS",
            PerfOverlay::Graph => "Graph",
            PerfOverlay::Full => "Full",
        }
    }

    pub fn label(self) -> String {
        match self {
            PerfOverlay::Off => crate::t!("prefs-perf-overlay-off"),
            PerfOverlay::Fps => crate::t!("prefs-perf-overlay-fps"),
            PerfOverlay::Graph => crate::t!("prefs-perf-overlay-graph"),
            PerfOverlay::Full => crate::t!("prefs-perf-overlay-full"),
        }
    }
}

/// Settings > Developer. Everything is off by default except the error and warning log and
/// redacting paths from diagnostics.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DevSettings {
    pub perf_overlay: PerfOverlay,
    /// Outline each full-resolution tile in the viewer.
    pub tile_bounds: bool,
    /// Ring each region in a new color whenever it draws again.
    pub flash_repaints: bool,
    /// Log viewer frames slower than `perf::SLOW_FRAME` to build.
    pub warn_slow_frames: bool,
    /// What the log file keeps; see `crate::logging`.
    pub log: crate::logging::LogConfig,
    /// Leave the home folder and user name out of copied and saved diagnostics.
    pub redact_paths: bool,
    /// Record every command to this computer's scanner from the next connection on. Never saved:
    /// recordings are large, so each start of the app begins with it off.
    #[serde(skip)]
    pub record_scanner: bool,
}

impl Default for DevSettings {
    fn default() -> Self {
        DevSettings {
            perf_overlay: PerfOverlay::Off,
            tile_bounds: false,
            flash_repaints: false,
            warn_slow_frames: false,
            log: Default::default(),
            redact_paths: true,
            record_scanner: false,
        }
    }
}

/// How the export size is chosen (Settings > Export).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SizeMode {
    /// A long edge in pixels (`ExportSpec::long_edge`), or full size.
    #[default]
    Pixels,
    /// A percent of the image's size (`ExportSpec::scale_percent`).
    Percent,
    /// A printed long edge at a resolution, which sets the long edge in pixels.
    Print,
}

/// Which job notifications to show; see `crate::notify`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct NotifySettings {
    /// A batch finished.
    pub done: bool,
    /// A job failed.
    pub failed: bool,
    /// The scanner made no progress for `stall_minutes`.
    pub stalled: bool,
    /// The scanner went away during a batch.
    pub disconnected: bool,
    /// The holder changed during a batch.
    pub holder: bool,
    /// Stay quiet while Flexdrum is the frontmost app.
    pub background_only: bool,
    /// Play the system notification sound.
    pub sound: bool,
    /// Play a sound when a batch of scans ends, even with its notification off. FlexColor has
    /// no such sound (its audio is the focus meter's tone), so it starts off.
    pub finish_sound: bool,
    /// Show the number of failed jobs on the Dock icon.
    pub badge: bool,
    pub stall_minutes: u32,
}

/// Range of the stall time setting, in minutes.
pub const STALL_MINUTES: (u32, u32) = (1, 60);

impl Default for NotifySettings {
    fn default() -> Self {
        NotifySettings {
            done: true,
            failed: true,
            stalled: true,
            disconnected: true,
            holder: true,
            background_only: false,
            sound: true,
            finish_sound: false,
            badge: true,
            stall_minutes: 5,
        }
    }
}

impl NotifySettings {
    pub fn prefs(&self) -> crate::notify::Prefs {
        crate::notify::Prefs {
            done: self.done,
            failed: self.failed,
            stalled: self.stalled,
            disconnected: self.disconnected,
            holder: self.holder,
            background_only: self.background_only,
            stall_after: Duration::from_secs(u64::from(self.stall_minutes) * 60),
        }
    }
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
    /// Brings the export spec in step with `size_mode` and its choices: only the chosen mode's
    /// fields stay set.
    pub fn apply_size_mode(&mut self) {
        let e = &mut self.export;
        match self.size_mode {
            SizeMode::Pixels => {
                e.scale_percent = None;
                e.ppi = None;
            }
            SizeMode::Percent => {
                e.scale_percent = Some(e.scale_percent.unwrap_or(50).clamp(1, 99));
                e.long_edge = None;
                e.ppi = None;
            }
            SizeMode::Print => {
                let px = self.print_long_mm / 25.4 * self.print_ppi as f32;
                e.scale_percent = None;
                e.long_edge = Some(px.round().max(1.0) as u32);
                e.ppi = Some(self.print_ppi);
            }
        }
    }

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
            check_updates: true,
            update_checked_at: None,
            update_found: None,
            auto_detect_holder: true,
            check_holder: false,
            autofocus: true,
            brightness: Brightness::Dark,
            follow_system: true,
            accent: Accent::Amber,
            text_size: TextSize::Normal,
            user_theme: None,
            viewer_surround: ViewerSurround::default(),
            style: Style::Flat,
            output_dir: None,
            name_template: "{frame} {n}".into(),
            name_presets: NamePresets::default(),
            compress_exports: true,
            link_exports: false,
            export: ExportSpec::default(),
            export_presets: Vec::new(),
            export_last: String::new(),
            export_also: Vec::new(),
            export_last_used: None,
            size_mode: SizeMode::Pixels,
            print_long_mm: 200.0,
            print_ppi: 300,
            open_with: None,
            open_after_export: false,
            export_rounding: Rounding8::Round,
            max_flexcolor_compat: false,
            output_space: OutputSpace::default(),
            gray_output: GrayOutput::default(),
            photo_engine: None,
            show_left: true,
            show_right: true,
            help_window: false,
            help_open: false,
            show_filmstrip: true,
            show_histogram: true,
            histogram_full: false,
            inspector_width: inspector_width(),
            show_crop_labels: true,
            strip_across: true,
            units: Units::default(),
            language: None,
            show_grid: false,
            grid_spacing: 1,
            manage_display: true,
            view_accuracy: ViewAccuracy::default(),
            cache_gb: default_cache_gb(),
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
            network: NetworkSettings::default(),
            scanners: Vec::new(),
            scanners_found: Vec::new(),
            scanners_guessed: Vec::new(),
            scanner_access_hidden: false,
            firmware_intro_seen: false,
            beta_notice_agreed: false,
            ai_dust_notice_hidden: false,
            auto_rotate: true,
            auto_rotate_notice_hidden: false,
            info_section_seen: true,
            live_effect: LiveEffect::default(),
            glow_line: true,
            effects_quality: EffectsQuality::default(),
            effects_rate: EffectsRate::default(),
            sharpening_section_seen: true,
            negative_section_seen: true,
            output_levels_section_seen: false,
            shortcuts: Default::default(),
            settings_pane: SettingsPane::default(),
            frame_margin_mm: 0.0,
            straighten_frames: true,
            auto_on_new_crop: false,
            neutral_presets: Vec::new(),
            current_roll: None,
            roll_batch: None,
            animations: true,
            mode: Default::default(),
            inspector_tab: Default::default(),
            develop_group: Default::default(),
            open_tools: Default::default(),
            tool_sets: Default::default(),
            show_cards: true,
            recent_files: Vec::new(),
            library_cell: crate::workspace::library_cell_default(),
            library_sort: Default::default(),
            hidden_panels: None,
            section_defaults_v2: false,
            section_defaults_v3: false,
            section_defaults_v4: false,
            notify: NotifySettings::default(),
            dev: DevSettings::default(),
            stats: StatsSettings::default(),
            batch: BatchSettings::default(),
            performance: Default::default(),
        }
    }
}

/// The conversion for negatives in a file from before the default photo engine, when it was not the
/// default of that time.
fn engine_before_photo_engine(file: &serde_json::Value) -> Option<EngineKind> {
    if file.get("photo_engine").is_some() {
        return None;
    }
    let old: EngineKind = serde_json::from_value(file.get("default_engine")?.clone()).ok()?;
    (old != EngineKind::Print).then_some(old)
}

impl AppSettings {
    fn path() -> PathBuf {
        config_dir().settings()
    }

    pub fn load() -> AppSettings {
        let bytes = std::fs::read(Self::path()).ok();
        let value: Option<serde_json::Value> = bytes
            .as_deref()
            .and_then(|b| serde_json::from_slice(b).ok());
        // A file from before the performance profile.
        let unprofiled = value
            .as_ref()
            .is_some_and(|v| v.get("performance").is_none());
        let old_engine = value.as_ref().and_then(engine_before_photo_engine);
        let not_asked = value.as_ref().is_some_and(before_scanner_question);
        let mut s: AppSettings = value
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        if old_engine.is_some() {
            s.photo_engine = old_engine;
        }
        if not_asked {
            s.scanners = vec![flextight::model::Model::F848.key().into()];
        }
        if unprofiled {
            crate::performance::migrate(&mut s);
        }
        s.open_old_group();
        // The presets (and the migration of a pre-preset file) come from the shared reader.
        s.name_presets = flexdrum_library::settings::name_presets(bytes.as_deref().unwrap_or(&[]));
        (s.output_space, s.gray_output) =
            super::profiles::resolve_output_profiles(s.output_space, s.gray_output);
        s
    }

    /// The group of tools that a file from before the rail names opens its first tool.
    fn open_old_group(&mut self) {
        if let Some(group) = self.develop_group.take() {
            self.open_tools.current =
                Some(crate::workspace::tools::Tool::first_of_old_group(&group));
        }
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config_dir().root());
        if let Ok(j) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(Self::path(), j);
        }
    }
}

/// A settings file from before the app asked for the scanner. The app knew only the 848, so that
/// is the scanner its user has.
fn before_scanner_question(file: &serde_json::Value) -> bool {
    file.get("scanners").is_none()
}

/// Cache sizes offered in Settings, GB.
pub const CACHE_GB: [u32; 5] = [1, 2, 5, 10, 20];

fn inspector_width() -> f32 {
    crate::workspace::panels::RIGHT_W.into()
}

fn default_cache_gb() -> u32 {
    (flexdrum_library::cache::DEFAULT_CAP_BYTES >> 30) as u32
}

impl AppSettings {
    /// The cache folder's size cap, bytes.
    pub fn cache_bytes(&self) -> u64 {
        u64::from(self.cache_gb) << 30
    }
}

/// serde default for switches that start on.
fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::{AppSettings, SizeMode};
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
    fn only_a_file_without_the_scanner_question_gets_the_848() {
        let old = serde_json::json!({ "collapsed": [] });
        assert!(super::before_scanner_question(&old));
        // Asked and not answered yet stays so.
        let new = serde_json::to_value(AppSettings::default()).unwrap();
        assert!(!super::before_scanner_question(&new));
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
    fn size_modes_set_only_their_own_export_fields() {
        use crate::units::Units;
        let mut s = AppSettings {
            size_mode: SizeMode::Print,
            print_long_mm: 254.0,
            print_ppi: 300,
            ..AppSettings::default()
        };
        s.apply_size_mode();
        assert_eq!(s.export.long_edge, Some(3000));
        assert_eq!(s.export.ppi, Some(300));
        assert_eq!(s.export.scale_percent, None);
        s.size_mode = SizeMode::Percent;
        s.apply_size_mode();
        assert_eq!(s.export.long_edge, None);
        assert_eq!(s.export.ppi, None);
        assert_eq!(s.export.scale_percent, Some(50));
        s.size_mode = SizeMode::Pixels;
        s.apply_size_mode();
        assert_eq!(s.export.scale_percent, None);
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.size_mode, SizeMode::Pixels);
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": []}"#).unwrap();
        assert_eq!(old.units, Units::Mm);
        assert!(!old.show_grid && !old.open_after_export && old.open_with.is_none());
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
    fn settings_pane_persists_old_files_open_on_connect_and_steps_stop_at_the_ends() {
        use super::SettingsPane;
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": ["Other"]}"#).unwrap();
        assert_eq!(old.settings_pane, SettingsPane::Connect);
        let s = AppSettings {
            settings_pane: SettingsPane::Export,
            ..Default::default()
        };
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.settings_pane, SettingsPane::Export);
        assert_eq!(SettingsPane::View.step(1), SettingsPane::Color);
        assert_eq!(SettingsPane::Connect.step(-1), SettingsPane::Connect);
        assert_eq!(SettingsPane::Shortcuts.step(1), SettingsPane::Developer);
        assert_eq!(SettingsPane::Developer.step(1), SettingsPane::Developer);
    }

    #[test]
    fn a_group_of_tools_from_an_older_file_opens_its_first_tool() {
        use crate::workspace::tools::Tool;
        let read = |json: &str| {
            let mut s: AppSettings = serde_json::from_str(json).unwrap();
            s.open_old_group();
            s.open_tools.current
        };
        assert_eq!(read(r#"{"develop_group": "Tone"}"#), Some(Tool::Levels));
        assert_eq!(read(r#"{"develop_group": "Color"}"#), Some(Tool::Balance));
        assert_eq!(read("{}"), Some(Tool::Film));
        // Nothing open is a choice too, and a tool that this version does not know is none.
        assert_eq!(read(r#"{"open_tools": {"current": null}}"#), None);
        assert_eq!(read(r#"{"open_tools": {"current": "Glow"}}"#), None);
        let s = serde_json::to_string(&AppSettings::default()).unwrap();
        assert!(!s.contains("develop_group"));
    }

    #[test]
    fn panes_saved_by_the_first_layout_open_where_their_settings_went() {
        use super::SettingsPane;
        for (old, new) in [
            ("Appearance", SettingsPane::Application),
            ("Scanning", SettingsPane::Scan),
            ("Scanner", SettingsPane::ScannerCare),
            ("Output", SettingsPane::Export),
            ("Viewer", SettingsPane::View),
            ("Performance", SettingsPane::Application),
            ("Notifications", SettingsPane::Notifications),
        ] {
            let json = format!(r#"{{"settings_pane": "{old}"}}"#);
            let s: AppSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(s.settings_pane, new, "{old}");
        }
    }

    #[test]
    fn old_settings_files_get_the_default_notifications_and_partial_ones_fill_in() {
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": []}"#).unwrap();
        assert_eq!(old.notify, super::NotifySettings::default());
        assert_eq!(old.notify.prefs(), crate::notify::Prefs::default());
        let part: AppSettings =
            serde_json::from_str(r#"{"notify": {"done": false, "stall_minutes": 9}}"#).unwrap();
        assert!(!part.notify.done && part.notify.failed && part.notify.stalled);
        assert_eq!(part.notify.prefs().stall_after, Duration::from_secs(540));
    }

    #[test]
    fn developer_options_are_off_by_default_and_persist() {
        use super::{DevSettings, PerfOverlay};
        use crate::logging::Level;
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": []}"#).unwrap();
        assert_eq!(old.dev, DevSettings::default());
        let d = &old.dev;
        assert_eq!(d.perf_overlay, PerfOverlay::Off);
        assert!(!d.tile_bounds && !d.flash_repaints && !d.warn_slow_frames);
        assert!(!d.log.scsi_trace && d.redact_paths);
        assert_eq!(d.log.level, Level::Warn);
        let mut s = AppSettings::default();
        s.dev.perf_overlay = PerfOverlay::Graph;
        s.dev.tile_bounds = true;
        s.dev.log.level = Level::Trace;
        s.dev.log.scsi_trace = true;
        s.dev.log.imaging = false;
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.dev, s.dev);
    }

    #[test]
    fn scanner_stats_choices_default_to_real_scanners_without_reminders_and_persist() {
        use flexdrum_library::stats::{Dimension, Period};
        let old: AppSettings = serde_json::from_str(r#"{"collapsed": []}"#).unwrap();
        assert_eq!(old.stats, super::StatsSettings::default());
        assert!(!old.stats.include_simulator);
        assert_eq!(
            (old.stats.clean_every_scans, old.stats.clean_every_days),
            (0, 0)
        );
        let mut s = AppSettings::default();
        s.stats.period = Period::All;
        s.stats.by = Dimension::Stock;
        s.stats.include_simulator = true;
        s.stats.clean_every_scans = 50;
        let back: AppSettings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.stats, s.stats);
    }

    #[test]
    fn shortcut_changes_persist_in_the_settings_file_and_old_files_get_the_defaults() {
        use crate::workspace::shortcuts::{assign, defaults, diff, effective, keys_for};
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

    /// A file from before the default photo engine keeps a conversion that the person chose for
    /// negatives. Print was the default, so it becomes Automatic.
    #[test]
    fn an_old_negative_conversion_becomes_the_photo_engine() {
        use flexdrum_imaging::workflow::EngineKind;
        let old =
            |text: &str| super::engine_before_photo_engine(&serde_json::from_str(text).unwrap());
        assert_eq!(
            old(r#"{"default_film": "BwNegative", "default_engine": "Flat"}"#),
            Some(EngineKind::Flat)
        );
        assert_eq!(
            old(r#"{"default_engine": "Classic"}"#),
            Some(EngineKind::Classic)
        );
        assert_eq!(old(r#"{"default_engine": "Print"}"#), None);
        assert_eq!(old("{}"), None);
        // The new setting wins, also when it is Automatic.
        assert_eq!(
            old(r#"{"default_engine": "Flat", "photo_engine": null}"#),
            None
        );
        let json = serde_json::to_value(AppSettings::default()).unwrap();
        assert!(json["photo_engine"].is_null() && json.get("photo_engine").is_some());
    }
}
