//! Edit history: an open document's setting and crops, with undo and redo.
//!
//! Every change goes through [`OpenDoc`], which records undo steps. One user gesture (a slider
//! drag, a crop move) is one step: its edits pass [`Step::Continue`] and the gesture ends with
//! [`OpenDoc::end_step`]. Also the crop geometry (aspect ratios, minimum size). No UI types here.
//!
//! Crops stay in film coordinates. A preview can be turned for display only (Flexdrum's own
//! state, never FlexColor's keys); the viewer works in that view space through the `*_view_*`
//! methods, which map back to film coordinates.
//!
//! A scan's crop is part of its setting (FlexColor's keys, `flexdrum_imaging::crop`). While the
//! user changes it ([`OpenDoc::set_cropping`]) the scan shows whole, with the crop as its one box
//! ([`OpenDoc::boxes`]), and the same methods edit it.

use std::path::PathBuf;
use std::sync::Arc;

use flexdrum_imaging::crop::{self, clear_crop};
use flexdrum_imaging::develop::{self, EngineKind, Film};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::dust_ai::Found;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::paste::{self, PasteGroup, PasteGroups};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_library::HistoryEvent;
use flextight::frames::Frame;

use crate::batch::{Crop, Orient};
use flexdrum_imaging::ScanDocumentExt;

/// Smallest crop drawn on a preview, in cm: anything smaller is a slip of the mouse.
pub const MIN_CROP_CM: f32 = 0.4;

/// Undo steps kept per document.
const HISTORY: usize = 100;

/// Crop aspect ratios offered for drawing and for fitting the selected crop (long : short side).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aspect {
    Free,
    Ratio(f32, f32),
    /// The holder frame's nominal picture aspect (6x7 for a 60x70 frame).
    Frame,
}

impl Aspect {
    pub const PRESETS: [(&'static str, Aspect); 9] = [
        ("Free", Aspect::Free),
        ("Frame", Aspect::Frame),
        ("1:1", Aspect::Ratio(1.0, 1.0)),
        ("5:4", Aspect::Ratio(5.0, 4.0)),
        ("4:3", Aspect::Ratio(4.0, 3.0)),
        ("7:6", Aspect::Ratio(7.0, 6.0)),
        ("3:2", Aspect::Ratio(3.0, 2.0)),
        ("16:9", Aspect::Ratio(16.0, 9.0)),
        ("65:24", Aspect::Ratio(65.0, 24.0)),
    ];

    /// Width / height in cm, None when free (or Frame on a frame without a nominal size).
    /// `frame` is the frame's [`frame_aspect`].
    pub fn ratio(self, portrait: bool, frame: Option<(f32, f32)>) -> Option<f32> {
        let (a, b) = match self {
            Aspect::Free => return None,
            Aspect::Ratio(a, b) => (a, b),
            Aspect::Frame => frame?,
        };
        let (long, short) = (a.max(b), a.min(b));
        Some(if portrait { short / long } else { long / short })
    }
}

/// A holder frame's nominal picture size from its name ("60x70" is 60 by 70, "24x36x4" holds
/// 24 by 36 pictures, `4"x5"` is 4 by 5, A4 is 210 by 297); None when the name has none.
pub fn frame_aspect(name: &str) -> Option<(f32, f32)> {
    if name.trim().eq_ignore_ascii_case("A4") {
        return Some((210.0, 297.0));
    }
    let first = name.split(['/', ' ']).find(|w| !w.is_empty())?;
    let mut parts = first
        .split('x')
        .map(|p| p.trim_matches('"').parse::<f32>().ok());
    match (parts.next()??, parts.next()??) {
        (a, b) if a > 0.0 && b > 0.0 => Some((a, b)),
        _ => None,
    }
}

/// The quarter turns that show a strip turned by `display` lying down (`across`) or upright,
/// with its first frame, the top of the film, on the left or at the top.
pub fn strip_turns(display: Orient, across: bool) -> u8 {
    (0..4)
        .find(|&t| {
            let (x, y) = display.rotated(t).point((0.5, 0.0));
            if across { x < 0.25 } else { y < 0.25 }
        })
        .unwrap_or_default() as u8
}

/// Whether a holder frame's preview is a film strip: a standard frame of several pictures
/// ("24x36x6 HiRes"), or a holder of the user's own at least three times as long as it is wide.
pub fn is_strip(frame: &Frame) -> bool {
    let several = (frame.name.split(' ').next())
        .and_then(|size| size.split('x').nth(2)?.parse::<u32>().ok())
        .is_some_and(|n| n >= 2);
    !frame.reflective && (several || frame.height >= 3.0 * frame.width_mode1)
}

pub enum Kind {
    Preview {
        frame: Frame,
        crops: Vec<Crop>,
        /// How the preview is turned on screen. Display only: the preview's setting keeps the
        /// film's orientation.
        display: Orient,
    },
    Scan {
        path: Option<PathBuf>,
    },
}

/// What Copy Adjustments takes from a document: its setting, and a preview's frame, crops and
/// display orientation.
#[derive(Clone)]
pub struct Clip {
    pub setting: ImageSetting,
    pub preview: Option<(Frame, Vec<Crop>, Orient)>,
}

/// What a selective paste did to one document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pasted {
    /// The document changed.
    pub changed: bool,
    /// Crops were to be pasted, but the frames differ and that was not asked for.
    pub crops_skipped: bool,
}

/// How an edit joins the edit history.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// The edit is an undo step of its own.
    New,
    /// The edit belongs to the gesture in progress: the first one opens a step, the rest join
    /// it, until [`OpenDoc::end_step`].
    Continue,
}

/// What the "before" half of before/after shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BeforeKind {
    /// The setting the document opened with or was last saved with.
    #[default]
    Saved,
    /// The defaults for the document's film type (the orientation is kept).
    Defaults,
    /// The picture the document was matched to; [`BeforeKind::Saved`] for one without a match.
    Reference,
}

/// One undo step: the setting, and the crops and display orientation when the document is a
/// preview.
#[derive(Clone, PartialEq)]
struct Snapshot {
    setting: ImageSetting,
    preview: Option<(Vec<Crop>, Orient)>,
    /// The strip's view turns that went with the display orientation.
    view_turns: u8,
}

/// A document open in the window, with its edit history.
pub struct OpenDoc {
    /// Stable identity across inserts and removals in the window's list.
    pub id: u64,
    pub name: String,
    kind: Kind,
    doc: Arc<ScanDocument>,
    /// The setting the document opened with or was last saved with, for before/after.
    original: ImageSetting,
    /// The oldest setting known: the one the scan was made or first opened with. Resets of the
    /// film type, conversion and rotation go back to it.
    start: ImageSetting,
    /// Downscaled linear copy that every edit re-renders.
    view: Arc<Image>,
    /// Settings changed since the document was last written.
    dirty: bool,
    /// The crop of this scan is being changed: it shows whole, with the crop as a box.
    cropping: bool,
    /// The AI dust detector's result for this scan ([`OpenDoc::ai_ready`]). Held so that
    /// `dust_ai` keeps it in memory for the renders.
    ai_found: Option<Arc<Found>>,
    /// Quarter turns a preview of a film strip is shown at on top of its display turn, so that
    /// it lies down (issue 751). Only the view: a change is not an undo step, and new crops do
    /// not inherit it.
    view_turns: u8,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The setting when the `Step::Continue` gesture under way recorded its undo step.
    gesture: Option<ImageSetting>,
    /// Whether the gesture under way was seen to change the dust repair.
    gesture_dust: bool,
    /// What happened to the setting and catalog since [`OpenDoc::take_events`] (the library
    /// history writes them).
    events: Vec<HistoryEvent>,
}

impl OpenDoc {
    pub fn new(id: u64, name: String, kind: Kind, doc: ScanDocument, view: Arc<Image>) -> Self {
        OpenDoc {
            id,
            name,
            kind,
            original: doc.current(),
            start: doc.current(),
            doc: Arc::new(doc),
            view,
            dirty: false,
            cropping: false,
            ai_found: None,
            view_turns: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            gesture_dust: false,
            events: Vec::new(),
        }
    }

    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    pub fn doc(&self) -> &Arc<ScanDocument> {
        &self.doc
    }

    /// The library no longer keeps this scan's edits: those that its file does not have are
    /// unsaved now.
    pub fn left_library(&mut self) {
        self.dirty |= self.setting() != self.original;
    }

    /// The scan's file was moved or renamed to `path`.
    pub fn file_moved(&mut self, path: PathBuf) {
        Arc::make_mut(&mut self.doc).image.moved_to(&path);
        self.kind = Kind::Scan { path: Some(path) };
    }

    pub fn original(&self) -> &ImageSetting {
        &self.original
    }

    pub fn start(&self) -> &ImageSetting {
        &self.start
    }

    /// The last setting of this document with the FlexColor conversion for `film`, before the one
    /// it has now: from its undo steps, else the one it was saved, opened or made with.
    pub fn last_flexcolor(&self, film: Film) -> Option<&ImageSetting> {
        self.undo
            .iter()
            .rev()
            .map(|s| &s.setting)
            .chain([&self.original, &self.start])
            .find(|s| develop::engine(s) == EngineKind::Classic && develop::film(s) == film)
    }

    pub fn set_start(&mut self, s: ImageSetting) {
        self.start = s;
    }

    pub fn view(&self) -> &Arc<Image> {
        &self.view
    }

    /// Puts the working copy in place of the small preview that the scan opened with. Not an edit:
    /// both are the same scan.
    pub fn set_view(&mut self, view: Arc<Image>) {
        self.view = view;
    }

    /// The full pixels' handle, to keep them in memory once read back or to record where they
    /// were written (`ScanPixels`). Not an edit: pixels never change.
    pub fn pixels_mut(&mut self) -> &mut flexdrum_imaging::document::ScanPixels {
        &mut Arc::make_mut(&mut self.doc).image
    }

