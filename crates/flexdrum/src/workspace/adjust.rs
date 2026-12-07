//! Adjustments of the selected document: sliders, film and engine, orientation, undo and
//! copied settings.

use flexdrum_imaging::develop::{self, Adjustments, EngineKind, Film, GrayMix, Sharpening};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow;
use gpui_kit::component::slider::SliderState;
use gpui_kit::*;

use super::Workspace;
use crate::batch::Orient;
use crate::doc::{Kind, Step};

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

    pub(super) fn sync_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn apply_sliders(
        &mut self,
        step: Step,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let v = |e: &Entity<SliderState>| e.read(cx).value().start();
        let sl = &self.sliders;
        let int = |e: &Entity<SliderState>| v(e).round() as i64;
        let (saturation, contrast, brightness) =
            (int(&sl.saturation), int(&sl.contrast), int(&sl.brightness));
        let usm = [
            int(&sl.usm_amount),
            int(&sl.usm_radius),
            int(&sl.usm_threshold),
            int(&sl.color_noise),
        ];
        let exposure = v(&sl.exposure);
        let balance = [v(&sl.red), v(&sl.green), v(&sl.blue)];
        let contrast_value = v(&sl.print_contrast);
        self.edit_selected(step, cx, |s| {
            let a = match develop::adjustments(s) {
                Adjustments::Classic { sharpen, .. } => Adjustments::Classic {
                    saturation,
                    contrast,
                    brightness,
                    // The toggles live in the setting; the sliders carry the numbers.
                    sharpen: Sharpening {
                        amount: usm[0],
                        radius: usm[1],
                        threshold: usm[2],
                        color_noise_radius: usm[3],
                        ..sharpen
                    },
                },
                Adjustments::Negative { print_contrast, .. } => Adjustments::Negative {
                    exposure,
                    balance,
                    print_contrast: print_contrast.map(|_| contrast_value),
                },
            };
            develop::set_adjustments(s, &a);
            true
        });
    }

    /// Sets one slider back to its neutral value.
    pub(super) fn reset_slider(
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

    pub(super) fn set_film(&mut self, f: Film, cx: &mut Context<Self>) {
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
        if self.engine == e || (self.film.is_positive() && e != EngineKind::Classic) {
            return;
        }
        self.engine = e;
        self.negative_engine = e;
        self.refit(cx);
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
        // Positives always use the classic engine; keep the panel in step with what was applied.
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
    pub(super) fn orient_doc(&mut self, turns: i64, mirror: bool, cx: &mut Context<Self>) {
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
    pub(super) fn preview_display(&self, frame: i32) -> Orient {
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

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if !self.docs[i].undo() {
            self.status = "Nothing to undo".into();
            cx.notify();
            return;
        }
        self.after_restore(i, cx);
        self.status = "Undone".into();
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if !self.docs[i].redo() {
            self.status = "Nothing to redo".into();
            cx.notify();
            return;
        }
        self.after_restore(i, cx);
        self.status = "Redone".into();
    }

    pub(super) fn after_restore(&mut self, i: usize, cx: &mut Context<Self>) {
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

    pub(super) fn copy_settings(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.clipboard = Some(self.docs[i].setting());
        self.status = format!("Copied the adjustments of {}", self.docs[i].name);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Pastes copied adjustments onto every marked document (each keeps its orientation).
    pub(super) fn paste_settings(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.clipboard.clone() else {
            return;
        };
        self.apply_to_marked(s, cx);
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
        self.status = format!("Adjustments applied to {n} document(s)");
        cx.notify();
    }
}
