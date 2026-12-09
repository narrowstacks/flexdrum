//! The Print and Flat engines' extras: the white balance picker (a click in the viewer makes the
//! area under it neutral), and the Negative section of the adjustments panel (roll fit, crosstalk
//! correction, where the film base came from, match to a reference picture). The math is
//! `flexdrum_imaging::negative`, `rebate`, `roll` and `reference`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use flexdrum_imaging::density::PixelRect;
use flexdrum_imaging::detect;
use flexdrum_imaging::develop::{self, Adjustments, FitHints};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::knobs::{KnobId, knob};
use flexdrum_imaging::negative::NegOutput;
use flexdrum_imaging::rebate::{self, FilmSample};
use flexdrum_imaging::reference::Reference;
use flexdrum_imaging::roll::{self, RollFrame};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::pick::{PickKind, pick_path};
use super::tasks::Task;
use super::testid::tid;
use crate::doc::{Kind, Step};
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::ToggleOn;
use crate::widgets::{ButtonKind, ButtonSize, button, checkbox};

/// Side of the area the white balance picker averages, as a share of the image's shorter side.
const PICK_SIDE: f32 = 0.01;

#[derive(Default)]
pub(super) struct NegUi {
    /// The next click in the viewer picks white balance.
    pub picking: bool,
    /// What rebate sampling found per document (by id and view), so refits stay quick.
    samples: RefCell<HashMap<u64, (usize, Arc<FilmSample>)>>,
    /// "Apply to roll" for the next reference match.
    pub match_roll: bool,
    /// A reference match is running.
    matching: bool,
    /// The last reference match's result, by document id, for the Negative section's note.
    last_match: HashMap<u64, String>,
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
    pub(super) fn film_sample(&self, i: usize) -> Arc<FilmSample> {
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
        let setting = self.docs[i].setting();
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
        // As far as the balance sliders reach.
        let clamped: [f32; 3] = std::array::from_fn(|c| {
            let k = knob([KnobId::Red, KnobId::Green, KnobId::Blue][c]);
            balance[c].clamp(k.min, k.max)
        });
        self.edit_docs(&[i], Step::New, cx, |s| {
            develop::set_adjustments(
                s,
                &Adjustments::Negative {
                    exposure,
                    balance: clamped,
                    print_contrast,
                },
            );
            true
        });
        self.status = if clamped == balance {
            format!("Balanced on {what}.")
        } else {
            format!("Balanced on {what} as far as the balance sliders reach.")
        };
        self.pending_slider_sync = true;
        cx.notify();
    }

    /// Turns faded-dye restoration on or off for the selected slide, refitted as Auto does, as one
    /// undo step.
    pub(super) fn set_fade_restore(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let sample = self.film_sample(i);
        let hints = FitHints {
            sample: Some(&sample),
            ..FitHints::default()
        };
        let Some(s) = develop::restore_fade(
            &self.docs[i].setting(),
            if on { 1.0 } else { 0.0 },
            self.docs[i].view(),
            self.auto_region(i),
            hints,
        ) else {
            return;
        };
        self.edit_selected(Step::New, cx, |cur| {
            *cur = s;
            true
        });
        self.status = if on {
            "Faded dyes restored.".into()
        } else {
            "Faded-dye restoration off.".into()
        };
        self.pending_slider_sync = true;
        cx.notify();
    }

    pub(super) fn toggle_wb_pick(&mut self, cx: &mut Context<Self>) {
        self.neg_ui.picking = !self.neg_ui.picking;
        if self.neg_ui.picking {
            self.dens.on = false;
            self.tone.tool = None;
            self.status = "Click a neutral gray or white in the picture.".into();
        }
        cx.notify();
    }

    /// The selected document and the film-space area a picker's click at a view point (0..1 of
    /// the shown image) averages: a square a hundredth of the image's shorter side, a pixel at
    /// least, inside the image.
    pub(super) fn pick_area(&self, view: (f32, f32)) -> Option<(usize, (f32, f32, f32, f32))> {
        let (i, (x, y)) = (self.selected?, self.film_point(view)?);
        let img = &self.docs[i].doc().image;
        let side = PICK_SIDE * img.width.min(img.height) as f32;
        let (w, h) = (side / img.width as f32, side / img.height as f32);
        let r = PixelRect::from_fractions((x - w / 2.0, y - h / 2.0, w, h), img.width, img.height);
        Some((
            i,
            (
                r.x0 as f32 / img.width as f32,
                r.y0 as f32 / img.height as f32,
                (r.x1 - r.x0) as f32 / img.width as f32,
                (r.y1 - r.y0) as f32 / img.height as f32,
            ),
        ))
    }

    /// The picker's click at a view point (0..1 of the shown image): makes the area around it
    /// neutral (the balance of Print and Flat, the neutral point of the classic engine) and puts
    /// the picker away.
    pub(super) fn wb_pick_at(&mut self, view: (f32, f32), cx: &mut Context<Self>) {
        self.neg_ui.picking = false;
        let Some((i, rect)) = self.pick_area(view) else {
            return cx.notify();
        };
        if develop::engine(&self.docs[i].setting()) == EngineKind::Classic {
            return self.neutral_pick(i, rect, cx);
        }
        self.neutralize(i, rect, "the picked area", cx);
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
        self.edit_docs(&members, Step::New, cx, |s| {
            develop::join_roll(s, &id, n, &fit)
        });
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
        let (cm, nominal) = self.film_size(i);
        let hints = FitHints {
            size_cm: Some(cm),
            nominal_cm: nominal,
            sample: None,
        };
        let Some(own) = develop::fit_own(&self.docs[i].setting(), self.docs[i].view(), hints)
        else {
            return;
        };
        self.edit_selected(Step::New, cx, |s| {
            develop::follow_roll(s, follow, &own);
            true
        });
    }

