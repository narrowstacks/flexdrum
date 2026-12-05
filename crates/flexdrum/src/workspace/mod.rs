//! The single main window: toolbar, frames on the left, the image in the middle with crops drawn
//! on the preview, adjustments on the right, the filmstrip of open documents at the bottom.
//!
//! State and behavior live here; drawing is split by area: `panels` (toolbar, side panels,
//! filmstrip, status bar), `viewer` (image, crops, zoom, compare, histogram), `prefs`
//! (preferences and about sheets, settings file, file-name templates) and `menus` (actions,
//! shortcuts, the menu bar).

mod menus;
mod panels;
mod prefs;
mod viewer;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use flexdrum_imaging::document::{Flavor, PixelEncoding, ScanDocument};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::negative::NegOutput;
use flexdrum_imaging::pipeline::EngineChoice;
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::{self, EngineKind, Film, ScanDetails};
use flextight::frames::{FRAMES_848, Frame};
use flextight::holders::Detection;
use flextight::optics::Calibration;
use flextight::scanner::{ScanRequest, plan_scan};
use gpui_kit::component::input::InputState;
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::*;

use crate::holder_editor::{Backdrop, EditorEvent, HolderEditor, Profiles};
use crate::render::{self, Histogram, VIEW_SIDE};
use crate::session::{Command, Event, ScanJob, Session, Source};

pub use menus::{MOD, bind_keys, menus};
pub use prefs::AppSettings;
use prefs::config_dir;

/// A crop on a preview, in 0..1 of the preview image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Crop {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Crop {
    fn from_points(a: (f32, f32), b: (f32, f32)) -> Crop {
        let (x0, x1) = (a.0.min(b.0).clamp(0.0, 1.0), a.0.max(b.0).clamp(0.0, 1.0));
        let (y0, y1) = (a.1.min(b.1).clamp(0.0, 1.0), a.1.max(b.1).clamp(0.0, 1.0));
        Crop {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    /// Keeps the crop inside the image, at least `min` across.
    fn clamped(mut self, min: (f32, f32)) -> Crop {
        self.w = self.w.clamp(min.0.min(1.0), 1.0);
        self.h = self.h.clamp(min.1.min(1.0), 1.0);
        self.x = self.x.clamp(0.0, 1.0 - self.w);
        self.y = self.y.clamp(0.0, 1.0 - self.h);
        self
    }
}

/// Crop aspect ratios offered for drawing and for fitting the selected crop (long : short side).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Aspect {
    Free,
    Ratio(f32, f32),
}

