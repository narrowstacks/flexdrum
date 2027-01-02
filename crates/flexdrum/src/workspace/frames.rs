//! Frame detection in the window: Detect Frames finds the pictures on the selected preview and
//! puts a crop on each (one undo step), keeping the film base margin from Settings and
//! straightening skewed pictures (`flexdrum_imaging::detect`).

use flexdrum_imaging::detect::{self, DetectOptions, FoundFrame};
use flexdrum_imaging::develop;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::shortcuts;
use super::testid::tid;
use crate::batch::{Crop, Orient};
use crate::doc::Kind;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::status::Status;
use crate::widgets::{ButtonKind, ButtonSize, button, tool_button};

/// Range of the film base margin, mm (negative trims into the picture), and its step.
pub(super) const MARGIN_MM: (f32, f32) = (-2.0, 5.0);
const MARGIN_STEP: f32 = 0.5;
/// Skews smaller than this are left alone, degrees: not worth resampling the scan for.
pub(super) const MIN_SKEW_DEG: f32 = 0.1;
/// Frames found with less confidence than this are named in the status line.
const LOW_CONFIDENCE: f32 = 0.5;

/// Crops (film coordinates, 0..1 of a preview `size_cm` across) for the exposed `frames`: each
/// picture grown by `margin_mm` of film base, carrying its skew when `straighten` (and the skew
/// is worth it), turned for output as `orient`. Parts outside the preview are cut off.
pub(crate) fn crops_for(
    frames: &[FoundFrame],
    size_cm: (f32, f32),
    margin_mm: f32,
    straighten: bool,
    orient: Orient,
) -> Vec<Crop> {
    frames
        .iter()
        .filter(|f| !f.blank)
        .filter_map(|f| {
            let skew = if straighten && f.skew_deg.abs() >= MIN_SKEW_DEG {
                f.skew_deg
            } else {
                0.0
            };
            // The box holds the turned picture either way.
            let [l, t, w, h] = f.bounds(margin_mm / 10.0);
            let (x0, y0) = ((l / size_cm.0).max(0.0), (t / size_cm.1).max(0.0));
            let (x1, y1) = (
                ((l + w) / size_cm.0).min(1.0),
                ((t + h) / size_cm.1).min(1.0),
            );
            let min = crate::doc::min_crop(size_cm);
            (x1 - x0 >= min.0 && y1 - y0 >= min.1).then_some(Crop {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
                orient,
                skew,
                look: crate::batch::CropLook::BATCH,
            })
        })
        .collect()
}

/// Share of the smaller of two crops that they have in common.
fn overlap(a: &Crop, b: &Crop) -> f32 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    w * h / (a.w * a.h).min(b.w * b.h).max(1e-9)
}

/// `found` added to `existing`, leaving out any that mostly cover a crop already there.
pub(crate) fn add_new(existing: &[Crop], found: Vec<Crop>) -> Vec<Crop> {
    let mut out = existing.to_vec();
    for c in found {
        if out.iter().all(|e| overlap(e, &c) < 0.5) {
            out.push(c);
        }
    }
    out
}

impl Workspace {
    /// Finds the frames on the selected preview and puts crops on them: in place of its crops,
    /// or with `add` next to those already there. One undo step.
    /// Runs frame detection on preview `i`: the crops it makes (film base margin, skew and the
    /// preview's turn from Settings and the view) and what it found.
    fn detect_on(&self, i: usize) -> Option<(Vec<Crop>, detect::Detection)> {
        let d = &self.docs[i];
        let Kind::Preview { frame, .. } = d.kind() else {
            return None;
        };
        let size_cm = d.size_cm();
        // A DX code on the film means 35 mm pictures, whatever holder carries the strip.
        let is_35mm = self
            .roll_ui
            .dx
            .get(&d.id)
            .is_some_and(|r| r.reading.vote().is_some());
        let opts = DetectOptions::for_film(
            size_cm,
            develop::film(&d.setting()).is_positive(),
            Some(frame.name),
            is_35mm,
        );
        let found = detect::detect(d.pixels(), &opts);
        let crops = crops_for(
            &found.frames,
            size_cm,
            self.settings.frame_margin_mm,
            self.settings.straighten_frames,
            d.output_orientation(),
        );
        Some((crops, found))
    }

