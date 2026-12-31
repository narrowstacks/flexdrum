//! The optional downloads: networks that are not part of the app. Each has an offer that the user
//! can hide where it is of use, a place in the welcome guide, and a row in Settings that is always
//! there. What they share is here; what each does is in `ai_dust.rs` and `auto_rotate.rs`.

use std::time::Duration;

use flexdrum_imaging::model_file::Error;
use flexdrum_imaging::{auto_rotate, dust_ai};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Status, button, status_line};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Extra {
    /// The AI dust detector.
    Dust,
    /// Automatic rotation.
    Rotate,
}

/// The test ids of an extra's controls.
struct Ids {
    offer: &'static str,
    get: &'static str,
    hide: &'static str,
    pref_get: &'static str,
    pref_remove: &'static str,
    pref_about: &'static str,
}

impl Extra {
    const ALL: [Extra; 2] = [Extra::Dust, Extra::Rotate];

    pub(super) fn name(self) -> String {
        match self {
            Extra::Dust => t!("prefs-ai-dust"),
            Extra::Rotate => t!("prefs-auto-rotate"),
        }
    }

    fn ids(self) -> Ids {
        match self {
            Extra::Dust => Ids {
                offer: "ai-dust-offer",
                get: "ai-dust-get",
                hide: "ai-dust-hide",
                pref_get: "pref-ai-dust-get",
                pref_remove: "pref-ai-dust-remove",
                pref_about: "pref-ai-dust-about",
            },
            Extra::Rotate => Ids {
                offer: "auto-rotate-offer",
                get: "auto-rotate-get",
                hide: "auto-rotate-hide",
                pref_get: "pref-auto-rotate-get",
                pref_remove: "pref-auto-rotate-remove",
                pref_about: "pref-auto-rotate-about",
            },
        }
    }

    /// The page of the project that made the network.
    fn project_url(self) -> &'static str {
        match self {
            Extra::Dust => dust_ai::PROJECT_URL,
            Extra::Rotate => auto_rotate::PROJECT_URL,
        }
    }

    fn is_there(self) -> bool {
        match self {
            Extra::Dust => dust_ai::installed(),
            Extra::Rotate => auto_rotate::installed(),
        }
    }

    fn uninstall(self) -> std::io::Result<()> {
        match self {
            Extra::Dust => dust_ai::uninstall(),
            Extra::Rotate => auto_rotate::uninstall(),
        }
    }

    /// How long the download can take: enough for a connection of about 0.2 Mbit/s.
    fn timeout(self) -> Duration {
        Duration::from_secs(match self {
            Extra::Dust => 600,
            Extra::Rotate => 3600,
        })
    }

    /// Downloads the network and stores it. Blocking.
    fn fetch(self) -> Result<(), String> {
        let done = match self {
            Extra::Dust => dust_ai::install(&get(dust_ai::URL, self.timeout())?),
            Extra::Rotate => auto_rotate::install(&get(auto_rotate::URL, self.timeout())?),
        };
        done.map_err(|e| match e {
            Error::WrongFile => t!("extra-wrong-file"),
            e => e.to_string(),
        })
    }
}

/// The UI tests download nothing.
#[cfg(feature = "ui-test")]
fn get(url: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    let _ = (url, timeout);
    Ok(b"model".to_vec())
}

#[cfg(not(feature = "ui-test"))]
fn get(url: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    flexdrum_update::http_get(
        url,
        timeout,
        concat!("Flexdrum/", env!("CARGO_PKG_VERSION")),
    )
}

/// Whether an extra is on this computer.
#[derive(Default)]
pub(super) struct Download {
    pub(super) installed: bool,
    pub(super) downloading: bool,
    /// Why the last download failed.
    pub(super) error: Option<String>,
}

impl Download {
    /// Call after the module of the extra knows its folder.
    pub(super) fn start(extra: Extra) -> Download {
        Download {
            installed: extra.is_there(),
            ..Download::default()
        }
    }

    /// Here, or on its way.
    pub(super) fn wanted(&self) -> bool {
        self.installed || self.downloading
    }

    /// The state in a few words, for the welcome guide's Status panel; None when there is
    /// nothing to say.
    pub(super) fn note(&self) -> Option<String> {
        if self.downloading {
            Some(t!("extra-downloading"))
        } else if self.installed {
            Some(t!("extra-installed"))
        } else {
            self.error.as_ref().map(|_| t!("extra-not-downloaded"))
        }
    }
}

/// A caption in the muted color.
pub(super) fn caption(text: String, cx: &App) -> Div {
    div()
        .text_role(TextRole::Caption, cx)
        .text_color(palette(cx).muted)
        .child(text)
}

impl Workspace {
    pub(super) fn extra(&self, extra: Extra) -> &Download {
        match extra {
            Extra::Dust => &self.ai_dust.download,
            Extra::Rotate => &self.auto_rotate.download,
        }
    }

    fn extra_mut(&mut self, extra: Extra) -> &mut Download {
        match extra {
            Extra::Dust => &mut self.ai_dust.download,
            Extra::Rotate => &mut self.auto_rotate.download,
        }
    }

    /// One of them is here, or on its way.
    pub(super) fn extras_wanted(&self) -> bool {
        Extra::ALL.iter().any(|e| self.extra(*e).wanted())
    }

