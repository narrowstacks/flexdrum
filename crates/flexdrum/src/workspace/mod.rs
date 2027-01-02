//! The single main window: toolbar, frames on the left, the image in the middle with crops drawn
//! on the preview, adjustments on the right, the filmstrip of open documents at the bottom.
//!
//! State and behavior live here; drawing is split by area: `panels` (toolbar, side panels,
//! filmstrip, status bar), `viewer` (image, crops, zoom, compare, histogram), `prefs`
//! (preferences and about sheets, settings file, file-name templates) and `menus` (actions,
//! shortcuts, the menu bar).

mod adjust;
mod ai_dust;
mod appearance;
mod appearance_preview;
mod auto_rotate;
mod balance;
mod batch_export;
mod batch_roll;
mod batch_start;
pub mod cli_tool;
mod contact_sheet;
pub mod control;
mod crop_entry;
mod crop_pick;
mod cube_look;
pub(crate) use library::cell_size::default as library_cell_default;
mod best_dpi;
mod debug_state;
mod densitometer;
mod detail;
mod disk_space;
mod documents;
mod downloads;
mod drawer;
mod dust;
mod dx;
mod empty_states;
mod export_draft;
mod export_sheet;
mod file_default;
mod file_drop;
mod filmstrip;
mod find;
mod firmware;
mod focus;
mod focus_check;
mod frames;
mod full_dust;
mod full_view;
mod fx;
mod grid;
mod help_panel;
mod help_topics;
mod help_window;
pub(crate) mod hide_panels;
mod holder_popover;
mod holders;
mod host_compat;
mod info;
mod inspector;
mod inspector_width;
mod job_failure;
mod job_log;
mod job_pill;
mod job_plan;
mod last_crops;
mod levels_editor;
mod library;
mod live;
mod live_view;
mod main_window;
mod menus;
mod message_details;
mod mode;
mod motion;
mod names;
mod nav_shortcuts;
mod negative;
mod network;
mod noise;
mod notifications;
mod onboarding;
mod one_preview;
mod open_in_app;
mod open_urls;
mod panels;
mod partial_scan;
mod paste_sheet;
mod perf_overlay;
pub mod pick;
mod prefs;
mod recent;
mod regions;
#[cfg(feature = "ui-test")]
pub mod render_hold;
mod rendering;
mod rescan;
mod reset;
mod ridgelines;
mod roll;
mod roll_break;
mod roundtrip;
mod save_export;
mod saved_scanners;
mod scan_crop;
mod scan_jobs;
mod scan_progress;
mod scanner_access;
mod scanner_driver;
mod scanner_models;
mod scanner_search;
mod selective_color;
mod session_events;
mod settings_links;
mod setup_preview;
mod setup_sheet;
mod setups;
mod sharing;
mod sharpening;
mod shortcut_editor;
mod shortcuts;
mod side_panel;
mod stats;
mod status;
mod strip_menu;
mod strip_view;
mod survey;
mod target;
mod tasks;
pub mod testid;
mod tile_view;
pub use mode::Mode;
mod tone;
mod toolbar;
pub(crate) mod tools;
mod updates;
mod value_entry;
mod view_more;
mod viewer;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use flexdrum_imaging::develop::{EngineKind, Film};
use flexdrum_imaging::document::{Flavor, ScanDocument};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::knobs::{KNOBS, Knob, KnobId};
use flexdrum_imaging::paste::PasteGroups;
use flexdrum_imaging::reference::{Picture, Placement};
use flexdrum_imaging::settings::ImageSetting;
use flextight::frames::Frame;
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::*;

use crate::batch::{Crop, Orient, Resolution};
pub(crate) use crate::doc::Aspect;
use crate::doc::{BeforeKind, Clip, Kind, OpenDoc, Step};
use crate::holder_editor::{HolderEditor, Profiles};
use crate::render::{self, HistSource, Histogram};
use crate::session::{Command, Session};

pub use appearance::apply_look;
pub use live::{EffectsQuality, EffectsRate, LiveEffect};
pub use main_window::{open_main_window, reset_menus_when_closed, show_main_window};
pub use menus::{MOD, bind_keys, menus};
pub use open_urls::{listen_for_open_requests, queue_open_paths, queue_open_urls};
use prefs::config_dir;
pub use prefs::{AppSettings, NetworkSettings, SavedScanner};

#[derive(Clone, Debug, PartialEq)]
enum SaveState {
    /// Never written (previews, imported files).
    None,
    Saving,
    Saved,
    Failed(String),
}

/// What a "before" was rendered for: the choice, the film type its defaults were for, and the
/// scan's crop ([`OpenDoc::shown_crop`]).
#[derive(Clone, Copy, PartialEq)]
struct BeforeOf {
    kind: BeforeKind,
    /// The reference's address, for [`BeforeKind::Reference`].
    reference: Option<usize>,
    film: Film,
    crop: Option<([u64; 4], i64)>,
    /// It renders without its LUT, which can be loaded later.
    lut_missing: bool,
}

