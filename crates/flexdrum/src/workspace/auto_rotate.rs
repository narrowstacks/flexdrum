//! Automatic rotation (`flexdrum_imaging::auto_rotate`), an optional download (`downloads.rs`): it
//! turns each new scan upright before the scan is saved, and Image > Rotate Automatically does the
//! same for the selected scans. A picture that the network is not sure of stays as it is.

use flexdrum_imaging::auto_rotate::{self, Error};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::downloads::{Download, Extra, caption};
use super::prefs::config_dir;
use super::testid::tid;
use super::{Doc, Workspace};
use crate::batch::Orient;
use crate::t;
use crate::widgets::{ButtonKind, ButtonSize, Status, button, status_caption};

pub(super) struct AutoRotate {
    pub(super) download: Download,
    /// Rotate Automatically is at work.
    running: bool,
}

/// A turn that the app made by itself.
#[derive(Clone, Copy)]
pub(super) struct Turned {
    /// Quarter turns clockwise.
    turns: u8,
    /// The orientation that it gave: with another one, the user has turned the picture since.
    to: Orient,
}

impl AutoRotate {
    pub(super) fn start() -> AutoRotate {
        auto_rotate::use_dir(&config_dir().models());
        #[cfg(feature = "ui-test")]
        auto_rotate::use_network(std::sync::Arc::new(stand_in));
        AutoRotate {
            download: Download::start(Extra::Rotate),
            running: false,
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.download.downloading || self.running
    }
}

/// The UI tests' network: the brightest side of the picture is the top. Not sure when two sides are
/// about as bright.
#[cfg(feature = "ui-test")]
fn stand_in(rgb: &[f32]) -> Result<Vec<f32>, String> {
    let side = (rgb.len() / 3).isqrt();
    let (mut sum, edge) = ([0f32; 4], side / 4);
    for y in 0..side {
        for x in 0..side {
            let v = rgb[y * side + x];
            // Top, left, bottom, right: this many quarter turns clockwise bring the side up.
            for (k, inside) in [y < edge, x < edge, y >= side - edge, x >= side - edge]
                .into_iter()
                .enumerate()
            {
                sum[k] += if inside { v } else { 0.0 };
            }
        }
    }
    Ok(sum
        .iter()
        .map(|s| 100.0 * s / (side * edge) as f32)
        .collect())
}

/// How Rotate Automatically went.
#[derive(Clone, Copy, Default)]
struct Tally {
    turned: usize,
    upright: usize,
    unsure: usize,
}

impl Tally {
    fn message(self) -> String {
        match self {
            Tally {
                turned: 1,
                upright: 0,
                unsure: 0,
            } => t!("auto-rotate-one-turned"),
            Tally {
                turned: 0,
                upright: 1,
                unsure: 0,
            } => t!("auto-rotate-one-upright"),
            Tally {
                turned: 0,
                upright: 0,
                unsure: 1,
            } => t!("auto-rotate-one-unsure"),
            t => t!(
                "auto-rotate-many",
                turned = t.turned,
                upright = t.upright,
                unsure = t.unsure
            ),
        }
    }
}

impl Doc {
    /// Keeps that the app turned the picture by `turns`, for the note with Undo Rotation.
    pub(super) fn set_auto_turned(&mut self, turns: u8) {
        self.auto_turned = Some(Turned {
            turns,
            to: self.orientation(),
        });
    }

    /// The quarter turns clockwise that the app made and nobody has changed since.
    fn auto_turned(&self) -> Option<u8> {
        (self.auto_turned.filter(|t| t.to == self.orientation())).map(|t| t.turns)
    }
}

impl Workspace {
    pub(super) fn auto_rotate_state(&self) -> String {
        let d = &self.auto_rotate.download;
        format!(
            "auto rotate: installed={} error={} on={} hidden={} turned={}\n",
            d.installed,
            d.error.is_some(),
            self.settings.auto_rotate,
            self.settings.auto_rotate_notice_hidden,
            (self.selected)
                .and_then(|i| self.docs[i].auto_turned())
                .unwrap_or(0),
        )
    }

    /// Whether new scans are turned upright.
    pub(super) fn turns_new_scans(&self) -> bool {
        self.auto_rotate.download.installed && self.settings.auto_rotate
    }

    /// The ids of the scans that Rotate Automatically looks at: none that the user cannot see.
    pub(super) fn scan_targets(&self) -> Vec<u64> {
        if self.in_library() {
            return Vec::new();
        }
        (self.apply_targets().into_iter())
            .filter(|&i| self.in_strip(i) && !self.docs[i].is_preview())
            .map(|i| self.docs[i].id)
            .collect()
    }

