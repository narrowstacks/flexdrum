//! Numeric crop entry: the selected crop's place and size on the film in the unit chosen in
//! Settings > View (mm, cm, inch or pixels), and the size of its scan in pixels, typed in the
//! Crops section.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::{Duration, Instant};

use super::Workspace;
use super::testid::tid;
use crate::batch::{self, Crop, ScanOptions};
use crate::doc::{self, CropSide, Kind, Step};
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::units::Units;

/// A numeric crop field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum CropField {
    Len(CropSide),
    /// Output width (false) or height (true) in pixels, as the scan comes out.
    Px(bool),
}

impl CropField {
    const ALL: [CropField; 6] = [
        CropField::Len(CropSide::Left),
        CropField::Len(CropSide::Top),
        CropField::Len(CropSide::Width),
        CropField::Len(CropSide::Height),
        CropField::Px(false),
        CropField::Px(true),
    ];

    fn id(self) -> &'static str {
        match self {
            CropField::Len(CropSide::Left) => "crop-mm-x",
            CropField::Len(CropSide::Top) => "crop-mm-y",
            CropField::Len(CropSide::Width) => "crop-mm-w",
            CropField::Len(CropSide::Height) => "crop-mm-h",
            CropField::Px(false) => "crop-px-w",
            CropField::Px(true) => "crop-px-h",
        }
    }

    fn label(self) -> &'static str {
        match self {
            CropField::Len(CropSide::Left) => "X",
            CropField::Len(CropSide::Top) => "Y",
            CropField::Len(CropSide::Width) | CropField::Px(false) => "W",
            CropField::Len(CropSide::Height) | CropField::Px(true) => "H",
        }
    }
}

/// A crop being entered: document id, crop index, the crop, its preview's frame and size in cm.
type Target = (u64, usize, Crop, flextight::frames::Frame, (f32, f32));

#[derive(Default)]
pub(super) struct CropEntry {
    inputs: Vec<(CropField, Entity<InputState>)>,
    /// What the fields were last filled from: document, crop index, the crop, the scan options.
    synced: Option<(u64, usize, Crop, ScanOptions, Units)>,
    /// The text each field was filled with: leaving a field unchanged edits nothing.
    filled: Vec<(CropField, String)>,
    /// While a crop is dragged: when the other regions last drew it.
    pub(super) drag: DragRefresh,
}

/// How often each region other than the viewer (the filmstrip's crop picture; the crop fields
/// and the histogram in the inspector) shows a crop that is being dragged. The viewer shows every
/// move.
pub(super) const DRAG_REFRESH: Duration = Duration::from_millis(100);

/// What a move of a crop drag draws besides the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DragDraw {
    /// Every region: the first move of a drag.
    All,
    Filmstrip,
    Inspector,
}

/// Paces the regions other than the viewer during a crop drag: drawing all of them on every
/// pointer move costs a new filmstrip picture, a histogram count and their layout each time. The
/// filmstrip and the inspector take turns, half a [`DRAG_REFRESH`] apart, so no frame draws both.
#[derive(Default)]
pub(super) struct DragRefresh {
    /// When a region other than the viewer was last told to draw, and which.
    last: Option<(Instant, DragDraw)>,
    /// The inspector's next draw also fills the crop fields.
    pub(super) sync: bool,
}

impl DragRefresh {
    /// What this move draws besides the viewer: everything on the first move of a drag, then
    /// the filmstrip and the inspector by turns.
    pub(super) fn due(&mut self, now: Instant) -> Option<DragDraw> {
        let next = match self.last {
            None => DragDraw::All,
            Some((t, _)) if now.saturating_duration_since(t) < DRAG_REFRESH / 2 => return None,
            Some((_, DragDraw::Filmstrip)) => DragDraw::Inspector,
            Some(_) => DragDraw::Filmstrip,
        };
        self.last = Some((now, next));
        self.sync |= next != DragDraw::Filmstrip;
        Some(next)
    }