    pub fn is_preview(&self) -> bool {
        matches!(self.kind, Kind::Preview { .. })
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The document was written with its current setting.
    pub fn mark_saved(&mut self) {
        self.dirty = false;
        self.original = self.setting();
    }

    /// Stores the scan's roll and frame. Not an undo step: it is metadata, not a setting. False
    /// when nothing changed.
    pub fn set_catalog(&mut self, c: Option<&flexdrum_imaging::catalog::Catalog>) -> bool {
        if self.doc.catalog().as_ref() == c {
            return false;
        }
        if matches!(self.kind, Kind::Scan { .. }) {
            self.dirty = true;
        }
        Arc::make_mut(&mut self.doc).set_catalog(c);
        self.events.push(HistoryEvent::CatalogChanged {
            roll: c.map(|c| c.roll.id.clone()),
            frame_no: c.and_then(|c| c.frame.frame_no.clone()),
        });
        true
    }

    /// The events recorded since the last call, oldest first. Edits are recorded when they
    /// finish (a gesture at [`OpenDoc::end_step`]); undo and redo only when the setting moves.
    pub fn take_events(&mut self) -> Vec<HistoryEvent> {
        std::mem::take(&mut self.events)
    }

    /// Undo and redo steps available.
    pub fn history_len(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    /// Size of the image in cm (from its pixel count and resolution).
    pub fn size_cm(&self) -> (f32, f32) {
        let dpi = self.doc.dpi.max(1.0) as f32;
        (
            self.doc.image.width() as f32 / dpi * 2.54,
            self.doc.image.height() as f32 / dpi * 2.54,
        )
    }

    pub fn setting(&self) -> ImageSetting {
        self.doc.current()
    }

    /// What this document is named from for an export or save (`{rotation}` from its orientation).
    pub fn name_fields(
        &self,
        spec: &flexdrum_imaging::export::ExportSpec,
        now: chrono::NaiveDateTime,
    ) -> flexdrum_imaging::naming::NameFields {
        flexdrum_imaging::naming::NameFields::of_document(
            self.doc(),
            &self.setting(),
            &self.name,
            spec,
            now,
        )
    }

    pub fn set_setting(&mut self, s: ImageSetting, step: Step) {
        self.change_setting(s, step, None);
    }

    /// Makes `s` the setting as an undo step of its own named `label` in the library history
    /// (a setup, a restore). False when that changes nothing.
    pub fn set_setting_labelled(&mut self, s: ImageSetting, label: String) -> bool {
        self.change_setting(s, Step::New, Some(label))
    }

    fn change_setting(&mut self, s: ImageSetting, step: Step, label: Option<String>) -> bool {
        let before = self.setting();
        if s == before {
            return false;
        }
        self.record(step);
        self.write_setting(s);
        if step == Step::New {
            self.committed(&before, label);
        }
        true
    }

    /// Lets `f` change a copy of the setting and stores the result as `step`. False, with no
    /// undo step, when `f` returns false or leaves the setting as it was.
    pub fn edit(&mut self, step: Step, f: impl FnOnce(&mut ImageSetting) -> bool) -> bool {
        let old = self.setting();
        let mut s = old.clone();
        if !f(&mut s) || s == old {
            return false;
        }
        self.set_setting(s, step);
        true
    }

    /// Gives the document another's adjustments, keeping its own orientation. False when that
    /// changes nothing.
    pub fn paste_adjustments(&mut self, s: &ImageSetting) -> bool {
        let new = develop::keep_orientation(&self.setting(), s.clone());
        if new == self.setting() {
            return false;
        }
        self.set_setting(new, Step::New);
        true
    }

    /// What to copy from this document.
    pub fn clip(&self) -> Clip {
        Clip {
            setting: self.setting(),
            preview: match &self.kind {
                Kind::Preview {
                    frame,
                    crops,
                    display,
                } => Some((*frame, crops.clone(), *display)),
                Kind::Scan { .. } => None,
            },
        }
    }

    /// Pastes the chosen groups of a copied document as one undo step. Crops (a preview's, in
    /// fractions of the frame) and orientation only move between previews or between scans, and
    /// crops only between the same frame unless `any_frame`.
    pub fn paste_groups(&mut self, clip: &Clip, groups: PasteGroups, any_frame: bool) -> Pasted {
        let mut out = Pasted::default();
        let before = self.snapshot();
        // A preview's setting keeps the film's orientation: its display turn is pasted below.
        let for_setting = if self.is_preview() {
            groups.with(PasteGroup::Orientation, false)
        } else {
            groups
        };
        let setting = paste::paste_groups(&clip.setting, &self.setting(), for_setting);
        let mut crops = None;
        let mut display = None;
        if let (Kind::Preview { frame, .. }, Some((from_frame, from_crops, from_display))) =
            (&self.kind, &clip.preview)
        {
            if groups.contains(PasteGroup::Crop) {
                if frame.id == from_frame.id || any_frame {
                    crops = Some(from_crops.clone());
                } else {
                    out.crops_skipped = true;
                }
            }
            if groups.contains(PasteGroup::Orientation) {
                display = Some(*from_display);
            }
        }
        let mut new = Snapshot {
            setting,
            preview: before.preview.clone(),
            view_turns: before.view_turns,
        };
        if let Some((c, o)) = &mut new.preview {
            if let Some(from) = crops {
                *c = from;
            }
            if let Some(from) = display {
                // A strip shown lying down stays so.
                if new.view_turns != 0 {
                    new.view_turns = strip_turns(from, self.orientation().swaps());
                }
                *o = from;
            }
        }
        out.changed = self.replace(new, None);
        out
    }

    /// Makes `new` the state as one undo step. False when that changes nothing.
    fn replace(&mut self, new: Snapshot, label: Option<String>) -> bool {
        let before = self.snapshot();
        if new == before {
            return false;
        }
        self.record(Step::New);
        self.restore(new);
        self.committed(&before.setting, label);
        true
    }

    /// Takes on `setting` as one undo step named `label`, and for a preview also shows it
    /// upright (`upright`, with the view turns to show a turned one with) and without its crops
    /// (`no_crops`). False when that changes nothing.
    pub fn reset(
        &mut self,
        setting: ImageSetting,
        upright: Option<u8>,
        no_crops: bool,
        label: String,
    ) -> bool {
        let mut new = self.snapshot();
        new.setting = setting;
        if let Some((crops, display)) = &mut new.preview {
            if no_crops {
                crops.clear();
            }
            if let Some(turns) = upright.filter(|_| *display != Orient::IDENTITY) {
                *display = Orient::IDENTITY;
                new.view_turns = turns;
            }
        }
        self.replace(new, Some(label))
    }

    /// How the document is shown: a scan as its setting asks, a preview as turned for display,
    /// and then by the view's own turns when it is a strip ([`OpenDoc::show_strip`]).
    pub fn orientation(&self) -> Orient {
        (self.output_orientation()).rotated(i64::from(self.view_turns))
    }

    /// The orientation new crops of a preview come out in: as it is turned, whether or not the
    /// strip is shown lying down. A scan's is the one it is shown in.
    pub fn output_orientation(&self) -> Orient {
        match &self.kind {
            Kind::Preview { display, .. } => *display,
            Kind::Scan { .. } => Orient::of_setting(&self.setting()),
        }
    }

    /// The turns of a strip's view, to show the next preview of its frame the same way.
    pub fn view_turns(&self) -> u8 {
        self.view_turns
    }

    pub fn set_view_turns(&mut self, turns: u8) {
        if self.is_preview() {
            self.view_turns = turns % 4;
        }
    }

    /// Shows a strip's preview lying down (`across`) or upright ([`strip_turns`]), without a
    /// change to its crops, their orientation or its display turn. False when it already is.
    pub fn show_strip(&mut self, across: bool) -> bool {
        if !self.is_preview() || self.orientation().swaps() == across {
            return false;
        }
        self.view_turns = strip_turns(self.output_orientation(), across);
        true
    }

    /// The setting to render the document with: a preview's display orientation goes in here
    /// and nowhere else, and a scan whose crop is being changed shows whole.
    pub fn render_setting(&self) -> ImageSetting {
        self.oriented(self.setting())
    }

    /// The "before" of before/after, as `kind` asks, to render.
    pub fn render_before(&self, kind: BeforeKind) -> ImageSetting {
        match kind {
            BeforeKind::Saved => self.oriented(self.with_crop(self.original.clone())),
            // Not a render of the scan: only its crop and turns count.
            BeforeKind::Reference => self.render_setting(),
            BeforeKind::Defaults => {
                let film = develop::film(&self.setting());
                self.oriented(develop::keep_orientation(
                    &self.setting(),
                    flexdrum_imaging::workflow::default_setting(film),
                ))
            }
        }
    }

    /// `s` with the crop the scan has now, so that both halves of before/after show the same
    /// part of it.
    fn with_crop(&self, mut s: ImageSetting) -> ImageSetting {
        crop::copy_crop(&self.setting(), &mut s);
        s
    }

    /// Whether the AI dust detector's result for this scan is there to render with.
    pub fn ai_ready(&self) -> bool {
        self.ai_found.is_some()
    }

    pub fn set_ai_found(&mut self, found: Arc<Found>) {
        self.ai_found = Some(found);
    }

    /// The document to export: a preview's has Auto in place of the AI detector, as on screen.
    pub fn export_doc(&self) -> Arc<ScanDocument> {
        let mut doc = self.doc.clone();
        if self.is_preview()
            && develop::ai_dust(&self.setting())
            && let Some(s) = Arc::make_mut(&mut doc).settings.current_mut()
        {
            *s = develop::auto_for_ai(s.clone());
        }
        doc
    }

    /// `s` turned for display as the document is: a preview's turn is not in its setting. Auto
    /// finds the dust until the AI detector has its result.
    pub fn oriented(&self, mut s: ImageSetting) -> ImageSetting {
        if !self.ai_ready() {
            s = develop::auto_for_ai(s);
        }
        match &self.kind {
            Kind::Preview { .. } => self.orientation().apply_to(s),
            Kind::Scan { .. } if self.cropping => {
                clear_crop(&mut s);
                // The box shows the fine rotation, as a preview's crops do.
                develop::set_skew(&mut s, 0.0);
                s
            }
            Kind::Scan { .. } => s,
        }
    }

    /// Whether a crop can be stored with this document: it is a scan of a known resolution.
    pub fn can_crop(&self) -> bool {
        !self.is_preview() && self.doc.scan_size().can_crop(&self.setting())
    }

    /// Whether the crop of this scan is being changed.
    pub fn cropping(&self) -> bool {
        self.cropping
    }

    /// Starts or ends changing the crop of a scan. Only the view: not an undo step. False when
    /// nothing changed.
    pub fn set_cropping(&mut self, on: bool) -> bool {
        let on = on && self.can_crop();
        std::mem::replace(&mut self.cropping, on) != on
    }

    /// The crop of a scan as its setting has it, in film coordinates; None for the whole scan
    /// and for a preview (which has [`OpenDoc::crops`]).
    pub fn scan_crop(&self) -> Option<Crop> {
        if self.is_preview() {
            return None;
        }
        let s = self.setting();
        let size = self.doc.scan_size();
        let (x, y, w, h) = size.crop(&s)?;
        let part = |v: usize, n: usize| (v as f64 / n as f64) as f32;
        Some(Crop {
            x: part(x, size.width),
            y: part(y, size.height),
            w: part(w, size.width),
            h: part(h, size.height),
            orient: Orient::of_setting(&s),
            skew: develop::skew(&s),
            ..Crop::WHOLE
        })
    }

    /// The crop the picture shows cut out: None when it shows whole. Changes with the crop.
    pub fn shown_crop(&self) -> Option<([u64; 4], i64)> {
        (!self.cropping)
            .then(|| crop::crop_key(&self.setting()))
            .flatten()
    }

    /// Stores `c` (film coordinates) as the scan's crop, None for the whole scan.
    fn set_scan_crop(&mut self, c: Option<Crop>, step: Step) -> bool {
        let size = self.doc.scan_size();
        self.edit(step, |s| {
            let Some(c) = c else {
                clear_crop(s);
                return true;
            };
            // The place and the size round apart, so that a crop keeps its size as it moves.
            let span = |lo: f32, len: f32, n: usize| {
                let px = |v: f32| (f64::from(v) * n as f64).round().max(0.0) as usize;
                let len = px(len).min(n);
                (px(lo).min(n - len), len)
            };
            let (x, w) = span(c.x, c.w, size.width);
            let (y, h) = span(c.y, c.h, size.height);
            size.set_crop(s, (x, y, w, h))
        })
    }

    /// The crop boxes the viewer shows and edits, in film coordinates: a preview's crops, or the
    /// crop of a scan while it is being changed.
    pub fn boxes(&self) -> Vec<Crop> {
        if self.cropping {
            self.scan_crop().into_iter().collect()
        } else {
            self.crops().to_vec()
        }
    }

    /// Box `i` of [`OpenDoc::boxes`].
    pub fn crop_box(&self, i: usize) -> Option<Crop> {
        if self.cropping {
            self.scan_crop().filter(|_| i == 0)
        } else {
            self.crops().get(i).copied()
        }
    }

    /// The point of the film (0..1 across the stored image) shown at `view` (0..1 across the
    /// picture as shown, which can be a part of the scan).
    pub fn film_at(&self, view: (f32, f32)) -> (f32, f32) {
        if self.is_preview() {
            return self.orientation().inverse().point(view);
        }
        let scan = self.doc.scan_size();
        let (x, y) = develop::scan_point(scan, &self.render_setting(), view);
        (x / scan.width.max(1) as f32, y / scan.height.max(1) as f32)
    }

    /// Where the picture shows the film point `film`: the inverse of [`OpenDoc::film_at`].
    /// Outside 0..1 when the crop leaves it out.
    pub fn view_at(&self, film: (f32, f32)) -> (f32, f32) {
        if self.is_preview() {
            return self.orientation().point(film);
        }
        // `film_at` is a cut, a turn and a scale: three points say what it does.
        let (o, u, v) = (
            self.film_at((0.0, 0.0)),
            self.film_at((1.0, 0.0)),
            self.film_at((0.0, 1.0)),
        );
        let (ux, uy, vx, vy) = (u.0 - o.0, u.1 - o.1, v.0 - o.0, v.1 - o.1);
        let (x, y) = (film.0 - o.0, film.1 - o.1);
        let det = ux * vy - uy * vx;
        ((x * vy - y * vx) / det, (y * ux - x * uy) / det)
    }

    /// The least a box can move, as parts of the picture as shown. A scan's crop is on whole
    /// pixels, so a smaller move would round away.
    pub fn least_move(&self) -> (f32, f32) {
        if !self.cropping {
            return (0.0, 0.0);
        }
        let size = self.doc.scan_size();
        let part = |n: usize| 1.0 / n.max(1) as f32;
        self.orientation()
            .size((part(size.width), part(size.height)))
    }

    /// Size in cm as shown (quarter turns swap the sides).
    pub fn view_size_cm(&self) -> (f32, f32) {
        self.orientation().size(self.size_cm())
    }

    /// Size in cm of the picture that the viewer shows: of a scan, only its crop.
    pub fn shown_size_cm(&self) -> (f32, f32) {
        if self.is_preview() {
            return self.view_size_cm();
        }
        let (w, h) = develop::oriented_size(self.doc.scan_size(), &self.render_setting());
        let cm = |px: usize| px as f32 / self.doc.dpi.max(1.0) as f32 * 2.54;
        (cm(w), cm(h))
    }

    /// Rotates by quarter turns (clockwise on screen), then flips left to right when `mirror`.
    /// A scan stores it in FlexColor's `Rotation`/`Mirror`; a preview only turns its display.
    pub fn rotate(&mut self, turns: i64, mirror: bool) {
        let turn = |o: Orient| {
            let o = o.rotated(turns);
            if mirror { o.flipped() } else { o }
        };
        if let Kind::Preview { display, .. } = &self.kind {
            // Turned as it is on screen, so a flip of a strip lying down is left to right there.
            let new = turn(self.orientation()).rotated(-i64::from(self.view_turns));
            if new == *display {
                return;
            }
            self.record(Step::New);
            if let Kind::Preview { display, .. } = &mut self.kind {
                *display = new;
            }
            return;
        }
        let s = turn(self.orientation()).apply_to(self.setting());
        self.set_setting(s, Step::New);
    }

    /// Turns the output of crop `i` (clockwise on screen, then a left-right flip when `mirror`).
    /// One undo step. False when there is no such crop.
    pub fn rotate_crop(&mut self, i: usize, turns: i64, mirror: bool) -> bool {
        let Some(&c) = self.crops().get(i) else {
            return false;
        };
        let o = c.orient.rotated(turns);
        let orient = if mirror { o.flipped() } else { o };
        self.edit_crop(i, Crop { orient, ..c }, Step::New);
        true
    }

    /// Turns the output of every crop by quarter turns (clockwise on screen), as one undo step
    /// that leaves the display orientation alone. False when there are no crops.
    pub fn rotate_all_crops(&mut self, turns: i64) -> bool {
        if self.crops().is_empty() || turns.rem_euclid(4) == 0 {
            return false;
        }
        self.record(Step::New);
        if let Some(crops) = self.crops_mut() {
            for c in crops {
                c.orient = c.orient.rotated(turns);
            }
        }
        true
    }

    /// The crops of a preview; scans have none.
    pub fn crops(&self) -> &[Crop] {
        match &self.kind {
            Kind::Preview { crops, .. } => crops,
            Kind::Scan { .. } => &[],
        }
    }

    /// The boxes as the document is shown (0..1 of the turned image).
    pub fn view_crops(&self) -> Vec<Crop> {
        let o = self.orientation();
        self.boxes().iter().map(|c| c.to_view(o)).collect()
    }

    /// Adds a crop drawn on the preview as shown. It comes out the way it was drawn: the scan
    /// inherits the display orientation (but not a strip's lying view).
    pub fn add_view_crop(&mut self, c: Crop) -> Option<usize> {
        let orient = self.output_orientation();
        self.add_crop(Crop { orient, ..c }.from_view(self.orientation()))
    }

    /// Changes crop `i` to a rectangle on the preview as shown, keeping its orientation.
    pub fn edit_view_crop(&mut self, i: usize, c: Crop, step: Step) {
        if self.cropping {
            self.set_scan_crop(Some(c.from_view(self.orientation())), step);
            return;
        }
        let Some(&old) = self.crops().get(i) else {
            return;
        };
        let o = self.orientation();
        self.edit_crop(
            i,
            Crop {
                orient: old.orient,
                look: old.look,
                ..c.from_view(o)
            },
            step,
        );
    }

    /// Adds a crop to a preview, returning its index. A scan has one crop at most: `c` takes its
    /// place while the user changes it (None otherwise).
    pub fn add_crop(&mut self, c: Crop) -> Option<usize> {
        if self.cropping {
            self.set_scan_crop(Some(c), Step::New);
            return self.scan_crop().map(|_| 0);
        }
        if !self.is_preview() {
            return None;
        }
        self.record(Step::New);
        let crops = self.crops_mut()?;
        crops.push(c);
        Some(crops.len() - 1)
    }

    pub fn edit_crop(&mut self, i: usize, c: Crop, step: Step) {
        if self.crops().get(i).is_none_or(|old| *old == c) {
            return;
        }
        self.record(step);
        if let Some(crops) = self.crops_mut() {
            crops[i] = c;
        }
    }

    pub fn remove_crop(&mut self, i: usize) {
        if self.cropping {
            self.set_scan_crop(None, Step::New);
            return;
        }
        if i >= self.crops().len() {
            return;
        }
        self.record(Step::New);
        if let Some(crops) = self.crops_mut() {
            crops.remove(i);
        }
    }

    pub fn clear_crops(&mut self) {
        if self.crops().is_empty() {
            return;
        }
        self.record(Step::New);
        if let Some(crops) = self.crops_mut() {
            crops.clear();
        }
    }

    /// Puts `crops` in place of a preview's crops as one undo step. False for a scan, or when
    /// that changes nothing.
    pub fn replace_crops(&mut self, crops: Vec<Crop>) -> bool {
        if !self.is_preview() || self.crops() == crops.as_slice() {
            return false;
        }
        self.record(Step::New);
        if let Some(c) = self.crops_mut() {
            *c = crops;
        }
        true
    }

    /// Ends the gesture in progress: the next `Step::Continue` edit opens a new step.
    pub fn end_step(&mut self) {
        if let Some(from) = self.gesture.take() {
            self.committed(&from, None);
        }
    }

    /// A `Step::Continue` gesture (a slider drag) is under way: its edit is not finished yet.
    pub fn in_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    /// Whether the gesture under way changes the dust repair (the Dust sliders), not only the
    /// look after it. Once it did, it does until it ends, also back at the value it started from.
    pub fn gesture_changes_dust(&mut self) -> bool {
        let Some(from) = &self.gesture else {
            return false;
        };
        if !self.gesture_dust {
            let key = |s| develop::repair_key(s, self.doc.dpi);
            self.gesture_dust = key(from) != key(&self.setting());
        }
        self.gesture_dust
    }

    /// Takes on a history kept elsewhere (the library's, when a scan is reopened): `past`
    /// becomes the undo steps (oldest first), `current` the setting, `future` the redo steps
    /// (next first). The document counts as unchanged: the library holds these edits.
    pub fn seed_history(
        &mut self,
        past: Vec<ImageSetting>,
        current: ImageSetting,
        future: Vec<ImageSetting>,
    ) {
        let snap = |setting| Snapshot {
            setting,
            preview: None,
            view_turns: 0,
        };
        let skip = past.len().saturating_sub(HISTORY);
        self.undo = past.into_iter().skip(skip).map(snap).collect();
        self.redo = future.into_iter().rev().map(snap).collect();
        self.gesture = None;
        if current != self.setting() {
            self.write_setting(current);
        }
        self.dirty = false;
    }

    /// Steps back once. False when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        self.end_step();
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        let now = self.snapshot();
        let before = now.setting.clone();
        self.redo.push(now);
        self.restore(prev);
        if self.setting() != before {
            self.events.push(HistoryEvent::Undone);
        }
        true
    }

    /// Steps forward once. False when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        self.end_step();
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let now = self.snapshot();
        let before = now.setting.clone();
        self.undo.push(now);
        self.restore(next);
        if self.setting() != before {
            self.events.push(HistoryEvent::Redone);
        }
        true
    }

