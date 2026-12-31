//! Making a scanner profile from a scan of an IT8.7/1 target
//! (docs/roadmap/custom-input-profile.md): a viewer tool with six marks to drag onto the target's
//! corner patches, and a card with the reference file, the color error and the Save button. Each
//! change of the marks or the file fits the profile again. The fit is `flexdrum_imaging::it8`.

mod card;
mod store;

use std::path::Path;
use std::sync::Arc;

use flexdrum_imaging::icc::InputProfile;
use flexdrum_imaging::it8::{Built, Grid, Reference, build_from_scan};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::densitometer::CARD_WIDTH;
use super::pick::{PickKind, pick_path};
use super::prefs::config_dir;
use super::tasks::Task;
use super::testid::tid;
use super::{Doc, Mode, Workspace};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::dock::INSET;

pub(super) use store::available;

/// The patches the marks go on, in the order of [`TargetUi::marks`].
const MARKS: [&str; 6] = ["A1", "A22", "L1", "L22", "GS0", "GS23"];
/// Where the marks are at first, in parts of the picture as shown: about where a target that
/// fills the scan has them.
const START: [(f32, f32); 6] = [
    (0.08, 0.10),
    (0.92, 0.10),
    (0.08, 0.76),
    (0.92, 0.76),
    (0.08, 0.90),
    (0.92, 0.90),
];
/// Side of a mark, points, and how far from its center the pointer grabs it.
const MARK: f32 = 16.0;
const GRAB: f32 = 12.0;

/// A held-out patch error (Delta E 2000, mean) from here on is taken as wrong marks or a wrong
/// file. Marks half a patch off are past 10 on the synthetic target; no real target is measured
/// yet, so the line is a guess.
const BAD_FIT: f64 = 6.0;

/// Room for the longest mark's label, points.
const LABEL_W: f32 = 40.0;

/// Whether the label of a mark at `x` goes on its left: at the right edge of a viewer this wide it
/// would be cut.
fn label_at_left(x: f32, viewer_w: f32) -> bool {
    x + MARK / 2.0 + LABEL_W > viewer_w
}

/// The state of the tool.
#[derive(Default)]
pub(super) struct TargetUi {
    /// The tool is open, on the document `doc`.
    pub on: bool,
    doc: Option<u64>,
    /// Centers of the [`MARKS`] patches, in film space (0..1 of the scan).
    marks: [(f32, f32); 6],
    /// The mark that the arrow keys move.
    pub sel: Option<usize>,
    /// The target's reference values and their file's name. They stay for the next scan.
    reference: Option<(Arc<Reference>, String)>,
    /// The fit for the marks as they are, or why there is none.
    result: Option<Result<Arc<Built>, String>>,
    /// What the last fit started from: only it may report, and it is out of date when anything
    /// in it is different now.
    asked: Option<Inputs>,
    /// A fit is running.
    busy: bool,
    name: Option<Entity<InputState>>,
    /// A name to put in the field when the window is next at hand.
    new_name: Option<String>,
}

/// All that a fit depends on.
#[derive(Clone)]
struct Inputs {
    doc: u64,
    marks: [(f32, f32); 6],
    reference: Arc<Reference>,
    /// The scanner profile that the new one is compared with.
    now: Arc<InputProfile>,
}

impl PartialEq for Inputs {
    fn eq(&self, o: &Self) -> bool {
        self.doc == o.doc
            && self.marks == o.marks
            && Arc::ptr_eq(&self.reference, &o.reference)
            && self.now == o.now
    }
}

/// What a fit tells the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    /// The marks or the reference file are likely wrong.
    Bad,
    /// No better than the profile in use.
    Worse,
    Better,
}

fn verdict(b: &Built) -> Verdict {
    let new = b.report.held_out.de2000.mean;
    if new >= BAD_FIT {
        Verdict::Bad
    } else if new >= b.now.de2000.mean {
        Verdict::Worse
    } else {
        Verdict::Better
    }
}