    /// The drag ended: the next drag starts with a full draw.
    pub(super) fn end(&mut self) {
        *self = Self::default();
    }
}

impl Workspace {
    /// The Scan section's choices, as every plan of a crop takes them.
    pub(super) fn scan_options(&self) -> ScanOptions {
        ScanOptions {
            resolution: self.resolution,
            zoom: self.zooms(),
            max_bytes: self.settings.batch.max_bytes(),
        }
    }

    /// Pixels per mm of the scan `c` would make (None when it cannot be planned), and the unit
    /// the length fields use: pixels need that resolution.
    fn unit_scale(
        &self,
        c: Crop,
        frame: flextight::frames::Frame,
        size: (f32, f32),
    ) -> (Option<f32>, Units) {
        let ppm = batch::plan_crop(frame, size, c, &self.scan_options(), &self.calibration())
            .plan
            .ok()
            .map(|p| p.dpi / 25.4);
        (ppm, self.settings.units.usable(ppm))
    }

    /// [`Workspace::unit_scale`] for a crop of `d`, a preview or a scan.
    pub(super) fn crop_units(&self, d: &doc::OpenDoc, c: Crop) -> (Option<f32>, Units) {
        match d.kind() {
            Kind::Preview { frame, .. } => self.unit_scale(c, *frame, d.size_cm()),
            Kind::Scan { .. } => (
                Some((d.doc().dpi.max(1.0) / 25.4) as f32),
                self.settings.units,
            ),
        }
    }

    /// The selected crop of the selected preview: document id, index, crop, frame, size in cm.
    fn entry_target(&self) -> Option<Target> {
        self.crop_target(self.docs[self.selected?].id, self.crop_sel?)
    }

    /// Crop `ci` of preview `id`, as [`Workspace::entry_target`] has it.
    fn crop_target(&self, id: u64, ci: usize) -> Option<Target> {
        let d = self.docs.iter().find(|d| d.id == id)?;
        let Kind::Preview { frame, .. } = d.kind() else {
            return None;
        };
        Some((d.id, ci, *d.crops().get(ci)?, *frame, d.size_cm()))
    }

