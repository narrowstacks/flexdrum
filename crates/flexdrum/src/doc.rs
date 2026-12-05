//! Edit history: an open document's setting and crops, with undo and redo.
//!
//! Every change goes through [`OpenDoc`], which records undo steps. One user gesture (a slider
//! drag, a crop move) is one step: its edits pass [`Step::Continue`] and the gesture ends with
//! [`OpenDoc::end_step`]. Also the crop geometry (aspect ratios, minimum size). No UI types here.

use std::path::PathBuf;
use std::sync::Arc;

use flexdrum_imaging::develop;
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::settings::ImageSetting;
use flextight::frames::Frame;

use crate::batch::Crop;

/// Smallest crop drawn on a preview, in cm: anything smaller is a slip of the mouse.
pub const MIN_CROP_CM: f32 = 0.4;

/// Undo steps kept per document.
const HISTORY: usize = 100;

/// Crop aspect ratios offered for drawing and for fitting the selected crop (long : short side).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aspect {
    Free,
    Ratio(f32, f32),
}

impl Aspect {
    pub const PRESETS: [(&'static str, Aspect); 8] = [
        ("Free", Aspect::Free),
        ("1:1", Aspect::Ratio(1.0, 1.0)),
        ("5:4", Aspect::Ratio(5.0, 4.0)),
        ("4:3", Aspect::Ratio(4.0, 3.0)),
        ("7:6", Aspect::Ratio(7.0, 6.0)),
        ("3:2", Aspect::Ratio(3.0, 2.0)),
        ("16:9", Aspect::Ratio(16.0, 9.0)),
        ("65:24", Aspect::Ratio(65.0, 24.0)),
    ];

    /// Width / height in cm, None when free.
    pub fn ratio(self, portrait: bool) -> Option<f32> {
        match self {
            Aspect::Free => None,
            Aspect::Ratio(a, b) => Some(if portrait { b / a } else { a / b }),
        }
    }
}

pub enum Kind {
    Preview { frame: Frame, crops: Vec<Crop> },
    Scan { path: Option<PathBuf> },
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

/// Rotate and flip apply to scans; previews keep the film's orientation so crops stay on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewOrientationRefused;

impl std::fmt::Display for PreviewOrientationRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Rotate and flip apply to scans; previews keep the film's orientation.")
    }
}

/// One undo step: the setting, and the crops when the document is a preview.
#[derive(Clone, PartialEq)]
struct Snapshot {
    setting: ImageSetting,
    crops: Option<Vec<Crop>>,
}

/// A document open in the window, with its edit history.
pub struct OpenDoc {
    /// Stable identity across inserts and removals in the window's list.
    pub id: u64,
    pub name: String,
    kind: Kind,
    doc: Arc<ScanDocument>,
    /// The setting the document opened with, for before/after.
    original: ImageSetting,
    /// Downscaled linear copy that every edit re-renders.
    view: Arc<Image>,
    /// Settings changed since the document was last written.
    dirty: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// A `Step::Continue` gesture has recorded its undo step.
    step_open: bool,
}

impl OpenDoc {
    pub fn new(id: u64, name: String, kind: Kind, doc: ScanDocument, view: Arc<Image>) -> Self {
        OpenDoc {
            id,
            name,
            kind,
            original: doc.current(),
            doc: Arc::new(doc),
            view,
            dirty: false,
            undo: Vec::new(),
            redo: Vec::new(),
            step_open: false,
        }
    }

    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    pub fn doc(&self) -> &Arc<ScanDocument> {
        &self.doc
    }

    pub fn original(&self) -> &ImageSetting {
        &self.original
    }

    pub fn view(&self) -> &Arc<Image> {
        &self.view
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
    }

