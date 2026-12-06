//! The single main window: toolbar, frames on the left, the image in the middle with crops drawn
//! on the preview, adjustments on the right, the filmstrip of open documents at the bottom.
//!
//! State and behavior live here; drawing is split by area: `panels` (toolbar, side panels,
//! filmstrip, status bar), `viewer` (image, crops, zoom, compare, histogram), `prefs`
//! (preferences and about sheets, settings file, file-name templates) and `menus` (actions,
//! shortcuts, the menu bar).

mod appearance;
mod densitometer;
mod drawer;
mod dust;
mod empty_states;
mod filmstrip;
mod firmware;
mod frames;
mod fx;
mod holder_popover;
mod info;
mod inspector;
mod library;
mod live;
mod menus;
mod names;
mod nav_shortcuts;
mod negative;
mod panels;
mod prefs;
mod regions;
mod roll;
mod scan_progress;
mod settings_links;
mod sharpening;
mod shortcut_editor;
mod shortcuts;
pub mod testid;
mod toolbar;
mod viewer;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use flexdrum_imaging::detect;
use flexdrum_imaging::develop::{
    self, Adjustments, EngineKind, Film, FitHints, GrayMix, Sharpening,
};
use flexdrum_imaging::document::{Flavor, PixelEncoding, SaveOptions, ScanDocument};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::provenance::CropCm;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::{self, DriverFacts, ScanDetails};
use flextight::frames::{FRAMES_848, Frame};
use flextight::holders::Detection;
use flextight::optics::{self, Calibration};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::*;

use crate::batch::{self, Crop, Orient, Resolution, ScanOptions};
pub(crate) use crate::doc::Aspect;
use crate::doc::{Kind, OpenDoc, Step};
use crate::holder_editor::{Backdrop, EditorEvent, HolderEditor, Profiles};
use crate::render::{self, Histogram, VIEW_SIDE};
use crate::session::{Command, Event, LiveTarget, ScanJob, Session, Source};
use flexdrum_imaging::ScanDocumentExt;

pub use appearance::apply_look;
pub use live::{EffectsQuality, EffectsRate, LiveEffect};
pub use menus::{MOD, bind_keys, menus};
pub use prefs::AppSettings;
use prefs::config_dir;

#[derive(Clone, Debug, PartialEq)]
enum SaveState {
    /// Never written (previews, imported files).
    None,
    Saving,
    Saved,
    Failed(String),
}

/// An open document as the window holds it: the document and its edit history, plus what the
/// window renders and saves for it.
struct Doc {
    open: OpenDoc,
    rendered: Option<Arc<RenderImage>>,
    histogram: Option<Arc<Histogram>>,
    clipping: Option<render::Clipping>,
    dust: Option<render::DustOverlay>,
    rendered_key: u64,
    rendering: bool,
    before: Option<Arc<RenderImage>>,
    rendering_before: bool,
    save: SaveState,
    /// Pictures of a preview's crops for the filmstrip, cut from `rendered`: per crop, what
    /// it was cut from and how, and the picture.
    crop_thumbs: RefCell<Vec<Option<CropThumb>>>,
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

impl Doc {
    fn new(id: u64, name: String, kind: Kind, doc: ScanDocument) -> Doc {
        let view = Arc::new(doc.image.downscale(VIEW_SIDE));
        Doc::with_view(id, name, kind, doc, view)
    }

    fn with_view(id: u64, name: String, kind: Kind, doc: ScanDocument, view: Arc<Image>) -> Doc {
        Doc {
            open: OpenDoc::new(id, name, kind, doc, view),
            rendered: None,
            histogram: None,
            clipping: None,
            dust: None,
            rendered_key: 0,
            rendering: false,
            before: None,
            rendering_before: false,
            save: SaveState::None,
            crop_thumbs: RefCell::new(Vec::new()),
        }
    }

    /// A picture of crop `n` as its scan will come out, at most `side` pixels across; cut
    /// from the current render and kept until the render or the crop changes.
    fn crop_thumb(&self, n: usize, side: u32) -> Option<Arc<RenderImage>> {
        let rendered = self.rendered.as_ref()?;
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

struct SliderSet {
    // Classic engine.
    saturation: Entity<SliderState>,
    contrast: Entity<SliderState>,
    brightness: Entity<SliderState>,
    // Classic engine sharpening.
    usm_amount: Entity<SliderState>,
    usm_radius: Entity<SliderState>,
    usm_threshold: Entity<SliderState>,
    color_noise: Entity<SliderState>,
    // Modern engine.
    exposure: Entity<SliderState>,
    red: Entity<SliderState>,
    green: Entity<SliderState>,
    blue: Entity<SliderState>,
    print_contrast: Entity<SliderState>,
}

/// Where a batch job is.
#[derive(Clone, Debug, PartialEq)]
enum JobState {
    Waiting,
    Scanning,
    Saving,
    Done(PathBuf),
    Failed(String),
    Canceled,
    Removed,
}

struct QueueItem {
    id: u64,
    name: String,
    /// One dense line for the queue popover: dpi, px, size, time.
    line: String,
    state: JobState,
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
    /// Resizing crop `index` by the edges in `edges` (left, top, right, bottom).
    Resize {
        index: usize,
        edges: [bool; 4],
        orig: Crop,
    },
    /// Panning the zoomed image, from the mouse position and pan at the start.
    Pan { start: (f32, f32), orig: (f32, f32) },
    /// Dragging the before/after divider.
    Split,
    /// Densitometer: a click pins a point, a drag measures an area (image coordinates, 0..1).
    Sample { anchor: (f32, f32), to: (f32, f32) },
}

/// An overlay sheet over the window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sheet {
    Preferences,
    About,
    Shortcuts,
    /// Scanner firmware onboarding and import.
    Firmware,
}

impl Sheet {
    /// The icon in the sheet's header.
    fn icon(self) -> crate::icons::IconName {
        use crate::icons::IconName;
        match self {
            Sheet::Preferences => IconName::Settings,
            Sheet::Shortcuts => IconName::Keyboard,
            Sheet::Firmware => IconName::Cpu,
            Sheet::About => IconName::Info,
        }
    }
}

pub struct Workspace {
    session: Session,
    connected: Option<(String, String)>,
    /// The connected scanner is the simulator.
    simulated: bool,
    /// The running scan as it fills in.
    live: Option<live::LiveScan>,
    /// A live effects redraw timer is running.
    live_ticking: bool,
    /// Auto stepped the live effects down to light after frames kept running late.
    fx_throttled: bool,
    /// Batch jobs' places on their preview: job -> (document id, crop).
    job_crops: HashMap<u64, (u64, Crop)>,
    /// How each batch job's scan is turned: job -> the crop's orientation.
    job_orients: HashMap<u64, Orient>,
    /// Fine rotation each batch job's scan is straightened by: job -> the crop's skew.
    job_skews: HashMap<u64, f32>,
    busy: bool,
    progress: Option<(f32, String)>,
    status: String,
    devices: Vec<flextight_transport::DeviceInfo>,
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
    detected: Option<String>,
    editor: Option<(Entity<HolderEditor>, Subscription)>,
    /// The regions drawn as views of their own; made on the first render.
    regions: Option<regions::Regions>,
    /// The Scan button's glow, a view of its own so its pulse redraws only itself; made on the
    /// first render.
    scan_glow: Option<Entity<crate::widgets::ScanGlow>>,
    /// A clipping overlay switched on after a render is being made (`ensure_clip_overlays`).
    making_clip_overlays: bool,
    /// Collapsed frame groups and panel sections (by title).
    collapsed: BTreeSet<String>,
    film: Film,
    engine: EngineKind,
    /// The engine last used for negatives, restored when going back from Positive.
    negative_engine: EngineKind,
    resolution: Resolution,
    zoom: bool,
    /// Why the resolution went back to Native on its own (zoom turned off, another holder),
    /// shown under the control until the user picks a resolution again.
    resolution_note: Option<String>,
    /// The holder and frame list is open over the window (from the toolbar's holder pill).
    holder_open: bool,
    /// The batch and queue drawer at the bottom is open.
    drawer_open: bool,
    /// The popover opened itself for a scan and closes again unless the user takes it.
    drawer_auto: bool,
    docs: Vec<Doc>,
    selected: Option<usize>,
    /// Documents picked in the filmstrip (ids), including the selected one.
    marked: BTreeSet<u64>,
    /// Copied adjustments, for Paste Settings.
    clipboard: Option<ImageSetting>,
    /// A close with unsaved documents was refused once; closing again discards them.
    close_armed: bool,
    /// Setting shared by the running batch (the target preview's); None fits each scan.
    batch_setting: Option<ImageSetting>,
    batch_film: Film,
    batch_engine: EngineKind,
    queue: Vec<QueueItem>,
    /// The batch last started, for its progress.
    scan_run: Option<scan_progress::ScanRun>,
    next_job: u64,
    next_doc: u64,
    focus: FocusHandle,
    // Viewer.
    gesture: Option<Gesture>,
    crop_sel: Option<usize>,
    aspect: Aspect,
    portrait: bool,
    /// Viewer magnification relative to fitting the whole image.
    view_zoom: f32,
    /// Offset of the image center from the viewer center, in points.
    pan: (f32, f32),
    /// Before/after: the share of the image (from the left) showing the original setting.
    compare: Option<f32>,
    viewer_bounds: Rc<Cell<Bounds<Pixels>>>,
    dens: densitometer::Densi,
    dust_ui: dust::DustUi,
    neg_ui: negative::NegUi,
    roll_ui: roll::RollUi,
    library: library::LibraryUi,
    /// The imported scanner firmware.
    fw: firmware::FirmwareUi,
    sheet: Option<Sheet>,
    /// The Settings sidebar, focused while Settings is open so Up and Down switch panes.
    pane_focus: FocusHandle,
    /// The file name preset editor and each queued scan's naming facts.
    names: names::NameEditor,
    /// The shortcut editor in Settings.
    key_edit: shortcut_editor::KeyEditor,
    sliders: SliderSet,
    syncing_sliders: bool,
    pending_slider_sync: bool,
    _subscriptions: Vec<Subscription>,
    _events: Task<()>,
}

fn slider(min: f32, max: f32, step: f32, value: f32, cx: &mut App) -> Entity<SliderState> {
    cx.new(|_| {
        SliderState::new()
            .min(min)
            .max(max)
            .step(step)
            .default_value(value)
    })
}

fn standard_frame(id: i32) -> Frame {
    FRAMES_848
        .iter()
        .find(|f| f.id == id)
        .copied()
        .unwrap_or(FRAMES_848[0])
}

/// Everything a scan's metadata needs, straight from the acquisition (preview or batch alike).
fn scan_details(info: &flextight::scanner::ScanInfo, include_serial: bool) -> ScanDetails {
    let serial = if include_serial { &info.serial } else { "" };
    ScanDetails::new(
        f64::from(info.plan.dpi),
        info.frame.name,
        info.frame.id as i16,
        i64::from(info.plan.take),
        f64::from(info.plan.field_width_cm),
        i64::from(info.integration_time),
        f64::from(info.white_target),
        &info.scanner,
        serial,
    )
    .with_driver(DriverFacts {
        shutter: Some(i64::from(info.shutter)),
        take_one_dpi: Some(f64::from(info.plan.take_one_dpi)),
        firmware: Some(info.firmware.clone()).filter(|f| !f.is_empty()),
        calibration_reused: Some(info.calibration.reused),
        calibration_age_secs: Some(info.calibration.age.as_secs() as i64),
        calibration_taken: Some(info.calibration.taken),
        crop_cm: Some(CropCm {
            left: f64::from(info.crop_cm.left),
            top: f64::from(info.crop_cm.top),
            width: f64::from(info.crop_cm.width),
            height: f64::from(info.crop_cm.height),
        }),
        scan_time: Some(info.scan_time),
        focus_offset: None,
    })
}

impl Workspace {
    /// True when no scan, render or save is in flight (used by the UI test harness).
    pub fn is_idle(&self) -> bool {
        !self.busy
            && self.docs.iter().all(|d| {
                !d.rendering
                    && !d.rendering_before
                    && d.rendered.is_some()
                    && d.save != SaveState::Saving
            })
    }