    fn crops_mut(&mut self) -> Option<&mut Vec<Crop>> {
        match &mut self.kind {
            Kind::Preview { crops, .. } => Some(crops),
            Kind::Scan { .. } => None,
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            setting: self.setting(),
            preview: match &self.kind {
                Kind::Preview { crops, display, .. } => Some((crops.clone(), *display)),
                Kind::Scan { .. } => None,
            },
            view_turns: self.view_turns,
        }
    }

    /// Records the state before an edit, once per gesture for `Step::Continue`.
    fn record(&mut self, step: Step) {
        match step {
            Step::New => self.end_step(),
            Step::Continue if self.gesture.is_some() => return,
            Step::Continue => {
                self.gesture = Some(self.setting());
                self.gesture_dust = false;
            }
        }
        let s = self.snapshot();
        if self.undo.last() != Some(&s) {
            self.undo.push(s);
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    /// A finished edit that started from `before`: an event when the setting changed (crops
    /// and a preview's display turn are not in the library history).
    fn committed(&mut self, before: &ImageSetting, label: Option<String>) {
        let setting = self.setting();
        if setting != *before {
            self.events.push(HistoryEvent::Committed {
                setting: Box::new(setting),
                label,
            });
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.gesture = None;
        if s.setting != self.setting() {
            self.write_setting(s.setting);
        }
        if let (Kind::Preview { crops, display, .. }, Some((c, o))) = (&mut self.kind, s.preview) {
            *crops = c;
            // With the same display turn, the view stays as the user shows it now.
            if *display != o {
                *display = o;
                self.view_turns = s.view_turns;
            }
        }
    }

    fn write_setting(&mut self, s: ImageSetting) {
        if matches!(self.kind, Kind::Scan { .. }) {
            self.dirty = true;
        }
        let doc = Arc::make_mut(&mut self.doc);
        match doc.settings.current_mut() {
            Some(cur) => *cur = s,
            None => doc.settings.settings.push(s),
        }
    }
}

/// The crop spanned from `anchor` toward `to` (0..1 of an image `size_cm` across), held to the
/// width / height `ratio` in cm and to the image.
pub fn constrain(
    anchor: (f32, f32),
    to: (f32, f32),
    ratio: Option<f32>,
    size_cm: (f32, f32),
) -> Crop {
    let to = (to.0.clamp(0.0, 1.0), to.1.clamp(0.0, 1.0));
    let Some(r) = ratio else {
        return Crop::from_points(anchor, to);
    };
    let (wcm, hcm) = size_cm;
    let (sx, sy) = ((to.0 - anchor.0).signum(), (to.1 - anchor.1).signum());
    let mut aw = (to.0 - anchor.0).abs() * wcm;
    let mut ah = (to.1 - anchor.1).abs() * hcm;
    if ah <= 0.0 || aw / ah > r {
        aw = ah * r;
    } else {
        ah = aw / r;
    }
    Crop::from_points(anchor, (anchor.0 + sx * aw / wcm, anchor.1 + sy * ah / hcm))
}

/// From a pointer at `p` to the edges of `orig` (left, top, right, bottom) a resize drags, per
/// axis (0 on an axis with no edge dragged). Added to the pointer during the drag, it moves the
/// edges as far as the pointer moves.
pub fn grab_offset(orig: Crop, edges: [bool; 4], p: (f32, f32)) -> (f32, f32) {
    let edge = |lo: f32, len: f32, low: bool, high: bool, p: f32| {
        if low {
            lo - p
        } else if high {
            lo + len - p
        } else {
            0.0
        }
    };
    (
        edge(orig.x, orig.w, edges[0], edges[2], p.0),
        edge(orig.y, orig.h, edges[1], edges[3], p.1),
    )
}

/// Crop `orig` (0..1 of an image `size_cm` across) resized by dragging the handle on `edges`
/// (left, top, right, bottom: one edge, or two for a corner) to `p`. With `ratio` (width /
/// height in cm) a corner keeps it and an edge sets the other side to match, centered as it
/// was; `from_center` moves the opposite side the other way, so the center stays put. The result
/// stays inside the image, at least `min` (fractions) across where the image allows it.
pub fn resize(
    orig: Crop,
    edges: [bool; 4],
    p: (f32, f32),
    ratio: Option<f32>,
    from_center: bool,
    size_cm: (f32, f32),
    min: (f32, f32),
) -> Crop {
    let (wcm, hcm) = size_cm;
    // Per axis in cm: (start, end) of the crop, the pointer, the image length, the minimum.
    let axis = |lo: f32, len: f32, p: f32, size: f32, min: f32, low: bool, high: bool| {
        let (a, b) = (lo * size, (lo + len) * size);
        let p = p.clamp(0.0, 1.0) * size;
        let c = (a + b) / 2.0;
        // Where the crop grows from, which way, and how far it reaches.
        if !(low || high) {
            return Axis {
                anchor: c,
                dir: 0.0,
                ext: b - a,
                size,
                min: min * size,
            };
        }
        let anchor = if from_center {
            c
        } else if low {
            b
        } else {
            a
        };
        let ext = (p - anchor).abs() * if from_center { 2.0 } else { 1.0 };
        // At the anchor itself the crop stays on the side it was on.
        let dir = if from_center {
            0.0
        } else if p > anchor || (p == anchor && high) {
            1.0
        } else {
            -1.0
        };
        Axis {
            anchor,
            dir,
            ext,
            size,
            min: min * size,
        }
    };
    let x = axis(orig.x, orig.w, p.0, wcm, min.0, edges[0], edges[2]);
    let y = axis(orig.y, orig.h, p.1, hcm, min.1, edges[1], edges[3]);
    let (hx, hy) = (edges[0] || edges[2], edges[1] || edges[3]);
    let (mut w, mut h) = (x.ext.max(x.min), y.ext.max(y.min));
    if let Some(r) = ratio {
        if hx && hy {
            if w / h > r {
                w = h * r;
            } else {
                h = w / r;
            }
        } else if hx {
            h = w / r;
        } else {
            w = h * r;
        }
        // Shrink both sides together until the crop fits the image.
        let k = (x.room() / w).min(y.room() / h).min(1.0);
        w *= k;
        h *= k;
    } else {
        w = w.min(x.room());
        h = h.min(y.room());
    }
    let (l, t) = (x.start(w), y.start(h));
    Crop {
        x: l / wcm,
        y: t / hcm,
        w: w / wcm,
        h: h / hcm,
        ..orig
    }
    .clamped((0.0, 0.0))
}

/// A crop value typed in mm on the film.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CropSide {
    Left,
    Top,
    Width,
    Height,
}

/// Crop `c` (film coordinates, on a preview `size_cm` across) with one value typed in mm. The
/// place moves the crop; a size keeps its left and top and, with `ratio` (width / height on the
/// film, cm), sets the other side to match. The crop stays inside the image and at least `min`
/// (fractions) across.
pub fn with_mm_value(
    c: Crop,
    side: CropSide,
    mm: f32,
    ratio: Option<f32>,
    size_cm: (f32, f32),
    min: (f32, f32),
) -> Crop {
    let mut m = c.to_mm(size_cm);
    let (fw, fh) = (size_cm.0 * 10.0, size_cm.1 * 10.0);
    let (minw, minh) = (min.0 * fw, min.1 * fh);
    let (mut w, mut h) = (m.width(), m.height());
    match side {
        CropSide::Left => m.left = mm.clamp(0.0, fw - w),
        CropSide::Top => m.top = mm.clamp(0.0, fh - h),
        CropSide::Width | CropSide::Height => {
            if side == CropSide::Width {
                w = mm.max(minw);
                if let Some(r) = ratio {
                    h = w / r;
                }
            } else {
                h = mm.max(minh);
                if let Some(r) = ratio {
                    w = h * r;
                }
            }
            // Too big for the image from here: move it back, then shrink it (both sides
            // together when the aspect is locked).
            let k = (fw / w).min(fh / h).min(1.0);
            if ratio.is_some() {
                (w, h) = (w * k, h * k);
            } else {
                (w, h) = (w.min(fw), h.min(fh));
            }
            m.left = m.left.min(fw - w);
            m.top = m.top.min(fh - h);
        }
    }
    let (w, h) = (w.max(0.0), h.max(0.0));
    m.right = m.left + w;
    m.bottom = m.top + h;
    c.with_mm(m, size_cm)
}

/// One axis of a crop being resized, in cm: it grows from `anchor` toward `dir` (0: both
/// ways, centered).
struct Axis {
    anchor: f32,
    dir: f32,
    ext: f32,
    size: f32,
    min: f32,
}

impl Axis {
    /// The longest the crop can reach on this axis inside the image.
    fn room(&self) -> f32 {
        match self.dir {
            d if d > 0.0 => self.size - self.anchor,
            d if d < 0.0 => self.anchor,
            _ => 2.0 * self.anchor.min(self.size - self.anchor),
        }
    }

    fn start(&self, len: f32) -> f32 {
        match self.dir {
            d if d > 0.0 => self.anchor,
            d if d < 0.0 => self.anchor - len,
            _ => self.anchor - len / 2.0,
        }
    }
}

/// `c` reshaped to the width / height `ratio` in cm around its center, about the same area,
/// inside the image.
pub fn fit_to_aspect(c: Crop, ratio: f32, size_cm: (f32, f32)) -> Crop {
    let (wcm, hcm) = size_cm;
    let (cx0, cy0) = (c.x + c.w / 2.0, c.y + c.h / 2.0);
    // Keep the area about the same: geometric mean of the sides.
    let side = (c.w * wcm * c.h * hcm).sqrt();
    let (mut w, mut h) = (side * ratio.sqrt(), side / ratio.sqrt());
    let k = (wcm / w).min(hcm / h).min(1.0);
    w *= k;
    h *= k;
    Crop {
        x: cx0 - w / wcm / 2.0,
        y: cy0 - h / hcm / 2.0,
        w: w / wcm,
        h: h / hcm,
        orient: c.orient,
        skew: c.skew,
        look: c.look,
    }
    .clamped((0.0, 0.0))
}

/// The width / height of the box that gives a picture of `ratio` once it is turned back by
/// `skew` degrees: the box around a turned picture is larger than the picture.
pub fn box_ratio(ratio: f32, skew: f32) -> f32 {
    let (w, h) = flexdrum_imaging::straighten::outer_size(ratio, 1.0, skew);
    w / h
}

/// The smallest crop on an image `size_cm` across, as fractions of it.
pub fn min_crop(size_cm: (f32, f32)) -> (f32, f32) {
    (MIN_CROP_CM / size_cm.0, MIN_CROP_CM / size_cm.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::workflow::{self, ScanDetails};
    use flextight::frames::FRAMES_848;

    fn scan_document() -> ScanDocument {
        let image = Image::new(40, 30);
        let details = ScanDetails {
            dpi: 400.0,
            frame_name: "Test".into(),
            frame_id: 1,
            take: 4,
            field_width_cm: 3.0,
            integration_time: 1000,
            white_target: 0.9,
            scanner: "Flextight 848".into(),
            serial: "000".into(),
            ..Default::default()
        };
        workflow::document_from_scan(
            image,
            &details,
            workflow::default_setting(develop::Film::ColorNegative),
            flexdrum_imaging::document::DateTime::from_unix(0),
        )
    }

    fn open(kind: Kind) -> OpenDoc {
        let doc = scan_document();
        let view = doc.image.load().unwrap();
        OpenDoc::new(1, "test".into(), kind, doc, view)
    }

    fn preview() -> OpenDoc {
        open(Kind::Preview {
            frame: FRAMES_848[0],
            crops: Vec::new(),
            display: Orient::IDENTITY,
        })
    }

    fn scan() -> OpenDoc {
        open(Kind::Scan { path: None })
    }

    fn crop(x: f32) -> Crop {
        Crop {
            x,
            y: 0.1,
            w: 0.2,
            h: 0.2,
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: crate::batch::CropLook::BATCH,
        }
    }

    fn rotation(d: &OpenDoc) -> Option<i64> {
        d.setting().description.and_then(|x| x.rotation)
    }

    /// Moving or resizing a crop on the view keeps its own film type and conversion.
    #[test]
    fn editing_a_crop_on_the_view_keeps_its_look() {
        use crate::batch::{CropLook, EngineKind, Film};
        let mut d = preview();
        let own = CropLook {
            film: Some(Film::BwNegative),
            engine: Some(EngineKind::Flat),
        };
        d.add_crop(Crop {
            look: own,
            ..crop(0.1)
        });
        d.rotate(1, false);
        // A rectangle redrawn on the view, as a drag makes it: no look of its own.
        d.edit_view_crop(0, Crop::from_points((0.2, 0.2), (0.6, 0.5)), Step::New);
        assert_eq!(d.crops()[0].look, own);
        assert!(d.undo());
        assert_eq!(d.crops()[0].look, own);
    }

    #[test]
    fn the_last_flexcolor_setting_outlives_other_conversions() {
        let film = Film::ColorNegative;
        let classic = |contrast| {
            let mut s = flexdrum_imaging::workflow::default_setting(film);
            s.correction.contrast = Some(contrast);
            s
        };
        let pixels = flexdrum_imaging::image::Image::from_interleaved(8, vec![900; 8 * 8 * 3]);
        let print =
            develop::fit(classic(0), EngineKind::Print, &pixels, false).expect("a Print fit");
        let set = |d: &mut OpenDoc, s: &ImageSetting| {
            d.edit(Step::New, |cur| {
                *cur = s.clone();
                true
            })
        };
        let mut d = scan();
        let opened = d.setting();
        assert!(set(&mut d, &print));
        assert_eq!(d.last_flexcolor(film), Some(&opened));
        assert!(set(&mut d, &classic(5)) && set(&mut d, &classic(9)) && set(&mut d, &print));
        d.mark_saved();
        assert_eq!(d.last_flexcolor(film), Some(&classic(9)));
        assert_eq!(d.last_flexcolor(Film::BwNegative), None);
    }

    #[test]
    fn selective_paste_is_one_undo_step_and_keeps_other_groups() {
        let mut src = scan();
        let mut s = src.setting();
        s.correction.contrast = Some(30);
        s.correction.usm_amount = Some(200);
        src.set_setting(s, Step::New);
        let mut a = scan();
        a.rotate(1, false);
        let tone = PasteGroups::NONE.with(PasteGroup::Tone, true);
        let r = a.paste_groups(&src.clip(), tone, false);
        assert!(r.changed && !r.crops_skipped);
        assert_eq!(a.setting().correction.contrast, Some(30));
        assert_eq!(a.setting().correction.usm_amount, None);
        assert_eq!(rotation(&a), Some(1));
        assert_eq!(a.history_len(), (2, 0));
        assert!(a.undo());
        assert_eq!(a.setting().correction.contrast, None);
        // The same paste again changes nothing and adds no step.
        a.redo();
        assert!(!a.paste_groups(&src.clip(), tone, false).changed);
        assert_eq!(a.history_len(), (2, 0));
    }

    #[test]
    fn crops_paste_across_equal_frames_only_unless_asked() {
        let mut src = preview();
        src.add_crop(crop(0.1));
        src.add_crop(crop(0.5));
        let crops = PasteGroups::NONE.with(PasteGroup::Crop, true);
        let mut same = preview();
        assert!(same.paste_groups(&src.clip(), crops, false).changed);
        assert_eq!(same.crops(), src.crops());
        assert_eq!(same.history_len(), (1, 0));
        assert!(same.undo());
        assert!(same.crops().is_empty());

        let mut other = open(Kind::Preview {
            frame: FRAMES_848[FRAMES_848.len() - 1],
            crops: Vec::new(),
            display: Orient::IDENTITY,
        });
        assert_ne!(
            other.clip().preview.unwrap().0.id,
            src.clip().preview.unwrap().0.id
        );
        let r = other.paste_groups(&src.clip(), crops, false);
        assert!(!r.changed && r.crops_skipped);
        assert!(other.crops().is_empty());
        assert!(other.paste_groups(&src.clip(), crops, true).changed);
        assert_eq!(other.crops().len(), 2);
    }

    #[test]
    fn previews_paste_their_display_turn_and_scans_get_no_crops() {
        let mut src = preview();
        src.rotate(1, false);
        let both = PasteGroups::NONE
            .with(PasteGroup::Orientation, true)
            .with(PasteGroup::Crop, true);
        let mut p = preview();
        assert!(p.paste_groups(&src.clip(), both, false).changed);
        assert_eq!(p.orientation().turns, 1);
        assert_eq!(
            rotation(&p),
            None,
            "the preview's setting keeps the film's turn"
        );
        let mut sc = scan();
        assert!(!sc.paste_groups(&src.clip(), both, false).changed);
        assert!(!sc.is_dirty());
    }

    #[test]
    fn replacing_crops_is_one_undo_step() {
        let mut d = preview();
        d.add_crop(crop(0.1));
        let found = vec![
            crop(0.3),
            Crop {
                skew: 1.2,
                ..crop(0.6)
            },
        ];
        assert!(d.replace_crops(found.clone()));
        assert_eq!(d.crops(), found.as_slice());
        assert!(!d.replace_crops(found.clone()));
        assert!(d.undo());
        assert_eq!(d.crops(), &[crop(0.1)]);
        assert!(d.redo());
        assert_eq!(d.crops()[1].skew, 1.2);
        assert!(!scan().replace_crops(found));
    }

    #[test]
    fn a_seeded_history_undoes_and_redoes_past_a_reopen() {
        let mut d = scan();
        let s0 = d.setting();
        let with = |b: i64| {
            let mut s = s0.clone();
            s.correction.brightness = Some(b);
            s
        };
        d.seed_history(vec![s0.clone(), with(1)], with(2), vec![with(3)]);
        assert_eq!(d.setting(), with(2));
        assert!(!d.is_dirty());
        assert_eq!(d.history_len(), (2, 1));
        assert!(d.redo());
        assert_eq!(d.setting(), with(3));
        assert!(d.undo() && d.undo() && d.undo());
        assert_eq!(d.setting(), s0);
        assert!(!d.undo());
    }

    #[test]
    fn a_reset_of_a_preview_is_one_undo_step() {
        let mut d = preview();
        d.add_crop(crop(0.1));
        d.rotate(1, false);
        let steps = d.history_len().0;
        let s = d.setting();
        assert!(!d.reset(s.clone(), None, false, "r".into()));
        assert!(d.reset(s, Some(0), true, "r".into()));
        assert_eq!(d.history_len().0, steps + 1);
        assert!(d.crops().is_empty());
        assert_eq!(d.output_orientation(), Orient::IDENTITY);
        assert!(d.undo());
        assert_eq!(d.crops().len(), 1);
        assert_eq!(d.output_orientation(), Orient::IDENTITY.rotated(1));
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        let mut d = preview();
        d.add_crop(crop(0.1));
        for k in 1..=10 {
            d.edit_crop(0, crop(0.1 + k as f32 * 0.01), Step::Continue);
        }
        d.end_step();
        assert_eq!(d.history_len(), (2, 0));
        assert!(d.undo());
        assert_eq!(d.crops(), &[crop(0.1)]);
        // The next drag is a step of its own.
        d.edit_crop(0, crop(0.5), Step::Continue);
        d.edit_crop(0, crop(0.6), Step::Continue);
        d.end_step();
        assert_eq!(d.history_len(), (2, 0));
    }

    #[test]
    fn an_edit_that_changes_nothing_adds_no_step() {
        let mut d = scan();
        let before = d.setting();
        // Declined, and accepted but unchanged: neither is a step.
        assert!(!d.edit(Step::New, |s| {
            s.correction.apply_usm = Some(false);
            false
        }));
        assert!(!d.edit(Step::New, |_| true));
        assert!(!d.edit(Step::New, |s| {
            s.correction.usm_amount = before.correction.usm_amount;
            true
        }));
        assert_eq!(d.history_len(), (0, 0));
        assert!(!d.is_dirty());
        assert!(d.setting() == before);
        // A real change is one step; a drag of them is still one.
        let set_usm = |d: &mut OpenDoc, amount, step| {
            d.edit(step, |s| {
                s.correction.usm_amount = Some(amount);
                true
            })
        };
        assert!(set_usm(&mut d, 40, Step::New));
        assert_eq!(d.history_len(), (1, 0));
        for k in 1..=3 {
            assert!(set_usm(&mut d, 40 + k, Step::Continue));
        }
        assert!(!set_usm(&mut d, 43, Step::Continue));
        d.end_step();
        assert_eq!(d.history_len(), (2, 0));
    }

    #[test]
    fn a_slider_drag_is_one_undo_step() {
        let mut d = scan();
        let before = d.setting();
        for k in 1..=5 {
            let mut s = d.setting();
            develop::set_adjustments(
                &mut s,
                &develop::Adjustments::Classic {
                    saturation: k * 5,
                    contrast: 0,
                    brightness: 0,
                    sharpen: develop::Sharpening::NEUTRAL,
                },
            );
            d.set_setting(s, Step::Continue);
        }
        d.end_step();
        assert!(d.is_dirty());
        assert_eq!(d.history_len(), (1, 0));
        d.undo();
        assert!(d.setting() == before);
    }

    #[test]
    fn a_usm_drag_is_one_undo_step_and_undo_restores_the_keys() {
        let mut d = scan();
        let before = d.setting();
        let develop::Adjustments::Classic {
            saturation,
            contrast,
            brightness,
            sharpen,
        } = develop::adjustments(&before)
        else {
            panic!("a scan starts classic");
        };
        for k in 1..=8 {
            let mut s = d.setting();
            develop::set_adjustments(
                &mut s,
                &develop::Adjustments::Classic {
                    saturation,
                    contrast,
                    brightness,
                    sharpen: develop::Sharpening {
                        amount: k * 20,
                        ..sharpen
                    },
                },
            );
            d.set_setting(s, Step::Continue);
        }
        d.end_step();
        assert_eq!(d.setting().correction.usm_amount, Some(160));
        assert_eq!(d.history_len(), (1, 0));
        // Toggling is a step of its own.
        let mut s = d.setting();
        s.correction.apply_usm = Some(false);
        d.set_setting(s, Step::New);
        assert_eq!(d.history_len(), (2, 0));
        assert!(d.undo());
        assert!(d.setting().correction.apply_usm());
        assert!(d.undo());
        assert!(d.setting() == before);
        assert!(d.redo());
        assert_eq!(d.setting().correction.usm_amount, Some(160));
    }

    #[test]
    fn undo_history_is_capped_at_100() {
        let mut d = preview();
        d.add_crop(crop(0.0));
        for k in 0..150 {
            d.edit_crop(0, crop(0.001 * (k + 1) as f32), Step::New);
        }
        assert_eq!(d.history_len(), (100, 0));
        while d.undo() {}
        // The oldest steps (no crop, the first positions) are gone.
        assert_eq!(d.crops(), &[crop(0.001 * 50.0)]);
    }

    #[test]
    fn paste_keeps_rotation() {
        let mut a = scan();
        a.rotate(1, false);
        let mut b = scan();
        let mut s = b.setting();
        develop::set_adjustments(
            &mut s,
            &develop::Adjustments::Classic {
                saturation: 20,
                contrast: -10,
                brightness: 5,
                sharpen: develop::Sharpening {
                    usm: true,
                    amount: 150,
                    radius: 20,
                    threshold: 4,
                    color_noise: true,
                    color_noise_radius: 10,
                },
            },
        );
        b.set_setting(s.clone(), Step::New);
        assert!(a.paste_adjustments(&b.setting()));
        assert_eq!(rotation(&a), Some(1));
        assert_eq!(develop::adjustments(&a.setting()), develop::adjustments(&s));
        // Pasting the same again changes nothing.
        assert!(!a.paste_adjustments(&b.setting()));
    }

    #[test]
    fn rotating_a_scan_writes_flexcolor_keys_and_flips_on_screen() {
        let mut s = scan();
        s.rotate(3, false);
        s.rotate(0, true);
        // A left-right flip of a quarter-turned image: mirror, and the turn reversed.
        assert_eq!(rotation(&s), Some(1));
        assert_eq!(s.setting().description.and_then(|d| d.mirror), Some(true));
        s.rotate(2, false);
        assert_eq!(rotation(&s), Some(3));
        assert_eq!(s.history_len(), (3, 0));
        assert_eq!(s.view_size_cm(), (s.size_cm().1, s.size_cm().0));
    }

    #[test]
    fn rotating_a_preview_turns_its_display_only() {
        let mut p = preview();
        let before = p.setting();
        p.rotate(1, false);
        assert!(
            p.setting() == before,
            "the preview's setting keeps the film's orientation"
        );
        assert_eq!(p.orientation(), Orient::IDENTITY.rotated(1));
        assert_eq!(
            p.render_setting().description.and_then(|d| d.rotation),
            Some(1)
        );
        assert_eq!(p.history_len(), (1, 0));
        assert!(!p.is_dirty());
        assert!(p.undo());
        assert_eq!(p.orientation(), Orient::IDENTITY);
        assert!(p.redo());
        assert_eq!(p.orientation().turns, 1);
    }

    fn px_crop(d: &OpenDoc) -> Option<(usize, usize, usize, usize)> {
        d.doc().scan_size().crop(&d.setting())
    }

    /// The scan is 40 x 30 pixels.
    #[test]
    fn a_scan_is_cropped_by_its_box_in_undo_steps() {
        let mut s = scan();
        let drawn = |x: f32| Crop {
            y: 0.0,
            w: 0.25,
            h: 0.5,
            ..crop(x)
        };
        assert_eq!(s.add_view_crop(drawn(0.5)), None, "not cropping");
        assert!(s.set_cropping(true) && !s.set_cropping(true));
        assert_eq!(s.add_view_crop(drawn(0.5)), Some(0));
        assert_eq!(px_crop(&s), Some((20, 0, 10, 15)));
        assert_eq!(s.boxes().len(), 1);
        assert!(s.crops().is_empty(), "a preview's crops only");
        // Another takes its place, and a move keeps the size and is one step.
        assert_eq!(s.add_view_crop(drawn(0.25)), Some(0));
        for i in 0..20 {
            s.edit_view_crop(0, drawn(0.25 + i as f32 * 0.0137), Step::Continue);
            let c = px_crop(&s).unwrap();
            assert_eq!((c.2, c.3), (10, 15));
        }
        s.end_step();
        assert_eq!(s.history_len(), (3, 0));
        assert!(s.is_dirty());
        assert!(s.undo());
        assert_eq!(px_crop(&s), Some((10, 0, 10, 15)));
        s.remove_crop(0);
        assert_eq!((px_crop(&s), s.boxes().len()), (None, 0));
        assert!(!scan().set_cropping(false));
        assert!(!preview().set_cropping(true));
    }

    /// While the crop changes the scan shows whole; after, only the crop, in the turn it has.
    #[test]
    fn the_box_of_a_turned_picture_gives_its_ratio() {
        for (ratio, skew) in [(1.5, 5.0), (65.0 / 24.0, -3.0), (0.8, 0.0)] {
            let b = box_ratio(ratio, skew);
            let (w, h) = flexdrum_imaging::straighten::inner_size(b * 1000.0, 1000.0, skew);
            assert!((w / h - ratio).abs() < 1e-3, "{ratio} {skew}: {}", w / h);
        }
    }

    #[test]
    fn a_scan_shows_whole_only_while_it_is_cropped() {
        let mut s = scan();
        let shown = |s: &OpenDoc| develop::oriented_size(s.doc().scan_size(), &s.render_setting());
        s.rotate(1, false);
        s.set_cropping(true);
        // Drawn on the turned picture: its top left quarter is the scan's bottom left one.
        let c = Crop {
            y: 0.0,
            w: 0.5,
            h: 0.5,
            ..crop(0.0)
        };
        s.add_view_crop(c);
        assert_eq!(px_crop(&s), Some((0, 15, 20, 15)));
        assert_eq!((shown(&s), s.shown_crop()), ((30, 40), None));
        assert!((s.view_crops()[0].h - 0.5).abs() < 1e-6);
        let key = s.shown_crop();
        s.set_cropping(false);
        assert_eq!(shown(&s), (15, 20));
        let (cm, whole) = (s.shown_size_cm(), s.view_size_cm());
        assert!((cm.0 * 2.0 - whole.0).abs() < 1e-5 && (cm.1 * 2.0 - whole.1).abs() < 1e-5);
        assert_ne!(s.shown_crop(), key);
        // The "before" is cut the same way.
        let before = s.render_before(BeforeKind::Defaults);
        assert_eq!(s.doc().scan_size().crop(&before), px_crop(&s));
        let saved = s.render_before(BeforeKind::Saved);
        assert_eq!(s.doc().scan_size().crop(&saved), px_crop(&s));
        // View points are of the crop, and go back and forth.
        assert_eq!(s.film_at((0.0, 0.0)), (0.0, 1.0));
        for p in [(0.2, 0.3), (1.0, 0.0), (0.5, 0.9)] {
            let (x, y) = s.view_at(s.film_at(p));
            assert!((x - p.0).abs() < 1e-5 && (y - p.1).abs() < 1e-5);
        }
    }

    #[test]
    fn a_strip_lying_down_changes_only_the_view() {
        let drawn = |lying: bool| {
            let mut p = preview();
            if lying {
                assert!(p.show_strip(true));
                assert!(!p.show_strip(true));
            }
            let film = Crop {
                w: 0.5,
                h: 0.125,
                ..crop(0.25)
            };
            let shown = film.to_view(p.orientation());
            p.add_view_crop(shown).unwrap();
            assert_eq!(p.view_crops()[0], p.crops()[0].to_view(p.orientation()));
            p
        };
        let (up, mut lying) = (drawn(false), drawn(true));
        assert_eq!(lying.orientation(), Orient::IDENTITY.rotated(-1));
        assert_eq!(lying.output_orientation(), Orient::IDENTITY);
        // The same pixels, turned the same way in the file.
        let (a, b) = (up.crops()[0], lying.crops()[0]);
        assert_eq!(a.orient, b.orient);
        for (a, b) in [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)] {
            assert!((a - b).abs() < 1e-6, "{a} {b}");
        }
        // Only the crop is an undo step, and standing it up again leaves the crop.
        assert_eq!(lying.history_len(), (1, 0));
        assert!(lying.show_strip(false));
        assert_eq!(lying.crops(), &[b]);
        // A flip is left to right as shown.
        lying.show_strip(true);
        let before = lying.orientation();
        lying.rotate(0, true);
        assert_eq!(lying.orientation(), before.flipped());
    }

    #[test]
    fn the_strip_switch_puts_the_first_frame_left_or_top_after_any_turn() {
        for turns in 0..4 {
            for mirror in [false, true] {
                let mut p = preview();
                p.rotate(turns, mirror);
                for across in [true, false, true] {
                    if p.show_strip(across) {
                        let (x, y) = p.orientation().point((0.5, 0.0));
                        assert_eq!(if across { x } else { y }, 0.0, "{turns} {mirror} {across}");
                    }
                }
            }
        }
    }

    #[test]
    fn undo_of_a_turn_brings_back_a_strip_as_it_was_shown() {
        let mut p = preview();
        p.show_strip(true);
        let lying = p.orientation();
        p.rotate(1, false);
        assert_eq!(p.orientation(), Orient::IDENTITY);
        assert!(p.show_strip(true));
        assert!(p.undo());
        assert_eq!(p.orientation(), lying);
        // An undo that does not touch the turn leaves the view alone.
        p.add_crop(crop(0.1));
        p.show_strip(false);
        assert!(p.undo());
        assert_eq!(p.orientation(), Orient::IDENTITY);
    }

    #[test]
    fn crops_drawn_on_a_turned_preview_map_back_to_the_film() {
        let film = Crop {
            x: 0.25,
            y: 0.125,
            w: 0.5,
            h: 0.25,
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: crate::batch::CropLook::BATCH,
        };
        for k in 0..8u8 {
            let o = Orient {
                turns: k % 4,
                mirror: k >= 4,
            };
            let mut p = preview();
            p.rotate(i64::from(o.turns), false);
            if o.mirror {
                // Flip on screen, then turn back to land on exactly `o`.
                p.rotate(0, true);
                let now = p.orientation();
                p.rotate(i64::from(o.turns) - i64::from(now.turns), false);
            }
            assert_eq!(p.orientation(), o);
            // Draw on screen where the film rectangle appears.
            let drawn = film.to_view(o);
            let i = p.add_view_crop(drawn).unwrap();
            let c = p.crops()[i];
            assert_eq!(
                (c.x, c.y, c.w, c.h),
                (film.x, film.y, film.w, film.h),
                "{o:?}"
            );
            // It inherits the display orientation, so it comes out as drawn.
            assert_eq!(c.orient, o);
            assert_eq!(p.view_crops()[i], Crop { orient: o, ..drawn });
            // Moving it on screen moves it on the film and keeps its orientation.
            let moved = Crop {
                x: drawn.x + 0.125,
                ..drawn
            };
            p.edit_view_crop(i, moved, Step::New);
            assert_eq!(p.crops()[i].orient, o);
            let back = p.view_crops()[i];
            assert!((back.x - moved.x).abs() < 1e-6 && (back.y - moved.y).abs() < 1e-6);
        }
    }

    #[test]
    fn rotating_a_crop_is_one_undo_step_and_keeps_the_rectangle() {
        let mut p = preview();
        p.add_crop(crop(0.1));
        assert!(p.rotate_crop(0, 1, false));
        assert_eq!(p.crops()[0].orient, Orient::IDENTITY.rotated(1));
        assert!(p.rotate_crop(0, 0, true));
        assert_eq!(p.crops()[0].orient, Orient::IDENTITY.rotated(1).flipped());
        let c = p.crops()[0];
        assert_eq!((c.x, c.y, c.w, c.h), (0.1, 0.1, 0.2, 0.2));
        assert_eq!(p.history_len(), (3, 0));
        assert!(p.undo());
        assert_eq!(p.crops()[0].orient, Orient::IDENTITY.rotated(1));
        assert!(p.undo());
        assert_eq!(p.crops()[0], crop(0.1));
        assert!(!p.rotate_crop(5, 1, false));
        // The display orientation is not the crop's.
        assert_eq!(p.orientation(), Orient::IDENTITY);
    }

    #[test]
    fn rotating_all_crops_is_one_undo_step_and_leaves_the_display_alone() {
        let mut p = preview();
        p.add_crop(crop(0.1));
        p.add_crop(crop(0.5));
        p.rotate_crop(1, 0, true);
        p.rotate(1, false);
        let before = p.crops().to_vec();
        let steps = p.history_len().0;
        assert!(p.rotate_all_crops(-1));
        for (c, b) in p.crops().iter().zip(&before) {
            assert_eq!(c.orient, b.orient.rotated(-1));
            assert_eq!((c.x, c.y, c.w, c.h), (b.x, b.y, b.w, b.h));
        }
        assert_eq!(p.orientation(), Orient::IDENTITY.rotated(1));
        assert_eq!(p.history_len().0, steps + 1);
        assert!(p.undo());
        assert_eq!(p.crops(), &before[..]);
        assert!(p.redo());
        assert!(!p.rotate_all_crops(4));
        assert!(!preview().rotate_all_crops(1));
    }

    #[test]
    fn redo_is_cleared_by_a_new_edit() {
        let mut d = preview();
        d.add_crop(crop(0.1));
        d.add_crop(crop(0.5));
        assert!(d.undo());
        assert_eq!(d.history_len(), (1, 1));
        d.edit_crop(0, crop(0.2), Step::New);
        assert_eq!(d.history_len(), (2, 0));
        assert!(!d.redo());
        assert!(d.undo());
        assert!(d.redo());
        assert_eq!(d.crops(), &[crop(0.2)]);
    }

    #[test]
    fn scans_have_no_crops() {
        let mut d = scan();
        assert_eq!(d.add_crop(crop(0.1)), None);
        assert!(d.crops().is_empty());
        assert_eq!(d.history_len(), (0, 0));
    }

    #[test]
    fn constrained_crops_keep_ratio_and_stay_inside() {
        let size = (6.0, 4.5);
        let ratio = 3.0 / 2.0;
        let cases = [
            ((0.2, 0.2), (0.9, 0.5)),
            ((0.8, 0.7), (-0.5, 0.1)),
            ((0.5, 0.5), (1.7, 1.9)),
            ((0.1, 0.9), (0.3, -3.0)),
        ];
        for (anchor, to) in cases {
            let c = constrain(anchor, to, Some(ratio), size);
            assert!(c.x >= 0.0 && c.y >= 0.0, "{c:?}");
            assert!(c.x + c.w <= 1.0 + 1e-6 && c.y + c.h <= 1.0 + 1e-6, "{c:?}");
            let r = c.w * size.0 / (c.h * size.1);
            assert!((r - ratio).abs() < 1e-3, "{c:?} ratio {r}");
        }
        for r in [1.0, 4.0 / 5.0, 65.0 / 24.0] {
            let c = fit_to_aspect(crop(0.7), r, size);
            assert!(c.x >= 0.0 && c.x + c.w <= 1.0 + 1e-6, "{c:?}");
            assert!(c.y >= 0.0 && c.y + c.h <= 1.0 + 1e-6, "{c:?}");
            assert!((c.w * size.0 / (c.h * size.1) - r).abs() < 1e-3, "{c:?}");
        }
        // Free crops just span the two points, clamped to the image.
        assert_eq!(
            constrain((0.5, 0.5), (1.5, 0.25), None, size),
            Crop::from_points((0.5, 0.5), (1.0, 0.25))
        );
        let (mw, mh) = min_crop(size);
        assert!(
            (mw * size.0 - MIN_CROP_CM).abs() < 1e-6 && (mh * size.1 - MIN_CROP_CM).abs() < 1e-6
        );
    }

    fn near(a: Crop, b: (f32, f32, f32, f32)) -> bool {
        [(a.x, b.0), (a.y, b.1), (a.w, b.2), (a.h, b.3)]
            .iter()
            .all(|(p, q)| (p - q).abs() < 1e-4)
    }

    #[test]
    fn eight_handles_resize_their_sides() {
        let size = (4.0, 4.0);
        let none = (0.0, 0.0);
        let c = Crop {
            x: 0.2,
            y: 0.2,
            w: 0.4,
            h: 0.4,
            ..Crop::WHOLE
        };
        let l = [true, false, false, false];
        let t = [false, true, false, false];
        let br = [false, false, true, true];
        // Free: an edge moves that side only, a corner both.
        assert!(near(
            resize(c, l, (0.1, 0.9), None, false, size, none),
            (0.1, 0.2, 0.5, 0.4)
        ));
        assert!(near(
            resize(c, t, (0.9, 0.3), None, false, size, none),
            (0.2, 0.3, 0.4, 0.3)
        ));
        assert!(near(
            resize(c, br, (0.7, 0.8), None, false, size, none),
            (0.2, 0.2, 0.5, 0.6)
        ));
        // Dragging past the opposite side flips the crop over it.
        assert!(near(
            resize(c, l, (0.7, 0.5), None, false, size, none),
            (0.6, 0.2, 0.1, 0.4)
        ));
        // From the center: the opposite side moves the other way.
        assert!(near(
            resize(c, l, (0.1, 0.5), None, true, size, none),
            (0.1, 0.2, 0.6, 0.4)
        ));
        assert!(near(
            resize(c, br, (0.7, 0.6), None, true, size, none),
            (0.1, 0.2, 0.6, 0.4)
        ));
        // Held to the image.
        assert!(near(
            resize(c, br, (1.5, 1.5), None, false, size, none),
            (0.2, 0.2, 0.8, 0.8)
        ));
        assert!(near(
            resize(c, l, (-0.5, 0.5), None, true, size, none),
            (0.0, 0.2, 0.8, 0.4)
        ));
        // And to the minimum size.
        let min = (0.05, 0.05);
        assert!(near(
            resize(c, l, (0.6, 0.5), None, false, size, min),
            (0.55, 0.2, 0.05, 0.4)
        ));
    }

    #[test]
    fn a_grabbed_handle_moves_its_edge_by_the_pointer_travel() {
        let c = Crop {
            x: 0.2,
            y: 0.2,
            w: 0.4,
            h: 0.4,
            ..Crop::WHOLE
        };
        // Grabbed a little off the left edge and below the corner: the edges move with the
        // pointer, they do not jump to it.
        let l = [true, false, false, false];
        let br = [false, false, true, true];
        let off = grab_offset(c, l, (0.21, 0.5));
        assert!((off.0 + 0.01).abs() < 1e-6 && off.1 == 0.0);
        let p = (0.31 + off.0, 0.5 + off.1);
        assert!(near(
            resize(c, l, p, None, false, (4.0, 4.0), (0.0, 0.0)),
            (0.3, 0.2, 0.3, 0.4)
        ));
        let off = grab_offset(c, br, (0.59, 0.62));
        assert!((off.0 - 0.01).abs() < 1e-6 && (off.1 + 0.02).abs() < 1e-6);
    }

    #[test]
    fn locked_aspect_handles_keep_the_ratio() {
        let size = (6.0, 4.0);
        let c = Crop {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
            ..Crop::WHOLE
        };
        let r = 3.0 / 2.0;
        let ratio = |c: Crop| c.w * size.0 / (c.h * size.1);
        let handles = [
            [true, false, false, false],
            [false, true, false, false],
            [false, false, true, false],
            [false, false, false, true],
            [true, true, false, false],
            [false, false, true, true],
        ];
        for edges in handles {
            for center in [false, true] {
                for p in [(0.1, 0.1), (0.9, 0.95), (1.4, -0.3), (0.6, 0.6)] {
                    let n = resize(c, edges, p, Some(r), center, size, (0.0, 0.0));
                    assert!((ratio(n) - r).abs() < 1e-3, "{edges:?} {p:?} {n:?}");
                    assert!(n.x >= -1e-6 && n.y >= -1e-6, "{n:?}");
                    assert!(n.x + n.w <= 1.0 + 1e-5 && n.y + n.h <= 1.0 + 1e-5, "{n:?}");
                    if center {
                        assert!((n.x + n.w / 2.0 - 0.5).abs() < 1e-4, "{n:?}");
                        assert!((n.y + n.h / 2.0 - 0.5).abs() < 1e-4, "{n:?}");
                    }
                }
            }
        }
        // An edge keeps the other side centered where it was.
        let n = resize(
            c,
            [false, false, true, false],
            (0.85, 0.5),
            Some(r),
            false,
            size,
            (0.0, 0.0),
        );
        assert!(
            (n.x - 0.25).abs() < 1e-5 && (n.y + n.h / 2.0 - 0.5).abs() < 1e-5,
            "{n:?}"
        );
    }

    #[test]
    fn typed_mm_values_place_and_size_the_crop() {
        let size = (6.0, 4.0);
        let none = (0.0, 0.0);
        let c = Crop {
            x: 0.1,
            y: 0.1,
            w: 0.5,
            h: 0.5,
            ..Crop::WHOLE
        };
        let mm = |c: Crop| {
            let m = c.to_mm(size);
            [m.left, m.top, m.width(), m.height()].map(|v| (v * 100.0).round() / 100.0)
        };
        assert_eq!(
            mm(with_mm_value(c, CropSide::Left, 12.5, None, size, none)),
            [12.5, 4.0, 30.0, 20.0]
        );
        // Past the far side: held inside.
        assert_eq!(
            mm(with_mm_value(c, CropSide::Top, 99.0, None, size, none)),
            [6.0, 20.0, 30.0, 20.0]
        );
        assert_eq!(
            mm(with_mm_value(c, CropSide::Width, 40.0, None, size, none)),
            [6.0, 4.0, 40.0, 20.0]
        );
        // A width that does not fit from here moves the crop back.
        assert_eq!(
            mm(with_mm_value(c, CropSide::Width, 58.0, None, size, none)),
            [2.0, 4.0, 58.0, 20.0]
        );
        // Locked aspect: the other side follows, and both shrink to fit.
        assert_eq!(
            mm(with_mm_value(
                c,
                CropSide::Height,
                30.0,
                Some(1.5),
                size,
                none
            )),
            [6.0, 4.0, 45.0, 30.0]
        );
        assert_eq!(
            mm(with_mm_value(
                c,
                CropSide::Width,
                90.0,
                Some(1.5),
                size,
                none
            )),
            [0.0, 0.0, 60.0, 40.0]
        );
        // Never under the minimum.
        assert_eq!(
            mm(with_mm_value(
                c,
                CropSide::Height,
                0.0,
                None,
                size,
                (0.1, 0.1)
            )),
            [6.0, 4.0, 30.0, 4.0]
        );
    }

    #[test]
    fn frame_aspects_come_from_the_frame_names() {
        let names: Vec<_> = FRAMES_848
            .iter()
            .map(|f| (f.name, frame_aspect(f.name)))
            .collect();
        for (name, want) in [
            ("24x36 / 36x24", Some((24.0, 36.0))),
            ("24x36x4 HiRes", Some((24.0, 36.0))),
            ("60x70", Some((60.0, 70.0))),
            ("4\"x5\"", Some((4.0, 5.0))),
            ("A4", Some((210.0, 297.0))),
            ("Transmission", None),
            ("35 mm Slide", None),
        ] {
            assert!(
                names.contains(&(name, want)),
                "{name}: {:?}",
                frame_aspect(name)
            );
        }
        // Presets are long : short, turned by the orientation.
        let f = frame_aspect("60x70");
        assert_eq!(Aspect::Frame.ratio(false, f), Some(70.0 / 60.0));
        assert_eq!(Aspect::Frame.ratio(true, f), Some(60.0 / 70.0));
        assert_eq!(Aspect::Frame.ratio(false, None), None);
        assert_eq!(Aspect::Ratio(4.0, 3.0).ratio(true, None), Some(0.75));
    }

    fn at() -> chrono::NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 7)
            .unwrap()
            .and_hms_opt(9, 30, 0)
            .unwrap()
    }