/// The marks as the fit's grid, in pixels of a scan of `w` x `h`.
fn grid(marks: &[(f32, f32); 6], w: usize, h: usize) -> Grid {
    let at = |n: usize| (marks[n].0 * w as f32, marks[n].1 * h as f32);
    Grid {
        a1: at(0),
        a22: at(1),
        l1: at(2),
        l22: at(3),
        gs0: at(4),
        gs23: at(5),
    }
}

impl Workspace {
    /// The tool shows: it is open on the picture in the viewer.
    pub(super) fn target_on(&self) -> bool {
        self.target.on
            && self.mode().shows_viewer()
            && self.library.survey.is_none()
            && self
                .selected
                .is_some_and(|i| self.target.doc == Some(self.docs[i].id))
    }

    /// The width that the picture leaves free for the card at the left of the viewer: the card
    /// would cover the first patches.
    pub(super) fn target_inset(&self) -> f32 {
        if self.target_on() {
            f32::from(INSET) + CARD_WIDTH
        } else {
            0.0
        }
    }

    /// Only a scan can make a profile: a preview has too few pixels for each patch.
    pub(super) fn can_make_profile(&self) -> bool {
        self.selected.is_some_and(|i| !self.docs[i].is_preview())
    }

    pub(super) fn toggle_target(&mut self, cx: &mut Context<Self>) {
        if self.target_on() {
            self.close_target();
        } else if self.can_make_profile() {
            self.open_target(cx);
        }
        self.refresh_menus(cx);
        cx.notify();
    }

    pub(super) fn close_target(&mut self) {
        self.target.on = false;
        // The picture has more room now.
        self.clamp_pan();
    }

    fn open_target(&mut self, cx: &mut Context<Self>) {
        if !self.mode().shows_viewer() {
            self.set_mode(Mode::Edit, cx);
        }
        // One tool takes the clicks in the viewer.
        self.end_cropping(cx);
        self.close_compare(cx);
        self.close_survey(cx);
        self.put_brush_away();
        self.dens.on = false;
        self.neg_ui.picking = false;
        self.tone.tool = None;
        let Some(d) = self.selected.map(|i| &self.docs[i]) else {
            return;
        };
        self.target.on = true;
        // The marks stay with the picture they were put on.
        if self.target.doc != Some(d.id) {
            self.target.doc = Some(d.id);
            self.target.marks = START.map(|p| d.film_at(p));
            self.target.sel = None;
            self.target.result = None;
            self.target.asked = None;
        }
        self.clamp_pan();
        // The profile in use can have changed since the last fit.
        self.measure_target(cx);
    }

