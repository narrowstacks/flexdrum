//! The Print and Flat engines' extras: the white balance picker (a click in the viewer makes the
//! area under it neutral), and the Negative section of the adjustments panel (roll fit, crosstalk
//! correction, where the film base came from, match to a reference picture). The math is
//! `flexdrum_imaging::negative`, `rebate`, `roll` and `reference`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::density::PixelRect;
use flexdrum_imaging::detect;
use flexdrum_imaging::develop::{self, Adjustments, Film, FitHints};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::knobs::{KnobId, knob};
use flexdrum_imaging::negative::{NegOutput, Roll};
use flexdrum_imaging::rebate::{self, FilmSample};
use flexdrum_imaging::reference::Reference;
use flexdrum_imaging::roll::{self, RollFrame};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::*;

use super::pick::{PickKind, pick_path};
use super::tasks::Task;
use super::testid::tid;
use super::{Doc, Workspace};
use crate::doc::{BeforeKind, Kind, Step};
use crate::icons::IconName;
use crate::t;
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
    /// The match strength a drag set, for the rest of the picture's roll on release, and the
    /// picture's document id: another one can be selected by then.
    roll_amount: Option<(u64, f32)>,
    /// What before/after showed before "Compare with reference".
    pub before_was: Option<BeforeKind>,
    /// The last reference match's result, by document id, for the Negative section's note.
    last_match: HashMap<u64, String>,
    /// The roll and film type a picture had when it went to the FlexColor conversion, which has no
    /// roll, by document id: it goes back on the roll with Print or Flat.
    left_rolls: HashMap<u64, (Film, Roll)>,
}

/// The rolls a scan is on: its catalog roll and the roll of its fit.
#[derive(Default)]
struct RollIds {
    catalog: Option<String>,
    fit: Option<String>,
}

impl RollIds {
    fn of(d: &Doc) -> RollIds {
        RollIds {
            catalog: d.doc().catalog().map(|c| c.roll.id),
            fit: develop::negative_params(&d.setting()).and_then(|p| Some(p.roll?.id)),
        }
    }

    /// Whether two scans are of one roll. The catalog decides for a scan that is in it: a scan
    /// taken off its roll there can still have the roll's fit.
    fn same_roll(&self, other: &RollIds) -> bool {
        if self.catalog.is_some() || other.catalog.is_some() {
            return self.catalog == other.catalog;
        }
        self.fit.is_some() && self.fit == other.fit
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
        // From the copy `develop::fit_with` reads, so that this sample gives the same fit as a new
        // preview or scan got without it, and Auto on one changes nothing.
        let s = Arc::new(rebate::sample(&view.downscale(1024), cm, nominal));
        let mut cache = self.neg_ui.samples.borrow_mut();
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(d.id, (key, s.clone()));
        s
    }

    /// The film sample a fit of document `i` as `film` with `engine` reads: the pictures without the
    /// holder and the gaps. FlexColor's levels read a positive whole.
    pub(super) fn fit_sample(
        &self,
        engine: EngineKind,
        film: develop::Film,
        i: usize,
    ) -> Option<Arc<FilmSample>> {
        let reads = engine != EngineKind::Classic || !film.is_positive();
        reads.then(|| self.film_sample(i))
    }

    /// `s` fitted to document `i` with `engine`: for the Print and Flat engines the film base
    /// comes from the rebate and the ranges from the pictures when frame detection finds them.
    /// FlexColor's levels come from the crop of a scan that has one.
    pub(super) fn fit_doc(&self, engine: EngineKind, s: ImageSetting, i: usize) -> ImageSetting {
        let sample = self.fit_sample(engine, develop::film(&s), i);
        let hints = FitHints {
            sample: sample.as_deref(),
            ..FitHints::default()
        };
        let view = self.docs[i].view();
        let fitted = develop::fit_with(s.clone(), engine, view, true, hints).unwrap_or(s);
        match self.auto_region(i) {
            Some(r) if engine == EngineKind::Classic && !self.docs[i].is_preview() => {
                develop::auto_correct(&fitted, view, Some(r), hints)
            }
            _ => fitted,
        }
    }

