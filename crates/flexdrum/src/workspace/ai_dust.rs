//! The optional AI dust detector in the app (`flexdrum_imaging::dust_ai`): its download, which
//! starts from the Dust section, the welcome guide or Settings, and its run on the selected scan.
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
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::prefs::config_dir;
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// How long the download can take on a slow connection.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Default)]
pub(super) struct AiDust {
    installed: bool,
    downloading: bool,
    /// Why the last download or removal failed.
    error: Option<String>,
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
    pub(super) fn installed(&self) -> bool {
        self.installed
    }

    pub(super) fn downloading(&self) -> bool {
        self.downloading
    }

    pub(super) fn busy(&self) -> bool {
        self.downloading || self.run.is_some()
    }

    /// Finds the model and the kept results in the user's folders.
    pub(super) fn start() -> AiDust {
        let dirs = config_dir();
        dust_ai::use_dirs(&dirs.models(), &dirs.dust_results());
        #[cfg(feature = "ui-test")]
        dust_ai::use_network(Arc::new(stand_in));
        AiDust {
            installed: dust_ai::installed(),
            ..AiDust::default()
        }
    }

    /// The state in a few words, for the welcome guide's Status panel; None when there is
    /// nothing to say.
    pub(super) fn note(&self) -> Option<String> {
        if self.downloading {
            Some(t!("ai-dust-downloading"))
        } else if self.installed {
            Some(t!("ai-dust-downloaded"))
        } else {
            self.error.as_ref().map(|_| t!("ai-dust-not-downloaded"))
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

/// Downloads the model and stores it. Blocking.
fn download() -> Result<(), String> {
    #[cfg(feature = "ui-test")]
    let data = Ok::<_, String>(b"model".to_vec());
    #[cfg(not(feature = "ui-test"))]
    let data = flexdrum_update::http_get(
        dust_ai::URL,
        DOWNLOAD_TIMEOUT,
        concat!("Flexdrum/", env!("CARGO_PKG_VERSION")),
    );
    #[cfg(feature = "ui-test")]
    let _ = DOWNLOAD_TIMEOUT;
    dust_ai::install(&data?).map_err(|e| match e {
        Error::WrongFile => t!("ai-dust-wrong-file"),
        e => e.to_string(),
    })
}

impl Workspace {
    pub(super) fn ai_dust_state(&self) -> String {
        let a = &self.ai_dust;
        format!(
            "ai dust: installed={} error={} hidden={} ready={}\n",
            a.installed,
            a.error.is_some(),
            self.settings.ai_dust_notice_hidden,
            self.selected.is_some_and(|i| self.docs[i].ai_ready()),
        )
    }

    pub(super) fn download_ai_dust(&mut self, cx: &mut Context<Self>) {
        if self.ai_dust.downloading || self.ai_dust.installed {
            return;
        }
        self.ai_dust.downloading = true;
        self.ai_dust.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = cx.background_executor().spawn(async { download() }).await;
            let _ = this.update(cx, |w, cx| {
                w.ai_dust.downloading = false;
                w.ai_dust.installed = dust_ai::installed();
                match done {
                    Ok(()) => {
                        w.status = t!("ai-dust-done");
                        // A scan that a damaged file failed on gets another try.
                        w.docs.iter_mut().for_each(|d| d.ai_dust_failed = None);
                    }
                    Err(e) => {
                        log::warn!("AI dust download: {e}");
                        w.status = t!("ai-dust-download-failed", error = e.as_str());
                        w.ai_dust.error = Some(e);
                    }
                }
                w.ensure_ai_dust(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_ai_dust(&mut self, cx: &mut Context<Self>) {
        self.ai_dust.error = None;
        if let Err(e) = dust_ai::uninstall() {
            self.status = t!("ai-dust-remove-failed", error = e.to_string());
        }
        self.ai_dust.installed = dust_ai::installed();
        cx.notify();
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
                        w.notify_right(cx);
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

    /// The button that starts the download, or says that it runs.
    pub(super) fn ai_dust_download_button(
        &self,
        id: &'static str,
        kind: ButtonKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.ai_dust.downloading;
        tid(
            id,
            button(id, kind, ButtonSize::Small, cx)
                .icon(icon(IconName::HardDriveDownload))
                .label(if busy {
                    t!("ai-dust-downloading")
                } else {
                    t!("ai-dust-download")
                })
                .loading(busy)
                .on_click(cx.listener(|this, _, _, cx| this.download_ai_dust(cx))),
        )
        .into_any_element()
    }

    /// The Dust section's part about the detector: the offer to download it, or what it does on
    /// the selected scan. None when there is nothing to say.
    pub(super) fn ai_dust_notice(&self, i: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = &self.docs[i];
        let setting = d.setting();
        let dust = develop::dust(&setting);
        let slide = develop::film(&setting).is_positive();
        let p = palette(cx);
        let text = |t: String, cx: &App| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(palette(cx).muted)
                .child(t)
        };
        let error = self
            .ai_dust
            .error
            .as_ref()
            .map(|e| t!("ai-dust-download-failed", error = e.as_str()));
        if dust.on && dust.level > 0 && dust.detector == develop::DustDetector::Ai {
            let note = if slide {
                t!("ai-dust-slides")
            } else if d.is_preview() {
                t!("ai-dust-previews")
            } else if d.ai_ready() {
                return None;
            } else if let Some(run) = self.ai_dust.run.as_ref().filter(|r| r.doc == d.id) {
                let percent = run.percent.load(Ordering::Relaxed);
                t!("ai-dust-runs", percent = percent)
            } else if let Some(e) = d
                .ai_dust_failed
                .as_ref()
                .filter(|e| **e != Error::NotInstalled)
            {
                t!("ai-dust-failed", error = e.to_string())
            } else if self.ai_dust.installed {
                t!("ai-dust-waits")
            } else {
                t!("ai-dust-missing")
            };
            let missing = !self.ai_dust.installed && !slide;
            return Some(
                tid(
                    "ai-dust-note",
                    div()
                        .v_flex()
                        .items_start()
                        .gap_1p5()
                        .py_1()
                        .child(text(note, cx))
                        .when(missing, |v| {
                            v.children(error.map(|e| text(e, cx))).child(
                                self.ai_dust_download_button(
                                    "ai-dust-get",
                                    ButtonKind::Secondary,
                                    cx,
                                ),
                            )
                        }),
                )
                .into_any_element(),
            );
        }
        if self.ai_dust.installed || self.settings.ai_dust_notice_hidden || slide {
            return None;
        }
        let card = div()
            .v_flex()
            .gap_2()
            .my_1()
            .p_2p5()
            .rounded(px(8.))
            .bg(p.raised)
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_role(TextRole::Label, cx)
                            .child(t!("ai-dust-offer")),
                    )
                    .child(text(t!("ai-dust-offer", "note"), cx))
                    .child(text(t!("ai-dust-offer", "settings"), cx))
                    .children(error.map(|e| text(e, cx))),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.ai_dust_download_button("ai-dust-get", ButtonKind::Secondary, cx))
                    .child(tid(
                        "ai-dust-hide",
                        button("ai-dust-hide", ButtonKind::Ghost, ButtonSize::Small, cx)
                            .label(t!("ai-dust-hide"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.ai_dust_notice_hidden = true;
                                this.status = t!("ai-dust-hidden");
                                this.save_settings(cx);
                            })),
                    )),
            );
        Some(tid("ai-dust-offer", card).into_any_element())
    }

    /// The Settings group: get, look at or remove the detector.
    pub(super) fn ai_dust_rows(&self, cx: &mut Context<Self>) -> Div {
        let installed = self.ai_dust.installed;
        let control = div()
            .h_flex()
            .flex_wrap()
            .gap_2()
            .when(!installed, |d| {
                d.child(self.ai_dust_download_button("pref-ai-dust-get", ButtonKind::Secondary, cx))
            })
            .when(installed, |d| {
                d.child(tid(
                    "pref-ai-dust-remove",
                    button(
                        "pref-ai-dust-remove",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(t!("ai-dust-remove"))
                    .on_click(cx.listener(|this, _, _, cx| this.remove_ai_dust(cx))),
                ))
            })
            .child(tid(
                "pref-ai-dust-about",
                button(
                    "pref-ai-dust-about",
                    ButtonKind::Ghost,
                    ButtonSize::Small,
                    cx,
                )
                .icon(icon(IconName::ExternalLink).small())
                .label(t!("ai-dust-about"))
                .tooltip(dust_ai::PROJECT_URL)
                .on_click(cx.listener(|_, _, _, cx| cx.open_url(dust_ai::PROJECT_URL))),
            ));
        let note = match &self.ai_dust.error {
            Some(e) => t!("ai-dust-download-failed", error = e.as_str()),
            None if installed => t!("ai-dust-use"),
            None => t!("ai-dust-size"),
        };
        div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-group-downloads"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-ai-dust"),
                Some(t!("prefs-ai-dust", "info")),
                control,
                Some(Self::note(note, cx)),
                cx,
            ))
    }
}