/// An open document as the window holds it: the document and its edit history, plus what the
/// window renders and saves for it.
struct Doc {
    open: OpenDoc,
    /// The tools whose eye is off.
    tools_off: tools::ToolsOff,
    rendered: Option<Arc<RenderImage>>,
    histogram: Option<Arc<Histogram>>,
    /// The rendered picture's subsample in the output space, for the histogram of a crop.
    output: Option<Arc<Image>>,
    /// The picture before its curves, for the histogram behind the curve editor.
    curve_ref: Option<rendering::CurveRef>,
    rendering_curve_ref: bool,
    /// The picture before its levels, as the film lies, for the histogram over them.
    levels_input: Option<rendering::CurveRef>,
    making_levels_input: bool,
    /// The last histogram of a crop or of raw data, with what it was counted from.
    hist_cache: RefCell<Option<(HistKey, Arc<Histogram>)>>,
    clipping: Option<render::Clipping>,
    dust: Option<render::DustOverlay>,
    /// What `dust` was made for; a draft without dust repair keeps it while it still fits.
    dust_for: Option<flexdrum_imaging::develop::MaskKey>,
    /// The scan's focus map and peaking, measured once when first needed.
    focus: Option<Arc<render::Focus>>,
    measuring_focus: bool,
    /// The lowest dpi that holds the scan's detail, when it was asked for.
    best_dpi: best_dpi::BestDpi,
    /// The full pixels are being read back from the file, or could not be (why).
    pixels: PixelLoad,
    /// The view is only the small preview stored in the file (`scan_cache::open_quick`), until the
    /// full pixels are read.
    quick: bool,
    /// It has been so for long enough to show a spinner.
    slow: bool,
    /// When the document was last shown (or opened): the memory budget keeps recent scans.
    seen: std::time::Instant,
    /// The focus map and peaking as last drawn; `drawing_focus` while a newer one is drawn.
    focus_overlay: Option<render::FocusOverlay>,
    drawing_focus: bool,
    /// `rendered` as dimmed gray under the focus map, with the `rendered` it was made from.
    focus_backdrop: Option<(Arc<RenderImage>, Arc<RenderImage>)>,
    drawing_backdrop: bool,
    /// The half-size draft of the view that slider drags render.
    view_cache: render::ViewCache,
    /// The dust repairs renders of the view, its draft and its tiles keep for the next.
    repairs: render::RepairCache,
    /// The working copy's dust repair made from the whole scan's.
    full_dust: full_dust::FullDust,
    /// Why the AI dust detector could not run on this scan.
    ai_dust_failed: Option<flexdrum_imaging::dust_ai::Error>,
    /// The turn that automatic rotation gave this scan.
    auto_turned: Option<auto_rotate::Turned>,
    /// The render key of `rendered`: its setting, view color, and whether it is a draft.
    rendered_key: u64,
    rendering: bool,
    /// The [`viewer::display_size`] of the setting that `rendered` is of.
    rendered_size: Option<(f32, f32)>,
    /// While `rendered` is still of the other crop view (see [`Doc::set_cropping`]).
    stale_view: Option<StaleView>,
    before: Option<Arc<RenderImage>>,
    /// What `before` shows.
    before_for: Option<BeforeOf>,
    rendering_before: bool,
    /// The picture this was last matched to and where it lies on the scan, for before/after.
    /// Kept until the document closes.
    reference: Option<Arc<(Picture, Placement)>>,
    save: SaveState,
    /// The flavor of this session's last write of the document (any destination).
    written: Option<Flavor>,
    /// No file holds the whole scan, see [`Self::unwritten`].
    only_copy: bool,
    /// Pictures of a preview's crops for the filmstrip, cut from `rendered`: per crop, what
    /// it was cut from and how, and the picture.
    crop_thumbs: RefCell<Vec<Option<CropThumb>>>,
    /// See [`Doc::film_image`]: the render it was made from, and the picture.
    film_image: RefCell<Option<(Arc<RenderImage>, Arc<RenderImage>)>>,
    /// Full-resolution tiles for zoom past the view's resolution.
    tiles: crate::tiles::Tiles,
    /// Full-resolution tiles of `before`, and what they render: `before`'s key (its setting's
    /// and the view color's), setting and full size. Set with `before`.
    before_tiles: crate::tiles::Tiles,
    before_setting: Option<(u64, ImageSetting, (usize, usize))>,
    /// `rendered` box-filtered down for the navigator.
    nav_thumb: Option<Arc<RenderImage>>,
    /// Opened from a file or the Library, not made by this session's scans: the Scan mode's
    /// filmstrip leaves it out.
    opened: bool,
}

/// How `rendered` was shown before its scan's crop view opened or closed. The viewer keeps it so
/// until the picture for the new view lands, or the old one would show stretched to the new shape.
#[derive(Clone, Copy)]
struct StaleView {
    /// [`Doc::rendered_size`].
    size: (f32, f32),
    /// The crop box that it had, as shown.
    crop: Option<Crop>,
}

/// What a cached histogram of a crop or of raw data was counted from.
#[derive(Clone, Copy, PartialEq)]
struct HistKey {
    source: HistSource,
    /// The render it counted (0 for raw data).
    render: u64,
    /// The region, as the bits of x, y, width, height.
    rect: [u32; 4],
    /// The working copy it counted.
    view: usize,
}

/// Reading a document's full pixels back from its file.
#[derive(Clone, Debug, PartialEq)]
enum PixelLoad {
    Idle,
    Loading,
    Failed(String),
}

/// A crop thumbnail and what it was cut from.
type CropThumb = (ThumbKey, Arc<RenderImage>);

/// What a crop thumbnail was cut from: the render, the crop as shown, its turn.
#[derive(Clone, Copy, PartialEq)]
struct ThumbKey {
    rendered: u64,
    crop: Crop,
    turn: Orient,
    side: u32,
}

/// Longest side of [`Doc::film_image`] when it has to be turned: enough for the holder editor,
/// and small enough to make inside a frame.
const FILM_IMAGE_SIDE: u32 = 1200;

impl Doc {
    /// The scan at `path`, as [`crate::scan_cache`] landed or opened it.
    fn scan(id: u64, name: String, path: Option<PathBuf>, shown: crate::scan_cache::Shown) -> Doc {
        let kind = Kind::Scan { path };
        let mut d = Doc::with_view(id, name, kind, shown.doc, shown.view);
        d.focus = shown.focus;
        d.quick = shown.quick;
        d
    }

    /// The small preview shows and the full picture is on its way.
    fn sharpens(&self) -> bool {
        self.quick && !matches!(self.pixels, PixelLoad::Failed(_))
    }

    fn with_view(id: u64, name: String, kind: Kind, doc: ScanDocument, view: Arc<Image>) -> Doc {
        Doc {
            open: OpenDoc::new(id, name, kind, doc, view),
            rendered: None,
            histogram: None,
            output: None,
            curve_ref: None,
            rendering_curve_ref: false,
            levels_input: None,
            making_levels_input: false,
            hist_cache: RefCell::new(None),
            clipping: None,
            dust: None,
            dust_for: None,
            tools_off: Default::default(),
            focus: None,
            measuring_focus: false,
            best_dpi: Default::default(),
            pixels: PixelLoad::Idle,
            quick: false,
            slow: false,
            seen: std::time::Instant::now(),
            focus_overlay: None,
            drawing_focus: false,
            focus_backdrop: None,
            drawing_backdrop: false,
            view_cache: render::ViewCache::default(),
            repairs: render::RepairCache::default(),
            full_dust: full_dust::FullDust::default(),
            ai_dust_failed: None,
            auto_turned: None,
            rendered_key: 0,
            rendering: false,
            rendered_size: None,
            stale_view: None,
            before: None,
            before_for: None,
            rendering_before: false,
            reference: None,
            save: SaveState::None,
            written: None,
            only_copy: false,
            crop_thumbs: RefCell::new(Vec::new()),
            film_image: RefCell::new(None),
            tiles: crate::tiles::Tiles::default(),
            before_tiles: crate::tiles::Tiles::bare(),
            before_setting: None,
            nav_thumb: None,
            opened: false,
        }
    }