    /// Creates the fields once and fills them when the selected crop changes. Called while
    /// rendering, which has the window the fields need.
    pub(super) fn sync_crop_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop_entry.inputs.is_empty() {
            for f in CropField::ALL {
                let input = cx.new(|cx| InputState::new(window, cx));
                let sub = cx.subscribe_in(
                    &input,
                    window,
                    move |this: &mut Self, input, ev: &InputEvent, window, cx| {
                        if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                            let v = input.read(cx).value().to_string();
                            this.crop_field_entered(f, &v, cx);
                        }
                        // Return hands the keys back: arrows nudge, shortcuts work.
                        if matches!(ev, InputEvent::PressEnter { .. }) {
                            window.focus(&this.focus, cx);
                        }
                    },
                );
                self._subscriptions.push(sub);
                self.crop_entry.inputs.push((f, input));
            }
        }
        // During a crop drag the fields follow at the drag's pace, not on every frame.
        if self.crop_dragging() && !std::mem::take(&mut self.crop_entry.drag.sync) {
            return;
        }
        let Some((id, ci, c, frame, size)) = self.entry_target() else {
            self.crop_entry.synced = None;
            return;
        };
        let opts = self.scan_options();
        let (ppm, units) = self.unit_scale(c, frame, size);
        let key = (id, ci, c, opts, units);
        if self.crop_entry.synced == Some(key) {
            return;
        }
        let m = c.to_mm(size);
        let px = batch::plan_crop(frame, size, c, &opts, &self.calibration()).output_px();
        let values: Vec<(CropField, Entity<InputState>, String)> = self
            .crop_entry
            .inputs
            .iter()
            .map(|(f, input)| {
                let v = match f {
                    CropField::Len(CropSide::Left) => units.format(m.left, ppm),
                    CropField::Len(CropSide::Top) => units.format(m.top, ppm),
                    CropField::Len(CropSide::Width) => units.format(m.width(), ppm),
                    CropField::Len(CropSide::Height) => units.format(m.height(), ppm),
                    CropField::Px(h) => px
                        .map(|(w, hh)| if *h { hh } else { w }.to_string())
                        .unwrap_or_default(),
                };
                (*f, input.clone(), v)
            })
            .collect();
        self.crop_entry.filled.clear();
        for (f, input, v) in values {
            if input.read(cx).value().as_ref() != v {
                input.update(cx, |st, cx| st.set_value(v.clone(), window, cx));
            }
            self.crop_entry.filled.push((f, v));
        }
        self.crop_entry.synced = Some(key);
    }

    /// The selected crop as the fields show it, for the UI tests' state.
    pub(super) fn crop_entry_state(&self) -> Option<String> {
        let (_, _, c, frame, size) = self.entry_target()?;
        let m = c.to_mm(size);
        let (w, h) = batch::plan_crop(frame, size, c, &self.scan_options(), &self.calibration())
            .output_px()
            .unwrap_or_default();
        Some(format!(
            "crop_mm: {:.1},{:.1} {:.1}x{:.1} out={w}x{h}\n",
            m.left,
            m.top,
            m.width(),
            m.height()
        ))
    }

    /// The width / height on the film the chosen aspect holds the box of crop `c` to, None when
    /// free.
    fn film_ratio(&self, c: Crop) -> Option<f32> {
        let r = self.aspect.ratio(self.portrait, self.frame_aspect())?;
        let r = if c.orient.swaps() { 1.0 / r } else { r };
        Some(doc::box_ratio(r, c.skew))
    }

    /// A value typed in a crop field (Return or leaving the field): one undo step.
    fn crop_field_entered(&mut self, f: CropField, text: &str, cx: &mut Context<Self>) {
        // The crop the fields were filled from: a click elsewhere may already have picked
        // another before this field lets go.
        let Some((id, ci, ..)) = self.crop_entry.synced else {
            return;
        };
        if self
            .crop_entry
            .filled
            .iter()
            .any(|(g, v)| *g == f && v == text.trim())
        {
            return;
        }
        let Some((_, ci, c, frame, size)) = self.crop_target(id, ci) else {
            return;
        };
        let (ppm, units) = self.unit_scale(c, frame, size);
        // Length fields are typed in the chosen unit, or with a unit of their own ("2 in").
        let parsed = match f {
            CropField::Len(_) => units.parse(text, ppm),
            CropField::Px(_) => text.trim().parse::<f32>().ok(),
        };
        let Some(v) = parsed else {
            // Not a number: show the crop's value again.
            self.crop_entry.synced = None;
            return cx.notify();
        };
        let ratio = self.film_ratio(c);
        let min = doc::min_crop(size);
        let n = match f {
            CropField::Len(side) => doc::with_mm_value(c, side, v, ratio, size, min),
            CropField::Px(tall) => {
                // Pixels follow from the planned dpi, which depends on the crop when the lens
                // zooms: scale toward the target a few times.
                let opts = self.scan_options();
                let film_h = tall != c.orient.swaps();
                let mut n = c;
                for _ in 0..4 {
                    let Some((w, h)) =
                        batch::plan_crop(frame, size, n, &opts, &self.calibration()).output_px()
                    else {
                        break;
                    };
                    let now = if tall { h } else { w } as f32;
                    if now <= 0.0 || (now - v).abs() < 0.5 {
                        break;
                    }
                    let m = n.to_mm(size);
                    let (side, len) = if film_h {
                        (CropSide::Height, m.height())
                    } else {
                        (CropSide::Width, m.width())
                    };
                    n = doc::with_mm_value(n, side, len * v / now, ratio, size, min);
                }
                n
            }
        };
        self.crop_entry.synced = None;
        if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) {
            d.edit_crop(ci, n, Step::New);
        }
        cx.notify();
    }

    /// The fields for the selected crop, under the crop list.
    /// Gives crop `n` of the selected preview its own film type and conversion (or the batch's
    /// back). One undo step.
    pub(in crate::workspace) fn set_crop_look(
        &mut self,
        n: usize,
        look: crate::batch::CropLook,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.selected.filter(|&i| self.docs[i].is_preview()) else {
            return;
        };
        let Some(&c) = self.docs[i].crops().get(n) else {
            return;
        };
        self.docs[i].edit_crop(n, Crop { look, ..c }, crate::doc::Step::New);
        let (film, engine) = look.resolve(self.film, self.engine);
        let crop = n + 1;
        let batch = if look == crate::batch::CropLook::BATCH {
            "yes"
        } else {
            "no"
        };
        self.status = crate::t!(
            "crop-look",
            crop = crop,
            film = super::film_name(film),
            engine = crate::labels::engine(engine),
            batch = batch
        );
        self.refresh_menus(cx);
        cx.notify();
    }

    pub(super) fn crop_entry_rows(&self, cx: &App) -> Option<Div> {
        let (_, _, c, frame, size) = self.entry_target()?;
        let p = palette(cx);
        let field = |f: CropField| {
            let input = self
                .crop_entry
                .inputs
                .iter()
                .find(|(g, _)| *g == f)
                .map(|(_, i)| i.clone());
            div()
                .h_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .items_center()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(f.label()),
                )
                .when_some(input, |d, input| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tid(f.id(), Input::new(&input).xsmall())),
                    )
                })
        };
        let row = |label: &str, fields: &[CropField]| {
            let mut r = div().h_flex().gap_2().items_center().py(px(1.)).child(
                div()
                    .w(px(64.))
                    .flex_shrink_0()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(label.to_string()),
            );
            for f in fields {
                r = r.child(field(*f));
            }
            r
        };
        let (_, units) = self.unit_scale(c, frame, size);
        let dpi = batch::plan_crop(frame, size, c, &self.scan_options(), &self.calibration())
            .plan
            .map(|p| crate::t!("crop-entry-optical-dpi", dpi = p.dpi.round()))
            .unwrap_or_default();
        let pixels = units == Units::Pixels;
        let u = units.label();
        Some(
            div()
                .v_flex()
                .mt_1p5()
                .child(row(
                    &crate::t!("crop-entry-place", unit = u.as_str()),
                    &[
                        CropField::Len(CropSide::Left),
                        CropField::Len(CropSide::Top),
                    ],
                ))
                .when(!pixels, |d| {
                    d.child(row(
                        &crate::t!("crop-entry-size", unit = u.as_str()),
                        &[
                            CropField::Len(CropSide::Width),
                            CropField::Len(CropSide::Height),
                        ],
                    ))
                })
                .child(row(
                    &if pixels {
                        crate::t!("crop-entry-size-px")
                    } else {
                        crate::t!("crop-entry-output-px")
                    },
                    &[CropField::Px(false), CropField::Px(true)],
                ))
                .child(
                    div()
                        .pl(px(72.))
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(dpi),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{DragDraw, DragRefresh};
    use std::time::{Duration, Instant};

    #[test]
    fn a_drag_draws_the_other_regions_by_turns() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut d = DragRefresh::default();
        // The first move draws everything and fills the fields.
        assert_eq!(d.due(t0), Some(DragDraw::All));
        assert!(std::mem::take(&mut d.sync));
        // Moves inside half the period draw the viewer alone.
        assert_eq!(d.due(ms(16)), None);
        assert_eq!(d.due(ms(49)), None);
        // Then the filmstrip and the inspector take turns; only the inspector fills the fields.
        assert_eq!(d.due(ms(50)), Some(DragDraw::Filmstrip));
        assert!(!d.sync);
        assert_eq!(d.due(ms(80)), None);
        assert_eq!(d.due(ms(100)), Some(DragDraw::Inspector));
        assert!(d.sync);
        assert_eq!(d.due(ms(150)), Some(DragDraw::Filmstrip));
        // A new drag starts with a full draw.
        d.end();
        assert_eq!(d.due(ms(151)), Some(DragDraw::All));
    }
}
