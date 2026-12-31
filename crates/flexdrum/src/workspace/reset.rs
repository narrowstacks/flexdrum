//! Resets: the look of the selected pictures, or one other part of their edits, or all of it,
//! back to how each picture started. One undo step per picture.

use std::sync::Arc;

use flexdrum_acquisition::finish::{self, FitRequest, fit_hints};
use flexdrum_imaging::crop::clear_crop;
use flexdrum_imaging::develop::{self, EngineKind, Film};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::paste::{PasteGroup, PasteGroups, paste_groups};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::setups::{self, Setup};
use gpui_kit::*;

use super::{Workspace, shortcuts};
use crate::batch::Orient;
use crate::doc::{self, Kind};
use crate::t;

/// What a reset takes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reset {
    /// Every adjustment: the look of a new picture ([`develop::reset_to`] says what stays).
    Edits,
    /// A preview's crops, or a scan's crop.
    Crops,
    /// A scan's turn, flip and fine rotation, or a preview's turn on screen.
    Rotation,
    /// The film type. Another one means a new fit, as when the user picks it.
    Film,
    /// The conversion. Another one means a new fit, as when the user picks it.
    Conversion,
    DustMarks,
    /// The film base and ranges shared with a roll or batch: the picture gets its own.
    RollFit,
    /// All of the above.
    Everything,
}

impl Reset {
    /// Its action, whose label names it in menus, the status line and the history.
    pub(super) fn action(self) -> &'static str {
        match self {
            Reset::Edits => "ResetEdits",
            Reset::Crops => "ResetCrops",
            Reset::Rotation => "ResetRotation",
            Reset::Film => "ResetFilmType",
            Reset::Conversion => "ResetConversion",
            Reset::DustMarks => "ResetDustMarks",
            Reset::RollFit => "ResetRollFit",
            Reset::Everything => "ResetEverything",
        }
    }
}

/// What a reset reads of one document, to work in the background.
struct Source {
    id: u64,
    old: ImageSetting,
    /// The oldest setting known ([`crate::doc::OpenDoc::start`]).
    start: ImageSetting,
    /// The film type and conversion after the reset, and the setup their fit starts from.
    film: Film,
    engine: EngineKind,
    setup: Option<Arc<Setup>>,
    view: Arc<Image>,
    size_cm: (f32, f32),
    /// A preview's holder frame.
    frame: Option<&'static str>,
}

impl Source {
    /// The setting a new picture gets, with this film type and conversion.
    fn fresh(&self) -> ImageSetting {
        // As a scan's first fit (`ScanLook::fit`): FlexColor's levels read all of it.
        let whole = self.frame.is_none() && self.engine == EngineKind::Classic;
        let cm = (!whole).then_some(self.size_cm);
        let req = FitRequest::auto(self.engine);
        setups::start(self.setup.as_deref(), self.film, self.engine, |s| {
            finish::fit(s.clone(), &self.view, cm, self.frame, req).map_or(s, |f| f.setting)
        })
    }

    /// `s` with a fit of its own when it shares a roll's; its adjustments stay.
    fn own_fit(&self, s: ImageSetting) -> ImageSetting {
        if develop::negative_params(&s).is_none_or(|p| p.roll.is_none()) {
            return s;
        }
        let hints = fit_hints(Some(self.size_cm), self.frame);
        develop::auto_correct(&s, &self.view, None, hints)
    }

    /// `s` turned as the picture was at the start. A preview's turn is not in its setting.
    fn first_turn(&self, s: &ImageSetting) -> ImageSetting {
        if self.frame.is_some() {
            return s.clone();
        }
        let turn = PasteGroups::NONE.with(PasteGroup::Orientation, true);
        paste_groups(&self.start, s, turn)
    }

    fn reset(&self, what: Reset) -> ImageSetting {
        let old = &self.old;
        let refit = || develop::reset_to(old, &self.fresh());
        match what {
            Reset::Edits => refit(),
            Reset::Film if self.film != develop::film(old) => refit(),
            Reset::Conversion if self.engine != develop::engine(old) => refit(),
            Reset::Crops => whole(old.clone()),
            Reset::Film | Reset::Conversion => old.clone(),
            Reset::Rotation => self.first_turn(old),
            Reset::DustMarks => without_dust_marks(old.clone()),
            Reset::RollFit => self.own_fit(old.clone()),
            Reset::Everything => whole(without_dust_marks(self.first_turn(&self.own_fit(refit())))),
        }
    }
}

fn without_dust_marks(mut s: ImageSetting) -> ImageSetting {
    develop::set_dust_edits(&mut s, None);
    s
}

/// `s` without a scan's crop, however the file came in: a new scan has none.
fn whole(mut s: ImageSetting) -> ImageSetting {
    clear_crop(&mut s);
    s
}

/// The film type and conversion after `what` on a picture that has `old` and started as `start`.
/// A film type of the other kind (positive or negative) brings its conversion along.
fn film_and_engine(what: Reset, old: &ImageSetting, start: &ImageSetting) -> (Film, EngineKind) {
    let now = (develop::film(old), develop::engine(old));
    let first = (develop::film(start), develop::engine(start));
    match what {
        Reset::Everything => first,
        Reset::Film if first.0.is_positive() == now.0.is_positive() => (first.0, now.1),
        Reset::Film => first,
        // The first conversion was for the first kind of film.
        Reset::Conversion if first.0.is_positive() == now.0.is_positive() => (now.0, first.1),
        _ => now,
    }
}

