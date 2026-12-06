//! The Print and Flat engines' extras: the white balance picker (a click in the viewer makes the
//! area under it neutral), and the Negative section of the adjustments panel (roll fit, crosstalk
//! correction, where the film base came from). The math is `flexdrum_imaging::negative`,
//! `rebate` and `roll`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use flexdrum_imaging::density::PixelRect;
use flexdrum_imaging::detect;
use flexdrum_imaging::develop::{self, Adjustments, FitHints};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::negative::{MAX_CROSSTALK, NegOutput};
use flexdrum_imaging::rebate::{self, FilmSample};
use flexdrum_imaging::roll::{self, RollFrame};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::testid::tid;
use super::{Workspace, slider};
use crate::doc::{Kind, Step};
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::ToggleOn;
use crate::widgets::{ButtonKind, ButtonSize, Fill, button, checkbox};

/// Side of the area the white balance picker averages, as a share of the image's shorter side.
const PICK_SIDE: f32 = 0.01;

pub(super) struct NegUi {
    pub crosstalk: Entity<SliderState>,
    /// The next click in the viewer picks white balance.
    pub picking: bool,
    /// What rebate sampling found per document (by id and view), so refits stay quick.
    samples: RefCell<HashMap<u64, (usize, Arc<FilmSample>)>>,
}

impl NegUi {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Workspace>,
        subs: &mut Vec<Subscription>,
    ) -> Self {
        let crosstalk = slider(0.0, MAX_CROSSTALK * 100.0, 5.0, 100.0, cx);
        subs.push(cx.subscribe_in(
            &crosstalk,
            window,
            |this: &mut Workspace, _, ev: &SliderEvent, _, cx| match ev {
                SliderEvent::Change(_) => this.apply_crosstalk(Step::Continue, cx),
                SliderEvent::Release(_) => {
                    if let Some(i) = this.selected {
                        this.docs[i].end_step();
                    }
                }
            },
        ));
        NegUi {
            crosstalk,
            picking: false,
            samples: RefCell::default(),
        }
    }
}

impl Workspace {
    /// The film size and holder picture size of document `i`, for fits.
    fn film_size(&self, i: usize) -> ((f32, f32), Option<(f32, f32)>) {
        let d = &self.docs[i];
        let nominal = match d.kind() {
            Kind::Preview { frame, .. } => detect::nominal_from_name(frame.name),
            Kind::Scan { .. } => None,
        };
        (d.size_cm(), nominal)
    }

    /// Frames and rebate found on document `i`'s view, computed once per view.
    fn film_sample(&self, i: usize) -> Arc<FilmSample> {
        let d = &self.docs[i];
        let view = d.view();
        let key = Arc::as_ptr(view) as usize;
        if let Some((k, s)) = self.neg_ui.samples.borrow().get(&d.id)
            && *k == key
        {
            return s.clone();
        }
        let (cm, nominal) = self.film_size(i);
        let s = Arc::new(rebate::sample(view, cm, nominal));
        let mut cache = self.neg_ui.samples.borrow_mut();
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(d.id, (key, s.clone()));
        s
    }

    /// `s` fitted to document `i` with `engine`: for the Print and Flat engines the film base
    /// comes from the rebate and the ranges from the pictures when frame detection finds them.
    pub(super) fn fit_doc(&self, engine: EngineKind, s: ImageSetting, i: usize) -> ImageSetting {
        let sample = (engine != EngineKind::Classic).then(|| self.film_sample(i));
        let hints = FitHints {
            sample: sample.as_deref(),
            ..FitHints::default()
        };
        develop::fit_with(s.clone(), engine, self.docs[i].view(), true, hints).unwrap_or(s)
    }

    /// Balances the Print or Flat engine so a film-space area of document `i` comes out
    /// neutral, as one undo step. `what` names the area in the status line.
    pub(super) fn neutralize(
        &mut self,
        i: usize,
        rect: (f32, f32, f32, f32),
        what: &str,
        cx: &mut Context<Self>,
    ) {
        let s = self.dens.stats(&self.docs[i], rect);
        let mut setting = self.docs[i].setting();
        let Some(balance) = develop::neutral_balance(&setting, s.channels.map(|c| c.mean_linear))
        else {
            return;
        };
        let Adjustments::Negative {
            exposure,
            print_contrast,
            ..
        } = develop::adjustments(&setting)
        else {
            return;
        };
        // The balance sliders reach 0.3 either way.
        let clamped = balance.map(|b| b.clamp(-0.3, 0.3));
        develop::set_adjustments(
            &mut setting,
            &Adjustments::Negative {
                exposure,
                balance: clamped,
                print_contrast,
            },
        );
        self.docs[i].set_setting(setting, Step::New);
        self.status = if clamped == balance {
            format!("Balanced on {what}.")
        } else {
            format!("Balanced on {what} as far as the balance sliders reach.")
        };
        self.pending_slider_sync = true;
        self.ensure_render(i, cx);
        cx.notify();
    }