    /// Image > Rotate Automatically: turns the selected scans that are not upright, each as one
    /// undo step.
    pub(super) fn rotate_automatically(&mut self, cx: &mut Context<Self>) {
        if self.auto_rotate.running || self.in_library() {
            return;
        }
        if !self.auto_rotate.download.installed {
            self.status = t!("auto-rotate-missing");
            cx.notify();
            return;
        }
        let scans = self.scan_targets();
        if scans.is_empty() {
            self.status = t!("auto-rotate-no-scans");
            cx.notify();
            return;
        }
        self.auto_rotate.running = true;
        self.status = t!("auto-rotate-runs");
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut tally = Tally::default();
            let mut failed = None;
            for id in scans {
                let Ok(open) = this.update(cx, |w, _| {
                    let d = w.docs.iter().find(|d| d.id == id)?;
                    Some((d.doc().clone(), d.view().clone(), d.setting()))
                }) else {
                    return;
                };
                // Closed meanwhile.
                let Some((doc, view, setting)) = open else {
                    continue;
                };
                let was = Orient::of_setting(&setting);
                let said = cx
                    .background_executor()
                    .spawn(async move {
                        flexdrum_pool::background(|| auto_rotate::guess(&doc, &view, &setting))
                    })
                    .await;
                match said.map(|g| g.sure()) {
                    Ok(None) => tally.unsure += 1,
                    Ok(Some(0)) => tally.upright += 1,
                    Ok(Some(turns)) => {
                        let done = this.update(cx, |w, cx| w.turn_scan(id, was, turns, cx));
                        tally.turned += usize::from(done.unwrap_or(false));
                    }
                    Err(e) => {
                        log::warn!("automatic rotation: {e}");
                        failed = Some(e);
                        break;
                    }
                }
            }
            let _ = this.update(cx, |w, cx| {
                w.auto_rotate.running = false;
                w.status = match failed {
                    None => tally.message(),
                    Some(e) if tally.turned == 0 => failure(&e),
                    Some(e) => failure(&e) + &t!("auto-rotate-before", turned = tally.turned),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Turns scan `id` as the network said for the orientation `was`. False when it was closed or
    /// turned meanwhile.
    fn turn_scan(&mut self, id: u64, was: Orient, turns: u8, cx: &mut Context<Self>) -> bool {
        let Some(i) = (self.docs.iter()).position(|d| d.id == id && d.orientation() == was) else {
            return false;
        };
        self.turn_doc(i, i64::from(turns), false, cx);
        self.docs[i].set_auto_turned(turns);
        true
    }

    /// The Film tool's part about rotation: that the app turned this scan, or the offer to
    /// download it. None when there is nothing to say.
    pub(super) fn auto_rotate_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.selected.map(|i| &self.docs[i])?;
        if d.is_preview() {
            return None;
        }
        if let Some(turns) = d.auto_turned() {
            let note = div()
                .v_flex()
                .items_start()
                .gap_1p5()
                .py_2()
                .child(caption(
                    t!(
                        "auto-rotate-turned",
                        turn = crate::labels::orient(Orient::IDENTITY.rotated(turns.into()))
                    ),
                    cx,
                ))
                .child(tid(
                    "auto-rotate-undo",
                    button(
                        "auto-rotate-undo",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(t!("auto-rotate-undo"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.orient_doc(-i64::from(turns), false, cx)
                    })),
                ));
            return Some(tid("auto-rotate-note", note).into_any_element());
        }
        if self.auto_rotate.download.installed || self.settings.auto_rotate_notice_hidden {
            return None;
        }
        Some(self.extra_offer(
            Extra::Rotate,
            t!("auto-rotate-offer"),
            t!("auto-rotate-offer", "note"),
            |s| &mut s.auto_rotate_notice_hidden,
            cx,
        ))
    }

    /// The row in Settings > Application > Optional downloads.
    pub(super) fn auto_rotate_row(&self, cx: &mut Context<Self>) -> Div {
        let installed = self.auto_rotate.download.installed;
        let control = div()
            .v_flex()
            .items_start()
            .gap_2()
            .when(installed, |d| {
                d.child(Self::pref_check(
                    "pref-auto-rotate-on",
                    t!("auto-rotate-on"),
                    self.settings.auto_rotate,
                    |s| s.auto_rotate = !s.auto_rotate,
                    cx,
                ))
            })
            .child(self.extra_control(Extra::Rotate, t!("auto-rotate-about"), cx));
        let note = match self.extra_error(Extra::Rotate) {
            Some(e) => status_caption(Status::Error, e, cx).into_any_element(),
            None if installed => Self::note(t!("auto-rotate-use"), cx),
            None => Self::note(t!("auto-rotate-size"), cx),
        };
        div().child(Self::pref_row_info(
            &t!("prefs-auto-rotate"),
            Some(t!("prefs-auto-rotate", "info")),
            control,
            Some(note),
            cx,
        ))
    }
}

/// What the status line says when the network could not run.
pub(super) fn failure(e: &Error) -> String {
    t!("auto-rotate-failed", error = e.to_string())
}

#[cfg(all(test, feature = "ui-test"))]
mod tests {
    use super::stand_in;

    #[test]
    fn the_stand_in_puts_the_brightest_side_up() {
        let side = 8;
        // Bright on the left: a quarter turn clockwise brings it up.
        let red: Vec<f32> = (0..side * side)
            .map(|i| f32::from(u8::from(i % side < 2)))
            .collect();
        let rgb = [red.clone(), red.clone(), red].concat();
        let s = stand_in(&rgb).unwrap();
        assert!((0..4).all(|k| k == 1 || s[k] < s[1]), "{s:?}");
    }
}