    #[test]
    fn export_names_carry_the_rotation() {
        let mut d = scan();
        assert_eq!(
            d.name_fields(&Default::default(), at()).rotation.as_deref(),
            Some("")
        );
        d.rotate(1, false);
        assert_eq!(
            d.name_fields(&Default::default(), at()).rotation.as_deref(),
            Some("r90")
        );
        d.rotate(0, true);
        let t = flexdrum_imaging::naming::Template::parse("{name}_{rotation}").unwrap();
        assert_eq!(
            t.expand(&d.name_fields(&Default::default(), at()))
                .display(""),
            "test_r270m"
        );
    }

    #[test]
    fn before_is_the_saved_setting_or_the_film_defaults_with_the_orientation_kept() {
        let mut d = scan();
        d.rotate(1, false);
        d.edit(Step::New, |s| {
            s.correction.usm_amount = Some(77);
            true
        });
        let saved = d.render_before(BeforeKind::Saved);
        assert_ne!(saved, d.setting(), "the opening setting, before the edit");
        let defaults = d.render_before(BeforeKind::Defaults);
        let film = workflow::default_setting(develop::film(&d.setting()));
        assert_eq!(defaults.correction, film.correction);
        assert_eq!(Orient::of_setting(&defaults), d.orientation());
        // Saving makes the current setting the one to compare with.
        d.mark_saved();
        assert_eq!(d.render_before(BeforeKind::Saved), d.setting());
    }