    /// Settings > Scan "Detect frames after each preview": crops the new preview `i` when
    /// detection is sure of every frame it found; otherwise leaves it uncropped and says why.
    /// Without crops, Preview and Scan stops here: it does not scan the full frame instead.
    pub(super) fn detect_after_preview(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((crops, found)) = self.detect_on(i) else {
            return;
        };
        let unsure: Vec<String> = found
            .pictures()
            .enumerate()
            .filter(|(_, f)| f.confidence < LOW_CONFIDENCE)
            .map(|(n, _)| (n + 1).to_string())
            .collect();
        let cropped = !crops.is_empty() && unsure.is_empty();
        let scan_stopped = !cropped && self.scan_after_preview.take().is_some();
        self.status = if crops.is_empty() {
            if scan_stopped {
                t!("frames-not-scanned-none")
            } else {
                t!("frames-ready-none")
            }
        } else if !unsure.is_empty() {
            let frames = unsure.join(", ");
            if scan_stopped {
                t!("frames-not-scanned-unsure", frames = frames)
            } else {
                t!("frames-ready-unsure", frames = frames)
            }
        } else {
            self.docs[i].replace_crops(crops.clone());
            self.crop_pick.clear();
            let skew = found.pictures().next().map(|f| f.skew_deg);
            self.read_dx(self.docs[i].id, skew, cx);
            t!("frames-ready-found", count = crops.len())
        };
        // Nothing found, or not sure: the crops are the user's to draw or check.
        self.mark_status(if cropped { Status::Ok } else { Status::Warn });
        self.refresh_menus(cx);
    }