    pub(super) fn toggle_wb_pick(&mut self, cx: &mut Context<Self>) {
        self.neg_ui.picking = !self.neg_ui.picking;
        if self.neg_ui.picking {
            self.dens.on = false;
            self.status = "Click a neutral gray or white in the picture.".into();
        }
        cx.notify();
    }

    /// The picker's click at a view point (0..1 of the shown image): makes the area around it
    /// neutral and puts the picker away.
    pub(super) fn wb_pick_at(&mut self, view: (f32, f32), cx: &mut Context<Self>) {
        self.neg_ui.picking = false;
        let (Some(i), Some((x, y))) = (self.selected, self.film_point(view)) else {
            return cx.notify();
        };
        let img = &self.docs[i].doc().image;
        let side = PICK_SIDE * img.width.min(img.height) as f32;
        let (w, h) = (side / img.width as f32, side / img.height as f32);
        let rect = (x - w / 2.0, y - h / 2.0, w, h);
        // A pixel at least, inside the image.
        let r = PixelRect::from_fractions(rect, img.width, img.height);
        let rect = (
            r.x0 as f32 / img.width as f32,
            r.y0 as f32 / img.height as f32,
            (r.x1 - r.x0) as f32 / img.width as f32,
            (r.y1 - r.y0) as f32 / img.height as f32,
        );
        self.neutralize(i, rect, "the picked area", cx);
    }

    /// Puts the Crosstalk slider's value into the setting.
    pub(super) fn apply_crosstalk(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.syncing_sliders {
            return;
        }
        let Some(i) = self.selected else { return };
        let v = self.neg_ui.crosstalk.read(cx).value().start() / 100.0;
        let mut s = self.docs[i].setting();
        if develop::crosstalk(&s).is_none_or(|c| (c - v).abs() < 1e-4) {
            return;
        }
        develop::set_crosstalk(&mut s, v);
        self.docs[i].set_setting(s, step);
        self.ensure_render(i, cx);
        cx.notify();
    }

    pub(super) fn sync_negative(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self
            .selected
            .and_then(|i| develop::crosstalk(&self.docs[i].setting()))
        else {
            return;
        };
        self.neg_ui
            .crosstalk
            .update(cx, |st, cx| st.set_value(c * 100.0, window, cx));
    }

    /// Roll fit: over the crops of the selected preview, or over the marked scans. Every frame
    /// gets the same film base and ranges and keeps its own adjustments; one undo step each.
    fn fit_roll(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.selected else { return };
        let Some(p) = develop::negative_params(&self.docs[sel].setting()) else {
            return;
        };
        let (output, clip) = match p.output {
            NegOutput::Flat => (NegOutput::Flat, 0.1),
            out => (out, 0.5),
        };
        let crops = self.docs[sel].crops().to_vec();
        let (members, fit) = if self.docs[sel].is_preview() {
            if crops.is_empty() {
                self.status = "Add crops for the frames first: the roll fit covers them.".into();
                return cx.notify();
            }
            let view: Arc<Image> = self.docs[sel].view().clone();
            let size = self.docs[sel].size_cm();
            let frames: Vec<RollFrame> = crops
                .iter()
                .map(|c| RollFrame {
                    image: &view,
                    size_cm: Some(size),
                    rect: Some((c.x, c.y, c.w, c.h)),
                })
                .collect();
            (vec![sel], roll::fit(&frames, output, clip))
        } else {
            let members: Vec<usize> = (0..self.docs.len())
                .filter(|&i| {
                    (i == sel || self.marked.contains(&self.docs[i].id))
                        && !self.docs[i].is_preview()
                        && develop::negative_params(&self.docs[i].setting()).is_some()
                })
                .collect();
            if members.len() < 2 {
                self.status =
                    "Mark two or more scans in the filmstrip (Print or Flat) to fit them as a roll."
                        .into();
                return cx.notify();
            }
            let views: Vec<(Arc<Image>, (f32, f32))> = members
                .iter()
                .map(|&i| (self.docs[i].view().clone(), self.docs[i].size_cm()))
                .collect();
            let frames: Vec<RollFrame> = views
                .iter()
                .map(|(v, cm)| RollFrame {
                    image: v,
                    size_cm: Some(*cm),
                    rect: None,
                })
                .collect();
            let fit = roll::fit(&frames, output, clip);
            (members, fit)
        };
        // A cataloged roll's frames share its id; otherwise the fit gets one of its own.
        let id = self.roll_fit_id(&members, self.docs[sel].is_preview());
        let n = if self.docs[sel].is_preview() {
            crops.len()
        } else {
            members.len()
        } as u32;
        for &i in &members {
            let mut s = self.docs[i].setting();
            if develop::join_roll(&mut s, &id, n, &fit) {
                self.docs[i].set_setting(s, Step::New);
                self.ensure_render(i, cx);
            }
        }
        self.status = format!(
            "Roll {id}: {n} frames share one fit (film base {}).",
            if fit.rebate_base {
                "from the rebate"
            } else {
                "estimated"
            }
        );
        cx.notify();
    }

