//! Adjustments of the selected document: sliders, film and engine, orientation, undo and
//! copied settings.

use flexdrum_imaging::develop::{self, Adjustments, EngineKind, Film, GrayMix, Sharpening};
use flexdrum_imaging::knobs::{KNOBS, Knob, KnobId, Section, knob};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow;
use gpui_kit::*;

use super::Workspace;
use super::tools::reset_value;
use crate::batch::Orient;
use crate::doc::{self, Kind, Step};
use crate::t;

/// The engines that negatives and positives start with. None (Automatic): Print for negatives,
/// FlexColor for slides.
pub(super) fn default_engines(photo: Option<EngineKind>) -> [EngineKind; 2] {
    photo.map_or([EngineKind::Print, EngineKind::Classic], |e| [e; 2])
}

impl Workspace {
    // ---- adjustments ---------------------------------------------------------------------

    /// Edits the selected document's setting as `step` and renders it (see [`OpenDoc::edit`]).
    /// Nothing happens while the sliders are being synced to a document. True when the
    /// setting changed.
    ///
    /// [`OpenDoc::edit`]: crate::doc::OpenDoc::edit
    pub(super) fn edit_selected(
        &mut self,
        step: Step,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ImageSetting) -> bool,
    ) -> bool {
        if self.syncing_sliders {
            return false;
        }
        let Some(i) = self.selected else { return false };
        let changed = self.edit_doc(i, step, cx, f);
        if changed {
            cx.notify();
        }
        changed
    }

    /// [`Self::edit_selected`] for each of `docs`, each edit an undo step of that document's.
    /// True when any setting changed.
    pub(super) fn edit_docs(
        &mut self,
        docs: &[usize],
        step: Step,
        cx: &mut Context<Self>,
        mut f: impl FnMut(&mut ImageSetting) -> bool,
    ) -> bool {
        let mut changed = false;
        for &i in docs {
            changed |= self.edit_doc(i, step, cx, &mut f);
        }
        if changed {
            cx.notify();
        }
        changed
    }

    fn edit_doc(
        &mut self,
        i: usize,
        step: Step,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut ImageSetting) -> bool,
    ) -> bool {
        let changed = self.docs[i].edit(step, f);
        if changed {
            self.ensure_render(i, cx);
        }
        changed
    }

    /// Puts the selected document's values on the sliders of its engine's knobs.
    pub(super) fn sync_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let setting = self.docs[i].setting();
        self.syncing_sliders = true;
        for k in KNOBS {
            if let Some(v) = k.get(&setting) {
                self.sliders[&k.id].update(cx, |st, cx| st.set_value(v, window, cx));
            }
        }
        self.syncing_sliders = false;
    }

    /// Puts a knob's slider value into the selected document's setting.
    pub(super) fn apply_knob(&mut self, id: KnobId, step: Step, cx: &mut Context<Self>) {
        if matches!(
            id,
            KnobId::AutoShadow | KnobId::AutoHighlight | KnobId::FadeRestore
        ) {
            return self.apply_auto_knob(id, step, cx);
        }
        if id == KnobId::MatchAmount {
            return self.apply_match_amount(step, cx);
        }
        let v = self.sliders[&id].read(cx).value().start();
        if id == KnobId::DarkDetail
            && let Some(i) = self.selected
            && develop::needs_shadow_noise(&self.docs[i].setting())
            && self.lacks_full_view(&[i], cx)
        {
            return;
        }
        // A slide saved before Dark detail existed has no measured noise yet.
        let measured = (id == KnobId::DarkDetail)
            .then(|| self.with_shadow_noise())
            .flatten();
        let changed = self.edit_selected(step, cx, |s| {
            if let Some(m) = measured {
                *s = m;
            }
            knob(id).set(s, v)
        });
        // Temperature and tint are another view of the Red, Green and Blue balance: moving one
        // moves the others' sliders. A level of all channels moves those of each, and one end
        // can move the other out of its way.
        if changed
            && (matches!(
                id,
                KnobId::Temperature | KnobId::Tint | KnobId::Red | KnobId::Green | KnobId::Blue
            ) || matches!(knob(id).section, Section::Levels | Section::OutputLevels))
        {
            self.pending_slider_sync = true;
        }
    }

    /// Where a reset of `k` puts it on the selected picture.
    pub(super) fn reset_of(&self, k: &Knob) -> f32 {
        self.selected.map_or(k.neutral, |i| {
            let d = &self.docs[i];
            reset_value(k, &d.setting(), d.start())
        })
    }

    /// Sets one knob back to its value on a new picture.
    pub(super) fn reset_knob(&mut self, id: KnobId, window: &mut Window, cx: &mut Context<Self>) {
        let neutral = self.reset_of(knob(id));
        self.sliders[&id].update(cx, |st, cx| st.set_value(neutral, window, cx));
        self.apply_knob(id, Step::New, cx);
    }

    /// Moves a knob by whole steps of its slider, as a key or a dial does: the picture changes as
    /// when the slider is dragged. A run of steps on one knob is one undo step, until a pause.
    pub(super) fn step_knob(
        &mut self,
        id: KnobId,
        steps: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.selected else { return };
        if self.stepping != Some(id) {
            self.end_nudge(cx);
        }
        let k = knob(id);
        let Some(v) = k.get(&self.docs[i].setting()) else {
            return;
        };
        let to = k.stepped(v, steps);
        if to == v {
            return;
        }
        self.sliders[&id].update(cx, |st, cx| st.set_value(to, window, cx));
        self.apply_knob(id, Step::Continue, cx);
        // First the end of a run on another picture, which clears `stepping`.
        self.end_nudge_after_pause(self.docs[i].id, cx);
        self.stepping = Some(id);
    }

    /// A press on a knob's slider, `clicks` long. A double-click resets the knob, as one undo step:
    /// its first click can move the thumb, and that move is taken back.
    pub(super) fn press_knob(
        &mut self,
        id: KnobId,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected.is_none() {
            return;
        }
        if clicks < 2 {
            // A drag is an undo step of its own, also right after a step of a dial.
            self.end_nudge(cx);
            return self.note_press();
        }
        self.take_back_press(cx);
        self.reset_knob(id, window, cx);
        cx.notify();
    }

    /// Remembers where the history was at the first press on a slider or the color pad.
    pub(super) fn note_press(&mut self) {
        if let Some(i) = self.selected {
            self.slider_press = Some((self.docs[i].id, self.docs[i].history_len().0));
        }
    }

    /// Takes back what the first click of a double-click changed, when it changed something.
    pub(super) fn take_back_press(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let now = (self.docs[i].id, self.docs[i].history_len().0);
        if self.slider_press == Some((now.0, now.1.wrapping_sub(1))) && self.docs[i].undo() {
            self.pending_slider_sync = true;
            self.ensure_render(i, cx);
        }
    }

    /// Picks a film type by hand: this also ends film type Auto.
    pub(super) fn set_film(&mut self, f: Film, cx: &mut Context<Self>) {
        if self.film != f && self.selection_lacks_full_view(cx) {
            return;
        }
        let was_auto = self.film_auto;
        self.film_auto = false;
        self.film_guess = None;
        if self.switch_film(f) {
            self.refit(cx);
        } else if was_auto {
            cx.notify();
        }
    }

    /// Makes `f` the film type, with the engine it last had; false when it already was.
    fn switch_film(&mut self, f: Film) -> bool {
        if self.film == f {
            return false;
        }
        self.remember_engine();
        self.film = f;
        self.take_default_engine();
        true
    }

    /// The engine that the film's kind (positive or negative) had last, or starts with.
    fn take_default_engine(&mut self) {
        self.engine = if self.film.is_positive() {
            self.positive_engine
        } else {
            self.negative_engine
        };
    }

    /// Settings > Scan > Default photo engine: for new previews and scans, from now on. A picture
    /// that is open keeps its own.
    pub(super) fn set_photo_engine(&mut self, e: Option<EngineKind>, cx: &mut Context<Self>) {
        self.settings.photo_engine = e;
        self.default_engine_changed = true;
        if self.selected.is_none() {
            self.follow_default_engine();
        }
        self.refresh_menus(cx);
        self.save_settings(cx);
    }

    /// A new preview starts: see [`Workspace::default_engine_changed`].
    pub(super) fn follow_default_engine(&mut self) {
        if std::mem::take(&mut self.default_engine_changed) {
            [self.negative_engine, self.positive_engine] =
                default_engines(self.settings.photo_engine);
            self.take_default_engine();
        }
    }

    /// Film type Auto: guesses the film of `image` (a preview) and takes it, unless the guess
    /// was not sure. Does not refit anything.
    pub(super) fn guess_film(&mut self, image: &flexdrum_imaging::image::Image) {
        let g = flexdrum_imaging::film_guess::guess(image, self.film);
        self.take_guess(g);
    }

    fn take_guess(&mut self, g: flexdrum_imaging::film_guess::FilmGuess) {
        if g.sure {
            self.switch_film(g.film);
        }
        self.film_guess = Some(g);
    }

    /// Turns film type Auto on or off. On, the selected preview's film is guessed now, later
    /// previews' as they land; off keeps the film type it last picked.
    pub(super) fn set_film_auto(&mut self, on: bool, cx: &mut Context<Self>) {
        self.film_auto = on;
        self.film_guess = None;
        if !on {
            self.refresh_menus(cx);
            cx.notify();
            return;
        }
        let before = self.film;
        if let Some(i) = self.selected.filter(|&i| self.docs[i].is_preview()) {
            let g = flexdrum_imaging::film_guess::guess(self.docs[i].pixels(), self.film);
            self.take_guess(g);
        }
        if self.film != before {
            self.refit(cx);
        } else {
            cx.notify();
        }
    }

    /// How the modern engines make gray for the selected document.
    /// Flips one of the sharpening toggles on the selected document, as one undo step.
    pub(super) fn set_sharpening(&mut self, f: fn(&mut Sharpening), cx: &mut Context<Self>) {
        self.edit_selected(Step::New, cx, |s| {
            let Adjustments::Classic {
                saturation,
                contrast,
                brightness,
                mut sharpen,
            } = develop::adjustments(s)
            else {
                return false;
            };
            f(&mut sharpen);
            develop::set_adjustments(
                s,
                &Adjustments::Classic {
                    saturation,
                    contrast,
                    brightness,
                    sharpen,
                },
            );
            true
        });
    }

    pub(super) fn set_gray_mix(&mut self, mix: GrayMix, cx: &mut Context<Self>) {
        self.edit_selected(Step::New, cx, |s| {
            if develop::gray_mix(s) == mix {
                return false;
            }
            develop::set_gray_mix(s, mix);
            true
        });
    }

    pub(super) fn set_engine(&mut self, e: EngineKind, cx: &mut Context<Self>) {
        let same = self.engine == e;
        if !same && self.selection_lacks_full_view(cx) {
            return;
        }
        // The last choice counts, also when it is what the picture has.
        self.default_engine_changed = false;
        self.engine = e;
        self.remember_engine();
        if same {
            return;
        }
        self.refit(cx);
    }

    /// Keeps the engine as the one the film's kind (positive or negative) returns to.
    pub(super) fn remember_engine(&mut self) {
        if self.film.is_positive() {
            self.positive_engine = self.engine;
        } else {
            self.negative_engine = self.engine;
        }
    }

    /// Film type or engine changed: rebuild the setting from defaults and fit it to the image.
    pub(super) fn refit(&mut self, cx: &mut Context<Self>) {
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
        if self.keep_roll(i, &old, &mut s) {
            self.status = t!("status-roll-other-output");
        }
        // Keep the panel in step with what was applied.
        self.engine = develop::engine(&s);
        self.edit_selected(Step::New, cx, |cur| {
            *cur = s;
            true
        });
        self.pending_slider_sync = true;
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Rotates (quarter turns, clockwise) or flips: the selected crop's scan, else the document
    /// (a scan in FlexColor's keys, a preview on screen only, its crops staying on the film).
    pub(super) fn orient(&mut self, turns: i64, mirror: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if let Some(ci) = self.crop_sel.filter(|_| self.docs[i].is_preview())
            && self.docs[i].rotate_crop(ci, turns, mirror)
        {
            let o = self.docs[i].crops()[ci].orient;
            let label = crate::labels::orient(o);
            let crop = ci + 1;
            let how = if label.is_empty() {
                "upright"
            } else if o.turns.is_multiple_of(4) {
                "flipped"
            } else {
                "turned"
            };
            self.status = t!("adjust-crop-orient", crop = crop, how = how, orient = label);
            cx.notify();
            return;
        }
        self.orient_doc(turns, mirror, cx);
    }

    /// Rotates or flips the selected document itself, whatever crop is selected: a scan in
    /// FlexColor's keys, a preview on screen only.
    pub(super) fn orient_doc(&mut self, turns: i64, mirror: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.turn_doc(i, turns, mirror, cx);
    }

    /// Rotates or flips document `i`, shown or not.
    pub(super) fn turn_doc(&mut self, i: usize, turns: i64, mirror: bool, cx: &mut Context<Self>) {
        self.docs[i].rotate(turns, mirror);
        if self.selected == Some(i) {
            return self.view_turned(i, cx);
        }
        self.docs[i].before = None;
        self.ensure_render(i, cx);
        cx.notify();
    }

    /// Draws document `i`, the selected one, again after it turned on screen.
    pub(super) fn view_turned(&mut self, i: usize, cx: &mut Context<Self>) {
        self.gesture = None;
        self.view_zoom = 1.0;
        self.end_crop_zoom(cx);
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
    pub(super) fn orient_all(&mut self, turns: i64, cx: &mut Context<Self>) {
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
            (0, _) => t!("adjust-turn-none"),
            (1, n) => {
                let way = if turns < 0 { "left" } else { "right" };
                t!("adjust-turned", count = n, way = way)
            }
            (d, n) => {
                let way = if turns < 0 { "left" } else { "right" };
                t!("adjust-turned-previews", count = n, previews = d, way = way)
            }
        };
        cx.notify();
    }

    /// How a new preview of `frame` is shown: as the newest earlier preview of it was, else
    /// upright, with a strip as Settings has it. The display turn, and a strip's view turns.
    pub(super) fn preview_display(&self, frame: &flextight::frames::Frame) -> (Orient, u8) {
        self.docs
            .iter()
            .find_map(|d| match d.kind() {
                Kind::Preview {
                    frame: f, display, ..
                } if f.id == frame.id => Some((*display, d.view_turns())),
                _ => None,
            })
            .unwrap_or_else(|| {
                let across = self.settings.strip_across && doc::is_strip(frame);
                (Orient::IDENTITY, doc::strip_turns(Orient::IDENTITY, across))
            })
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        // A match strength that is undone at once does not go to the rest of the roll.
        self.neg_ui.roll_amount = None;
        self.end_nudge(cx);
        if !self.docs[i].undo() {
            self.status = t!("adjust-nothing-undo");
            cx.notify();
            return;
        }
        self.after_restore(i, cx);
        self.status = t!("adjust-undone");
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.end_nudge(cx);
        if !self.docs[i].redo() {
            self.status = t!("adjust-nothing-redo");
            cx.notify();
            return;
        }
        self.after_restore(i, cx);
        self.status = t!("adjust-redone");
    }

    pub(super) fn after_restore(&mut self, i: usize, cx: &mut Context<Self>) {
        // Undo and Redo can add or take away crops: the picked indices may name other crops.
        self.crop_pick.clear();
        // The orientation may have changed: before/after renders again when shown.
        self.docs[i].before = None;
        if self.compare.is_some() {
            self.ensure_before(i, cx);
        }
        self.clamp_pan();
        let s = self.docs[i].setting();
        self.engine = develop::engine(&s);
        self.film = develop::film(&s);
        self.crop_sel = if self.docs[i].cropping() {
            self.docs[i].scan_crop().map(|_| 0)
        } else {
            (self.crop_sel).filter(|&c| c < self.docs[i].crops().len())
        };
        self.pending_slider_sync = true;
        self.ensure_render(i, cx);
        cx.notify();
    }

    /// The documents that a setup or a reset applies to: the marked ones, else the selected one.
    pub(super) fn apply_targets(&self) -> Vec<usize> {
        let marked: Vec<usize> = (0..self.docs.len())
            .filter(|&i| self.marked.contains(&self.docs[i].id))
            .collect();
        if marked.is_empty() {
            self.selected.into_iter().collect()
        } else {
            marked
        }
    }

    /// Settings of whole documents changed (a setup, a reset): the panel follows the selected
    /// document's.
    pub(super) fn looks_applied(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            let s = self.docs[i].setting();
            self.engine = develop::engine(&s);
            self.film = develop::film(&s);
            if self.compare.is_some() {
                self.ensure_before(i, cx);
            }
        }
        self.pending_slider_sync = true;
        self.refresh_menus(cx);
        cx.notify();
    }

    pub(super) fn copy_settings(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.clipboard = Some((self.docs[i].name.clone(), self.docs[i].clip()));
        let name = self.docs[i].name.clone();
        self.status = t!("adjust-copied", name = name);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Pastes copied adjustments onto every marked document (each keeps its orientation).
    pub(super) fn paste_settings(&mut self, cx: &mut Context<Self>) {
        let Some((_, clip)) = self.clipboard.clone() else {
            return;
        };
        self.apply_to_marked(clip.setting, cx);
    }

    /// Gives the other marked documents the selected one's adjustments.
    pub(super) fn sync_marked(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let s = self.docs[i].setting();
        self.apply_to_marked(s, cx);
    }

    pub(super) fn apply_to_marked(&mut self, s: ImageSetting, cx: &mut Context<Self>) {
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
        self.status = t!("adjust-applied", count = n);
        cx.notify();
    }
}