impl Aspect {
    const PRESETS: [(&'static str, Aspect); 8] = [
        ("Free", Aspect::Free),
        ("1:1", Aspect::Ratio(1.0, 1.0)),
        ("5:4", Aspect::Ratio(5.0, 4.0)),
        ("4:3", Aspect::Ratio(4.0, 3.0)),
        ("7:6", Aspect::Ratio(7.0, 6.0)),
        ("3:2", Aspect::Ratio(3.0, 2.0)),
        ("16:9", Aspect::Ratio(16.0, 9.0)),
        ("65:24", Aspect::Ratio(65.0, 24.0)),
    ];
}

enum Kind {
    Preview { frame: Frame, crops: Vec<Crop> },
    Scan { path: Option<PathBuf> },
}

#[derive(Clone, Debug, PartialEq)]
enum SaveState {
    /// Never written (previews, imported files).
    None,
    Saving,
    Saved,
    Failed(String),
}

/// One undo step: the setting, and the crops when the document is a preview.
#[derive(Clone, PartialEq)]
struct Snapshot {
    setting: ImageSetting,
    crops: Option<Vec<Crop>>,
}

struct Doc {
    /// Stable identity across inserts and removals in `docs`.
    id: u64,
    name: String,
    kind: Kind,
    doc: Arc<ScanDocument>,
    /// The setting the document opened with, for before/after.
    original: ImageSetting,
    /// Downscaled linear copy that every edit re-renders.
    view: Arc<Image>,
    rendered: Option<Arc<RenderImage>>,
    histogram: Option<Arc<Histogram>>,
    clipping: Option<render::Clipping>,
    rendered_key: u64,
    rendering: bool,
    before: Option<Arc<RenderImage>>,
    rendering_before: bool,
    save: SaveState,
    /// Settings changed since the document was last written.
    dirty: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl Doc {
    fn new(id: u64, name: String, kind: Kind, doc: ScanDocument) -> Doc {
        let view = Arc::new(doc.image.downscale(VIEW_SIDE));
        Doc::with_view(id, name, kind, doc, view)
    }

    fn with_view(id: u64, name: String, kind: Kind, doc: ScanDocument, view: Arc<Image>) -> Doc {
        Doc {
            id,
            name,
            kind,
            original: doc.current(),
            doc: Arc::new(doc),
            view,
            rendered: None,
            histogram: None,
            clipping: None,
            rendered_key: 0,
            rendering: false,
            before: None,
            rendering_before: false,
            save: SaveState::None,
            dirty: false,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            setting: self.setting(),
            crops: match &self.kind {
                Kind::Preview { crops, .. } => Some(crops.clone()),
                Kind::Scan { .. } => None,
            },
        }
    }

    /// Records the current state so the next change can be undone.
    fn checkpoint(&mut self) {
        let s = self.snapshot();
        if self.undo.last() != Some(&s) {
            self.undo.push(s);
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    fn restore(&mut self, s: Snapshot) {
        if s.setting != self.setting() {
            self.set_setting(s.setting);
        }
        if let (Kind::Preview { crops, .. }, Some(c)) = (&mut self.kind, s.crops) {
            *crops = c;
        }
    }

    fn setting(&self) -> ImageSetting {
        self.doc.current()
    }

    fn set_setting(&mut self, s: ImageSetting) {
        if matches!(self.kind, Kind::Scan { .. }) {
            self.dirty = true;
        }
        let doc = Arc::make_mut(&mut self.doc);
        match doc.settings.current_mut() {
            Some(cur) => *cur = s,
            None => doc.settings.settings.push(s),
        }
    }

    fn crops(&self) -> &[Crop] {
        match &self.kind {
            Kind::Preview { crops, .. } => crops,
            Kind::Scan { .. } => &[],
        }
    }

    fn crops_mut(&mut self) -> Option<&mut Vec<Crop>> {
        match &mut self.kind {
            Kind::Preview { crops, .. } => Some(crops),
            Kind::Scan { .. } => None,
        }
    }

    /// Size of the image in cm (from its pixel count and resolution).
    fn size_cm(&self) -> (f32, f32) {
        let dpi = self.doc.dpi.max(1.0) as f32;
        (
            self.doc.image.width as f32 / dpi * 2.54,
            self.doc.image.height as f32 / dpi * 2.54,
        )
    }

    fn is_preview(&self) -> bool {
        matches!(self.kind, Kind::Preview { .. })
    }
}

struct SliderSet {
    // Classic engine.
    saturation: Entity<SliderState>,
    contrast: Entity<SliderState>,
    brightness: Entity<SliderState>,
    // Modern engine.
    exposure: Entity<SliderState>,
    red: Entity<SliderState>,
    green: Entity<SliderState>,
    blue: Entity<SliderState>,
    print_contrast: Entity<SliderState>,
}

#[derive(Clone, Copy, PartialEq)]
enum Resolution {
    Native,
    Dpi(f32),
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
    detail: String,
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
}

/// An overlay sheet over the window.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sheet {
    Preferences,
    About,
    Shortcuts,
}

pub struct Workspace {
    session: Session,
    connected: Option<(String, String)>,
    busy: bool,
    progress: Option<(f32, String)>,
    status: String,
    devices: Vec<flextight_transport::DeviceInfo>,
    frame: Frame,
    profiles: Entity<Profiles>,
    settings: AppSettings,
    /// What the last holder read found, for the left panel.
    detected: Option<String>,
    editor: Option<(Entity<HolderEditor>, Subscription)>,
    /// Collapsed frame groups and panel sections (by title).
    collapsed: BTreeSet<String>,
    film: Film,
    engine: EngineKind,
    /// The engine last used for negatives, restored when going back from Positive.
    negative_engine: EngineKind,
    resolution: Resolution,
    zoom: bool,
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
    next_job: u64,
    next_doc: u64,
    /// The next slider change starts a new undo step (set again when a drag ends).
    slider_undo_armed: bool,
    focus: FocusHandle,
    // Viewer.
    gesture: Option<Gesture>,
    /// Whether the current gesture has pushed an undo step yet.
    gesture_checkpoint: bool,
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
    sheet: Option<Sheet>,
    template_input: Option<Entity<InputState>>,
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

fn film_of(s: &ImageSetting) -> Film {
    match s.correction.film() {
        flexdrum_imaging::settings::FilmType::Positive => Film::Positive,
        flexdrum_imaging::settings::FilmType::ColorNegative => Film::ColorNegative,
        flexdrum_imaging::settings::FilmType::BwNegative => Film::BwNegative,
    }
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
        for (i, d) in self.docs.iter().enumerate() {
            let kind = match &d.kind {
                Kind::Preview { frame, crops } => {
                    let c: Vec<String> = crops
                        .iter()
                        .map(|c| format!("({:.3},{:.3} {:.3}x{:.3})", c.x, c.y, c.w, c.h))
                        .collect();
                    format!("preview {} crops=[{}]", frame.name, c.join(" "))
                }
                Kind::Scan { path } => format!(
                    "scan {}",
                    path.as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                ),
            };
            out += &format!(
                "doc {i}: {} [{kind}] {}x{} engine={:?} save={:?} dirty={} undo={} redo={}\n",
                d.name,
                d.doc.image.width,
                d.doc.image.height,
                EngineKind::of(&d.setting()),
                d.save,
                d.dirty,
                d.undo.len(),
                d.redo.len()
            );
        }
        out += &format!(
            "clipping: shadows={} highlights={}\ncrop_sel: {:?}\naspect: {:?}\nview_zoom: {:.2}\ncompare: {:?}\nsheet: {:?}\npanels: left={} right={} filmstrip={}\nlook: {:?} {:?} {:?}\ntemplate: {}\noutput: {}\n",
            self.settings.clip_shadows,
            self.settings.clip_highlights,
            self.crop_sel,
            self.aspect,
            self.view_zoom,
            self.compare,
            self.sheet,
            self.settings.show_left,
            self.settings.show_right,
            self.settings.show_filmstrip,
            self.settings.brightness,
            self.settings.accent,
            self.settings.text_size,
            self.settings.name_template,
            self.output_dir().display(),
        );
        for q in &self.queue {
            out += &format!("job {}: {} {:?}\n", q.id, q.name, q.state);
        }
        out += &format!(
            "detected: {:?}\nauto_detect: {}\neditor: {}\n",
            self.detected,
            self.settings.auto_detect_holder,
            self.editor.is_some()
        );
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
        out
    }

    /// Connects the simulator and takes a preview, for trying the app without a scanner.
    pub fn demo(&mut self, cx: &mut Context<Self>) {
        self.session.send(Command::Connect(Source::Simulator));
        self.start_preview(cx);
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Workspace {
        let settings = AppSettings::load();
        crate::theme::apply(settings.brightness, settings.accent, settings.text_size, cx);
        let (session, events) = Session::start();
        let profiles = cx.new(|_| Profiles::load(config_dir().join("holders.json")));
        let profiles_watch = cx.observe(&profiles, |_, _, cx| cx.notify());
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let sliders = SliderSet {
            saturation: slider(-50.0, 50.0, 1.0, 0.0, cx),
            contrast: slider(-50.0, 50.0, 1.0, 0.0, cx),
            brightness: slider(-50.0, 50.0, 1.0, 0.0, cx),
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
                    SliderEvent::Change(_) => this.apply_sliders(window, cx),
                    SliderEvent::Release(_) => this.slider_undo_armed = true,
                },
            ));
        }
        subs.push(profiles_watch);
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
        let ws = Workspace {
            session,
            connected: None,
            busy: false,
            progress: None,
            status: "Looking for scanners...".into(),
            devices: Vec::new(),
            frame: standard_frame(1),
            profiles,
            settings,
            detected: None,
            editor: None,
            collapsed,
            film,
            engine: if film == Film::Positive {
                EngineKind::Classic
            } else {
                engine
            },
            negative_engine: if engine == EngineKind::Classic && film == Film::Positive {
                EngineKind::Print
            } else {
                engine
            },
            resolution: Resolution::Native,
            zoom: false,
            docs: Vec::new(),
            selected: None,
            marked: BTreeSet::new(),
            clipboard: None,
            close_armed: false,
            batch_setting: None,
            batch_film: film,
            batch_engine: engine,
            queue: Vec::new(),
            next_job: 1,
            next_doc: 1,
            slider_undo_armed: true,
            focus,
            gesture: None,
            gesture_checkpoint: false,
            crop_sel: None,
            aspect: Aspect::Free,
            portrait: false,
            view_zoom: 1.0,
            pan: (0.0, 0.0),
            compare: None,
            viewer_bounds: Rc::new(Cell::new(Bounds::default())),
            sheet: None,
            template_input: None,
            sliders,
            syncing_sliders: false,
            pending_slider_sync: false,
            _subscriptions: subs,
            _events: events_task,
        };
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

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        self.settings.collapsed = self.collapsed.iter().cloned().collect();
        self.settings.save();
        self.refresh_menus(cx);
        cx.notify();
    }