    /// Balances the Print or Flat engine so a film-space area of document `i` comes out
    /// neutral, as one undo step. `what` names the area in the status line: `measured` (the
    /// densitometer's area), `point` (its selected point) or `picked` (the picker's).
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
            // Levels that differ by channel would put a cast back.
            develop::even_print_levels(s);
            true
        });
        self.status = if clamped == balance {
            t!("status-balanced", area = what)
        } else {
            t!("status-balanced-limit", area = what)
        };
        self.pending_slider_sync = true;
        cx.notify();
    }

    pub(super) fn toggle_wb_pick(&mut self, cx: &mut Context<Self>) {
        self.neg_ui.picking = !self.neg_ui.picking;
        if self.neg_ui.picking {
            self.show_all_tools(|_| true, cx);
            self.dens.on = false;
            self.close_target();
            self.tone.tool = None;
            self.status = t!("status-pick-neutral");
        }
        cx.notify();
    }

    /// The selected document and the film-space area a picker's click at a view point (0..1 of
    /// the shown image) averages: a square a hundredth of the image's shorter side, a pixel at
    /// least, inside the image.
    pub(super) fn pick_area(&self, view: (f32, f32)) -> Option<(usize, (f32, f32, f32, f32))> {
        let (i, (x, y)) = (self.selected?, self.film_point(view)?);
        let img = &self.docs[i].doc().image;
        let (iw, ih) = (img.width(), img.height());
        let side = PICK_SIDE * iw.min(ih) as f32;
        let (w, h) = (side / iw as f32, side / ih as f32);
        let r = PixelRect::from_fractions((x - w / 2.0, y - h / 2.0, w, h), iw, ih);
        Some((
            i,
            (
                r.x0 as f32 / iw as f32,
                r.y0 as f32 / ih as f32,
                (r.x1 - r.x0) as f32 / iw as f32,
                (r.y1 - r.y0) as f32 / ih as f32,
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
        self.neutralize(i, rect, "picked", cx);
    }

    /// Whether `roll` is only document `i`'s own automatic fit over the frames it shows: a
    /// preview's, or a scan's of a piece of strip. Its next fit makes it again.
    pub(super) fn own_roll(&self, i: usize, roll: &Roll) -> bool {
        !roll.explicit
            && (self.docs[i].is_preview() || {
                let pictures = self.film_sample(i).pictures.len();
                pictures > 1 && pictures == roll.frames as usize
            })
    }

    /// Keeps document `i` on its roll in `s`, its new fit with another conversion: `old` is the
    /// setting before. A new film type leaves the roll. Whether the roll's fit was made for the
    /// other kind of output, so that Fit roll would make a better one.
    pub(super) fn keep_roll(&mut self, i: usize, old: &ImageSetting, s: &mut ImageSetting) -> bool {
        let id = self.docs[i].id;
        let before = develop::negative_params(old);
        let Some(p) = develop::negative_params(s) else {
            // An undo can come back to the FlexColor conversion, so the entry stays when it is
            // read, and each change to that conversion writes it.
            if let Some(p) = before {
                match p.roll.filter(|r| !self.own_roll(i, r)) {
                    Some(r) => self.neg_ui.left_rolls.insert(id, (develop::film(old), r)),
                    None => self.neg_ui.left_rolls.remove(&id),
                };
            }
            return false;
        };
        let film = develop::film(s);
        let (roll, other_output) = match before {
            Some(b) => {
                let kind = std::mem::discriminant::<NegOutput>;
                let roll = b.roll.filter(|_| develop::film(old) == film);
                (roll, kind(&b.output) != kind(&p.output))
            }
            None => {
                let left = self.neg_ui.left_rolls.get(&id);
                (left.filter(|l| l.0 == film).map(|l| l.1.clone()), false)
            }
        };
        let Some(roll) = roll.filter(|r| !self.own_roll(i, r)) else {
            return false;
        };
        let follow = roll.follow;
        let sample = self.film_sample(i);
        let hints = FitHints {
            sample: Some(&sample),
            ..FitHints::default()
        };
        develop::rejoin_roll(s, roll, self.docs[i].view(), self.auto_region(i), hints);
        follow && other_output
    }

    /// The scans that Fit roll fits with the selected scan `sel`, and whether they are its whole
    /// roll: the marked scans when there are two or more, else the open scans of its roll that
    /// did not opt out of the roll's fit. Scans of another film type or on the FlexColor
    /// conversion stay out.
    fn roll_fit_members(&self, sel: usize) -> (Vec<usize>, bool) {
        let film = develop::film(&self.docs[sel].setting());
        let scans = || (0..self.docs.len()).filter(|&i| !self.docs[i].is_preview());
        let marked = |i: usize| self.marked.contains(&self.docs[i].id);
        let by_mark = scans().filter(|&i| marked(i)).count() > 1;
        let ids = RollIds::of(&self.docs[sel]);
        let members = scans()
            .filter(|&i| {
                let s = self.docs[i].setting();
                let Some(p) = develop::negative_params(&s) else {
                    return false;
                };
                let takes = if by_mark {
                    marked(i)
                } else {
                    p.roll.is_none_or(|r| r.follow) && ids.same_roll(&RollIds::of(&self.docs[i]))
                };
                develop::film(&s) == film && (i == sel || takes)
            })
            .collect();
        (members, !by_mark)
    }

    /// The rolls of document `i`, also while it is on the FlexColor conversion.
    fn roll_ids(&self, i: usize) -> RollIds {
        let mut ids = RollIds::of(&self.docs[i]);
        if ids.fit.is_none() {
            let left = self.neg_ui.left_rolls.get(&self.docs[i].id);
            ids.fit = left.map(|(_, r)| r.id.clone());
        }
        ids
    }

    /// Gives the new fit `roll` to the open scans `rest` of the roll that did not take it, for
    /// when they go back to the roll's fit.
    fn offer_roll(&mut self, rest: &[usize], roll: &Roll, cx: &mut Context<Self>) {
        self.edit_docs(rest, Step::New, cx, |s| develop::offer_roll(s, roll));
        for &i in rest {
            if let Some((_, left)) = self.neg_ui.left_rolls.get_mut(&self.docs[i].id) {
                let follow = left.follow;
                *left = Roll {
                    follow,
                    ..roll.clone()
                };
            }
        }
    }

    /// Roll fit: over the crops of the selected preview, or over scans
    /// ([`Self::roll_fit_members`]). Every frame gets the same film base and ranges and keeps its
    /// own adjustments; one undo step each.
    fn fit_roll(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.selected else { return };
        let setting = self.docs[sel].setting();
        let Some(p) = develop::negative_params(&setting) else {
            return;
        };
        let (film, output) = (develop::film(&setting), p.output);
        let mut crops = self.docs[sel].crops().to_vec();
        crops.retain(|c| c.look.film.is_none_or(|f| f == film));
        // The roll's other open scans, which keep their look.
        let mut rest = Vec::new();
        let (members, fit) = if self.docs[sel].is_preview() {
            if crops.is_empty() {
                self.status = t!("status-roll-fit-no-crops");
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
            (vec![sel], roll::fit(&frames, film, output))
        } else {
            let (members, whole_roll) = self.roll_fit_members(sel);
            if members.len() < 2 {
                self.status = t!("status-roll-fit-mark");
                return cx.notify();
            }
            if self.lacks_full_view(&members, cx) {
                return;
            }
            let views: Vec<(Arc<Image>, (f32, f32))> = members
                .iter()
                .map(|&i| (self.docs[i].view().clone(), self.docs[i].size_cm()))
                .collect();
            let scans: Vec<(&Image, (f32, f32))> =
                views.iter().map(|(v, cm)| (v.as_ref(), *cm)).collect();
            if whole_roll {
                let ids = RollIds::of(&self.docs[sel]);
                rest = (0..self.docs.len())
                    .filter(|i| !members.contains(i) && !self.docs[*i].is_preview())
                    .filter(|&i| develop::film(&self.docs[i].setting()) == film)
                    .filter(|&i| ids.same_roll(&self.roll_ids(i)))
                    .collect();
            }
            // The selected scan's output, as for a preview's crops (#442).
            let fit = roll::fit_scans(&scans, film, output);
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
            develop::join_roll(s, &id, n, &fit, true)
        });
        if let Some(roll) = develop::negative_params(&self.docs[sel].setting()).and_then(|p| p.roll)
        {
            self.offer_roll(&rest, &roll, cx);
        }
        self.status = t!(
            "status-roll-fit",
            roll = id.clone(),
            count = n,
            base = if fit.rebate_base {
                "rebate"
            } else {
                "estimated"
            }
        );
        cx.notify();
    }

    /// Opts the selected frame in or out of its roll's fit.
    fn follow_roll(&mut self, follow: bool, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if self.lacks_full_view(&[i], cx) {
            return;
        }
        let sample = self.film_sample(i);
        let hints = FitHints {
            sample: Some(&sample),
            ..FitHints::default()
        };
        // Its own fit is the one Auto makes, of the crop when there is one.
        let (s, area) = (self.docs[i].setting(), self.auto_region(i));
        let own = develop::auto_correct_frame(&s, self.docs[i].view(), area, hints);
        let Some(own) = develop::negative_params(&own) else {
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
            &t!("negative-reference-prompt"),
            |w, path, cx| w.match_reference(path, cx),
        );
    }

    /// Fits the selected negative's Print or Flat develop to the picture at `path`, in the
    /// background, then applies it as one undo step (to every open frame of its roll with
    /// "Apply to roll").
    pub(super) fn match_reference(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        if self.lacks_full_view(&[i], cx) {
            return;
        }
        let d = &self.docs[i];
        let (id, setting, view) = (d.id, d.setting(), d.view().clone());
        let Some(before) = develop::negative_params(&setting) else {
            return;
        };
        let name = path.file_name().map_or_else(
            || t!("negative-the-reference"),
            |n| n.to_string_lossy().into_owned(),
        );
        self.neg_ui.matching = true;
        let task = Task::new("Matching", name.clone())
            .status(t!("negative-matching-to", name = name.clone()));
        self.run_task(
            task,
            cx,
            move || {
                let side = view.width.max(view.height);
                let (reference, picture) = Reference::open_to_show(&path, side)?;
                let m = develop::match_reference(&setting, &view, &reference)?;
                let placement = m.placement;
                Ok((m, Arc::new((picture, placement))))
            },
            move |w, result: flexdrum_imaging::Result<_>, cx| {
                w.neg_ui.matching = false;
                let (m, reference) = match result {
                    Ok(r) => r,
                    Err(e) => {
                        w.tell_failed(t!(
                            "status-match-failed",
                            name = name.clone(),
                            error = e.to_string()
                        ));
                        return;
                    }
                };
                let Some(i) = w.docs.iter().position(|d| d.id == id) else {
                    return;
                };
                w.docs[i].reference = Some(reference);
                w.docs[i].before = None;
                let members = w.match_members(i);
                w.edit_docs(&members, Step::New, cx, |s| {
                    // The fit is of the picture without a LUT, so a LUT would undo the match.
                    let off = develop::set_creative_lut(s, None);
                    // Print levels too: the fit did not see them.
                    let levels = develop::clear_print_levels(s);
                    develop::take_look(s, &before, &m.params, 1.0) || off || levels
                });
                if w.compare.is_some() && w.selected == Some(i) {
                    w.ensure_before(i, cx);
                }
                let (before, after) = (
                    crate::i18n::decimal(f64::from(m.before.mean), 1),
                    crate::i18n::decimal(f64::from(m.after.mean), 1),
                );
                let note = if members.len() > 1 {
                    t!(
                        "status-matched-roll",
                        name = name.clone(),
                        count = members.len(),
                        before = before,
                        after = after,
                        registration = crate::labels::registration(&m.registration)
                    )
                } else {
                    t!(
                        "status-matched",
                        name = name.clone(),
                        before = before,
                        after = after,
                        registration = crate::labels::registration(&m.registration)
                    )
                };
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

    /// The documents a match of document `i` applies to: with "Apply to roll", every open frame
    /// that follows its roll.
    fn match_members(&self, i: usize) -> Vec<usize> {
        let follows = |j: usize| {
            let roll = develop::negative_params(&self.docs[j].setting())?.roll?;
            roll.follow.then_some(roll.id)
        };
        match follows(i).filter(|_| self.neg_ui.match_roll) {
            Some(id) => (0..self.docs.len())
                .filter(|&j| j == i || follows(j).as_ref() == Some(&id))
                .collect(),
            None => vec![i],
        }
    }

    /// Puts the strength slider's value into the match of the selected document, and of its roll
    /// with "Apply to roll".
    pub(super) fn apply_match_amount(&mut self, step: Step, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let k = knob(KnobId::MatchAmount);
        let v = self.sliders[&k.id].read(cx).value().start();
        // The values the match is made of move with it. During a drag only the shown picture
        // renders; the roll follows on release.
        self.pending_slider_sync |= self.edit_docs(&[i], step, cx, |s| k.set(s, v));
        let id = self.docs[i].id;
        self.neg_ui.roll_amount = Some((id, v));
        if step == Step::New {
            self.match_amount_to_roll(cx);
        }
    }

    /// Ends a drag of the match strength when another document is selected during it. The slider
    /// may be gone then (no match there), and with it the release.
    pub(super) fn match_amount_left(&mut self, cx: &mut Context<Self>) {
        let shown = self.selected.map(|i| self.docs[i].id);
        if (self.neg_ui.roll_amount).is_some_and(|(id, _)| Some(id) != shown) {
            self.match_amount_to_roll(cx);
        }
    }

    /// With "Apply to roll", gives the match strength last set on a document to the other matched
    /// frames of its roll.
    pub(super) fn match_amount_to_roll(&mut self, cx: &mut Context<Self>) {
        let Some((id, v)) = self.neg_ui.roll_amount.take() else {
            return;
        };
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        let mut others = self.match_members(i);
        others.retain(|&j| j != i);
        self.edit_docs(&others, Step::New, cx, |s| {
            knob(KnobId::MatchAmount).set(s, v)
        });
    }

    /// Whether before/after shows the selected document's reference.
    fn comparing_reference(&self) -> bool {
        self.compare.is_some()
            && (self.selected).is_some_and(|i| self.before_kind_of(i) == BeforeKind::Reference)
    }

    /// Shows the reference next to the selected document in before/after, or closes that.
    fn toggle_compare_reference(&mut self, cx: &mut Context<Self>) {
        if self.comparing_reference() {
            return self.toggle_compare(cx);
        }
        let was = self.before_kind;
        self.set_before_kind(BeforeKind::Reference, cx);
        // Closing before/after goes back to the choice from before the button.
        if was != BeforeKind::Reference {
            self.neg_ui.before_was = Some(was);
        }
        if self.compare.is_none() {
            self.toggle_compare(cx);
        }
    }

    /// The white balance picker button, for the Color balance section.
    pub(super) fn wb_pick_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        tid(
            "wb-pick",
            button("wb-pick", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::Pipette))
                .label(t!("negative-pick-neutral"))
                .tooltip(t!("negative-pick-neutral-tip"))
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
        // How Match reference and the LUT export work goes in the section's info card (issue 721).
        let help = format!(
            "{}\n\n{}",
            t!("negative-match-note"),
            t!("negative-lut-note")
        );
        let (head, open) = self.header_with_help("Negative", Some(help.into()), None, cx);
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
        panel = panel.child(note(if params.rebate_base {
            t!("negative-base-rebate")
        } else {
            t!("negative-base-estimated")
        }));
        let preview = self.docs[i].is_preview();
        let mut row = div().h_flex().gap_1().pt_1().child(tid(
            "roll-fit",
            button("roll-fit", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::Film))
                .label(t!("negative-fit-roll"))
                .tooltip(if preview {
                    t!("negative-fit-roll-preview-tip")
                } else {
                    t!("negative-fit-roll-tip")
                })
                .on_click(cx.listener(|this, _, _, cx| this.fit_roll(cx))),
        ));
        if let Some(r) = &params.roll {
            let follow = r.follow;
            row = row.child(tid(
                "roll-follow",
                checkbox("roll-follow")
                    .label(t!("negative-use-roll-fit"))
                    .checked(follow)
                    .disabled(preview)
                    .on_click(
                        cx.listener(move |this, _: &bool, _, cx| this.follow_roll(!follow, cx)),
                    ),
            ));
        }
        panel = panel.child(row).child(note(match &params.roll {
            Some(r) if r.follow => {
                t!(
                    "negative-roll-shared",
                    roll = r.id.clone(),
                    count = r.frames
                )
            }
            Some(r) => t!("negative-roll-own", roll = r.id.clone()),
            None => t!("negative-roll-none"),
        }));
        let roll_look = params.roll.as_ref().is_some_and(|r| r.follow);
        let mut row = div().h_flex().gap_1().pt_1().child(tid(
            "ref-match",
            button("ref-match", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::Image))
                .label(if self.neg_ui.matching {
                    t!("negative-matching")
                } else {
                    t!("negative-match")
                })
                .disabled(self.neg_ui.matching)
                .tooltip(t!("negative-match-tip"))
                .on_click(cx.listener(|this, _, _, cx| this.pick_reference(cx))),
        ));
        if roll_look {
            let on = self.neg_ui.match_roll;
            row = row.child(tid(
                "ref-match-roll",
                checkbox("ref-match-roll")
                    .label(t!("negative-apply-roll"))
                    .checked(on)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        this.neg_ui.match_roll = !on;
                        cx.notify();
                    })),
            ));
        }
        panel = panel.child(row);
        if let Some(row) = self.knob_row(KnobId::MatchAmount, &setting, cx) {
            panel = panel.child(div().pt_1().child(row));
        }
        if self.docs[i].reference.is_some() {
            panel = panel.child(
                div().h_flex().pt_1().child(tid(
                    "ref-compare",
                    button("ref-compare", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::Columns2))
                        .label(t!("negative-compare"))
                        .tooltip(t!("negative-compare-tip"))
                        .toggle_on(self.comparing_reference(), IconName::Columns2, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_compare_reference(cx))),
                )),
            );
        }
        panel = panel.children(
            self.neg_ui
                .last_match
                .get(&self.docs[i].id)
                .cloned()
                .map(note),
        );
        panel.child(
            div().h_flex().pt_1().child(tid(
                "lut-export",
                button("lut-export", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::ArrowUpToLine))
                    .label(if roll_look {
                        t!("negative-lut-roll")
                    } else {
                        t!("negative-lut")
                    })
                    .tooltip(t!("negative-lut-tip"))
                    .on_click(cx.listener(|this, _, _, cx| this.export_lut_selected(cx))),
            )),
        )
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn negative_state(&self) -> String {
        // Distinct roll fits over every open document, the preview's included.
        let mut rolls: Vec<String> = self
            .docs
            .iter()
            .filter_map(|d| develop::negative_params(&d.setting())?.roll)
            .map(|r| format!("{}x{}", r.id, r.frames))
            .collect();
        rolls.sort();
        rolls.dedup();
        format!(
            "roll fits: {}\n{}",
            rolls.len(),
            self.selected_negative_state()
        )
    }

    fn selected_negative_state(&self) -> String {
        let p = self
            .selected
            .and_then(|i| develop::negative_params(&self.docs[i].setting()));
        let Some(p) = p else {
            return format!("negative: none picking={}\n", self.neg_ui.picking);
        };
        format!(
            "negative: crosstalk={:.2} base={} roll={} picking={} balance={:+.3?} \
             exposure={:+.2} match={} match_roll={} matching={} saturation={:.2} tone={:+.2?}\n",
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
            p.reference_match
                .map_or("none".into(), |m| format!("{:.0}%", m.amount * 100.0)),
            self.neg_ui.match_roll,
            self.neg_ui.matching,
            p.saturation,
            [
                p.tone.highlights,
                p.tone.shadows,
                p.tone.whites,
                p.tone.blacks
            ],
        )
    }
}