    /// Asks for a reference picture of the selected frame and matches its develop to it.
    fn pick_reference(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Files,
            "Choose a reference picture of this frame",
            |w, path, cx| w.match_reference(path, cx),
        );
    }

    /// Fits the selected negative's Print or Flat develop to the picture at `path`, in the
    /// background, then applies it as one undo step (to every open frame of its roll with
    /// "Apply to roll").
    pub(super) fn match_reference(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let d = &self.docs[i];
        let (id, setting, view) = (d.id, d.setting(), d.view().clone());
        let Some(before) = develop::negative_params(&setting) else {
            return;
        };
        let name = path.file_name().map_or_else(
            || "the reference".into(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.neg_ui.matching = true;
        let task = Task::new("Matching", name.clone()).status(format!("Matching to {name}..."));
        self.run_task(
            task,
            cx,
            move || {
                let reference = Reference::open(&path)?;
                develop::match_reference(&setting, &view, &reference)
            },
            move |w, result, cx| {
                w.neg_ui.matching = false;
                let m = match result {
                    Ok(m) => m,
                    Err(e) => {
                        w.status = format!("Match to {name} failed: {e}");
                        return;
                    }
                };
                let Some(i) = w.docs.iter().position(|d| d.id == id) else {
                    return;
                };
                let roll = before
                    .roll
                    .as_ref()
                    .filter(|r| r.follow && w.neg_ui.match_roll);
                let members: Vec<usize> = match roll {
                    Some(r) => (0..w.docs.len())
                        .filter(|&j| {
                            j == i
                                || develop::negative_params(&w.docs[j].setting()).is_some_and(|p| {
                                    p.roll.is_some_and(|q| q.follow && q.id == r.id)
                                })
                        })
                        .collect(),
                    None => vec![i],
                };
                w.edit_docs(&members, Step::New, cx, |s| {
                    develop::take_look(s, &before, &m.params, 1.0)
                });
                let whom = if members.len() > 1 {
                    format!(" on {} frames of the roll", members.len())
                } else {
                    String::new()
                };
                let note = format!(
                    "Matched to {name}{whom}: Delta E {:.1} to {:.1} ({}).",
                    m.before.mean,
                    m.after.mean,
                    m.registration.describe()
                );
                w.status = std::iter::once(note.clone())
                    .chain(m.warnings.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut shown = note;
                if let Some(first) = m.warnings.iter().find(|t| !t.contains("taken as sRGB")) {
                    shown = format!("{shown} {first}");
                }
                w.neg_ui.last_match.insert(id, shown);
                w.pending_slider_sync = true;
            },
        );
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
        panel = panel.children(self.knob_row(KnobId::Crosstalk, &setting, cx));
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
        panel = panel.child(row).child(note(match &params.roll {
            Some(r) if r.follow => {
                format!("Roll {}: {} frames share this fit.", r.id, r.frames)
            }
            Some(r) => format!("Roll {}: this frame uses its own fit.", r.id),
            None => "Not on a roll: fitted on this image alone.".into(),
        }));
        let roll_look = params.roll.as_ref().is_some_and(|r| r.follow);
        let mut row = div().h_flex().gap_1().pt_1().child(tid(
            "ref-match",
            button("ref-match", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::Image))
                .label(if self.neg_ui.matching {
                    "Matching..."
                } else {
                    "Match reference..."
                })
                .disabled(self.neg_ui.matching)
                .tooltip(
                    "Fit exposure, balance, contrast and crosstalk to a lab scan or photo of \
                     this frame",
                )
                .on_click(cx.listener(|this, _, _, cx| this.pick_reference(cx))),
        ));
        if roll_look {
            let on = self.neg_ui.match_roll;
            row = row.child(tid(
                "ref-match-roll",
                checkbox("ref-match-roll")
                    .label("Apply to roll")
                    .checked(on)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        this.neg_ui.match_roll = !on;
                        cx.notify();
                    })),
            ));
        }
        panel = panel.child(row).child(note(
            self.neg_ui
                .last_match
                .get(&self.docs[i].id)
                .cloned()
                .unwrap_or_else(|| {
                    "Turned, cropped or scaled references line up by themselves. A starting \
                     point: color edits and sharpening in the reference are not matched."
                        .into()
                }),
        ));
        panel
            .child(
                div().h_flex().pt_1().child(tid(
                    "lut-export",
                    button("lut-export", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::ArrowUpToLine))
                        .label(if roll_look {
                            "Export roll look as LUT..."
                        } else {
                            "Export look as LUT..."
                        })
                        .tooltip(
                            "This develop's color and tone as a .cube 3D LUT, with the scan's \
                             log TIFF beside it as its input",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.export_lut_selected(cx))),
                )),
            )
            .child(note(
                "For Resolve, Photoshop, darktable and others, on this scan's log TIFF. \
                 Sharpening and dust repair are not in a LUT."
                    .into(),
            ))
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
            "negative: crosstalk={:.2} base={} roll={} picking={} balance={:+.3?} \
             exposure={:+.2} match_roll={} matching={}\n",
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
            p.exposure,
            self.neg_ui.match_roll,
            self.neg_ui.matching,
        )
    }
}