    /// [`OpenDoc::set_cropping`], which also changes the shape of the picture: remembers how the
    /// one on screen is shown until a render of the new shape replaces it.
    fn set_cropping(&mut self, on: bool) -> bool {
        if self.open.cropping() == on {
            return false;
        }
        let size = viewer::display_size(self);
        let shown = self.rendered_size.unwrap_or(size);
        let old = StaleView {
            size: shown,
            // Just turned, and not rendered so yet: the box is not where the picture has it.
            crop: (self.view_crops().first().copied()).filter(|_| shown == size),
        };
        if !self.open.set_cropping(on) {
            return false;
        }
        // Opened and closed again before a render landed: the picture is still the first one.
        if self.rendered.is_some() && self.stale_view.is_none() {
            self.stale_view = Some(old);
        }
        true
    }

    /// A file of `flavor` was written. FlexColor's rounds the pixels, so it is no full copy.
    fn copied(&mut self, flavor: Flavor) {
        self.written = Some(flavor);
        if flavor == Flavor::Flexdrum {
            self.only_copy = false;
        }
    }

    /// The document was written to `path` in `flavor`: remembered for saving again, and a
    /// lossless file becomes where its full pixels are read back from.
    fn wrote(&mut self, path: &std::path::Path, flavor: Flavor) {
        self.copied(flavor);
        if let Err(e) = self.pixels_mut().written(path, flavor) {
            log::warn!("{}: {e}", path.display());
        }
    }

    /// A save of this scan failed, which can also damage the file it wrote over, and no 3F has
    /// been written since: its pixels are only in memory. While a new save runs, not yet known.
    fn unwritten(&self) -> bool {
        self.only_copy && self.save != SaveState::Saving
    }

    /// Saving to the scan's own file failed.
    fn save_failed(&mut self, error: String) {
        self.save = SaveState::Failed(error);
        self.only_copy = true;
    }

    /// What the memory budget needs to know of this document; `selected` always stays.
    fn held(&self, selected: bool) -> crate::memory_budget::Held {
        let px = &self.doc().image;
        let bytes = px.resident().map_or(0, |i| (i.data.len() * 2) as u64);
        let saved = matches!(self.save, SaveState::Saved | SaveState::None);
        crate::memory_budget::Held {
            bytes,
            may_unload: !selected
                && bytes > 0
                && matches!(self.kind(), Kind::Scan { .. })
                && saved
                && px.reloadable(),
            seen: self.seen,
        }
    }

    /// The full pixels, or the working copy while they are read back from the file (a scan
    /// opened from the cache, see `ensure_pixels`): for readings placed by fractions of the
    /// picture, such as the densitometer's.
    fn pixels(&self) -> &Arc<Image> {
        self.doc().image.resident().unwrap_or(self.view())
    }

    /// The tiles of `before`, when they are of it: the picture's own when it is unedited.
    fn before_tiles(&self) -> Option<&crate::tiles::Tiles> {
        let key = self.before_setting.as_ref()?.0;
        let tiles = if key == self.rendered_key {
            &self.tiles
        } else {
            &self.before_tiles
        };
        (tiles.key() == key).then_some(tiles)
    }

    /// The flavor of the 3F this scan is in: the last write of this session, else what the file
    /// opened with (a Flexdrum block means Flexdrum wrote it). None for previews and other files.
    fn flavor(&self) -> Option<Flavor> {
        let Kind::Scan { path: Some(p) } = self.kind() else {
            return None;
        };
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        if !matches!(ext.as_deref(), None | Some("fff" | "3f")) {
            return None;
        }
        self.written
            .or(Some(if self.doc().settings.metadata.is_some() {
                Flavor::Flexdrum
            } else {
                Flavor::FlexColor
            }))
    }

    /// The render turned back to film orientation, for the holder editor; kept until the next
    /// render.
    fn film_image(&self) -> Option<Arc<RenderImage>> {
        let rendered = self.whole_picture()?;
        let o = self.orientation();
        if o == Orient::IDENTITY {
            return Some(rendered.clone());
        }
        let mut kept = self.film_image.borrow_mut();
        if let Some((from, img)) = &*kept
            && Arc::ptr_eq(from, rendered)
        {
            return Some(img.clone());
        }
        let whole = (0.0, 0.0, 1.0, 1.0);
        let img = render::crop_thumbnail(rendered, whole, 0.0, o.inverse(), FILM_IMAGE_SIDE)?;
        *kept = Some((rendered.clone(), img.clone()));
        Some(img)
    }

    /// A picture of crop `n` as its scan will come out, at most `side` pixels across; cut
    /// from the current render and kept until the render or the crop changes.
    fn crop_thumb(&self, n: usize, side: u32) -> Option<Arc<RenderImage>> {
        let rendered = self.whole_picture()?;
        let display = self.orientation();
        let c = self.crops().get(n)?;
        let key = ThumbKey {
            rendered: self.rendered_key ^ (Arc::as_ptr(rendered) as u64),
            crop: c.to_view(display),
            turn: c.relative_to(display),
            side,
        };
        let mut cache = self.crop_thumbs.borrow_mut();
        if cache.len() <= n {
            cache.resize(n + 1, None);
        }
        if let Some((k, img)) = &cache[n]
            && *k == key
        {
            return Some(img.clone());
        }
        let v = key.crop;
        let img = render::crop_thumbnail(rendered, (v.x, v.y, v.w, v.h), v.skew, key.turn, side)?;
        cache[n] = Some((key, img.clone()));
        Some(img)
    }
}

impl std::ops::Deref for Doc {
    type Target = OpenDoc;
    fn deref(&self) -> &OpenDoc {
        &self.open
    }
}

impl std::ops::DerefMut for Doc {
    fn deref_mut(&mut self) -> &mut OpenDoc {
        &mut self.open
    }
}

/// Where a batch job is.
#[derive(Clone, Debug)]
enum JobState {
    Waiting,
    Scanning,
    Saving,
    Done(PathBuf),
    Failed(job_failure::Failure),
    Canceled,
    Removed,
}

#[derive(Clone)]
struct QueueItem {
    id: u64,
    name: String,
    /// The planned scan: the queue popover's line (dpi, px, size, time) and what a retry sends.
    job: crate::batch::PlannedJob,
    /// The frame (holder format) it is scanned from, for the log.
    frame: String,
    state: JobState,
    /// The scan's focus check found one side of the frame softer (`sharpness::FocusMap::check`).
    focus_warning: Option<String>,
    /// When the scanner started it.
    started: Option<std::time::Instant>,
    /// Seconds from the scanner starting it to its end, once it ended.
    took: Option<f64>,
    /// When it ended, for the details card (issue 755).
    ended: Option<crate::clock::Now>,
    /// Things worth knowing about the scan that is not a failure, for the log.
    warnings: Vec<String>,
    /// The failed job this one retries.
    retry_of: Option<u64>,
    /// What a retry needs besides `job`.
    again: job_log::Again,
}

