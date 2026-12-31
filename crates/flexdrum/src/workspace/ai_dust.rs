//! The optional AI dust detector in the app (`flexdrum_imaging::dust_ai`), an optional
//! download (`downloads.rs`): what the Dust section says of it, and its run on the selected scan.
//!
//! The network takes a minute or more on a scan, so it runs once in the background at low
//! priority. Until it ends the scan renders with Auto's marks
//! ([`OpenDoc::render_setting`](crate::doc::OpenDoc::render_setting)); then the view and its tiles
//! render again with the kept result. An export that comes first runs the network itself.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use flexdrum_imaging::develop;
use flexdrum_imaging::dust_ai::{self, Error};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::downloads::{Download, Extra, caption};
use super::prefs::config_dir;
use super::testid::tid;
use crate::t;
use crate::theme::TextRoleExt;
use crate::widgets::{ButtonKind, Status, progress_bar, status_caption};

#[derive(Default)]
pub(super) struct AiDust {
    pub(super) download: Download,
    run: Option<Run>,
}

/// The network at work on a document.
struct Run {
    doc: u64,
    stop: Arc<AtomicBool>,
    /// Percent done.
    percent: Arc<AtomicU32>,
}

impl AiDust {
    pub(super) fn busy(&self) -> bool {
        self.download.downloading || self.run.is_some()
    }

    /// Finds the model and the kept results in the user's folders.
    pub(super) fn start() -> AiDust {
        let dirs = config_dir();
        dust_ai::use_dirs(&dirs.models(), &dirs.dust_results());
        #[cfg(feature = "ui-test")]
        dust_ai::use_network(Arc::new(stand_in));
        AiDust {
            download: Download::start(Extra::Dust),
            run: None,
        }
    }
}

/// The UI tests' network: anything much darker than its tile is dust.
#[cfg(feature = "ui-test")]
fn stand_in(rgb: &[f32]) -> Result<Vec<f32>, String> {
    let red = &rgb[..rgb.len() / 3];
    let mean = red.iter().sum::<f32>() / red.len() as f32;
    Ok(red
        .iter()
        .map(|v| if *v < mean * 0.7 { 0.9 } else { 0.0 })
        .collect())
}

/// How far the network is, with a bar, and whose marks show until it ends. Each of the two texts
/// starts a line of its own.
fn ai_dust_progress(line: String, fraction: f32, cx: &App) -> AnyElement {
    tid(
        "ai-dust-note",
        div()
            .v_flex()
            .gap_1()
            .py_1()
            .child(caption(line, cx).numeric())
            .child(progress_bar(fraction, cx))
            .child(caption(t!("ai-dust-auto-now"), cx)),
    )
    .into_any_element()
}

impl Workspace {
    pub(super) fn ai_dust_state(&self) -> String {
        let a = &self.ai_dust.download;
        format!(
            "ai dust: installed={} error={} hidden={} ready={}\n",
            a.installed,
            a.error.is_some(),
            self.settings.ai_dust_notice_hidden,
            self.selected.is_some_and(|i| self.docs[i].ai_ready()),
        )
    }

    /// The detector is there now.
    pub(super) fn ai_dust_downloaded(&mut self, cx: &mut Context<Self>) {
        self.status = t!("ai-dust-done");
        // A scan that a damaged file failed on gets another try.
        self.docs.iter_mut().for_each(|d| d.ai_dust_failed = None);
        self.ensure_ai_dust(cx);
    }

    /// Whether document `i` waits for the network: a scan of a negative with the AI detector on.
    fn wants_ai_dust(&self, i: usize) -> bool {
        let d = &self.docs[i];
        !d.is_preview() && !d.ai_ready() && develop::ai_dust(&d.setting())
    }