    fn brightness(d: &OpenDoc, v: i64) -> ImageSetting {
        let mut s = d.setting();
        s.correction.brightness = Some(v);
        s
    }

    fn committed(s: &ImageSetting, label: Option<&str>) -> HistoryEvent {
        HistoryEvent::Committed {
            setting: Box::new(s.clone()),
            label: label.map(Into::into),
        }
    }

    #[test]
    fn an_edit_records_one_committed_event_with_its_label() {
        let mut d = scan();
        let b3 = brightness(&d, 3);
        d.set_setting(b3.clone(), Step::New);
        assert_eq!(d.take_events(), [committed(&b3, None)]);
        let b6 = brightness(&d, 6);
        assert!(d.set_setting_labelled(b6.clone(), "Setup: Warm".into()));
        assert!(!d.set_setting_labelled(b6.clone(), "Setup: Warm".into()));
        assert_eq!(d.take_events(), [committed(&b6, Some("Setup: Warm"))]);
        assert!(d.take_events().is_empty());
    }

    #[test]
    fn only_a_dust_gesture_changes_the_dust_repair() {
        let mut d = scan();
        let mut s = d.setting();
        let dust = develop::Dust {
            on: true,
            level: 50,
            ..develop::dust(&s)
        };
        develop::set_dust(&mut s, &dust);
        d.set_setting(s, Step::New);
        assert!(!d.gesture_changes_dust(), "no gesture");
        d.set_setting(brightness(&d, 5), Step::Continue);
        assert!(d.in_gesture() && !d.gesture_changes_dust());
        d.end_step();
        let mut s = d.setting();
        develop::set_dust(&mut s, &develop::Dust { level: 70, ..dust });
        let from = d.setting();
        d.set_setting(s, Step::Continue);
        assert!(d.gesture_changes_dust());
        d.set_setting(from, Step::Continue);
        assert!(
            d.gesture_changes_dust(),
            "back at the start, still a dust drag"
        );
        d.end_step();
        d.set_setting(brightness(&d, 7), Step::Continue);
        assert!(!d.gesture_changes_dust());
    }