/// What a mouse drag in the viewer is doing.
#[derive(Clone, Copy, Debug)]
enum Gesture {
    /// Drawing a new crop from `anchor` (image coordinates, 0..1).
    Draw { anchor: (f32, f32), to: (f32, f32) },
    /// Moving crop `index`, grabbed at `grab`.
    Move {
        index: usize,
        grab: (f32, f32),
        orig: Crop,
    },
    /// Resizing crop `index` by the edges in `edges` (left, top, right, bottom). `offset` is
    /// from the pointer to the grabbed edges (image coordinates), so they move with the pointer
    /// and do not jump to it: a handle is drawn on whole device pixels, a little off its edge.
    Resize {
        index: usize,
        edges: [bool; 4],
        orig: Crop,
        offset: (f32, f32),
    },
    /// Panning the zoomed image, from the mouse position and pan at the start.
    Pan { start: (f32, f32), orig: (f32, f32) },
    /// Dragging the before/after divider.
    Split,
    /// Densitometer: a click pins a point, a drag measures an area (image coordinates, 0..1).
    Sample { anchor: (f32, f32), to: (f32, f32) },
    /// Densitometer: moving a pinned point from `orig`, grabbed at `grab` (image coordinates,
    /// 0..1). It stays in place until the pointer has `moved` further than a click does.
    MovePoint {
        index: usize,
        grab: (f32, f32),
        orig: (f32, f32),
        moved: bool,
    },
    /// Moving mark `index` of the target grid from `orig`, grabbed at `grab` (image coordinates,
    /// 0..1).
    MoveMark {
        index: usize,
        grab: (f32, f32),
        orig: (f32, f32),
    },
    /// Dragging on the navigator: the view follows the pointer.
    Navigate,
    /// Bending the curve at the tone that the press found (its point is in `ToneUi::bend`).
    Bend,
    /// Painting a dust mask stroke (the points are in `DustUi::stroke`).
    Brush,
}

/// An overlay sheet over the window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sheet {
    Preferences,
    About,
    Shortcuts,
    /// Scanner firmware onboarding and import.
    Firmware,
    /// The welcome guide: one question at a time (`setup_sheet.rs`).
    Setup,
    /// Choosing which groups of the copied adjustments to paste.
    PasteSelected,
    /// Closing documents with unsaved changes: keep them open, or discard.
    CloseUnsaved,
    /// Updating an export that may have been edited in another program.
    UpdateExport,
    /// Opening an export whose source scan is not available.
    SourceMissing,
    /// Using a file that is not the recorded scan as the source of an export.
    OtherScan,
    /// Exporting the selected document: preset, kind, format, size and quality.
    Export,
    /// Exporting the marked documents at once.
    BatchExport,
    /// Exporting the scans that the Library shows as a contact sheet.
    Contact,
    /// A scan or export the output disk has no room for.
    DiskSpace,
    /// Quitting while background tasks run.
    QuitWhileBusy,
    /// Taking the selected scans out of the library.
    RemoveScans,
    /// The scanner host and this app cannot work together: which one to update, and how.
    HostCompat,
    /// How to update this copy (Linux, where no updater does it).
    Update,
    /// Pairing with a scanner host found on the network, by the code that it shows.
    Pair,
    /// Replacing a damaged scan with its backup copy.
    RestoreScan,
}

impl Sheet {
    /// The icon in the sheet's header.
    fn icon(self) -> crate::icons::IconName {
        use crate::icons::IconName;
        match self {
            Sheet::Preferences => IconName::Settings,
            Sheet::Shortcuts => IconName::Keyboard,
            Sheet::Firmware => IconName::Cpu,
            Sheet::Setup => IconName::Scan,
            Sheet::About => IconName::Info,
            Sheet::PasteSelected => IconName::ClipboardPaste,
            Sheet::Export | Sheet::BatchExport => IconName::ImageDown,
            Sheet::Contact => IconName::Grid3x3,
            Sheet::DiskSpace | Sheet::RestoreScan => IconName::HardDriveDownload,
            Sheet::HostCompat => IconName::TriangleAlert,
            Sheet::Update => IconName::ArrowDownToLine,
            Sheet::Pair => IconName::Wifi,
            Sheet::RemoveScans => IconName::Trash,
            Sheet::CloseUnsaved
            | Sheet::UpdateExport
            | Sheet::SourceMissing
            | Sheet::OtherScan
            | Sheet::QuitWhileBusy => IconName::TriangleAlert,
        }
    }
}

/// The sentence a finished preview starts the status line with. While the line still starts
/// with it (notes may follow), the line names the crops instead of it.
#[derive(Clone, Debug)]
pub(crate) struct PreviewStatus {
    base: String,
}