    /// A plain-text summary of what the window shows, for the UI test harness.
    pub fn debug_state(&self, cx: &App) -> String {
        let mut out = format!(
            "connected: {}\nbusy: {}\nstatus: {}\nframe: {}\nfilm: {:?}\nengine: {:?}\nselected: {:?}\nmarked: {}\n",
            self.connected
                .as_ref()
                .map(|(n, s)| format!("{n} {s}"))
                .unwrap_or_else(|| "no".into()),
            self.busy,
            self.status,
            self.frame.name,
            self.film,
            self.engine,
            self.selected,
            self.marked.len(),
        );
        let readout = self.resolution_readout();
        out += &format!(
            "resolution: {:?} zoom={} readout={}{}\n",
            self.resolution,
            self.zoom,
            readout.line,
            if readout.warn { " (warning)" } else { "" },
        );
        if let Some(n) = &self.resolution_note {
            out += &format!("resolution note: {n}\n");
        }
        let jobs = self.jobs();
        let total = batch::estimate_batch(&jobs, self.output_format());
        out += &format!(
            "estimate: {} jobs, 3F {} bytes, {:.0} s{}\n",
            total.jobs,
            total.bytes_3f,
            total.seconds,
            if total.warnings.is_empty() {
                ""
            } else {
                ", over 3F limits"
            }
        );
        for (i, d) in self.docs.iter().enumerate() {
            let kind = match d.kind() {
                Kind::Preview {
                    frame,
                    crops,
                    display,
                } => {
                    let c: Vec<String> = crops
                        .iter()
                        .map(|c| {
                            let mut o = if c.orient == Orient::IDENTITY {
                                String::new()
                            } else {
                                format!(" {}", c.orient.code())
                            };
                            if c.skew != 0.0 {
                                o += &format!(" skew={:+.2}", c.skew);
                            }
                            format!("({:.3},{:.3} {:.3}x{:.3}{o})", c.x, c.y, c.w, c.h)
                        })
                        .collect();
                    let view = if *display == Orient::IDENTITY {
                        String::new()
                    } else {
                        format!(" view={}", display.code())
                    };
                    format!("preview {} crops=[{}]{view}", frame.name, c.join(" "))
                }
                Kind::Scan { path } => format!(
                    "scan {}",
                    path.as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                ),
            };
            let (iw, ih) = (d.doc().image.width, d.doc().image.height);
            let (sw, sh) = if d.is_preview() {
                d.orientation().size((iw, ih))
            } else {
                develop::oriented_size(iw, ih, &d.setting())
            };
            out += &format!(
                "doc {i}: {} [{kind}] {}x{} film={:?} engine={:?} gray={} mix={:?} histogram={} save={:?} dirty={} undo={} redo={} orient={} shown={sw}x{sh}\n",
                d.name,
                d.doc().image.width,
                d.doc().image.height,
                develop::film(&d.setting()),
                develop::engine(&d.setting()),
                develop::is_gray(&d.setting()),
                develop::gray_mix(&d.setting()),
                d.histogram
                    .as_ref()
                    .map_or("none", |h| if h.gray { "gray" } else { "rgb" }),
                d.save,
                d.is_dirty(),
                d.history_len().0,
                d.history_len().1,
                d.orientation().code()
            );
        }
        out += &self.dust_state();
        if let Some(Adjustments::Classic { sharpen: u, .. }) = self
            .selected
            .map(|i| develop::adjustments(&self.docs[i].setting()))
        {
            out += &format!(
                "usm: on={} amount={} radius={} threshold={} color_noise={} color_noise_radius={}\nsharpening_section: {}\n",
                u.usm,
                u.amount,
                u.radius,
                u.threshold,
                u.color_noise,
                u.color_noise_radius,
                if self.collapsed.contains("Sharpening") {
                    "collapsed"
                } else {
                    "open"
                },
            );
        }
        out += &format!(
            "layout: tab={:?} holder={} drawer={}\nclipping: shadows={} highlights={}\ncrop_sel: {:?}\naspect: {:?}\nview_zoom: {:.2}\ncompare: {:?}\nsheet: {:?}\nsettings pane: {:?}\npanels: left={} right={} filmstrip={} histogram={}\nlook: {:?} {:?} {:?} theme={:?} surround={:?}\ntemplate: {}\noutput: {}\n",
            self.settings.inspector_tab,
            if self.holder_open { "open" } else { "closed" },
            if self.drawer_open { "open" } else { "closed" },
            self.settings.clip_shadows,
            self.settings.clip_highlights,
            self.crop_sel,
            self.aspect,
            self.view_zoom,
            self.compare,
            self.sheet,
            self.settings.settings_pane,
            self.settings.show_left,
            self.settings.show_right,
            self.settings.show_filmstrip,
            self.settings.show_histogram,
            self.settings.brightness,
            self.settings.accent,
            self.settings.text_size,
            self.settings.user_theme,
            self.settings.viewer_surround,
            self.settings.name_template,
            self.output_dir().display(),
        );
        let p = crate::theme::palette(cx);
        let hex = |c: Hsla| {
            let c = Rgba::from(c);
            let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            format!("#{:02x}{:02x}{:02x}", ch(c.r), ch(c.g), ch(c.b))
        };
        out += &format!(
            "style: setting={:?} drawn={:?}\ninspector: floats={} panel={:.2} cards={:.2}\ncolors: accent={} on_accent={} accent_text={} crop={}/{}\n",
            self.settings.style,
            p.style,
            crate::theme::effects::inspector_floats(&p),
            crate::theme::effects::inspector_opacity(&p).0,
            crate::theme::effects::inspector_opacity(&p).1,
            hex(p.accent),
            hex(p.accent_fg),
            hex(p.accent_text),
            hex(viewer::crop_ink().0),
            hex(viewer::crop_ink().1),
        );
        for q in &self.queue {
            out += &format!("job {}: {} {:?}\n", q.id, q.name, q.state);
        }
        out += &self.scan_progress_state(cx);
        out += &self.densitometer_state();
        out += &self.negative_state();
        out += &self.fw.debug_line();
        out += &format!(
            "{}\nlive_effect: {:?} glow={} quality={:?} shown={:?} full={} rate={:?} interval_ms={}\nsim: simulated={} speed={}\n",
            self.live
                .as_ref()
                .map_or_else(|| "live: none".to_string(), |l| l.summary()),
            self.settings.live_effect,
            self.settings.glow_line,
            self.settings.effects_quality,
            self.shown_effect(cx),
            self.full_effects(cx),
            self.settings.effects_rate,
            self.settings
                .effects_rate
                .interval(self.full_effects(cx), self.native_fps)
                .as_millis(),
            self.simulated,
            prefs::speed_label(self.sim_speed()),
        );
        out += &format!(
            "detected: {:?}\nauto_detect: {}\neditor: {}\n",
            self.detected,
            self.settings.auto_detect_holder,
            self.editor.is_some()
        );
        out += &format!(
            "frame detection: margin={:+.1}mm straighten={}\n",
            self.settings.frame_margin_mm, self.settings.straighten_frames
        );
        out += &format!(
            "color: rgb={:?} gray={:?} input={:?} approximate={}\n",
            self.settings.output_space,
            self.settings.gray_output,
            self.input_profile.name(),
            self.input_profile.is_approximate(),
        );
        out += &format!(
            "view color: managed={} display={:?} origin={}\n",
            self.settings.manage_display,
            self.display.name(),
            self.display_origin.label(),
        );
        out += &format!(
            "output prefs: compress={} max_flexcolor_compat={}\n",
            self.settings.compress_exports, self.settings.max_flexcolor_compat,
        );
        let e = &self.settings.export;
        out += &format!(
            "export: format={:?} bits={} quality={} long_edge={} sharpening={:?} rounding={:?} \
             dng={:?}\n",
            e.format,
            e.bits(),
            e.quality(),
            e.long_edge.map_or("full".into(), |v| v.to_string()),
            e.sharpening,
            self.settings.export_rounding,
            e.dng_content,
        );
        out += &format!(
            "scanner prefs: calibrate_every_scan={} idle_minutes={} include_serial={}\ninfo_section: {}\n",
            self.settings.calibrate_every_scan,
            self.settings.idle_minutes,
            self.settings.include_serial,
            if self.collapsed.contains("Info") {
                "collapsed"
            } else {
                "open"
            },
        );
        if let Some(rows) = self
            .selected
            .map(|i| self.docs[i].doc())
            .map(|d| info::info_rows(d))
        {
            out += &match rows {
                Some(rows) => rows
                    .iter()
                    .map(|(k, v)| format!("info {k}: {v}\n"))
                    .collect::<String>(),
                None => "info: none\n".into(),
            };
        }
        out += &self.roll_state();
        out += &self.names_state();
        out += &self.shortcuts_state(cx);
        for h in &self.profiles.read(cx).store.holders {
            let aps: Vec<String> = h
                .apertures
                .iter()
                .map(|a| {
                    format!(
                        "{}@{:.2}+{:.2}x{:.2}",
                        a.name, a.y_offset, a.height, a.width
                    )
                })
                .collect();
            out += &format!(
                "holder {}: {} group={} code={:?} apertures=[{}]\n",
                h.id,
                h.name,
                h.group(),
                h.code.map(|c| format!("{c:04X}")),
                aps.join(", ")
            );
        }
        out += &self.library_state();
        out
    }