    // ---- scanner events -------------------------------------------------------------------

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Connected { name, serial } => {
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
            Event::Preview { frame, image, info } => {
                let details = ScanDetails {
                    dpi: f64::from(info.plan.dpi),
                    frame_name: frame.name.into(),
                    frame_id: frame.id as i16,
                    take: i64::from(info.plan.take),
                    field_width_cm: f64::from(info.plan.field_width_cm),
                    ..Default::default()
                };
                let setting = fit_for(
                    self.film,
                    self.engine,
                    workflow::default_setting(self.film),
                    &image,
                );
                let doc = workflow::document_from_scan(image, &details, setting);
                // Earlier previews stay in the filmstrip with their crops; the newest goes first.
                let n = self
                    .docs
                    .iter()
                    .filter(
                        |d| matches!(&d.kind, Kind::Preview { frame: f, .. } if f.id == frame.id),
                    )
                    .count();
                let name = if n == 0 {
                    format!("Preview {}", frame.name)
                } else {
                    format!("Preview {} ({})", frame.name, n + 1)
                };
                let id = self.alloc_doc();
                self.docs.insert(
                    0,
                    Doc::new(
                        id,
                        name,
                        Kind::Preview {
                            frame,
                            crops: Vec::new(),
                        },
                        doc,
                    ),
                );
                self.select(Some(0), cx);
                self.status = "Preview ready. Drag on the image to add crops, then Scan.".into();
            }
            Event::JobStarted { job } => self.set_job(job, JobState::Scanning),
            Event::Scanned {
                job,
                name,
                frame,
                image,
                info,
                serial,
                scanner,
            } => {
                let details = ScanDetails {
                    dpi: f64::from(info.plan.dpi),
                    frame_name: frame.name.into(),
                    frame_id: frame.id as i16,
                    take: i64::from(info.plan.take),
                    field_width_cm: f64::from(info.plan.field_width_cm),
                    integration_time: i64::from(info.integration_time),
                    white_target: 17406.0,
                    scanner,
                    serial,
                };
                // The batch shares the preview's setting; levels for the classic engine are
                // re-fitted per frame, negative parameters stay shared for consistency. Without a
                // preview every frame is fitted on its own.
                let base = self.batch_setting.clone();
                let (film, engine) = (self.batch_film, self.batch_engine);
                let id = self.alloc_doc();
                let dir = self.output_dir();
                let path = match reserve_path(&dir, &name, "fff") {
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
                                Some(b) if EngineKind::of(&b) == EngineKind::Classic => {
                                    fit_for(film, EngineKind::Classic, b, &image)
                                }
                                Some(b) => b,
                                None => {
                                    fit_for(film, engine, workflow::default_setting(film), &image)
                                }
                            };
                            let doc = workflow::document_from_scan(image, &details, setting);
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
                        w.docs.push(d);
                        let i = w.docs.len() - 1;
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
                self.busy = false;
                self.progress = None;
                self.refresh_menus(cx);
            }
            Event::Error(e) => {
                self.busy = false;
                self.progress = None;
                self.status = e;
                self.refresh_menus(cx);
            }
        }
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
            self.engine = EngineKind::of(&s);
            self.film = film_of(&s);
            if self.film != Film::Positive {
                self.negative_engine = self.engine;
            }
            if let Kind::Preview { frame, .. } = &self.docs[i].kind {
                self.frame = *frame;
            }
            self.pending_slider_sync = true;
            self.slider_undo_armed = true;
            self.ensure_render(i, cx);
            if self.compare.is_some() {
                self.ensure_before(i, cx);
            }
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    fn ensure_render(&mut self, i: usize, cx: &mut Context<Self>) {
        let d = &mut self.docs[i];
        let setting = d.setting();
        let key = render::setting_key(&setting);
        if d.rendering || (d.rendered.is_some() && d.rendered_key == key) {
            return;
        }
        d.rendering = true;
        let view = d.view.clone();
        let doc_id = d.id;
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move { render::render_view(&view, &setting, 2.0) })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.docs.iter().position(|d| d.id == doc_id) {
                    let d = &mut w.docs[i];
                    d.rendering = false;
                    d.rendered = Some(r.image);
                    d.histogram = Some(r.histogram);
                    d.clipping = Some(r.clipping);
                    d.rendered_key = key;
                    // Settings may have moved on while this rendered.
                    w.ensure_render(i, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Renders the document's original setting once, for before/after.
    fn ensure_before(&mut self, i: usize, cx: &mut Context<Self>) {
        let d = &mut self.docs[i];
        if d.before.is_some() || d.rendering_before {
            return;
        }
        d.rendering_before = true;
        let (view, setting, doc_id) = (d.view.clone(), d.original.clone(), d.id);
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_executor()
                .spawn(async move { render::render_view(&view, &setting, 2.0) })
                .await
                .image;
            let _ = this.update(cx, |w, cx| {
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == doc_id) {
                    d.rendering_before = false;
                    d.before = Some(image);
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- adjustments ---------------------------------------------------------------------

    fn sync_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let s = self.docs[i].setting();
        let c = &s.correction;
        self.syncing_sliders = true;
        let set = |e: &Entity<SliderState>, v: f32, window: &mut Window, cx: &mut Context<Self>| {
            e.update(cx, |st, cx| st.set_value(v, window, cx));
        };
        set(
            &self.sliders.saturation.clone(),
            c.saturation.unwrap_or(0) as f32,
            window,
            cx,
        );
        set(
            &self.sliders.contrast.clone(),
            c.contrast.unwrap_or(0) as f32,
            window,
            cx,
        );
        set(
            &self.sliders.brightness.clone(),
            c.brightness.unwrap_or(0) as f32,
            window,
            cx,
        );
        if let EngineChoice::Modern(p) = ScanDocument::engine_choice(&s) {
            set(&self.sliders.exposure.clone(), p.exposure, window, cx);
            set(&self.sliders.red.clone(), p.balance[0], window, cx);
            set(&self.sliders.green.clone(), p.balance[1], window, cx);
            set(&self.sliders.blue.clone(), p.balance[2], window, cx);
            if let NegOutput::Print { contrast } = p.output {
                set(&self.sliders.print_contrast.clone(), contrast, window, cx);
            }
        }
        self.syncing_sliders = false;
    }

    fn apply_sliders(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.syncing_sliders {
            return;
        }
        let Some(i) = self.selected else { return };
        let v = |e: &Entity<SliderState>, cx: &Context<Self>| e.read(cx).value().start();
        if std::mem::take(&mut self.slider_undo_armed) {
            self.docs[i].checkpoint();
        }
        let mut s = self.docs[i].setting();
        match ScanDocument::engine_choice(&s) {
            EngineChoice::Classic => {
                s.correction.saturation = Some(v(&self.sliders.saturation, cx).round() as i64);
                s.correction.contrast = Some(v(&self.sliders.contrast, cx).round() as i64);
                s.correction.brightness = Some(v(&self.sliders.brightness, cx).round() as i64);
            }
            EngineChoice::Modern(mut p) => {
                p.exposure = v(&self.sliders.exposure, cx);
                p.balance = [
                    v(&self.sliders.red, cx),
                    v(&self.sliders.green, cx),
                    v(&self.sliders.blue, cx),
                ];
                if let NegOutput::Print { .. } = p.output {
                    p.output = NegOutput::Print {
                        contrast: v(&self.sliders.print_contrast, cx),
                    };
                }
                let _ = ScanDocument::set_engine_choice(&mut s, &EngineChoice::Modern(p));
            }
        }
        self.docs[i].set_setting(s);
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
        self.slider_undo_armed = true;
        which.update(cx, |st, cx| st.set_value(value, window, cx));
        self.apply_sliders(window, cx);
        self.slider_undo_armed = true;
    }

    fn set_film(&mut self, f: Film, cx: &mut Context<Self>) {
        if self.film == f {
            return;
        }
        if self.film != Film::Positive {
            self.negative_engine = self.engine;
        }
        self.film = f;
        if f != Film::Positive {
            self.engine = self.negative_engine;
        }
        self.refit(cx);
    }

    fn set_engine(&mut self, e: EngineKind, cx: &mut Context<Self>) {
        if self.engine == e || (self.film == Film::Positive && e != EngineKind::Classic) {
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
        let view = self.docs[i].view.clone();
        let mut s = fit_for(
            self.film,
            self.engine,
            workflow::default_setting(self.film),
            &view,
        );
        // Keep the orientation the user chose.
        s.description = self.docs[i].setting().description.clone().or(s.description);
        // Positives always use the classic engine; keep the panel in step with what was applied.
        self.engine = EngineKind::of(&s);
        self.docs[i].checkpoint();
        self.docs[i].set_setting(s);
        self.pending_slider_sync = true;
        self.ensure_render(i, cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Rotates (quarter turns, clockwise) or mirrors a scan; previews keep their orientation so
    /// crops stay on the film.
    fn orient(&mut self, turns: i64, mirror: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if self.docs[i].is_preview() {
            self.status =
                "Rotate and flip apply to scans; previews keep the film's orientation.".into();
            cx.notify();
            return;
        }
        self.docs[i].checkpoint();
        let mut s = self.docs[i].setting();
        let mut d = s.description.clone().unwrap_or_default();
        d.rotation = Some((d.rotation.unwrap_or(0) + turns).rem_euclid(4));
        if mirror {
            d.mirror = Some(!d.mirror.unwrap_or(false));
        }
        s.description = Some(d);
        self.docs[i].set_setting(s);
        self.docs[i].before = None;
        self.ensure_render(i, cx);
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let Some(prev) = self.docs[i].undo.pop() else {
            self.status = "Nothing to undo".into();
            cx.notify();
            return;
        };
        let now = self.docs[i].snapshot();
        self.docs[i].redo.push(now);
        self.docs[i].restore(prev);
        self.after_restore(i, cx);
        self.status = "Undone".into();
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let Some(next) = self.docs[i].redo.pop() else {
            self.status = "Nothing to redo".into();
            cx.notify();
            return;
        };
        let now = self.docs[i].snapshot();
        self.docs[i].undo.push(now);
        self.docs[i].restore(next);
        self.after_restore(i, cx);
        self.status = "Redone".into();
    }

    fn after_restore(&mut self, i: usize, cx: &mut Context<Self>) {
        let s = self.docs[i].setting();
        self.engine = EngineKind::of(&s);
        self.film = film_of(&s);
        self.crop_sel = self.crop_sel.filter(|&c| c < self.docs[i].crops().len());
        self.pending_slider_sync = true;
        self.slider_undo_armed = true;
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
            if !self.marked.contains(&self.docs[i].id) || self.docs[i].setting() == s {
                continue;
            }
            let mut new = s.clone();
            new.description = self.docs[i]
                .setting()
                .description
                .clone()
                .or(new.description);
            self.docs[i].checkpoint();
            self.docs[i].set_setting(new);
            self.ensure_render(i, cx);
            n += 1;
        }
        if let Some(i) = self.selected {
            let s = self.docs[i].setting();
            self.engine = EngineKind::of(&s);
            self.film = film_of(&s);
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
            .filter(|d| ids.contains(&d.id) && (d.dirty || d.save == SaveState::Saving))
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
        let shows =
            |i: usize| matches!(&self.docs[i].kind, Kind::Preview { frame, .. } if frame.id == cur);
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

    fn can_scan(&self) -> bool {
        self.connected.is_some() && !self.busy
    }

    /// Scan requests for the target preview's crops (or the whole frame without crops).
    fn jobs(&self) -> Vec<(String, ScanRequest, Option<String>)> {
        let preview = self
            .target_preview()
            .map(|i| (self.docs[i].crops().to_vec(), self.docs[i].size_cm()));
        let frame = self.frame;
        let (crops, (wcm, hcm)) =
            preview.unwrap_or_else(|| (Vec::new(), (frame.width_mode1, frame.height)));
        let crops = if crops.is_empty() {
            vec![Crop {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            }]
        } else {
            crops
        };
        let now = chrono::Local::now();
        crops
            .iter()
            .enumerate()
            .map(|(n, c)| {
                let mut req = ScanRequest::whole_frame(frame);
                req.crop_left = c.x * wcm;
                req.crop_top = c.y * hcm;
                req.crop_width = (c.w * wcm).max(0.1);
                req.crop_height = (c.h * hcm).max(0.1);
                req.dpi = match self.resolution {
                    Resolution::Native => None,
                    Resolution::Dpi(d) => Some(d),
                };
                req.zoom_to_crop = self.zoom;
                let mut note = None;
                if req.zoom_to_crop && plan_scan(&req, &Calibration::DEFAULT).is_err() {
                    req.zoom_to_crop = false;
                    note = Some("not centered, scanned without zoom".to_string());
                }
                let dpi = plan_scan(&req, &Calibration::DEFAULT)
                    .map(|p| p.dpi)
                    .unwrap_or(0.0);
                let name = crate::naming::expand_template(
                    &self.settings.name_template,
                    &crate::naming::NameFields {
                        frame: frame.name,
                        n: n + 1,
                        film: self.film,
                        dpi,
                        now,
                    },
                );
                (name, req, note)
            })
            .collect()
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
        let jobs: Vec<ScanJob> = self
            .jobs()
            .into_iter()
            .map(|(name, request, note)| {
                let id = self.next_job;
                self.next_job += 1;
                let detail = match plan_scan(&request, &Calibration::DEFAULT) {
                    Ok(p) => format!(
                        "{:.0} dpi, {} x {} px{}",
                        p.dpi,
                        p.width,
                        p.lines,
                        note.map(|n| format!(", {n}")).unwrap_or_default()
                    ),
                    Err(e) => e.to_string(),
                };
                self.queue.push(QueueItem {
                    id,
                    name: name.clone(),
                    detail,
                    state: JobState::Waiting,
                });
                ScanJob { id, name, request }
            })
            .collect();
        self.batch_setting = self.target_preview().map(|i| self.docs[i].setting());
        self.batch_film = self.film;
        self.batch_engine = self.engine;
        self.busy = true;
        self.collapsed.remove("Queue");
        self.status = format!("Scanning {} frame(s)...", jobs.len());
        self.session.send(Command::Scan(jobs));
        self.refresh_menus(cx);
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.gesture.take().is_some() {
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
                        ScanDocument::open(&p).or_else(|_| {
                            // A 3F that another program re-saved: FlexColor's data, no tags.
                            ScanDocument::import_tiff(
                                &p,
                                PixelEncoding::FlexColorGamma2,
                                workflow::default_setting(Film::ColorNegative),
                            )
                        })
                    })
                    .await;
                let _ = this.update(cx, |w, cx| {
                    match loaded {
                        Ok(doc) => {
                            let name = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let id = w.alloc_doc();
                            w.docs.push(Doc::new(
                                id,
                                name,
                                Kind::Scan {
                                    path: Some(path.clone()),
                                },
                                doc,
                            ));
                            let i = w.docs.len() - 1;
                            w.select(Some(i), cx);
                        }
                        Err(e) => w.status = format!("Could not open {}: {e}", path.display()),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn export_selected(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let doc = self.docs[i].doc.clone();
        let name = format!("{}.tif", self.docs[i].name);
        let dir = self.output_dir();
        let _ = std::fs::create_dir_all(&dir);
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { doc.export_tiff(&p, 16) })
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
        let path = match (&d.kind, &d.save) {
            (Kind::Scan { path: Some(p) }, SaveState::Saved | SaveState::Failed(_)) => p.clone(),
            _ => return self.save_selected(Flavor::Flexdrum, cx),
        };
        let (doc, id) = (d.doc.clone(), d.id);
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
                    d.dirty &= result.is_err();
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
        let doc = self.docs[i].doc.clone();
        let suffix = if flavor == Flavor::FlexColor {
            " (FlexColor)"
        } else {
            ""
        };
        let name = format!("{}{suffix}.fff", self.docs[i].name);
        let dir = self.output_dir();
        let _ = std::fs::create_dir_all(&dir);
        let target = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let p = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { doc.save(&p, flavor) })
                .await;
            let _ = this.update(cx, |w, cx| {
                if result.is_ok() && flavor == Flavor::Flexdrum {
                    if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                        d.dirty = false;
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
        self.docs.iter().find_map(|d| match (&d.kind, &d.rendered) {
            (Kind::Preview { frame, .. }, Some(image)) => Some(Backdrop {
                image: image.clone(),
                y_offset: frame.aux[1],
                width: frame.width_mode1,
                height: frame.height,
                label: format!("Preview: {}", frame.name),
            }),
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

/// Picks `stem.ext`, `stem 2.ext`, ... and creates it empty so concurrent saves can't collide.
fn reserve_path(dir: &std::path::Path, stem: &str, ext: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    for n in 1.. {
        let p = if n == 1 {
            dir.join(format!("{stem}.{ext}"))
        } else {
            dir.join(format!("{stem} {n}.{ext}"))
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
        {
            Ok(_) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// Fits a setting for a film and engine; positives always use the classic engine.
fn fit_for(film: Film, engine: EngineKind, s: ImageSetting, image: &Image) -> ImageSetting {
    let engine = if film == Film::Positive {
        EngineKind::Classic
    } else {
        engine
    };
    workflow::fit(s.clone(), engine, image, true).unwrap_or(s)
}