pub struct Workspace {
    session: Session,
    connected: Option<(String, String)>,
    /// The connection was lost and has not come back: Some(true) while the session waits for
    /// the scanner to return by itself, Some(false) when it needs Reconnect.
    lost: Option<bool>,
    /// The scanner that was connected last (name, serial): the greyed entry in the device list
    /// while `lost` is set.
    last_scanner: Option<(String, String)>,
    /// The Tasks tab and the quit guard.
    tasks: tasks::TasksUi,
    /// The connected scanner's firmware revision, for diagnostics.
    firmware_revision: String,
    /// The connected scanner is the simulator.
    simulated: bool,
    /// The running scan as it fills in.
    live: Option<live::LiveScan>,
    /// A live effects redraw timer is running.
    live_ticking: bool,
    /// The live scan over the viewer, a view of its own so its animation redraws only itself;
    /// made on the first render.
    live_view: Option<Entity<live_view::LiveView>>,
    /// Auto stepped the live effects down to light after frames kept running late.
    fx_throttled: bool,
    /// The UI test harness pins the lag step-down off so scripts do not depend on machine load.
    fx_lag_pinned: bool,
    /// Batch jobs' places on their preview: job -> (document id, crop).
    job_crops: HashMap<u64, (u64, Crop)>,
    /// What each batch job plans for its frame, until its scan is received.
    job_plans: job_plan::JobPlans,
    /// Autofocus lines read from the target preview, reused while it and the crops stay.
    focus_lines: RefCell<crate::batch::FocusLines>,
    /// The output folder's files, for the Scan readout's disk check under Skip.
    existing_scans: RefCell<batch_start::ExistingScans>,
    /// This machine's memory, cores and architecture, read once at startup: the performance
    /// profile's Auto, the worker pool and the memory budget follow it.
    machine: crate::platform::Machine,
    /// This machine's byte budgets: the full pixels kept, held partial rows, the batch warning.
    budget: crate::memory_budget::Budget,
    /// Rows of scans the lost connection cut short, until saved or the job is gone.
    partials: partial_scan::Partials,
    /// Jobs the scanner host finished while the network was down and handed over on
    /// reconnecting, until saved: the status says so.
    collected: Vec<u64>,
    busy: bool,
    /// The scanner's progress report, which the progress readouts observe.
    progress: Entity<scan_progress::ScannerProgress>,
    status: String,
    /// The "Panels are hidden" status as it was set, so it is cleared only while it still shows
    /// (`hide_panels`), without matching on display text.
    panels_status: Option<String>,
    updates: updates::UpdateState,
    devices: Vec<flextight::Candidate>,
    /// Finding plugged-in scanners and selecting them (`scanner_search.rs`).
    search: scanner_search::ScannerSearch,
    /// Linux: whether this user may open a scanner (`scanner_access.rs`).
    access: scanner_access::ScannerAccess,
    /// Whether `flexctl` works in a terminal (`cli_tool.rs`).
    cli: cli_tool::CliTool,
    /// Sharing the scanner of this computer with others (`sharing.rs`).
    sharing: sharing::Sharing,
    /// Windows: whether it has a driver for a scanner (`scanner_driver.rs`).
    driver: scanner_driver::ScannerDriver,
    frame: Frame,
    profiles: Entity<Profiles>,
    settings: AppSettings,
    /// The scanner profile the FlexColor engine's exports convert from.
    input_profile: Arc<flexdrum_imaging::icc::InputProfile>,
    /// The profile the viewer converts to, and where it came from.
    display: Arc<flexdrum_imaging::icc::DisplayProfile>,
    display_origin: crate::display::DisplayOrigin,
    /// Refresh rate of the window's screen, for the Native effects rate.
    native_fps: u32,
    /// `ViewColor::key` of what the documents were last asked to render with.
    view_color_key: u64,
    /// What the last holder read found, for the left panel.
    detected: Option<holder_popover::HolderRead>,
    /// The code and frame id of the holder the last detection found, for the jobs queued from it.
    detected_holder: Option<(u16, i32)>,
    /// The status that says the holder changed; later scan messages leave it in view until a
    /// retry or a new holder reading.
    holder_note: Option<String>,
    editor: Option<(Entity<HolderEditor>, Subscription)>,
    /// The regions drawn as views of their own; made on the first render.
    regions: Option<regions::Regions>,
    /// The performance overlay and its refresh timer, while Settings > Developer shows it.
    perf_view: Option<Entity<perf_overlay::PerfOverlayView>>,
    perf_ticker: Option<Task<()>>,
    /// The Scan button's glow, a view of its own so its pulse redraws only itself; made on the
    /// first render.
    scan_glow: Option<Entity<crate::widgets::ScanGlow>>,
    /// The spinner on a picture that is not at its full quality yet.
    load_spinner: Option<Entity<crate::widgets::BusySpinner>>,
    /// The Scan button's spinner while a scan runs, a view of its own for the same reason.
    scan_spinner: Option<Entity<crate::widgets::ScanSpinner>>,
    /// A clipping overlay switched on after a render is being made (`ensure_clip_overlays`).
    making_clip_overlays: bool,
    /// Collapsed frame groups and panel sections (by title).
    collapsed: BTreeSet<String>,
    film: Film,
    /// Film type Auto: each preview picks `film` by its colors (`film_guess`).
    film_auto: bool,
    /// What Auto picked for the last preview.
    film_guess: Option<flexdrum_imaging::film_guess::FilmGuess>,
    /// "Preview and scan": scan as soon as a preview with an id from this one on has landed.
    scan_after_preview: Option<u64>,
    engine: EngineKind,
    /// The engine last used for negatives, restored when going back from Positive.
    negative_engine: EngineKind,
    /// The engine positives return to after a negative: Classic until one is picked.
    positive_engine: EngineKind,
    /// The default photo engine changed while a picture was selected, which keeps its own: the
    /// next preview takes the new one.
    default_engine_changed: bool,
    resolution: Resolution,
    zoom: bool,
    /// Why the resolution went back to Native on its own (zoom turned off, another holder),
    /// shown under the control until the user picks a resolution again.
    resolution_note: Option<String>,
    /// The holder and frame list is open over the window (from the toolbar's holder pill).
    holder_open: bool,
    /// Files from another application are dragged over the window (`file_drop`).
    file_drag: bool,
    /// The help panel beside the inspector.
    help: help_panel::HelpState,
    /// The optional AI dust detector: its download and its run.
    ai_dust: ai_dust::AiDust,
    /// Automatic rotation: its download and its run.
    auto_rotate: auto_rotate::AutoRotate,
    /// The menu bar above the toolbar on Windows and Linux, which have no native one; None on
    /// macOS.
    menu_bar: Option<Entity<gpui_kit::component::menu::AppMenuBar>>,
    /// The batch and queue drawer at the bottom is open.
    drawer_open: bool,
    /// The open message details card (issue 755).
    details: Option<message_details::Details>,
    /// The typed value field over a slider's value (issue 749).
    value_entry: Option<value_entry::ValueEntry>,
    /// The popover opened itself for a scan and closes again unless the user takes it.
    drawer_auto: bool,
    docs: Vec<Doc>,
    selected: Option<usize>,
    /// Documents picked in the filmstrip (ids), including the selected one.
    marked: BTreeSet<u64>,
    /// The filmstrip's sideways scroll: it shows the selected document and follows new scans.
    filmstrip_scroll: ScrollHandle,
    /// The status line a preview left, while it may still follow the crops (issue 714).
    preview_status: Option<PreviewStatus>,
    /// The last message about one place in the app, which only that place shows.
    here: Option<status::Here>,
    /// The mark of the last message that has one.
    marked_status: Option<status::Marked>,
    /// The inspector's scroll area, and where its section headers were drawn (issue 727).
    inspector_scroll: ScrollHandle,
    /// The viewer bar's More menu is open.
    view_more_open: bool,
    /// The panel over the picture: Setups or History.
    side: Option<side_panel::SidePanel>,
    find: find::FindUi,
    /// Where each inspector tab not shown now was scrolled to.
    tab_scroll: std::collections::HashMap<inspector::InspectorTab, Point<Pixels>>,
    inspector_pins: inspector::pinned::Pins,
    /// Copied adjustments, for Paste Settings, and the name of the document they came from.
    clipboard: Option<(String, Clip)>,
    /// The groups the Paste Selected sheet pastes, and whether crops may land on a frame of
    /// another size. Kept between uses.
    paste_groups: PasteGroups,
    paste_any_frame: bool,
    /// The documents a close is waiting on, while the unsaved-changes sheet is up.
    close_pending: Vec<u64>,
    /// Round-trip editing: the exports documents are linked to.
    round: roundtrip::RoundTripUi,
    /// Setting shared by the running batch (the target preview's); None fits each scan.
    batch_setting: Option<ImageSetting>,
    batch_film: Film,
    batch_engine: EngineKind,
    /// The running batch's roll fit, applied once the batch is over.
    batch_roll: batch_roll::BatchRoll,
    queue: Vec<QueueItem>,
    /// Batch exports (beside the scanner queue).
    bx: batch_export::BatchExport,
    ex: export_sheet::ExportUi,
    /// The free disk space check's held-back start.
    disk: disk_space::DiskState,
    /// The scanner host and this app cannot work together: which to update.
    host_compat: host_compat::HostCompat,
    /// The batch log as read from the output folder, and the queue popover's tab.
    joblog: job_log::LogState,
    /// Job notifications: what to tell the user, and what was told.
    notify: notifications::NotifyState,
    /// The batch last started, for its progress.
    scan_run: Option<scan_progress::ScanRun>,
    next_job: u64,
    next_doc: u64,
    focus: FocusHandle,
    // Viewer.
    gesture: Option<Gesture>,
    crop_sel: Option<usize>,
    /// The crops picked for Scan (issue 787); none picked means every crop.
    crop_pick: crop_pick::CropPick,
    /// The crops of the last scanned preview, for Use Last Crops (issue 753).
    last_crops: Option<last_crops::LastCrops>,
    /// Open Recent's files that were not found at the last check (issue 754).
    recent_missing: std::collections::HashSet<PathBuf>,
    /// A missing recent file and the file that was selected for it, until that one opens.
    recent_found: Option<(PathBuf, PathBuf)>,
    /// The Check focus popover's state; None when closed.
    focus_check: Option<focus_check::FocusCheck>,
    /// The Detail view's scan over a preview; None when there is none.
    detail: Option<detail::Detail>,
    aspect: Aspect,
    portrait: bool,
    /// Viewer magnification relative to fitting the whole image.
    view_zoom: f32,
    /// The crop the viewer is fitted to: ] and [ keep the next crop fitted (issue 750). Any
    /// other zoom or pan ends it.
    crop_zoom: Option<usize>,
    /// Offset of the image center from the viewer center, in points.
    pan: (f32, f32),
    /// Before/after: the share of the image (from the left) showing the original setting.
    compare: Option<f32>,
    /// What the "before" half of before/after shows.
    before_kind: BeforeKind,
    /// What the histogram counts.
    hist_source: HistSource,
    viewer_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The item lit in the open Theme menu, by index (see `appearance::theme_dropdown`).
    theme_menu_lit: Rc<Cell<Option<usize>>>,
    /// Screen pixels per point where the window is.
    screen_scale: f32,
    dens: densitometer::Densi,
    target: target::TargetUi,
    dust_ui: dust::DustUi,
    focus_ui: focus::FocusUi,
    neg_ui: negative::NegUi,
    balance: balance::BalanceUi,
    tools_ui: tools::ToolsUi,
    inspector_width: inspector_width::InspectorWidth,
    /// The panel of tools drawn now has a section already: the next one gets a line above it.
    section_above: Cell<bool>,
    tone: tone::ToneUi,
    levels: levels_editor::LevelsUi,
    roll_ui: roll::RollUi,
    crop_entry: crop_entry::CropEntry,
    open_app: open_in_app::OpenState,
    library: library::LibraryUi,
    /// Named settings: the setups of Edit.
    setups: setups::SetupsUi,
    setup_preview: setup_preview::SetupPreview,
    /// The imported scanner firmware.
    fw: firmware::FirmwareUi,
    /// The application that opens 3F scans on a double-click (Settings > Export).
    scan_default: file_default::ScanDefaultUi,
    setup: setup_sheet::SetupUi,
    /// Scanner usage statistics and the cleaning reminder.
    stats: stats::StatsUi,
    sheet: Option<Sheet>,
    /// Settings opened the sheet: closing it returns there.
    sheet_returns: bool,
    /// The window's bounds at a press beside the open sheet, until its release.
    scrim_press: Option<Bounds<Pixels>>,
    /// The Settings sidebar, focused while Settings is open so Up and Down switch panes.
    pane_focus: FocusHandle,
    /// The file name preset editor and each queued scan's naming facts.
    names: names::NameEditor,
    /// The default byline, copyright and keywords fields in Settings.
    credit_inputs: Option<prefs::CreditInputs>,
    network_inputs: Option<network::NetworkInputs>,
    settings_search: prefs::SettingsSearch,
    /// The shortcut editor in Settings.
    key_edit: shortcut_editor::KeyEditor,
    /// A slider per adjustment knob (`flexdrum_imaging::knobs`).
    sliders: HashMap<KnobId, Entity<SliderState>>,
    syncing_sliders: bool,
    pending_slider_sync: bool,
    /// The knob that a run of steps moves now (see `step_knob`).
    stepping: Option<KnobId>,
    /// The document and its undo steps when a slider was last pressed with a first click.
    slider_press: Option<(u64, usize)>,
    _subscriptions: Vec<Subscription>,
    _events: Task<()>,
}