    /// Connects the simulator and takes a preview, for trying the app without a scanner.
    pub fn demo(&mut self, cx: &mut Context<Self>) {
        self.session.send(Command::Connect(Source::Simulator));
        self.start_preview(cx);
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Workspace {
        let mut settings = AppSettings::load();
        let (display, display_origin) =
            crate::display::resolve(window, settings.display_profile.as_deref());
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
        let (session, events) = Session::start();
        session.send(Command::SetCalPolicy(settings.cal_policy()));
        let profiles = cx.new(|_| Profiles::load(config_dir().join("holders.json")));
        let profiles_watch = cx.observe(&profiles, |_, _, cx| cx.notify());
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let sliders = SliderSet {
            saturation: slider(-50.0, 50.0, 1.0, 0.0, cx),
            contrast: slider(-50.0, 50.0, 1.0, 0.0, cx),
            brightness: slider(-50.0, 50.0, 1.0, 0.0, cx),
            usm_amount: slider(-100.0, 500.0, 5.0, 0.0, cx),
            usm_radius: slider(1.0, 50.0, 1.0, 10.0, cx),
            usm_threshold: slider(0.0, 255.0, 1.0, 0.0, cx),
            color_noise: slider(0.0, 40.0, 1.0, 0.0, cx),
            exposure: slider(-2.0, 2.0, 0.05, 0.0, cx),
            red: slider(-0.3, 0.3, 0.005, 0.0, cx),
            green: slider(-0.3, 0.3, 0.005, 0.0, cx),
            blue: slider(-0.3, 0.3, 0.005, 0.0, cx),
            print_contrast: slider(0.4, 2.5, 0.05, 1.0, cx),
        };
        let mut subs = Vec::new();
        for s in [
            &sliders.saturation,
            &sliders.contrast,
            &sliders.brightness,
            &sliders.usm_amount,
            &sliders.usm_radius,
            &sliders.usm_threshold,
            &sliders.color_noise,
            &sliders.exposure,
            &sliders.red,
            &sliders.green,
            &sliders.blue,
            &sliders.print_contrast,
        ] {
            subs.push(cx.subscribe_in(
                s,
                window,
                |this: &mut Workspace, _, ev: &SliderEvent, window, cx| match ev {
                    SliderEvent::Change(_) => this.apply_sliders(Step::Continue, window, cx),
                    SliderEvent::Release(_) => {
                        if let Some(i) = this.selected {
                            this.docs[i].end_step();
                        }
                    }
                },
            ));
        }
        subs.push(profiles_watch);
        // The display profile follows the window to another screen.
        subs.push(
            cx.observe_window_bounds(window, |this, window, cx| this.refresh_display(window, cx)),
        );
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            this.refresh_display(window, cx);
            this.follow_system_accent(cx);
        }));
        let dust_ui = dust::DustUi::new(window, cx, &mut subs);
        let neg_ui = negative::NegUi::new(window, cx, &mut subs);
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
        // Looking for SCSI devices can take a moment; don't hold up the window for it.
        cx.spawn(async move |this, cx| {
            let devices = cx
                .background_executor()
                .spawn(async { flextight_transport::enumerate().unwrap_or_default() })
                .await;
            let _ = this.update(cx, |w, cx| w.set_devices(devices, cx));
        })
        .detach();
        let (film, engine) = (
            settings.default_film.film(),
            settings.default_engine.engine(),
        );
        let collapsed = settings.collapsed.iter().cloned().collect();
        let library = library::LibraryUi::open();
        let roll_ui = roll::RollUi::new(settings.current_roll.as_deref(), library.rolls_store());
        let mut ws = Workspace {
            session,
            connected: None,
            simulated: false,
            live: None,
            live_ticking: false,
            fx_throttled: false,
            job_crops: HashMap::new(),
            job_orients: HashMap::new(),
            job_skews: HashMap::new(),
            busy: false,
            progress: None,
            status: "Looking for scanners...".into(),
            devices: Vec::new(),
            frame: standard_frame(1),
            profiles,
            settings,
            input_profile: Arc::new(prefs::load_input_profile()),
            display,
            display_origin,
            native_fps: crate::display::refresh_rate(window),
            view_color_key: 0,
            detected: None,
            editor: None,
            regions: None,
            scan_glow: None,
            making_clip_overlays: false,
            collapsed,
            film,
            engine: if film.is_positive() {
                EngineKind::Classic
            } else {
                engine
            },
            negative_engine: if engine == EngineKind::Classic && film.is_positive() {
                EngineKind::Print
            } else {
                engine
            },
            resolution: Resolution::Native,
            zoom: false,
            resolution_note: None,
            holder_open: false,
            drawer_open: false,
            drawer_auto: false,
            docs: Vec::new(),
            selected: None,
            marked: BTreeSet::new(),
            clipboard: None,
            close_armed: false,
            batch_setting: None,
            batch_film: film,
            batch_engine: engine,
            queue: Vec::new(),
            scan_run: None,
            next_job: 1,
            next_doc: 1,
            focus,
            gesture: None,
            crop_sel: None,
            aspect: Aspect::Free,
            portrait: false,
            view_zoom: 1.0,
            pan: (0.0, 0.0),
            compare: None,
            viewer_bounds: Rc::new(Cell::new(Bounds::default())),
            dens: Default::default(),
            dust_ui,
            neg_ui,
            roll_ui,
            library,
            fw: firmware::FirmwareUi::load(),
            sheet: None,
            pane_focus: cx.focus_handle(),
            names: Default::default(),
            key_edit: Default::default(),
            sliders,
            syncing_sliders: false,
            pending_slider_sync: false,
            _subscriptions: subs,
            _events: events_task,
        };
        ws.view_color_key = ws.view_color().key();
        ws.first_run_firmware();
        ws.library_startup(cx);
        ws.refresh_menus(cx);
        ws
    }