    /// Runs the network on the selected scan in the background when its setting asks for it and
    /// there is no result yet, one scan at a time.
    pub(super) fn ensure_ai_dust(&mut self, cx: &mut Context<Self>) {
        if self.ai_dust.run.is_some() {
            return;
        }
        let Some(i) = self.selected.filter(|&i| self.wants_ai_dust(i)) else {
            return;
        };
        let d = &self.docs[i];
        if d.ai_dust_failed.is_some() {
            return;
        }
        let Some(linear) = d.doc().image.resident().cloned() else {
            return;
        };
        let (id, dpi) = (d.id, d.doc().dpi);
        let (stop, percent) = (Arc::<AtomicBool>::default(), Arc::<AtomicU32>::default());
        self.ai_dust.run = Some(Run {
            doc: id,
            stop: stop.clone(),
            percent: percent.clone(),
        });
        let stopped = stop.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let heard = |part: f32| {
                        percent.store((part * 100.0) as u32, Ordering::Relaxed);
                        !stopped.load(Ordering::Relaxed)
                    };
                    // Threads of its own, at low priority: renders still get the pool.
                    let threads = flexdrum_pool::threads().saturating_sub(1).max(1);
                    flexdrum_pool::background(|| dust_ai::find(&linear, dpi, threads, &heard))
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.ai_dust.run = None;
                if let Some(i) = w.docs.iter().position(|d| d.id == id) {
                    match found {
                        Ok(found) => w.docs[i].set_ai_found(found),
                        // No longer wanted, or it made way for an export: tried again below.
                        Err(Error::Stopped) => {}
                        // A download tries again.
                        Err(e) => {
                            if e != Error::NotInstalled {
                                log::warn!("AI dust: {e}");
                            }
                            w.docs[i].ai_dust_failed = Some(e);
                        }
                    }
                    w.ensure_render(i, cx);
                }
                // Another scan was selected meanwhile.
                if w.selected.is_some_and(|i| w.docs[i].id != id) {
                    w.ensure_ai_dust(cx);
                }
                cx.notify();
            });
        })
        .detach();
        self.watch_ai_dust(stop, cx);
    }

    /// Shows how far the run is, and stops it when its scan is closed or no longer wants it.
    fn watch_ai_dust(&self, stop: Arc<AtomicBool>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut shown = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let going = this.update(cx, |w, cx| {
                    let Some(run) = w
                        .ai_dust
                        .run
                        .as_ref()
                        .filter(|r| Arc::ptr_eq(&r.stop, &stop))
                    else {
                        return false;
                    };
                    let doc = w.docs.iter().position(|d| d.id == run.doc);
                    if !doc.is_some_and(|i| w.wants_ai_dust(i)) {
                        run.stop.store(true, Ordering::Relaxed);
                        return false;
                    }
                    let now = run.percent.load(Ordering::Relaxed);
                    if now != shown {
                        shown = now;
                        // Dust can be in a card too.
                        w.notify_right(cx);
                        w.notify_cards(cx);
                    }
                    true
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The Dust section's part about the detector: the offer to download it, or what it does on
    /// the selected scan. None when there is nothing to say.
    pub(super) fn ai_dust_notice(&self, i: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = &self.docs[i];
        let setting = d.setting();
        let dust = develop::dust(&setting);
        let slide = develop::film(&setting).is_positive();
        let installed = self.ai_dust.download.installed;
        if dust.on && dust.level > 0 && dust.detector == develop::DustDetector::Ai {
            let note = if slide {
                t!("ai-dust-slides")
            } else if d.is_preview() {
                t!("ai-dust-previews")
            } else if d.ai_ready() {
                return None;
            } else if let Some(run) = self.ai_dust.run.as_ref().filter(|r| r.doc == d.id) {
                let percent = run.percent.load(Ordering::Relaxed);
                let line = t!("ai-dust-runs", percent = percent);
                return Some(ai_dust_progress(line, percent as f32 / 100.0, cx));
            } else if let Some(e) = d
                .ai_dust_failed
                .as_ref()
                .filter(|e| **e != Error::NotInstalled)
            {
                t!("ai-dust-failed", error = e.to_string())
            } else if installed {
                return Some(ai_dust_progress(t!("ai-dust-waits"), 0.0, cx));
            } else {
                t!("ai-dust-missing")
            };
            let missing = !installed && !slide;
            return Some(
                tid(
                    "ai-dust-note",
                    div()
                        .v_flex()
                        .items_start()
                        .gap_1p5()
                        .py_1()
                        .child(caption(note, cx))
                        .when(missing, |v| {
                            v.children(self.extra_error(Extra::Dust).map(|e| caption(e, cx)))
                                .child(self.extra_get_button(
                                    Extra::Dust,
                                    "ai-dust-get",
                                    ButtonKind::Secondary,
                                    cx,
                                ))
                        }),
                )
                .into_any_element(),
            );
        }
        if installed || self.settings.ai_dust_notice_hidden || slide {
            return None;
        }
        Some(self.extra_offer(
            Extra::Dust,
            t!("ai-dust-offer"),
            t!("ai-dust-offer", "note"),
            |s| &mut s.ai_dust_notice_hidden,
            cx,
        ))
    }

    /// The row in Settings > Application > Optional downloads.
    pub(super) fn ai_dust_row(&self, cx: &mut Context<Self>) -> Div {
        let note = match self.extra_error(Extra::Dust) {
            Some(e) => status_caption(Status::Error, e, cx).into_any_element(),
            None if self.ai_dust.download.installed => Self::note(t!("ai-dust-use"), cx),
            None => Self::note(t!("ai-dust-size"), cx),
        };
        div().child(Self::pref_row_info(
            &t!("prefs-ai-dust"),
            Some(t!("prefs-ai-dust", "info")),
            self.extra_control(Extra::Dust, t!("ai-dust-about"), cx),
            Some(note),
            cx,
        ))
    }
}