fn knob_slider(k: &Knob, cx: &mut App) -> Entity<SliderState> {
    cx.new(|_| {
        SliderState::new()
            .min(k.min)
            .max(k.max)
            .step(k.step)
            .default_value(k.neutral)
    })
}

impl Workspace {
    /// True when no scan, render or save is in flight (used by the UI test harness).
    pub fn is_idle(&self) -> bool {
        !self.busy
            && !self.setup_preview.busy()
            && !self.ai_dust.busy()
            && !self.auto_rotate.busy()
            && self.docs.iter().all(|d| {
                !d.rendering
                    && !d.sharpens()
                    && !d.rendering_before
                    && !d.rendering_curve_ref
                    && !d.making_levels_input
                    && d.rendered.is_some()
                    && d.save != SaveState::Saving
                    && !d.tiles.busy
                    && !d.before_tiles.busy
                    && !d.full_dust.busy()
            })
    }

    /// Connects the simulator and takes a preview, for trying the app without a scanner.
    pub fn demo(&mut self, cx: &mut Context<Self>) {
        let model = self.connect_simulator();
        // The preview is asked for before the connection says which scanner it is.
        self.set_frame_model(model);
        let detect = self.settings.auto_detect_holder && model.reads_holder_code();
        self.preview_frame(detect, cx);
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Workspace {
        let mut settings = AppSettings::load();
        let machine = crate::platform::machine();
        let budget = crate::performance::start(&mut settings, &machine);
        if crate::secrets::load_network_secret(
            &mut settings.network,
            crate::secrets::default_store(),
        ) {
            settings.save();
        }
        let (display, display_origin) =
            crate::display::resolve(window, settings.display_profile.as_deref());
        crate::theme::set_system_dark(window.appearance(), cx);
        apply_look(&settings, cx);
        if !settings.info_section_seen {
            settings.info_section_seen = true;
            settings.collapsed.push("Info".into());
        }
        if !settings.sharpening_section_seen {
            settings.sharpening_section_seen = true;
            settings.collapsed.push("Sharpening".into());
        }
        if !settings.negative_section_seen {
            settings.negative_section_seen = true;
            settings.collapsed.push("Negative".into());
        }
        if !settings.output_levels_section_seen {
            settings.output_levels_section_seen = true;
            settings.collapsed.push("OutputLevels".into());
        }
        if !settings.section_defaults_v2 {
            settings.section_defaults_v2 = true;
            settings
                .collapsed
                .retain(|c| !matches!(c.as_str(), "Adjust" | "Negative" | "Sharpening"));
            for c in ["Output", "Roll", "Info"] {
                if !settings.collapsed.iter().any(|x| x == c) {
                    settings.collapsed.push(c.into());
                }
            }
        }
        if !settings.section_defaults_v3 {
            settings.section_defaults_v3 = true;
            settings.collapsed.retain(|c| c != "Info");
        }
        if !settings.section_defaults_v4 {
            settings.section_defaults_v4 = true;
            settings.collapsed.push(inspector::SCAN_HISTOGRAM.into());
        }
        // Adjust became Light and Color balance: a fold it had stays on both.
        if let Some(n) = settings.collapsed.iter().position(|c| c == "Adjust") {
            settings.collapsed[n] = "Light".into();
            settings.collapsed.push("Balance".into());
        }
        flexdrum_imaging::cube_look::use_dir(&config_dir().luts());
        let (session, events) = Session::start();
        session.send(Command::SetCalPolicy(settings.cal_policy()));
        session.send(Command::SetStateBackups(Some(config_dir().scanners())));
        session.send(Command::SetFirmwareRoot(Some(firmware::firmware_root())));
        let profiles = cx.new(|_| Profiles::load(config_dir().holders()));
        let profiles_watch = cx.observe(&profiles, |_, _, cx| cx.notify());
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut sliders = HashMap::new();
        let mut subs = Vec::new();
        for k in KNOBS {
            let id = k.id;
            let s = knob_slider(k, cx);
            subs.push(cx.subscribe_in(
                &s,
                window,
                move |this: &mut Workspace, _, ev: &SliderEvent, _, cx| match ev {
                    SliderEvent::Change(_) => this.apply_knob(id, Step::Continue, cx),
                    SliderEvent::Release(_) => this.end_gesture(cx),
                },
            ));
            sliders.insert(id, s);
        }
        subs.push(profiles_watch);
        // The display profile follows the window to another screen.
        subs.push(
            cx.observe_window_bounds(window, |this, window, cx| this.refresh_display(window, cx)),
        );
        // The System theme follows the OS from dark to light and back.
        subs.push(cx.observe_window_appearance(window, |this, window, cx| {
            if crate::theme::set_system_dark(window.appearance(), cx) && this.settings.follow_system
            {
                apply_look(&this.settings, cx);
                cx.notify();
            }
        }));
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            this.refresh_display(window, cx);
            this.follow_system_accent(cx);
            // The user can change the application for 3F scans in the OS settings.
            if window.is_window_active() && this.output_pane_open() {
                this.check_scan_default(cx);
            }
            if window.is_window_active() {
                this.recheck_scanner_access(cx);
                if this.application_pane_open() {
                    this.check_cli_tool(cx);
                }
            }
            // Live effects paused in the background (on Intel) start again.
            this.ensure_live_ticker(cx);
        }));
        // While the shortcut editor records, keys go to it instead of running their actions.
        let weak = cx.weak_entity();
        subs.push(cx.intercept_keystrokes(move |ev, _, cx| {
            let Some(ws) = weak.upgrade() else { return };
            if ws.update(cx, |w, cx| w.intercept_keystroke(&ev.keystroke, cx)) {
                cx.stop_propagation();
            }
        }));
        let events_task = cx.spawn(async move |this, cx| {
            while let Ok(ev) = events.recv().await {
                if this.update(cx, |w, cx| w.on_event(ev, cx)).is_err() {
                    break;
                }
            }
        });
        let film = Film::ColorNegative;
        let [negative_engine, positive_engine] = adjust::default_engines(settings.photo_engine);
        let collapsed = settings.collapsed.iter().cloned().collect();
        let library = library::LibraryUi::open(settings.cache_bytes());
        let roll_ui = roll::RollUi::new(settings.current_roll.as_deref(), library.rolls_store());
        let mut ws = Workspace {
            session,
            connected: None,
            lost: None,
            last_scanner: None,
            tasks: Default::default(),
            firmware_revision: String::new(),
            simulated: false,
            live: None,
            live_ticking: false,
            live_view: None,
            fx_throttled: false,
            fx_lag_pinned: false,
            job_crops: HashMap::new(),
            job_plans: Default::default(),
            focus_lines: Default::default(),
            existing_scans: Default::default(),
            machine,
            budget,
            partials: partial_scan::Partials::new(budget.held_rows()),
            collected: Vec::new(),
            busy: false,
            progress: cx.new(|_| Default::default()),
            status: crate::t!("scanner-looking"),
            panels_status: None,
            updates: Default::default(),
            devices: Vec::new(),
            search: Default::default(),
            access: Default::default(),
            cli: Default::default(),
            sharing: Default::default(),
            driver: Default::default(),
            frame: scanner_models::first_frame(flextight::model::Model::F848),
            profiles,
            settings,
            input_profile: Arc::new(prefs::load_input_profile()),
            display,
            display_origin,
            native_fps: crate::display::refresh_rate(window),
            view_color_key: 0,
            detected: None,
            detected_holder: None,
            holder_note: None,
            editor: None,
            regions: None,
            perf_view: None,
            perf_ticker: None,
            scan_glow: None,
            load_spinner: None,
            scan_spinner: None,
            making_clip_overlays: false,
            collapsed,
            film,
            film_auto: false,
            film_guess: None,
            scan_after_preview: None,
            engine: negative_engine,
            negative_engine,
            positive_engine,
            default_engine_changed: false,
            resolution: Resolution::Native,
            zoom: false,
            resolution_note: None,
            holder_open: false,
            file_drag: false,
            help: Default::default(),
            ai_dust: ai_dust::AiDust::start(),
            auto_rotate: auto_rotate::AutoRotate::start(),
            menu_bar: (!crate::platform::MAC)
                .then(|| gpui_kit::component::menu::AppMenuBar::new(cx)),
            drawer_open: false,
            details: None,
            value_entry: None,
            drawer_auto: false,
            docs: Vec::new(),
            selected: None,
            marked: BTreeSet::new(),
            filmstrip_scroll: ScrollHandle::new(),
            preview_status: None,
            here: None,
            marked_status: None,
            inspector_scroll: ScrollHandle::new(),
            view_more_open: false,
            side: None,
            find: Default::default(),
            tab_scroll: Default::default(),
            inspector_pins: Default::default(),
            clipboard: None,
            paste_groups: PasteGroups::look(),
            paste_any_frame: false,
            close_pending: Vec::new(),
            round: Default::default(),
            batch_setting: None,
            batch_film: film,
            batch_engine: negative_engine,
            batch_roll: Default::default(),
            queue: Vec::new(),
            bx: Default::default(),
            ex: Default::default(),
            disk: Default::default(),
            host_compat: Default::default(),
            joblog: Default::default(),
            notify: Default::default(),
            scan_run: None,
            next_job: 1,
            next_doc: 1,
            focus,
            gesture: None,
            crop_sel: None,
            crop_pick: Default::default(),
            last_crops: None,
            recent_missing: Default::default(),
            recent_found: None,
            focus_check: None,
            detail: None,
            aspect: Aspect::Free,
            portrait: false,
            view_zoom: 1.0,
            crop_zoom: None,
            pan: (0.0, 0.0),
            compare: None,
            before_kind: BeforeKind::default(),
            hist_source: HistSource::default(),
            viewer_bounds: Rc::new(Cell::new(Bounds::default())),
            theme_menu_lit: Rc::new(Cell::new(None)),
            screen_scale: 1.0,
            dens: densitometer::Densi::load(),
            target: Default::default(),
            dust_ui: Default::default(),
            focus_ui: Default::default(),
            balance: balance::BalanceUi::new(cx),
            tools_ui: tools::ToolsUi::new(cx),
            inspector_width: inspector_width::InspectorWidth::new(cx),
            section_above: Cell::new(false),
            neg_ui: Default::default(),
            tone: Default::default(),
            levels: Default::default(),
            roll_ui,
            crop_entry: Default::default(),
            open_app: Default::default(),
            library,
            setups: setups::SetupsUi::load(),
            setup_preview: Default::default(),
            fw: firmware::FirmwareUi::load(),
            scan_default: Default::default(),
            setup: Default::default(),
            stats: stats::StatsUi::open(),
            sheet: None,
            sheet_returns: false,
            scrim_press: None,
            pane_focus: cx.focus_handle(),
            names: Default::default(),
            credit_inputs: None,
            network_inputs: None,
            settings_search: Default::default(),
            key_edit: Default::default(),
            sliders,
            syncing_sliders: false,
            pending_slider_sync: false,
            stepping: None,
            slider_press: None,
            _subscriptions: subs,
            _events: events_task,
        };
        ws.set_notify_listener(Self::listen_notifications(cx));
        ws.view_color_key = ws.view_color().key();
        ws.first_run_firmware();
        ws.discover_devices(Some(flextight::transport::Prompt::Never), cx);
        ws.library_startup(cx);
        ws.stats_startup(cx);
        Self::install_quit_guard(window, cx);
        ws.refresh_menus(cx);
        ws.apply_dev_settings(cx);
        motion::apply(ws.settings.animations, cx);
        ws.start_updates(cx);
        // Look for scanner hosts on the network from the start, for the toolbar.
        ws.ensure_network_inputs(window, cx);
        ws.follow_sharing(window, cx);
        ws.restore_help(window, cx);
        ws.check_recent_files(cx);
        ws
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.collapsed = self.collapsed.iter().cloned().collect();
        self.budget = crate::performance::changed(&mut self.settings, &self.machine);
        self.session
            .send(Command::SetCalPolicy(self.settings.cal_policy()));
        self.settings.save();
        self.refresh_badge();
        self.refresh_menus(cx);
        self.view_color_changed(cx);
        self.apply_dev_settings(cx);
        motion::apply(self.settings.animations, cx);
        self.refresh_cleaning(crate::clock::now());
        cx.notify();
    }
}