    /// Finds the frames on the selected preview and puts crops on them: in place of its crops,
    /// or with `add` next to those already there. One undo step. Finding none leaves the crops.
    pub(super) fn detect_frames(&mut self, add: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected.filter(|&i| self.docs[i].is_preview()) else {
            return;
        };
        let Some((crops, found)) = self.detect_on(i) else {
            return;
        };
        let blank = found.frames.iter().filter(|f| f.blank).count();
        let unsure: Vec<String> = found
            .pictures()
            .enumerate()
            .filter(|(_, f)| f.confidence < LOW_CONFIDENCE)
            .map(|(n, _)| (n + 1).to_string())
            .collect();
        let skewed: Vec<f32> = crops.iter().map(|c| c.skew).filter(|s| *s != 0.0).collect();
        let all = if add || crops.is_empty() {
            add_new(self.docs[i].crops(), crops.clone())
        } else {
            crops.clone()
        };
        let added = all.len() - if add { self.docs[i].crops().len() } else { 0 };
        let changed = self.docs[i].replace_crops(all);
        if !crops.is_empty() {
            self.crop_sel = None;
            self.crop_pick.clear();
        }
        let mut msg = match (crops.len(), changed) {
            (0, _) => t!("frames-none"),
            (n, false) => t!("frames-unchanged", count = n),
            (n, true) if add => t!("frames-added", count = n, added = added),
            (n, true) => t!("frames-found", count = n),
        };
        if let Some(s) = skewed.first() {
            let degrees = crate::i18n::signed(f64::from(*s), 2);
            msg += &t!("frames-straightened", degrees = degrees);
        }
        if blank > 0 {
            msg += &t!("frames-blank", count = blank);
        }
        if !unsure.is_empty() {
            msg += &t!("frames-unsure", frames = unsure.join(", "));
        }
        self.status = msg;
        self.mark_status(if crops.is_empty() || !unsure.is_empty() {
            Status::Warn
        } else {
            Status::Ok
        });
        // Read the DX code again along the film's measured skew.
        let skew = found.pictures().next().map(|f| f.skew_deg);
        self.read_dx(self.docs[i].id, skew, cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// The Crops section's Detect Frames row: replace the crops with detected frames, or add
    /// the ones not cropped yet; shows the film base kept.
    pub(super) fn detect_row(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let mm = self.settings.frame_margin_mm;
        let shown = crate::i18n::signed(f64::from(mm), 1);
        div()
            .h_flex()
            .gap_1()
            .pt_1()
            .child(tid(
                "detect-frames",
                button(
                    "detect-frames",
                    ButtonKind::Secondary,
                    ButtonSize::XSmall,
                    cx,
                )
                .icon(icon(IconName::ScanSearch))
                .label(t!("frames-detect"))
                .tooltip(shortcuts::with_hint(
                    &t!("frames-detect-tip"),
                    "DetectFrames",
                    cx,
                ))
                .on_click(cx.listener(|this, _, _, cx| this.detect_frames(false, cx))),
            ))
            .child(tid(
                "detect-frames-add",
                button(
                    "detect-frames-add",
                    ButtonKind::Ghost,
                    ButtonSize::XSmall,
                    cx,
                )
                .icon(icon(IconName::Plus))
                .tooltip(t!("frames-add-tip"))
                .on_click(cx.listener(|this, _, _, cx| this.detect_frames(true, cx))),
            ))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .child(t!("frames-film-base", mm = shown.as_str())),
            )
    }

    /// Minus and plus around the film base margin in mm.
    pub(super) fn margin_stepper(&self, cx: &mut Context<Self>) -> Div {
        let mm = self.settings.frame_margin_mm;
        let shown = crate::i18n::signed(f64::from(mm), 1);
        div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-margin-less",
                tool_button("pref-margin-less", IconName::Minus, t!("frames-less-base"))
                    .disabled(mm <= MARGIN_MM.0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_margin(-MARGIN_STEP, cx))),
            ))
            .child(
                div()
                    .w(px(64.))
                    .text_role(TextRole::Body, cx)
                    .numeric()
                    .text_center()
                    .child(t!("frames-margin", mm = shown.as_str())),
            )
            .child(tid(
                "pref-margin-more",
                tool_button("pref-margin-more", IconName::Plus, t!("frames-more-base"))
                    .disabled(mm >= MARGIN_MM.1)
                    .on_click(cx.listener(|this, _, _, cx| this.step_margin(MARGIN_STEP, cx))),
            ))
    }

    fn step_margin(&mut self, by: f32, cx: &mut Context<Self>) {
        let m = ((self.settings.frame_margin_mm + by) * 2.0).round() / 2.0;
        self.settings.frame_margin_mm = m.clamp(MARGIN_MM.0, MARGIN_MM.1);
        self.save_settings(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Crop, FoundFrame, Orient, add_new, crops_for};

    fn frame(cx: f32, cy: f32, skew: f32) -> FoundFrame {
        FoundFrame {
            center: (cx, cy),
            size: (2.4, 3.6),
            skew_deg: skew,
            confidence: 1.0,
            blank: false,
        }
    }

    #[test]
    fn crops_keep_the_margin_and_skew() {
        let size = (3.2, 23.2);
        let c = crops_for(&[frame(1.6, 2.0, 0.0)], size, 1.0, true, Orient::IDENTITY);
        assert_eq!(c.len(), 1);
        // 2.4 cm wide plus 1 mm on each side.
        assert!((c[0].w * size.0 - 2.6).abs() < 1e-4, "{:?}", c[0]);
        assert!((c[0].h * size.1 - 3.8).abs() < 1e-4);
        assert_eq!(c[0].skew, 0.0);
        // Negative margins trim; skews below the threshold are dropped, others kept.
        let c = crops_for(
            &[frame(1.6, 2.0, 0.05), frame(1.6, 6.0, 1.5)],
            size,
            -1.0,
            true,
            Orient::IDENTITY,
        );
        // (The box of a 0.05 degree tilt is a hair wider than the picture.)
        assert!((c[0].w * size.0 - 2.2).abs() < 0.01);
        assert_eq!((c[0].skew, c[1].skew), (0.0, 1.5));
        // The box holds the turned picture.
        assert!(c[1].w * size.0 > 2.2 && c[1].h * size.1 > 3.4);
        // Without straightening the skew is not kept, but the box still holds the picture.
        let c = crops_for(&[frame(1.6, 6.0, 1.5)], size, 0.0, false, Orient::IDENTITY);
        assert_eq!(c[0].skew, 0.0);
        assert!(c[0].w * size.0 > 2.4);
    }

    #[test]
    fn crops_are_cut_to_the_preview_and_blank_frames_left_out() {
        let size = (3.2, 23.2);
        let blank = FoundFrame {
            blank: true,
            ..frame(1.6, 10.0, 0.0)
        };
        let c = crops_for(
            &[frame(1.0, 1.0, 0.0), blank],
            size,
            0.0,
            true,
            Orient::IDENTITY.rotated(1),
        );
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].x, c[0].y), (0.0, 0.0));
        assert_eq!(c[0].orient, Orient::IDENTITY.rotated(1));
    }

    #[test]
    fn adding_skips_frames_that_already_have_a_crop() {
        let a = Crop {
            x: 0.1,
            y: 0.1,
            w: 0.3,
            h: 0.2,
            orient: Orient::IDENTITY,
            skew: 0.0,
            look: crate::batch::CropLook::BATCH,
        };
        let near = Crop { x: 0.12, ..a };
        let far = Crop { y: 0.6, ..a };
        assert_eq!(add_new(&[a], vec![near, far]), vec![a, far]);
    }
}