    /// Opts the selected frame in or out of its roll's fit.
    fn follow_roll(&mut self, follow: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let mut s = self.docs[i].setting();
        let (cm, nominal) = self.film_size(i);
        let hints = FitHints {
            size_cm: Some(cm),
            nominal_cm: nominal,
            sample: None,
        };
        let Some(own) = develop::fit_own(&s, self.docs[i].view(), hints) else {
            return;
        };
        develop::follow_roll(&mut s, follow, &own);
        self.docs[i].set_setting(s, Step::New);
        self.ensure_render(i, cx);
        cx.notify();
    }

    /// The white balance picker button, for the Adjust section's balance rows.
    pub(super) fn wb_pick_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        tid(
            "wb-pick",
            button("wb-pick", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::Pipette))
                .label("Pick neutral")
                .tooltip("Click a gray or white in the picture to balance on it")
                .toggle_on(self.neg_ui.picking, IconName::Pipette, cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_wb_pick(cx))),
        )
    }

    /// Collapsed by default: roll fit, crosstalk and the film base's source, for the Print and
    /// Flat engines.
    pub(super) fn negative_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        let Some(params) = develop::negative_params(&setting) else {
            return panel;
        };
        let p = palette(cx);
        let (head, open) = self.header("Negative", IconName::Layers, None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let note = |t: String| {
            div()
                .text_role_with(TextRole::Caption, &p)
                .text_color(p.muted)
                .pt_1()
                .child(t)
        };
        if !develop::is_gray(&setting) {
            panel = panel.child(self.slider_row(
                "crosstalk",
                "Crosstalk",
                format!("{:.0}%", self.neg_ui.crosstalk.read(cx).value().start()),
                &self.neg_ui.crosstalk,
                flexdrum_imaging::negative::DEFAULT_CROSSTALK * 100.0,
                Fill::Left,
                cx,
            ));
        }
        panel = panel.child(note(format!(
            "Film base {}.",
            if params.rebate_base {
                "sampled from the rebate"
            } else {
                "estimated from the clearest film"
            }
        )));
        let preview = self.docs[i].is_preview();
        let mut row = div().h_flex().gap_1().pt_1().child(tid(
            "roll-fit",
            button("roll-fit", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::Film))
                .label("Fit roll")
                .tooltip(if preview {
                    "One fit over all crops, shared by every frame scanned from them"
                } else {
                    "One fit over the marked scans, so the frames of a roll match"
                })
                .on_click(cx.listener(|this, _, _, cx| this.fit_roll(cx))),
        ));
        if let Some(r) = &params.roll {
            let follow = r.follow;
            row = row.child(tid(
                "roll-follow",
                checkbox("roll-follow")
                    .label("Use roll fit")
                    .checked(follow)
                    .disabled(preview)
                    .on_click(
                        cx.listener(move |this, _: &bool, _, cx| this.follow_roll(!follow, cx)),
                    ),
            ));
        }
        panel = panel.child(row);
        panel.child(note(match &params.roll {
            Some(r) if r.follow => format!("Roll {}: {} frames share this fit.", r.id, r.frames),
            Some(r) => format!("Roll {}: this frame uses its own fit.", r.id),
            None => "Not on a roll: fitted on this image alone.".into(),
        }))
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn negative_state(&self) -> String {
        let p = self
            .selected
            .and_then(|i| develop::negative_params(&self.docs[i].setting()));
        let Some(p) = p else {
            return format!("negative: none picking={}\n", self.neg_ui.picking);
        };
        format!(
            "negative: crosstalk={:.2} base={} roll={} picking={} balance={:+.3?}\n",
            p.crosstalk,
            if p.rebate_base { "rebate" } else { "estimate" },
            p.roll.as_ref().map_or("none".into(), |r| format!(
                "{}x{}{}",
                r.id,
                r.frames,
                if r.follow { "" } else { " own" }
            )),
            self.neg_ui.picking,
            p.balance,
        )
    }
}