/// The working copy's size over the full scan, for the classic sharpening radius.
fn view_scale(view: &Image, doc: &ScanDocument) -> f32 {
    view.width as f32 / doc.image.width().max(1) as f32
}

/// "Color negative": a film type as the app names it in sentences.
pub(crate) fn film_name(f: Film) -> String {
    match f {
        Film::Positive => crate::t!("film-positive"),
        Film::ColorNegative => crate::t!("film-color-negative"),
        Film::BwNegative => crate::t!("film-bw-negative"),
        Film::BwPositive => crate::t!("film-bw-positive"),
    }
}

/// Document names for a sheet: the first six, and how many more there are.
fn names_shown<'a>(names: impl ExactSizeIterator<Item = &'a str>) -> String {
    let more = names.len().saturating_sub(6);
    let shown = names.take(6).collect::<Vec<_>>().join(", ");
    match more {
        0 => shown,
        _ => crate::t!("names-and-more", names = shown, more = more),
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: the GPUI prelude's `test` attribute would shadow the standard one.
    use super::{Doc, Film, Flavor, Kind, SaveState};
    use flexdrum_imaging::ScanDocumentExt;
    use flexdrum_library::fixtures;

    /// A landed scan as the window holds it, with its 3F at `path` once saved.
    fn landed(path: &std::path::Path) -> Doc {
        let doc = fixtures::scan(3, Film::ColorNegative);
        let view = doc.image.load().unwrap();
        let kind = Kind::Scan {
            path: Some(path.to_path_buf()),
        };
        Doc::with_view(1, "scan".into(), kind, doc, view)
    }

    #[test]
    fn only_a_saved_unselected_scan_may_leave_memory_and_it_reads_back_exactly() {
        let dir = std::env::temp_dir().join(format!("flexdrum-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scan.fff");
        let mut d = landed(&path);
        let pixels = d.doc().image.load().unwrap();
        // Landed, not saved yet: no file holds the pixels.
        d.save = SaveState::Saving;
        assert!(!d.held(false).may_unload);
        // The save failed: they stay, whatever the budget.
        d.save_failed("disk full".into());
        assert!(!d.held(false).may_unload);
        assert!(d.unwritten());
        // A FlexColor file is no full copy; Save As 3F is, also with a FlexColor file after it.
        d.copied(Flavor::FlexColor);
        assert!(d.unwritten());
        d.copied(Flavor::Flexdrum);
        d.copied(Flavor::FlexColor);
        assert!(!d.unwritten());
        // Saving again over its file failed: that file can be cut short.
        d.save_failed("disk full".into());
        assert!(d.unwritten());
        // Saved: they may go, unless the scan is selected.
        d.doc().save(&path, Flavor::Flexdrum).unwrap();
        d.save = SaveState::Saved;
        d.wrote(&path, Flavor::Flexdrum);
        assert!(d.held(false).may_unload && !d.held(true).may_unload);
        assert_eq!(d.held(false).bytes, (pixels.data.len() * 2) as u64);
        assert!(d.pixels_mut().unload());
        assert_eq!(d.held(false).bytes, 0);
        assert_eq!(*d.doc().image.load().unwrap(), *pixels);
        std::fs::remove_dir_all(&dir).ok();
    }
}