    /// Creates the name field once (it needs the window), and puts a new name in it. Also fits
    /// again after a change made elsewhere: another scanner profile in Settings, or a reference
    /// file selected while another picture was in the viewer.
    pub(super) fn target_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.target.name.is_none() && self.target.on {
            let name =
                cx.new(|cx| InputState::new(window, cx).placeholder(t!("target-name-placeholder")));
            self.target.name = Some(name);
        }
        if let Some(input) = &self.target.name
            && let Some(v) = self.target.new_name.take()
        {
            input.update(cx, |st, cx| st.set_value(v, window, cx));
        }
        // The field goes with the card, whatever closes it: the keys are for the window again.
        if let Some(name) = self.target.name.as_ref().filter(|_| !self.target_on())
            && name.focus_handle(cx).is_focused(window)
        {
            window.focus(&self.focus, cx);
        }
        self.measure_target(cx);
    }

    // ---- the marks -----------------------------------------------------------------------

    /// The mark within reach of a viewer-local position.
    pub(super) fn mark_at(&self, local: (f32, f32)) -> Option<usize> {
        if !self.target_on() {
            return None;
        }
        let (x, y, w, h) = self.selected_rect()?;
        (0..MARKS.len())
            .filter_map(|n| {
                let (vx, vy) = self.mark_in_view(n)?;
                let far = (x + vx * w - local.0).hypot(y + vy * h - local.1);
                (far <= GRAB).then_some((n, far))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(n, _)| n)
    }

    /// Where mark `n` shows (0..1 of the picture as shown).
    pub(super) fn mark_in_view(&self, n: usize) -> Option<(f32, f32)> {
        let d = &self.docs[self.selected?];
        Some(d.view_at(*self.target.marks.get(n)?))
    }

    /// Moves mark `n` to a view point, and stays on the picture.
    pub(super) fn move_mark(&mut self, n: usize, to: (f32, f32)) {
        let Some(d) = self.selected.map(|i| &self.docs[i]) else {
            return;
        };
        let to = d.film_at((to.0.clamp(0.0, 1.0), to.1.clamp(0.0, 1.0)));
        if let Some(m) = self.target.marks.get_mut(n) {
            *m = to;
        }
    }

    /// Esc during a drag: the mark goes back to where it was.
    pub(super) fn put_mark_back(&mut self) {
        if let Some(super::Gesture::MoveMark { index, orig, .. }) = self.gesture {
            self.move_mark(index, orig);
        }
    }

    /// An arrow key moves the selected mark by screen points. False when none is selected.
    pub(super) fn nudge_mark(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) -> bool {
        let Some(n) = self.target.sel.filter(|_| self.target_on()) else {
            return false;
        };
        let (Some((_, _, w, h)), Some((vx, vy))) = (self.selected_rect(), self.mark_in_view(n))
        else {
            return false;
        };
        if w > 0.0 && h > 0.0 {
            self.move_mark(n, (vx + dx / w, vy + dy / h));
            self.measure_target(cx);
        }
        true
    }

    // ---- the fit -------------------------------------------------------------------------

    /// Asks for the target's reference file, and fits with it.
    fn choose_reference(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Files,
            &t!("target-reference-prompt"),
            |w, path, cx| w.load_reference(&path, cx),
        );
    }

    /// The file is a few kilobytes ([`Reference::load`] refuses a large one), so it is read here.
    fn load_reference(&mut self, path: &Path, cx: &mut Context<Self>) {
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match Reference::load(path) {
            Ok(r) => {
                let target = r.name.clone().unwrap_or_else(|| {
                    let stem = path.file_stem().unwrap_or_default();
                    stem.to_string_lossy().into_owned()
                });
                self.target.new_name = Some(t!("target-default-name", target = target));
                self.target.reference = Some((Arc::new(r), file));
                // It can be about the file that did not work.
                self.status.clear();
                self.measure_target(cx);
            }
            Err(e) => {
                self.tell_failed(t!(
                    "status-target-reference-failed",
                    file = file,
                    error = e.to_string()
                ));
            }
        }
        cx.notify();
    }

    /// What a fit would start from now. None when the tool is not open or has no file.
    fn target_inputs(&self) -> Option<Inputs> {
        let (reference, _) = self.target.reference.as_ref()?;
        // The marks belong to one picture.
        self.target_on().then(|| Inputs {
            doc: self.target.doc.unwrap_or_default(),
            marks: self.target.marks,
            reference: reference.clone(),
            now: self.input_profile.clone(),
        })
    }

    fn moving_mark(&self) -> bool {
        matches!(self.gesture, Some(super::Gesture::MoveMark { .. }))
    }

    /// Fits the profile to the marks as they are now, off the main thread. Does nothing while a
    /// mark moves, or when the last fit started from the same things.
    pub(super) fn measure_target(&mut self, cx: &mut Context<Self>) {
        let (Some(i), Some(inputs)) = (self.selected, self.target_inputs()) else {
            return;
        };
        if self.moving_mark() || self.target.asked.as_ref() == Some(&inputs) {
            return;
        }
        let d = &self.docs[i];
        let doc = d.doc().clone();
        let task = Task::new("Scanner profile", d.name.clone());
        self.target.asked = Some(inputs.clone());
        self.target.busy = true;
        let from = inputs.clone();
        self.run_task(
            task,
            cx,
            move || {
                let image = doc.image.load()?;
                let grid = grid(&from.marks, image.width, image.height);
                build_from_scan(&image, &from.reference, &grid, from.now.icc())
            },
            move |w, result, _| {
                if w.target.asked.as_ref() == Some(&inputs) {
                    w.target.busy = false;
                    w.target.result = Some(result.map(Arc::new).map_err(|e| e.to_string()));
                }
            },
        );
    }

    /// The fit for the marks as they are, when it is done.
    fn target_fit(&self) -> Option<&Arc<Built>> {
        let done = !self.target.busy && !self.moving_mark();
        match &self.target.result {
            // Not the fit of a change that no new fit has started for yet.
            Some(Ok(b)) if done && self.target_inputs() == self.target.asked => Some(b),
            _ => None,
        }
    }

    /// Writes the profile to the profiles folder, makes it the scanner profile, and closes the
    /// tool.
    fn save_target_profile(&mut self, cx: &mut Context<Self>) {
        let Some(built) = self.target_fit().cloned() else {
            return;
        };
        let typed = self
            .target
            .name
            .as_ref()
            .map(|n| n.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let name = if typed.is_empty() {
            t!("target-name-placeholder")
        } else {
            typed
        };
        let dir = config_dir().scanner_profiles();
        let saved = store::save(&dir, &name, |name| built.fit.icc(name))
            .map_err(|e| e.to_string())
            .and_then(|path| self.use_input_profile(&path));
        match saved {
            Ok(name) => {
                self.tell_done(t!("status-target-saved", profile = name));
                self.close_target();
                self.refresh_menus(cx);
                self.view_color_changed(cx);
            }
            Err(e) => self.tell_failed(t!("status-target-save-failed", error = e)),
        }
        cx.notify();
    }

    // ---- drawing -------------------------------------------------------------------------

    /// The outlines of the sampled areas, the marks and the card, over the image at
    /// `(x, y, w, h)` in the viewer.
    pub(super) fn target_overlays(
        &self,
        (x, y, w, h): (f32, f32, f32, f32),
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(i) = self.selected.filter(|_| self.target_on()) else {
            return Vec::new();
        };
        let d = &self.docs[i];
        let p = palette(cx);
        let mut out = vec![self.patch_outlines(d, (x, y, w, h), p.warn)];
        for (n, label) in MARKS.iter().enumerate() {
            let (vx, vy) = d.view_at(self.target.marks[n]);
            let on = self.target.sel == Some(n);
            let color = if on { p.accent } else { p.warn };
            let left = label_at_left(x + vx * w, self.viewer_bounds.get().size.width.into());
            out.push(
                tid(
                    format_args!("target-mark-{}", label.to_lowercase()),
                    div()
                        .absolute()
                        .left(px(x + vx * w - MARK / 2.0))
                        .top(px(y + vy * h - MARK / 2.0))
                        .size(px(MARK))
                        .rounded_full()
                        .border_2()
                        .border_color(color)
                        .cursor_move()
                        .child(
                            div()
                                .absolute()
                                .map(|l| match left {
                                    true => l.right(px(MARK - 2.0)),
                                    false => l.left(px(MARK - 2.0)),
                                })
                                .top(px(-MARK))
                                .px_1()
                                .whitespace_nowrap()
                                .rounded(px(3.))
                                .bg(gpui_kit::black().opacity(0.7))
                                .text_role(TextRole::Caption, cx)
                                .text_color(gpui_kit::white())
                                .child(*label),
                        ),
                )
                .into_any_element(),
            );
        }
        out.push(self.target_card(cx));
        out
    }

    /// One outline for each sampled area. Painted as one element: 288 elements would cost too
    /// much of the frame while a mark moves.
    fn patch_outlines(
        &self,
        d: &Doc,
        (x, y, w, h): (f32, f32, f32, f32),
        color: Hsla,
    ) -> AnyElement {
        // Film to view is a turn, a cut and a scale: three points say what it does.
        let (o, u, v) = (
            d.view_at((0.0, 0.0)),
            d.view_at((1.0, 0.0)),
            d.view_at((0.0, 1.0)),
        );
        let place = move |fx: f32, fy: f32| {
            (
                x + (o.0 + fx * (u.0 - o.0) + fy * (v.0 - o.0)) * w,
                y + (o.1 + fx * (u.1 - o.1) + fy * (v.1 - o.1)) * h,
            )
        };
        // The boxes are square to the scan's pixels, so they are made in its pixels.
        let size_px = d.doc().scan_size();
        let (iw, ih) = (size_px.width.max(1), size_px.height.max(1));
        let boxes = grid(&self.target.marks, iw, ih).boxes();
        let (iw, ih) = (iw as f32, ih as f32);
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                for [l, t, r, b] in &boxes {
                    let (p, q) = (place(l / iw, t / ih), place(r / iw, b / ih));
                    let (left, top) = (p.0.min(q.0), p.1.min(q.1));
                    let area = Bounds::new(
                        bounds.origin + point(px(left), px(top)),
                        size(px((p.0 - q.0).abs()), px((p.1 - q.1).abs())),
                    );
                    // Dark next to light, so that one of the two shows on each patch color.
                    window.paint_quad(outline(area, color, BorderStyle::Solid));
                    let dark = gpui_kit::black().opacity(0.6);
                    window.paint_quad(outline(area.dilate(px(1.)), dark, BorderStyle::Solid));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    /// A line for the UI test harness's `state`.
    pub(super) fn target_state(&self) -> String {
        let fit = match &self.target.result {
            None => "none".into(),
            Some(Err(e)) => format!("failed {e}"),
            Some(Ok(b)) => format!(
                "{:?} patches={} new={:.2} now={:.2} worst={} clipped={}",
                verdict(b),
                b.patches,
                b.report.held_out.de2000.mean,
                b.now.de2000.mean,
                b.worst.0,
                b.clipped.len()
            ),
        };
        format!(
            "target: on={} file={:?} busy={} sel={:?} fit={fit}\n",
            self.target_on(),
            self.target.reference.as_ref().map(|(_, f)| f),
            self.target.busy,
            self.target.sel.map(|n| MARKS[n]),
        )
    }
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI's `test` attribute would stand in for the usual one.
    use super::{START, Verdict, build_from_scan, grid, verdict};
    use flexdrum_imaging::icc::InputProfile;
    use flexdrum_imaging::it8::{SYNTHETIC_SCANNER, synthetic};

    /// The marks on the right patches beat the profile in use; the marks where they start do not
    /// pass for a good fit; the profile just made is not better than itself.
    #[test]
    fn the_verdict_tells_a_good_fit_from_marks_in_the_wrong_place() {
        let (reference, img, g) = synthetic(&SYNTHETIC_SCANNER, 0.002, 7);
        let part = |(x, y): (f32, f32)| (x / img.width as f32, y / img.height as f32);
        let right = [g.a1, g.a22, g.l1, g.l22, g.gs0, g.gs23].map(part);
        let run = |marks, now: &[u8]| {
            build_from_scan(&img, &reference, &grid(marks, img.width, img.height), now).unwrap()
        };
        let stand_in = InputProfile::approximate();
        let good = run(&right, stand_in.icc());
        assert_eq!(verdict(&good), Verdict::Better);
        assert_eq!(verdict(&run(&START, stand_in.icc())), Verdict::Bad);
        let mine = good.fit.icc("Mine").unwrap();
        assert_eq!(verdict(&run(&right, &mine)), Verdict::Worse);
    }
}