    #[test]
    fn a_gesture_records_its_edit_when_it_ends() {
        let mut d = scan();
        for v in 1..=5 {
            d.set_setting(brightness(&d, v), Step::Continue);
        }
        assert!(d.take_events().is_empty());
        d.end_step();
        assert_eq!(d.take_events(), [committed(&brightness(&d, 5), None)]);
        // A drag that ends where it started changed nothing.
        let at = d.setting();
        d.set_setting(brightness(&d, 9), Step::Continue);
        d.set_setting(at, Step::Continue);
        d.end_step();
        assert!(d.take_events().is_empty());
        // A new edit or an undo ends the gesture first.
        d.set_setting(brightness(&d, 7), Step::Continue);
        let b8 = brightness(&d, 8);
        d.set_setting(b8.clone(), Step::New);
        assert_eq!(
            d.take_events(),
            [committed(&brightness(&d, 7), None), committed(&b8, None)]
        );
        d.set_setting(brightness(&d, 2), Step::Continue);
        assert!(d.undo());
        assert_eq!(
            d.take_events(),
            [committed(&brightness(&d, 2), None), HistoryEvent::Undone]
        );
    }

    #[test]
    fn undo_and_redo_record_when_the_setting_moves() {
        let mut d = scan();
        let (b3, b6) = (brightness(&d, 3), brightness(&d, 6));
        d.set_setting(b3, Step::New);
        d.set_setting(b6, Step::New);
        d.take_events();
        assert!(d.undo() && d.undo());
        assert!(!d.undo());
        assert!(d.redo());
        assert_eq!(
            d.take_events(),
            [
                HistoryEvent::Undone,
                HistoryEvent::Undone,
                HistoryEvent::Redone
            ]
        );
        // A step that only moved a preview's crops is not in the setting's history.
        let mut p = preview();
        p.add_crop(crop(0.1));
        assert!(p.undo() && p.redo());
        assert!(p.take_events().is_empty());
    }