    fn set_devices(
        &mut self,
        devices: Vec<flextight_transport::DeviceInfo>,
        cx: &mut Context<Self>,
    ) {
        if self.connected.is_none() {
            self.status = if devices.is_empty() {
                "No scanner found. Use the simulator to try things out.".into()
            } else {
                format!("{} SCSI device(s) found.", devices.len())
            };
        }
        self.devices = devices;
        cx.notify();
    }

    fn find_scanners(&mut self, cx: &mut Context<Self>) {
        self.status = "Looking for scanners...".into();
        cx.spawn(async move |this, cx| {
            let devices = cx
                .background_executor()
                .spawn(async { flextight_transport::enumerate().unwrap_or_default() })
                .await;
            let _ = this.update(cx, |w, cx| w.set_devices(devices, cx));
        })
        .detach();
        cx.notify();
    }

    /// Where scans are written: `FLEXDRUM_OUTPUT_DIR`, the chosen folder, or Pictures.
    fn output_dir(&self) -> PathBuf {
        if let Some(d) = std::env::var_os("FLEXDRUM_OUTPUT_DIR") {
            return PathBuf::from(d);
        }
        self.settings.output_dir.clone().unwrap_or_else(|| {
            dirs::picture_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Flexdrum")
        })
    }

    /// Shows or hides the histogram (the toolbar and viewer toggles, the View menu, Alt Cmd/Ctrl H).
    fn toggle_histogram(&mut self, cx: &mut Context<Self>) {
        self.settings.show_histogram = !self.settings.show_histogram;
        self.save_settings(cx);
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.collapsed = self.collapsed.iter().cloned().collect();
        self.session
            .send(Command::SetCalPolicy(self.settings.cal_policy()));
        self.settings.save();
        self.refresh_menus(cx);
        self.view_color_changed(cx);
        cx.notify();
    }

    /// How the viewer shows images now: the export's color options and format, and the display
    /// profile unless color management of the display is off.
    pub(super) fn view_color(&self) -> render::ViewColor {
        render::ViewColor {
            color: flexdrum_imaging::icc::ColorOptions {
                rgb: self.settings.output_space,
                gray: self.settings.gray_output,
                input: Some(self.input_profile.clone()),
            },
            format: self.settings.export.format,
            display: self.settings.manage_display.then(|| self.display.clone()),
        }
    }

    /// Looks up the display profile again (the window moved, or the chosen file changed).
    pub(super) fn refresh_display(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.native_fps = crate::display::refresh_rate(window);
        // Only the screen's profile changes with the window; a chosen one stays.
        match &self.display_origin {
            crate::display::DisplayOrigin::Env => return,
            crate::display::DisplayOrigin::File(p)
                if self.settings.display_profile.as_deref() == Some(p.as_path()) =>
            {
                return;
            }
            _ => {}
        }
        let (display, origin) =
            crate::display::resolve(window, self.settings.display_profile.as_deref());
        if display.id() != self.display.id() || origin != self.display_origin {
            self.display = display;
            self.display_origin = origin;
            self.view_color_changed(cx);
            cx.notify();
        }
    }

    /// Re-renders what is on screen when the output space, the scanner profile or the display
    /// changed. Other documents re-render when shown (their render key no longer matches).
    pub(super) fn view_color_changed(&mut self, cx: &mut Context<Self>) {
        let key = self.view_color().key();
        if key == self.view_color_key {
            return;
        }
        self.view_color_key = key;
        for d in &mut self.docs {
            d.before = None;
        }
        if let Some(i) = self.selected {
            self.ensure_render(i, cx);
            if self.compare.is_some() {
                self.ensure_before(i, cx);
            }
        }
    }