    /// Undo and redo steps available.
    pub fn history_len(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    /// Size of the image in cm (from its pixel count and resolution).
    pub fn size_cm(&self) -> (f32, f32) {
        let dpi = self.doc.dpi.max(1.0) as f32;
        (
            self.doc.image.width as f32 / dpi * 2.54,
            self.doc.image.height as f32 / dpi * 2.54,
        )
    }

    pub fn setting(&self) -> ImageSetting {
        self.doc.current()
    }

    pub fn set_setting(&mut self, s: ImageSetting, step: Step) {
        if s == self.setting() {
            return;
        }
        self.record(step);
        self.write_setting(s);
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

    /// Rotates by quarter turns (clockwise) and optionally mirrors. Scans only.
    pub fn rotate(&mut self, turns: i64, mirror: bool) -> Result<(), PreviewOrientationRefused> {
        if self.is_preview() {
            return Err(PreviewOrientationRefused);
        }
        let mut s = self.setting();
        let mut d = s.description.clone().unwrap_or_default();
        d.rotation = Some((d.rotation.unwrap_or(0) + turns).rem_euclid(4));
        if mirror {
            d.mirror = Some(!d.mirror.unwrap_or(false));
        }
        s.description = Some(d);
        self.set_setting(s, Step::New);
        Ok(())
    }

    /// The crops of a preview; scans have none.
    pub fn crops(&self) -> &[Crop] {
        match &self.kind {
            Kind::Preview { crops, .. } => crops,
            Kind::Scan { .. } => &[],
        }
    }

    /// Adds a crop to a preview, returning its index (None for a scan).
    pub fn add_crop(&mut self, c: Crop) -> Option<usize> {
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

    /// Ends the gesture in progress: the next `Step::Continue` edit opens a new step.
    pub fn end_step(&mut self) {
        self.step_open = false;
    }

    /// Steps back once. False when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        let now = self.snapshot();
        self.redo.push(now);
        self.restore(prev);
        true
    }

    /// Steps forward once. False when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let now = self.snapshot();
        self.undo.push(now);
        self.restore(next);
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
            crops: match &self.kind {
                Kind::Preview { crops, .. } => Some(crops.clone()),
                Kind::Scan { .. } => None,
            },
        }
    }

    /// Records the state before an edit, once per gesture for `Step::Continue`.
    fn record(&mut self, step: Step) {
        match step {
            Step::New => self.step_open = false,
            Step::Continue if self.step_open => return,
            Step::Continue => self.step_open = true,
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

    fn restore(&mut self, s: Snapshot) {
        self.step_open = false;
        if s.setting != self.setting() {
            self.write_setting(s.setting);
        }
        if let (Kind::Preview { crops, .. }, Some(c)) = (&mut self.kind, s.crops) {
            *crops = c;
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
    }
    .clamped((0.0, 0.0))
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
        let details = ScanDetails::new(400.0, "Test", 1, 4, 3.0, 1000, 0.9, "Flextight 848", "000");
        workflow::document_from_scan(
            image,
            &details,
            workflow::default_setting(develop::Film::ColorNegative),
        )
    }

    fn open(kind: Kind) -> OpenDoc {
        let doc = scan_document();
        let view = doc.image.clone();
        OpenDoc::new(1, "test".into(), kind, doc, view)
    }

    fn preview() -> OpenDoc {
        open(Kind::Preview {
            frame: FRAMES_848[0],
            crops: Vec::new(),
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
        }
    }

    fn rotation(d: &OpenDoc) -> Option<i64> {
        d.setting().description.and_then(|x| x.rotation)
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
        assert_eq!(d.setting().correction.apply_usm, Some(true));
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
        a.rotate(1, false).unwrap();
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
    fn rotating_a_preview_is_refused() {
        let mut p = preview();
        assert_eq!(p.rotate(1, false), Err(PreviewOrientationRefused));
        assert_eq!(p.history_len(), (0, 0));
        let mut s = scan();
        s.rotate(3, true).unwrap();
        s.rotate(2, false).unwrap();
        assert_eq!(rotation(&s), Some(1));
        assert_eq!(s.history_len(), (2, 0));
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
}