impl Workspace {
    /// Resets `what` on the selected documents ([`Self::apply_targets`]) that the filmstrip
    /// shows. The fits run in the background. Not in the Library, which does not show the
    /// documents it would change.
    pub(super) fn reset(&mut self, what: Reset, cx: &mut Context<Self>) {
        if self.in_library() {
            return;
        }
        let targets: Vec<usize> = (self.apply_targets().into_iter())
            .filter(|&i| self.in_strip(i))
            .collect();
        let measures = match what {
            Reset::Crops | Reset::Rotation | Reset::DustMarks => false,
            Reset::Edits | Reset::Film | Reset::Conversion | Reset::RollFit | Reset::Everything => {
                true
            }
        };
        if measures && self.lacks_full_view(&targets, cx) {
            return;
        }
        let sources: Vec<Source> = (targets.into_iter())
            .map(|i| {
                let d = &self.docs[i];
                let (old, start) = (d.setting(), d.start().clone());
                let (film, engine) = film_and_engine(what, &old, &start);
                Source {
                    id: d.id,
                    film,
                    engine,
                    setup: self.doc_setup(i, film),
                    view: d.view().clone(),
                    size_cm: d.size_cm(),
                    frame: match d.kind() {
                        Kind::Preview { frame, .. } => Some(frame.name),
                        Kind::Scan { .. } => None,
                    },
                    old,
                    start,
                }
            })
            .collect();
        if sources.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    let reset = |s: Source| {
                        let new = s.reset(what);
                        (s.id, s.old, new)
                    };
                    sources.into_iter().map(reset).collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |w, cx| w.finish_reset(what, done, cx));
        })
        .detach();
    }

    /// Puts the settings [`Self::reset`] made on their documents (id, the setting it started
    /// from, the new one). A document that closed or changed since then is left alone.
    fn finish_reset(
        &mut self,
        what: Reset,
        done: Vec<(u64, ImageSetting, ImageSetting)>,
        cx: &mut Context<Self>,
    ) {
        let name = shortcuts::label(what.action()).to_string();
        let upright = matches!(what, Reset::Rotation | Reset::Everything);
        let no_crops = matches!(what, Reset::Crops | Reset::Everything);
        // Reset, changed meanwhile by the user, and already as wanted (Reset clicked twice).
        let (mut n, mut changed, mut already) = (0, 0, 0);
        for (id, old, new) in done {
            let Some(i) = self.docs.iter().position(|d| d.id == id) else {
                continue;
            };
            // A turned strip shows again as Settings has it.
            let turns = match self.docs[i].kind() {
                Kind::Preview { frame, .. } if doc::is_strip(frame) => {
                    doc::strip_turns(Orient::IDENTITY, self.settings.strip_across)
                }
                _ => 0,
            };
            let upright = upright.then_some(turns);
            let now = self.docs[i].setting();
            if now != old {
                if now == new {
                    already += 1;
                } else {
                    changed += 1;
                }
                continue;
            }
            if !self.docs[i].reset(new, upright, no_crops, name.clone()) {
                continue;
            }
            n += 1;
            if self.selected == Some(i) {
                self.after_restore(i, cx);
            } else {
                self.docs[i].before = None;
                self.ensure_render(i, cx);
            }
        }
        if changed > 0 {
            self.status = t!("status-reset-changed", action = name, count = changed);
        } else if n > 0 {
            self.status = t!("status-reset", action = name, count = n);
        } else if already == 0 {
            self.status = t!("status-reset-unchanged", action = name);
        }
        self.refresh_menus(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Reset, film_and_engine};
    use flexdrum_imaging::develop::{self, EngineKind, Film};
    use flexdrum_imaging::image::Image;
    use flexdrum_imaging::settings::ImageSetting;
    use flexdrum_imaging::workflow;

    fn setting(film: Film, engine: EngineKind) -> ImageSetting {
        let image = Image::from_interleaved(64, vec![9000; 64 * 64 * 3]);
        let s = develop::fit(workflow::default_setting(film), engine, &image, false).unwrap();
        assert_eq!((develop::film(&s), develop::engine(&s)), (film, engine));
        s
    }

    #[test]
    fn film_and_conversion_go_back_to_the_start_apart_and_together() {
        use EngineKind::{Classic, Flat, Print};
        let start = setting(Film::ColorNegative, Print);
        let bw = setting(Film::BwNegative, Flat);
        let of = |what, old: &ImageSetting| film_and_engine(what, old, &start);
        assert_eq!(of(Reset::Edits, &bw), (Film::BwNegative, Flat));
        assert_eq!(of(Reset::Film, &bw), (Film::ColorNegative, Flat));
        assert_eq!(of(Reset::Conversion, &bw), (Film::BwNegative, Print));
        assert_eq!(of(Reset::Everything, &bw), (Film::ColorNegative, Print));
        // A slide does not take a negative's conversion, nor the other way round.
        let slide = setting(Film::Positive, Classic);
        assert_eq!(of(Reset::Film, &slide), (Film::ColorNegative, Print));
        assert_eq!(of(Reset::Conversion, &slide), (Film::Positive, Classic));
    }
}