    #[test]
    fn a_paste_records_one_committed_event() {
        let mut from = scan();
        let b4 = brightness(&from, 4);
        from.set_setting(b4, Step::New);
        let mut d = scan();
        assert!(d.paste_adjustments(&from.setting()));
        assert_eq!(d.take_events(), [committed(&from.setting(), None)]);
        let mut d = scan();
        let out = d.paste_groups(&from.clip(), PasteGroups::look(), false);
        assert!(out.changed);
        assert_eq!(d.take_events(), [committed(&d.setting(), None)]);
    }

    #[test]
    fn a_catalog_change_records_the_roll_and_frame() {
        use flexdrum_imaging::catalog::{Catalog, Roll};
        let mut d = scan();
        let mut roll = Roll::new("2026-041");
        roll.id = "R1".into();
        let c = Catalog::new(roll, Some("7".into()));
        assert!(d.set_catalog(Some(&c)));
        assert!(!d.set_catalog(Some(&c)));
        assert!(d.set_catalog(None));
        assert_eq!(
            d.take_events(),
            [
                HistoryEvent::CatalogChanged {
                    roll: Some("R1".into()),
                    frame_no: Some("7".into()),
                },
                HistoryEvent::CatalogChanged {
                    roll: None,
                    frame_no: None,
                },
            ]
        );
    }
}