    /// The state of all of them in a few words: the first of "Downloading...", "Installed" and
    /// "Not downloaded" that is true of one.
    pub(super) fn extras_note(&self) -> Option<String> {
        let all = Extra::ALL.map(|e| self.extra(e));
        (all.iter().find(|d| d.downloading))
            .or(all.iter().find(|d| d.installed))
            .or(all.iter().find(|d| d.error.is_some()))
            .and_then(|d| d.note())
    }

    pub(super) fn download_extra(&mut self, extra: Extra, cx: &mut Context<Self>) {
        if self.extra(extra).wanted() {
            return;
        }
        let d = self.extra_mut(extra);
        d.downloading = true;
        d.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { extra.fetch() })
                .await;
            let _ = this.update(cx, |w, cx| {
                let d = w.extra_mut(extra);
                d.downloading = false;
                d.installed = extra.is_there();
                if let Err(e) = done {
                    log::warn!("download of {extra:?}: {e}");
                    d.error = Some(e);
                    w.status = w.extra_error(extra).unwrap_or_default();
                } else {
                    match extra {
                        Extra::Dust => w.ai_dust_downloaded(cx),
                        Extra::Rotate => w.status = t!("auto-rotate-done"),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_extra(&mut self, extra: Extra, cx: &mut Context<Self>) {
        if let Err(e) = extra.uninstall() {
            self.status = t!(
                "extra-remove-failed",
                name = extra.name(),
                error = e.to_string()
            );
        }
        let d = self.extra_mut(extra);
        d.error = None;
        d.installed = extra.is_there();
        cx.notify();
    }

    /// Why the last download of `extra` failed, as a sentence.
    pub(super) fn extra_error(&self, extra: Extra) -> Option<String> {
        let e = self.extra(extra).error.as_ref()?;
        Some(t!(
            "extra-download-failed",
            name = extra.name(),
            error = e.as_str()
        ))
    }

    /// The button that starts the download, or says that it runs.
    pub(super) fn extra_get_button(
        &self,
        extra: Extra,
        id: &'static str,
        kind: ButtonKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.extra(extra).downloading;
        tid(
            id,
            button(id, kind, ButtonSize::Small, cx)
                .icon(icon(IconName::HardDriveDownload))
                .label(if busy {
                    t!("extra-downloading")
                } else {
                    t!("extra-download")
                })
                .loading(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.download_extra(extra, cx))),
        )
        .into_any_element()
    }

    /// The card that offers `extra` where it is of use, until the user hides it: `hidden` is the
    /// setting for that.
    pub(super) fn extra_offer(
        &self,
        extra: Extra,
        title: String,
        note: String,
        hidden: fn(&mut super::prefs::AppSettings) -> &mut bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ids = extra.ids();
        let error = self.extra_error(extra).map(|e| caption(e, cx));
        let card = div()
            .v_flex()
            .gap_2()
            .my_1()
            .p_2p5()
            .rounded(px(8.))
            .bg(palette(cx).raised)
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(div().text_role(TextRole::Label, cx).child(title))
                    .child(caption(note, cx))
                    .child(caption(t!("extra-offer-settings"), cx))
                    .children(error),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.extra_get_button(extra, ids.get, ButtonKind::Secondary, cx))
                    .child(tid(
                        ids.hide,
                        button(ids.hide, ButtonKind::Ghost, ButtonSize::Small, cx)
                            .label(t!("extra-hide"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                *hidden(&mut this.settings) = true;
                                this.tell_here(t!("extra-hidden", name = extra.name()));
                                this.save_settings(cx);
                            })),
                    )),
            );
        tid(ids.offer, card).into_any_element()
    }

    /// The buttons of an extra's row in Settings: get it or remove it, and who made it. `about`
    /// is the label for the last.
    pub(super) fn extra_control(&self, extra: Extra, about: String, cx: &mut Context<Self>) -> Div {
        let ids = extra.ids();
        let installed = self.extra(extra).installed;
        let url = extra.project_url();
        let buttons = div()
            .h_flex()
            .flex_wrap()
            .gap_2()
            .when(!installed, |d| {
                d.child(self.extra_get_button(extra, ids.pref_get, ButtonKind::Secondary, cx))
            })
            .when(installed, |d| {
                d.child(tid(
                    ids.pref_remove,
                    button(
                        ids.pref_remove,
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(t!("extra-remove"))
                    .on_click(cx.listener(move |this, _, _, cx| this.remove_extra(extra, cx))),
                ))
            })
            .child(tid(
                ids.pref_about,
                button(ids.pref_about, ButtonKind::Ghost, ButtonSize::Small, cx)
                    .icon(icon(IconName::ExternalLink).small())
                    .label(about)
                    .tooltip(url)
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url))),
            ));
        div()
            .v_flex()
            .gap_2()
            .children(self.extra_installed_line(extra, cx))
            .child(buttons)
    }

    /// "Installed", with its green check mark, when `extra` is.
    pub(super) fn extra_installed_line(&self, extra: Extra, cx: &App) -> Option<AnyElement> {
        let id = match extra {
            Extra::Dust => "ai-dust-installed",
            Extra::Rotate => "auto-rotate-installed",
        };
        (self.extra(extra).installed)
            .then(|| tid(id, status_line(Status::Ok, t!("extra-installed"), cx)).into_any_element())
    }

    /// The Settings group with all of them.
    pub(super) fn download_rows(&self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-group-downloads"), cx))
            .child(self.ai_dust_row(cx))
            .child(self.auto_rotate_row(cx))
    }
}