    // ---- scanner events -------------------------------------------------------------------

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Connected {
                name,
                serial,
                simulated,
            } => {
                self.simulated = simulated;
                if simulated {
                    self.simulator_connected();
                }
                self.status = format!("Connected to {name} {serial}");
                self.connected = Some((name, serial));
                self.refresh_menus(cx);
            }
            Event::Disconnected => {
                self.connected = None;
                self.detected = None;
                self.status = "Disconnected".into();
                self.refresh_menus(cx);
            }
            Event::Progress { fraction, message } => self.progress = Some((fraction, message)),
            Event::Rows(band) => self.on_rows(band, cx),
            Event::HolderDetected { detection, frame } => {
                let what = match (detection, frame) {
                    (_, Some(f)) => {
                        self.frame = f;
                        format!("Holder: {}", f.name)
                    }
                    (Detection::Empty, _) => "No holder inserted".to_string(),
                    (Detection::Unreadable, _) => "Holder not recognized".to_string(),
                    (Detection::Code(c), None) => format!("Unknown holder code {c:04X}"),
                };
                self.status = match frame {
                    Some(f) => format!("Detected {}; previewing...", f.name),
                    None => format!(
                        "{what}. Insert a holder, or turn off holder detection to pick a frame by hand."
                    ),
                };
                self.detected = Some(what);
            }
            Event::Preview { image, info } => {
                let frame = info.frame;
                let details = scan_details(&info, self.settings.include_serial);
                let hints = FitHints {
                    size_cm: Some(size_cm(&image, info.plan.dpi)),
                    nominal_cm: detect::nominal_from_name(frame.name),
                    sample: None,
                };
                let setting = fit_for(
                    self.engine,
                    workflow::default_setting(self.film),
                    &image,
                    hints,
                );
                let doc = workflow::document_from_scan(image, &details, setting);
                // Earlier previews stay in the filmstrip with their crops; the newest goes first.
                let n = self
                    .docs
                    .iter()
                    .filter(
                        |d| matches!(d.kind(), Kind::Preview { frame: f, .. } if f.id == frame.id),
                    )
                    .count();
                let name = if n == 0 {
                    format!("Preview {}", frame.name)
                } else {
                    format!("Preview {} ({})", frame.name, n + 1)
                };
                let id = self.alloc_doc();
                let display = self.preview_display(frame.id);
                let mut d = Doc::new(
                    id,
                    name,
                    Kind::Preview {
                        frame,
                        crops: Vec::new(),
                        display,
                    },
                    doc,
                );
                // The finished live frame stands in until the real render lands (no blank flash).
                if let Some(l) = self.live.take().filter(|l| l.received >= l.total) {
                    d.rendered = l.frame.map(|f| f.image);
                }
                self.docs.insert(0, d);
                self.select(Some(0), cx);
                self.status = "Preview ready. Drag on the image to add crops, then Scan.".into();
            }
            Event::JobStarted { job } => self.set_job(job, JobState::Scanning),
            Event::Scanned {
                job,
                name,
                image,
                info,
            } => {
                self.end_live(LiveTarget::Job(job));
                let details = scan_details(&info, self.settings.include_serial);
                // The batch shares the preview's setting; levels for the classic engine are
                // re-fitted per frame, negative parameters stay shared for consistency. Without a
                // preview every frame is fitted on its own.
                let base = self.batch_setting.clone();
                let (film, engine) = (self.batch_film, self.batch_engine);
                // The crop's rotation goes into FlexColor's keys, so the file opens upright.
                let orient = self.job_orients.remove(&job).unwrap_or_default();
                // The crop's skew is Flexdrum's own key: the 3F keeps the unturned box.
                let skew = self.job_skews.remove(&job).unwrap_or(0.0);
                // The roll and frame number the job got when the batch started.
                let catalog = self.roll_ui.jobs.remove(&job);
                let dpi = info.plan.dpi;
                let id = self.alloc_doc();
                let dir = self.output_dir();
                let path = match self.scan_target(job, &name, catalog.as_ref()) {
                    Ok(p) => p,
                    Err(e) => {
                        let msg = format!("cannot write to {}: {e}", dir.display());
                        self.status = format!("Scan {job}: {msg}");
                        self.set_job(job, JobState::Failed(msg));
                        cx.notify();
                        return;
                    }
                };
                self.set_job(job, JobState::Saving);
                self.status = format!("Scan {job} received, saving...");
                cx.spawn(async move |this, cx| {
                    let (doc, view) = cx
                        .background_executor()
                        .spawn(async move {
                            let setting = match base {
                                Some(b) if develop::engine(&b) == EngineKind::Classic => {
                                    fit_for(EngineKind::Classic, b, &image, FitHints::default())
                                }
                                Some(b) => b,
                                None => fit_for(
                                    engine,
                                    workflow::default_setting(film),
                                    &image,
                                    FitHints {
                                        size_cm: Some(size_cm(&image, dpi)),
                                        ..FitHints::default()
                                    },
                                ),
                            };
                            let mut setting = orient.apply_to(setting);
                            develop::set_skew(&mut setting, skew);
                            let mut doc = workflow::document_from_scan(image, &details, setting);
                            doc.set_catalog(catalog.as_ref());
                            let view = Arc::new(doc.image.downscale(VIEW_SIDE));
                            (doc, view)
                        })
                        .await;
                    let to_save = doc.clone();
                    let doc_name = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or(name);
                    let _ = this.update(cx, |w, cx| {
                        let mut d = Doc::with_view(
                            id,
                            doc_name,
                            Kind::Scan {
                                path: Some(path.clone()),
                            },
                            doc,
                            view,
                        );
                        d.save = SaveState::Saving;
                        // Scans develop in parallel and can finish out of order; keep them in
                        // the order they were scanned (ids rise with each scan).
                        let i = w.docs.iter().rposition(|d| d.id < id).map_or(0, |p| p + 1);
                        w.docs.insert(i, d);
                        if let Some(s) = w.selected.as_mut().filter(|s| **s >= i) {
                            *s += 1;
                        }
                        w.ensure_render(i, cx);
                        cx.notify();
                    });
                    let p = path.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move { to_save.save(&p, Flavor::Flexdrum) })
                        .await;
                    let _ = this.update(cx, |w, cx| {
                        if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                            d.save = match &result {
                                Ok(()) => SaveState::Saved,
                                Err(e) => SaveState::Failed(e.to_string()),
                            };
                        }
                        if result.is_ok() {
                            w.library_attach(id, path.clone(), cx);
                        }
                        w.set_job(
                            job,
                            match &result {
                                Ok(()) => JobState::Done(path.clone()),
                                Err(e) => JobState::Failed(format!("not saved: {e}")),
                            },
                        );
                        w.status = match result {
                            Ok(()) => format!("Scan {job} saved to {}", path.display()),
                            Err(e) => format!("Scan {job} NOT saved ({}): {e}", path.display()),
                        };
                        cx.notify();
                    });
                })
                .detach();
            }
            Event::JobFailed { job, error } => {
                self.end_live(LiveTarget::Job(job));
                let state = match error.as_str() {
                    "canceled" => JobState::Canceled,
                    "removed" => JobState::Removed,
                    _ => JobState::Failed(error.clone()),
                };
                if !matches!(state, JobState::Removed) {
                    self.status = match &state {
                        JobState::Canceled => format!("Scan {job} canceled"),
                        _ => format!("Scan {job} failed: {error}"),
                    };
                }
                self.set_job(job, state);
            }
            Event::Idle => {
                self.live = None;
                self.busy = false;
                self.progress = None;
                self.refresh_menus(cx);
            }
            Event::Error(e) => {
                self.live = None;
                self.busy = false;
                self.progress = None;
                self.status = e;
                self.refresh_menus(cx);
            }
        }
        cx.notify();
    }

    fn end_live(&mut self, target: LiveTarget) {
        if self.live.as_ref().is_some_and(|l| l.target == target) {
            self.live = None;
        }
    }

    /// The simulator's speed multiplier (0 = instant).
    pub fn sim_speed(&self) -> f32 {
        self.session.sim_speed().get()
    }

    /// Sets the simulator's speed; a running scan picks it up from its next read.
    pub fn set_sim_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
        self.session.sim_speed().set(speed);
        cx.notify();
    }

    fn set_job(&mut self, job: u64, state: JobState) {
        if let Some(q) = self.queue.iter_mut().find(|q| q.id == job) {
            q.state = state;
        }
    }

    fn alloc_doc(&mut self) -> u64 {
        self.next_doc += 1;
        self.next_doc
    }

    // ---- selection, rendering ------------------------------------------------------------

    fn select(&mut self, i: Option<usize>, cx: &mut Context<Self>) {
        self.selected = i.filter(|i| *i < self.docs.len());
        self.marked.clear();
        self.focus_doc(cx);
    }

    /// Makes `selected` the document shown, keeping the filmstrip marks.
    fn focus_doc(&mut self, cx: &mut Context<Self>) {
        self.gesture = None;
        self.crop_sel = None;
        self.view_zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.close_armed = false;
        if let Some(i) = self.selected {
            self.marked.insert(self.docs[i].id);
            let s = self.docs[i].setting();
            self.engine = develop::engine(&s);
            self.film = develop::film(&s);
            if !self.film.is_positive() {
                self.negative_engine = self.engine;
            }
            if let Kind::Preview { frame, .. } = self.docs[i].kind() {
                self.frame = *frame;
            }
            self.pending_slider_sync = true;
            self.docs[i].end_step();
            self.ensure_render(i, cx);
            if self.compare.is_some() {
                self.ensure_before(i, cx);
            }
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    fn ensure_render(&mut self, i: usize, cx: &mut Context<Self>) {
        // A render in flight calls this again when it lands, so the key (a serialization of the
        // whole setting) is only worked out once per render, not for every slider event.
        if self.docs[i].rendering {
            return;
        }
        let color = self.view_color();
        let d = &mut self.docs[i];
        let setting = d.render_setting();
        let key = render::setting_key(&setting) ^ color.key();
        if d.rendered.is_some() && d.rendered_key == key {
            return;
        }
        d.rendering = true;
        let view = d.view().clone();
        let (dark, dpi) = (d.doc().dark_std_dev(), d.doc().dpi);
        let scale = view_scale(&view, d.doc());
        let doc_id = d.id;
        let clip = self.clip_overlays();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    render::render_view(&view, &setting, dark, dpi, scale, &color, clip)
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    let d = &mut w.docs[i];
                    d.rendering = false;
                    d.rendered = Some(r.image);
                    d.histogram = Some(r.histogram);
                    d.clipping = Some(r.clipping);
                    d.dust = r.dust;
                    d.rendered_key = key;
                    // Settings may have moved on while this rendered.
                    w.ensure_render(i, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Which clipping overlays are switched on: (shadows, highlights).
    fn clip_overlays(&self) -> (bool, bool) {
        (self.settings.clip_shadows, self.settings.clip_highlights)
    }

    /// Makes, in the background, a clipping overlay that was switched on after the shown
    /// document rendered (renders make only the overlays that are on).
    pub(super) fn ensure_clip_overlays(&mut self, cx: &mut Context<Self>) {
        let want = self.clip_overlays();
        let Some(i) = self.selected else { return };
        let d = &self.docs[i];
        let Some(c) = &d.clipping else { return };
        if self.making_clip_overlays || !c.missing(want) {
            return;
        }
        self.making_clip_overlays = true;
        let (map, doc_id) = (c.map.clone(), d.id);
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn({
                    let map = map.clone();
                    async move { render::Clipping::new(map, want) }
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.making_clip_overlays = false;
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == doc_id)
                    && let Some(c) = &mut d.clipping
                    // A newer render may have replaced the map meanwhile.
                    && Arc::ptr_eq(&c.map, &map)
                {
                    c.shadows = c.shadows.take().or(made.shadows);
                    c.highlights = c.highlights.take().or(made.highlights);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Renders the document's original setting once, for before/after.
    fn ensure_before(&mut self, i: usize, cx: &mut Context<Self>) {
        let color = self.view_color();
        let key = color.key();
        let d = &mut self.docs[i];
        if d.before.is_some() || d.rendering_before {
            return;
        }
        d.rendering_before = true;
        let (view, setting, doc_id) = (d.view().clone(), d.render_original(), d.id);
        let (dark, dpi) = (d.doc().dark_std_dev(), d.doc().dpi);
        let scale = view_scale(&view, d.doc());
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_executor()
                .spawn(async move {
                    render::render_view(&view, &setting, dark, dpi, scale, &color, (false, false))
                })
                .await
                .image;
            let _ = this.update(cx, |w, cx| {
                let current = w.view_color().key() == key;
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    let d = &mut w.docs[i];
                    d.rendering_before = false;
                    if current {
                        d.before = Some(image);
                    } else if w.compare.is_some() && w.selected == Some(i) {
                        // The display or output space changed while this rendered.
                        w.ensure_before(i, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- adjustments ---------------------------------------------------------------------

    fn sync_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let a = develop::adjustments(&self.docs[i].setting());
        self.syncing_sliders = true;
        let set = |e: &Entity<SliderState>, v: f32, window: &mut Window, cx: &mut Context<Self>| {
            e.update(cx, |st, cx| st.set_value(v, window, cx));
        };
        match a {
            Adjustments::Classic {
                saturation,
                contrast,
                brightness,
                sharpen,
            } => {
                for (e, v) in [
                    (&self.sliders.usm_amount, sharpen.amount),
                    (&self.sliders.usm_radius, sharpen.radius),
                    (&self.sliders.usm_threshold, sharpen.threshold),
                    (&self.sliders.color_noise, sharpen.color_noise_radius),
                ] {
                    set(&e.clone(), v as f32, window, cx);
                }
                set(
                    &self.sliders.saturation.clone(),
                    saturation as f32,
                    window,
                    cx,
                );
                set(&self.sliders.contrast.clone(), contrast as f32, window, cx);
                set(
                    &self.sliders.brightness.clone(),
                    brightness as f32,
                    window,
                    cx,
                );
            }
            Adjustments::Negative {
                exposure,
                balance,
                print_contrast,
            } => {
                set(&self.sliders.exposure.clone(), exposure, window, cx);
                set(&self.sliders.red.clone(), balance[0], window, cx);
                set(&self.sliders.green.clone(), balance[1], window, cx);
                set(&self.sliders.blue.clone(), balance[2], window, cx);
                if let Some(c) = print_contrast {
                    set(&self.sliders.print_contrast.clone(), c, window, cx);
                }
            }
        }
        self.sync_dust(window, cx);
        self.sync_negative(window, cx);
        self.syncing_sliders = false;
    }

    fn apply_sliders(&mut self, step: Step, _window: &mut Window, cx: &mut Context<Self>) {
        if self.syncing_sliders {
            return;
        }
        let Some(i) = self.selected else { return };
        let v = |e: &Entity<SliderState>, cx: &Context<Self>| e.read(cx).value().start();
        let mut s = self.docs[i].setting();
        let a = match develop::adjustments(&s) {
            Adjustments::Classic { sharpen, .. } => Adjustments::Classic {
                saturation: v(&self.sliders.saturation, cx).round() as i64,
                contrast: v(&self.sliders.contrast, cx).round() as i64,
                brightness: v(&self.sliders.brightness, cx).round() as i64,
                // The toggles live in the setting; the sliders carry the numbers.
                sharpen: Sharpening {
                    amount: v(&self.sliders.usm_amount, cx).round() as i64,
                    radius: v(&self.sliders.usm_radius, cx).round() as i64,
                    threshold: v(&self.sliders.usm_threshold, cx).round() as i64,
                    color_noise_radius: v(&self.sliders.color_noise, cx).round() as i64,
                    ..sharpen
                },
            },
            Adjustments::Negative { print_contrast, .. } => Adjustments::Negative {
                exposure: v(&self.sliders.exposure, cx),
                balance: [
                    v(&self.sliders.red, cx),
                    v(&self.sliders.green, cx),
                    v(&self.sliders.blue, cx),
                ],
                print_contrast: print_contrast.map(|_| v(&self.sliders.print_contrast, cx)),
            },
        };
        develop::set_adjustments(&mut s, &a);
        self.docs[i].set_setting(s, step);
        self.ensure_render(i, cx);
        cx.notify();
    }

    /// Sets one slider back to its neutral value.
    fn reset_slider(
        &mut self,
        which: &Entity<SliderState>,
        value: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        which.update(cx, |st, cx| st.set_value(value, window, cx));
        if *which == self.dust_ui.level {
            return self.apply_dust_level(Step::New, cx);
        }
        if *which == self.neg_ui.crosstalk {
            return self.apply_crosstalk(Step::New, cx);
        }
        self.apply_sliders(Step::New, window, cx);
    }

    fn set_film(&mut self, f: Film, cx: &mut Context<Self>) {
        if self.film == f {
            return;
        }
        if !self.film.is_positive() {
            self.negative_engine = self.engine;
        }
        self.film = f;
        if !f.is_positive() {
            self.engine = self.negative_engine;
        }
        self.refit(cx);
    }

    /// How the modern engines make gray for the selected document.
    /// Flips one of the sharpening toggles on the selected document, as one undo step.
    fn set_sharpening(&mut self, f: fn(&mut Sharpening), cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let mut s = self.docs[i].setting();
        let Adjustments::Classic {
            saturation,
            contrast,
            brightness,
            mut sharpen,
        } = develop::adjustments(&s)
        else {
            return;
        };
        f(&mut sharpen);
        develop::set_adjustments(
            &mut s,
            &Adjustments::Classic {
                saturation,
                contrast,
                brightness,
                sharpen,
            },
        );
        self.docs[i].set_setting(s, Step::New);
        self.ensure_render(i, cx);
        cx.notify();
    }

    fn set_gray_mix(&mut self, mix: GrayMix, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let mut s = self.docs[i].setting();
        if develop::gray_mix(&s) == mix {
            return;
        }
        develop::set_gray_mix(&mut s, mix);
        self.docs[i].set_setting(s, Step::New);
        self.ensure_render(i, cx);
        cx.notify();
    }

    fn set_engine(&mut self, e: EngineKind, cx: &mut Context<Self>) {
        if self.engine == e || (self.film.is_positive() && e != EngineKind::Classic) {
            return;
        }
        self.engine = e;
        self.negative_engine = e;
        self.refit(cx);
    }

    /// Film type or engine changed: rebuild the setting from defaults and fit it to the image.
    fn refit(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else {
            self.refresh_menus(cx);
            cx.notify();
            return;
        };
        // Keep the orientation and gray mix the user chose.
        let old = self.docs[i].setting();
        let mut s = develop::keep_orientation(
            &old,
            self.fit_doc(self.engine, workflow::default_setting(self.film), i),
        );
        develop::set_gray_mix(&mut s, develop::gray_mix(&old));
        // Positives always use the classic engine; keep the panel in step with what was applied.
        self.engine = develop::engine(&s);
        self.docs[i].set_setting(s, Step::New);
        self.pending_slider_sync = true;
        self.ensure_render(i, cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Rotates (quarter turns, clockwise) or flips: the selected crop's scan, else the document
    /// (a scan in FlexColor's keys, a preview on screen only, its crops staying on the film).
    fn orient(&mut self, turns: i64, mirror: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if let Some(ci) = self.crop_sel.filter(|_| self.docs[i].is_preview())
            && self.docs[i].rotate_crop(ci, turns, mirror)
        {
            let o = self.docs[i].crops()[ci].orient;
            let label = o.label();
            self.status = format!(
                "Crop {} scans {}",
                ci + 1,
                if label.is_empty() {
                    "upright".to_string()
                } else {
                    format!(
                        "{} {label}",
                        if o.turns.is_multiple_of(4) {
                            ""
                        } else {
                            "turned"
                        }
                    )
                    .trim()
                    .to_string()
                }
            );
            cx.notify();
            return;
        }
        self.orient_doc(turns, mirror, cx);
    }

    /// Rotates or flips the selected document itself, whatever crop is selected: a scan in
    /// FlexColor's keys, a preview on screen only.
    fn orient_doc(&mut self, turns: i64, mirror: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.docs[i].rotate(turns, mirror);
        self.gesture = None;
        self.view_zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.docs[i].before = None;
        self.ensure_render(i, cx);
        if self.compare.is_some() {
            self.ensure_before(i, cx);
        }
        cx.notify();
    }

    /// Turns every crop of the selected preview, and of every other marked preview when several
    /// are marked, as one undo step each.
    fn orient_all(&mut self, turns: i64, cx: &mut Context<Self>) {
        let Some(sel) = self.selected else { return };
        let many = self.marked.len() > 1 && self.marked.contains(&self.docs[sel].id);
        let (mut docs, mut crops) = (0, 0);
        for i in 0..self.docs.len() {
            if i != sel && !(many && self.marked.contains(&self.docs[i].id)) {
                continue;
            }
            let n = self.docs[i].crops().len();
            if self.docs[i].rotate_all_crops(turns) {
                docs += 1;
                crops += n;
            }
        }
        self.status = match (docs, crops) {
            (0, _) => "No crops to turn".to_string(),
            (1, n) => format!(
                "Turned {n} crop{} {}",
                if n == 1 { "" } else { "s" },
                if turns < 0 { "left" } else { "right" }
            ),
            (d, n) => format!(
                "Turned {n} crops on {d} previews {}",
                if turns < 0 { "left" } else { "right" }
            ),
        };
        cx.notify();
    }

    /// How a new preview of `frame` is shown: as the newest earlier preview of it was.
    fn preview_display(&self, frame: i32) -> Orient {
        self.docs
            .iter()
            .find_map(|d| match d.kind() {
                Kind::Preview {
                    frame: f, display, ..
                } if f.id == frame => Some(*display),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if !self.docs[i].undo() {
            self.status = "Nothing to undo".into();
            cx.notify();
            return;
        }
        self.after_restore(i, cx);
        self.status = "Undone".into();
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if !self.docs[i].redo() {
            self.status = "Nothing to redo".into();
            cx.notify();
            return;
        }
        self.after_restore(i, cx);
        self.status = "Redone".into();
    }

    fn after_restore(&mut self, i: usize, cx: &mut Context<Self>) {
        // The orientation may have changed: before/after renders again when shown.
        self.docs[i].before = None;
        if self.compare.is_some() {
            self.ensure_before(i, cx);
        }
        self.clamp_pan();
        let s = self.docs[i].setting();
        self.engine = develop::engine(&s);
        self.film = develop::film(&s);
        self.crop_sel = self.crop_sel.filter(|&c| c < self.docs[i].crops().len());
        self.pending_slider_sync = true;
        self.ensure_render(i, cx);
        cx.notify();
    }

    fn copy_settings(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.clipboard = Some(self.docs[i].setting());
        self.status = format!("Copied the adjustments of {}", self.docs[i].name);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Pastes copied adjustments onto every marked document (each keeps its orientation).
    fn paste_settings(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.clipboard.clone() else {
            return;
        };
        self.apply_to_marked(s, cx);
    }

    /// Gives the other marked documents the selected one's adjustments.
    fn sync_marked(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let s = self.docs[i].setting();
        self.apply_to_marked(s, cx);
    }

    fn apply_to_marked(&mut self, s: ImageSetting, cx: &mut Context<Self>) {
        let mut n = 0;
        for i in 0..self.docs.len() {
            if !self.marked.contains(&self.docs[i].id) || !self.docs[i].paste_adjustments(&s) {
                continue;
            }
            self.ensure_render(i, cx);
            n += 1;
        }
        if let Some(i) = self.selected {
            let s = self.docs[i].setting();
            self.engine = develop::engine(&s);
            self.film = develop::film(&s);
        }
        self.pending_slider_sync = true;
        self.status = format!("Adjustments applied to {n} document(s)");
        cx.notify();
    }

    // ---- filmstrip -------------------------------------------------------------------------

    /// A click on filmstrip cell `i`: plain selects, Cmd/Ctrl toggles, Shift extends.
    fn click_doc(&mut self, i: usize, m: Modifiers, cx: &mut Context<Self>) {
        let id = self.docs[i].id;
        if m.shift {
            let from = self.selected.unwrap_or(i);
            let (a, b) = (from.min(i), from.max(i));
            for d in &self.docs[a..=b] {
                self.marked.insert(d.id);
            }
            self.selected = Some(i);
            self.focus_doc(cx);
        } else if if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        } {
            if self.marked.contains(&id) && self.marked.len() > 1 {
                self.marked.remove(&id);
                if self.selected == Some(i) {
                    self.selected = self.docs.iter().position(|d| self.marked.contains(&d.id));
                    self.focus_doc(cx);
                }
            } else {
                self.selected = Some(i);
                self.focus_doc(cx);
            }
        } else {
            self.select(Some(i), cx);
        }
        cx.notify();
    }

    /// A click on the filmstrip cell of crop `n` of preview `i`: shows that preview zoomed onto
    /// the crop, with the crop selected for editing.
    fn click_crop(&mut self, i: usize, n: usize, cx: &mut Context<Self>) {
        if self.selected != Some(i) {
            self.select(Some(i), cx);
        }
        if n >= self.docs[i].crops().len() {
            return;
        }
        self.gesture = None;
        self.crop_sel = Some(n);
        self.zoom_to_crop(n, cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    fn select_all_docs(&mut self, cx: &mut Context<Self>) {
        self.marked = self.docs.iter().map(|d| d.id).collect();
        if self.selected.is_none() && !self.docs.is_empty() {
            self.selected = Some(0);
            self.focus_doc(cx);
        }
        cx.notify();
    }

    /// Closes documents; unsaved edits need a second close to be discarded.
    fn close_docs(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        let unsaved = self
            .docs
            .iter()
            .filter(|d| ids.contains(&d.id) && (d.is_dirty() || d.save == SaveState::Saving))
            // The library keeps a linked scan's edits.
            .filter(|d| d.save == SaveState::Saving || !self.library.is_linked(d.id))
            .count();
        if unsaved > 0 && !self.close_armed {
            self.close_armed = true;
            self.status =
                format!("{unsaved} document(s) have unsaved changes. Close again to discard them.");
            cx.notify();
            return;
        }
        let current = self.selected.map(|i| self.docs[i].id);
        self.docs.retain(|d| !ids.contains(&d.id));
        for id in &ids {
            self.marked.remove(id);
        }
        let next = current
            .and_then(|c| self.docs.iter().position(|d| d.id == c))
            .or(if self.docs.is_empty() { None } else { Some(0) });
        self.selected = next;
        self.close_armed = false;
        self.status = format!("Closed {} document(s)", ids.len());
        if self.selected.is_some() {
            self.focus_doc(cx);
        } else {
            self.refresh_menus(cx);
        }
        cx.notify();
    }

    fn close_marked(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.marked.iter().copied().collect();
        if !ids.is_empty() {
            self.close_docs(ids, cx);
        }
    }

    // ---- scanning ------------------------------------------------------------------------

    /// The preview that Scan works from: the selected one if it shows the chosen frame, otherwise
    /// the newest preview of that frame.
    fn target_preview(&self) -> Option<usize> {
        let cur = self.frame.id;
        let shows = |i: usize| matches!(self.docs[i].kind(), Kind::Preview { frame, .. } if frame.id == cur);
        self.selected
            .filter(|&i| shows(i))
            .or_else(|| (0..self.docs.len()).find(|&i| shows(i)))
    }

    fn scan_label(&self) -> String {
        let crops = self
            .target_preview()
            .map_or(0, |i| self.docs[i].crops().len());
        match crops {
            0 => format!("Scan whole {}", self.frame.name),
            1 => "Scan 1 crop".to_string(),
            n => format!("Scan {n} crops"),
        }
    }

    /// dpi of the selected frame's whole field at take 1: what Native scans at without zoom.
    fn native_dpi(&self) -> f32 {
        optics::take_one_dpi(optics::clamp_field_width(self.frame.width_mode1))
    }

    pub(super) fn set_resolution(&mut self, r: Resolution, cx: &mut Context<Self>) {
        self.resolution = r;
        self.resolution_note = None;
        cx.notify();
    }

    pub(super) fn set_zoom(&mut self, on: bool, cx: &mut Context<Self>) {
        self.zoom = on;
        if on {
            self.resolution_note = None;
        }
        self.keep_resolution_offered();
        cx.notify();
    }

    /// Puts the resolution back to Native when the control no longer offers it (zoom off, or a
    /// holder whose native dpi is higher), with a note saying so: a selected value is never
    /// hidden.
    fn keep_resolution_offered(&mut self) {
        let native = self.native_dpi();
        let r = batch::offered_resolution(self.resolution, native, self.zoom);
        if r == self.resolution {
            return;
        }
        if let Resolution::Dpi(d) = self.resolution
            && d > native + 1.0
        {
            self.resolution_note = Some(format!(
                "{d:.0} dpi needs zoom: back to Native {native:.0} dpi"
            ));
        }
        self.resolution = r;
    }

    fn can_scan(&self) -> bool {
        self.connected.is_some() && !self.busy && (self.simulated || self.fw.ready())
    }

    /// The crops a scan would make: the target preview's, or its whole frame (turned as the
    /// preview is shown) when it has none. With the preview's document id.
    fn batch_crops(&self) -> Option<(u64, Vec<Crop>)> {
        let i = self.target_preview()?;
        let d = &self.docs[i];
        let crops = d.crops().to_vec();
        Some((
            d.id,
            if crops.is_empty() {
                vec![Crop {
                    orient: d.orientation(),
                    ..Crop::WHOLE
                }]
            } else {
                crops
            },
        ))
    }

    /// Planned scans for the target preview's crops (or the whole frame without crops).
    fn jobs(&self) -> Vec<batch::PlannedJob> {
        let (crops, size) = match (self.batch_crops(), self.target_preview()) {
            (Some((_, crops)), Some(i)) => (crops, Some(self.docs[i].size_cm())),
            _ => (Vec::new(), None),
        };
        let opts = ScanOptions {
            resolution: self.resolution,
            zoom: self.zoom,
        };
        let mut jobs = batch::plan_batch(
            self.frame,
            size,
            &crops,
            &opts,
            &Calibration::DEFAULT,
            |_, _, _| String::new(),
        );
        self.name_jobs(&mut jobs, None);
        jobs
    }

    fn start_preview(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.preview_frame(self.settings.auto_detect_holder, cx);
    }

    /// Previews the chosen frame; with `detect`, the scanner's holder decides instead.
    fn preview_frame(&mut self, detect: bool, cx: &mut Context<Self>) {
        self.busy = true;
        if !detect {
            // A by-hand pick: the last holder reading no longer describes what is previewed.
            self.detected = None;
        }
        let custom = detect.then(|| {
            let store = &self.profiles.read(cx).store;
            store
                .holders
                .iter()
                .filter_map(|h| Some((h.code?, h.overview_frame()?)))
                .collect::<Vec<_>>()
        });
        self.session.send(Command::Preview {
            frame: self.frame,
            detect: custom,
        });
        self.status = if detect {
            "Reading the holder...".to_string()
        } else {
            format!("Previewing {}...", self.frame.name)
        };
        self.refresh_menus(cx);
        cx.notify();
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        let target = self.batch_crops();
        let planned = self.jobs();
        let total = planned.len();
        let planned: Vec<_> = planned
            .into_iter()
            .enumerate()
            .filter(|(_, job)| !self.skip_existing(job))
            .collect();
        let first_job = self.next_job;
        let jobs: Vec<ScanJob> = planned
            .into_iter()
            .map(|(n, job)| {
                let id = self.next_job;
                if let Some((doc, crops)) = &target
                    && let Some(c) = crops.get(n)
                {
                    self.job_crops.insert(id, (*doc, *c));
                }
                self.job_orients.insert(id, job.orient);
                self.job_skews.insert(id, job.skew);
                self.roll_for_job(id);
                self.remember_job_name(id, n + 1, &job);
                self.next_job += 1;
                let line = drawer::job_line(&job, self.output_format());
                let (name, request) = (job.name, job.request);
                self.queue.push(QueueItem {
                    id,
                    name: name.clone(),
                    line,
                    state: JobState::Waiting,
                });
                ScanJob { id, name, request }
            })
            .collect();
        self.batch_setting = self.target_preview().map(|i| self.docs[i].setting());
        self.batch_film = self.film;
        self.batch_engine = self.engine;
        self.scan_run = Some(scan_progress::ScanRun::new(first_job..self.next_job));
        self.busy = true;
        self.collapsed.remove("Queue");
        self.peek_drawer(cx);
        self.status = format!("Scanning {} frame(s)...", jobs.len());
        if jobs.len() < total {
            self.status += &format!(" ({} skipped: their files exist)", total - jobs.len());
        }
        self.session.send(Command::Scan(jobs));
        self.refresh_menus(cx);
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        // An open sheet goes first: Esc in Settings during a scan must not cancel the scan.
        if self.gesture.take().is_some() || self.sheet.take().is_some() {
        } else if self.busy {
            self.session.cancel();
            self.status = "Canceling...".into();
        } else if self.crop_sel.take().is_none() && self.sheet.take().is_none() {
            self.compare = None;
        }
        cx.notify();
    }

    fn remove_job(&mut self, job: u64, cx: &mut Context<Self>) {
        self.session.skip(job);
        self.set_job(job, JobState::Removed);
        cx.notify();
    }

    fn clear_finished_jobs(&mut self, cx: &mut Context<Self>) {
        self.queue.retain(|q| {
            matches!(
                q.state,
                JobState::Waiting | JobState::Scanning | JobState::Saving
            )
        });
        cx.notify();
    }

    // ---- files ---------------------------------------------------------------------------

    fn open_files(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let _ = this.update(cx, |w, cx| w.open_paths(paths, cx));
        })
        .detach();
    }

    /// Opens 3F files, or TIFFs that hold FlexColor data (a 3F re-saved by another program).
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            for path in paths {
                let p = path.clone();
                let loaded = cx
                    .background_executor()
                    .spawn(async move {
                        let doc = ScanDocument::open(&p).or_else(|_| {
                            // A 3F that another program re-saved: FlexColor's data, no tags.
                            ScanDocument::import_tiff(
                                &p,
                                PixelEncoding::FlexColorGamma2,
                                workflow::default_setting(Film::ColorNegative),
                            )
                        })?;
                        // Downscaling a full scan takes a while; keep it off the main thread.
                        let view = Arc::new(doc.image.downscale(VIEW_SIDE));
                        Ok::<_, flexdrum_imaging::Error>((doc, view))
                    })
                    .await;
                let _ = this.update(cx, |w, cx| {
                    match loaded {
                        Ok((doc, view)) => {
                            let name = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let id = w.alloc_doc();
                            w.docs.push(Doc::with_view(
                                id,
                                name,
                                Kind::Scan {
                                    path: Some(path.clone()),
                                },
                                doc,
                                view,
                            ));
                            let i = w.docs.len() - 1;
                            w.select(Some(i), cx);
                            w.library_attach(id, path.clone(), cx);
                        }
                        Err(e) => w.status = format!("Could not open {}: {e}", path.display()),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Asks where to export the selected document in the format chosen in Settings.
    fn export_selected(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let ext = self.settings.export.format.extension();
        let (dir, name) = self.suggested(i, "", ext);
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let _ = this.update(cx, |w, cx| w.export_to(path, cx));
        })
        .detach();
    }

    /// Exports the selected document to `path` with the export settings, in the background.
    pub fn export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let doc = self.docs[i].doc().clone();
        let spec = self.settings.export.clone();
        let opts = flexdrum_imaging::document::ExportOptions {
            rounding: self.settings.export_rounding,
            compress: self.settings.compress_exports,
            color: Some(flexdrum_imaging::icc::ColorOptions {
                rgb: self.settings.output_space,
                gray: self.settings.gray_output,
                input: Some(self.input_profile.clone()),
            }),
        };
        self.status = format!("Exporting {}...", spec.format.label());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { doc.export(&p, &spec, &opts) })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.status = match result {
                    Ok(()) => format!("Exported {}", path.display()),
                    Err(e) => format!("Export failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Cmd/Ctrl+S: rewrite a scan this session saved; anything else (opened files, previews)
    /// asks for a location so an original 3F is never overwritten in our format.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let d = &mut self.docs[i];
        let path = match (d.kind(), &d.save) {
            (Kind::Scan { path: Some(p) }, SaveState::Saved | SaveState::Failed(_)) => p.clone(),
            _ => return self.save_selected(Flavor::Flexdrum, cx),
        };
        let (doc, id) = (d.doc().clone(), d.id);
        d.save = SaveState::Saving;
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { doc.save(&p, Flavor::Flexdrum) })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                    d.save = match &result {
                        Ok(()) => SaveState::Saved,
                        Err(e) => SaveState::Failed(e.to_string()),
                    };
                    if result.is_ok() {
                        d.mark_saved();
                    }
                }
                if result.is_ok() {
                    w.library_file_saved(path.clone(), cx);
                }
                w.status = match result {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(e) => format!("Save failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_selected(&mut self, flavor: Flavor, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let id = self.docs[i].id;
        let doc = self.docs[i].doc().clone();
        let suffix = if flavor == Flavor::FlexColor {
            " (FlexColor)"
        } else {
            ""
        };
        let (dir, name) = self.suggested(i, suffix, "fff");
        let opts = SaveOptions {
            binary_settings: self.settings.max_flexcolor_compat,
        };
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { doc.save_with(&p, flavor, opts) })
                .await;
            let _ = this.update(cx, |w, cx| {
                if result.is_ok() && flavor == Flavor::Flexdrum {
                    if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                        d.mark_saved();
                    }
                }
                w.status = match result {
                    Ok(()) => format!("Saved {}", path.display()),
                    Err(e) => format!("Save failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_output_dir(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |w, cx| {
                w.status = format!("Scans now go to {}", dir.display());
                w.settings.output_dir = Some(dir);
                w.save_settings(cx);
            });
        })
        .detach();
    }

    fn reveal_output(&mut self, cx: &mut Context<Self>) {
        let dir = self.output_dir();
        let _ = std::fs::create_dir_all(&dir);
        cx.reveal_path(&dir);
    }

    // ---- custom holders --------------------------------------------------------------------

    fn open_editor(&mut self, holder: u32, window: &mut Window, cx: &mut Context<Self>) {
        let profiles = self.profiles.clone();
        let editor = cx.new(|cx| HolderEditor::new(profiles, holder, window, cx));
        let sub = cx.subscribe_in(
            &editor,
            window,
            |this: &mut Self, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Close => {
                    this.editor = None;
                    // The editor's fields had focus; give it back so shortcuts work again.
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                EditorEvent::Use(frame_id) => {
                    let found = this
                        .profiles
                        .read(cx)
                        .store
                        .frames()
                        .into_iter()
                        .find(|(_, f)| f.id == *frame_id);
                    if let Some((_, f)) = found {
                        this.frame = f;
                        this.editor = None;
                        window.focus(&this.focus, cx);
                        if this.can_scan() {
                            // The chosen custom frame, not whatever the holder code says.
                            this.preview_frame(false, cx);
                        }
                    }
                    cx.notify();
                }
            },
        );
        self.editor = Some((editor, sub));
        // Shown behind the apertures by default: take one if there is none yet.
        let has_preview = self.docs.iter().any(|d| d.is_preview());
        if !has_preview && self.can_scan() {
            self.preview_frame(self.settings.auto_detect_holder, cx);
        }
        cx.notify();
    }

    /// The newest rendered preview, placed on the holder by its frame's offset and size.
    fn backdrop(&self) -> Option<Backdrop> {
        self.docs
            .iter()
            .find_map(|d| match (d.kind(), &d.rendered) {
                // The holder editor draws in film orientation.
                (Kind::Preview { frame, display, .. }, Some(image))
                    if *display == Orient::IDENTITY =>
                {
                    Some(Backdrop {
                        image: image.clone(),
                        y_offset: frame.aux[1],
                        width: frame.width_mode1,
                        height: frame.height,
                        label: format!("Preview: {}", frame.name),
                    })
                }
                _ => None,
            })
    }

    fn new_holder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.frame;
        let id = self.profiles.update(cx, |p, cx| {
            let n = p.store.holders.len() + 1;
            let id = p.store.create_from(&base, &format!("Custom holder {n}"));
            p.save();
            cx.notify();
            id
        });
        self.open_editor(id, window, cx);
    }

    fn import_holders(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |w, cx| {
                let result = w.profiles.update(cx, |p, cx| {
                    let r = p.store.import_flexcolor(&path);
                    p.save();
                    cx.notify();
                    r
                });
                w.status = match result {
                    Ok(n) => format!("Imported {n} custom holder(s) from {}", path.display()),
                    Err(e) => format!("Could not import {}: {e}", path.display()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_auto_detect(&mut self, cx: &mut Context<Self>) {
        self.settings.auto_detect_holder = !self.settings.auto_detect_holder;
        if !self.settings.auto_detect_holder {
            self.detected = None;
        }
        self.save_settings(cx);
    }
}

/// Fits a setting with auto levels (positives get the classic engine), keeping it as is if the
/// fit fails.
/// The working copy's size over the full scan, for the classic sharpening radius.
fn view_scale(view: &Image, doc: &ScanDocument) -> f32 {
    view.width as f32 / doc.image.width.max(1) as f32
}

fn fit_for(engine: EngineKind, s: ImageSetting, image: &Image, hints: FitHints) -> ImageSetting {
    develop::fit_with(s.clone(), engine, image, true, hints).unwrap_or(s)
}

/// Size on the film of an image scanned at `dpi`, cm.
fn size_cm(image: &Image, dpi: f32) -> (f32, f32) {
    let k = 2.54 / dpi.max(1.0);
    (image.width as f32 * k, image.height as f32 * k)
}
