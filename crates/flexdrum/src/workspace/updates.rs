//! Software updates in the window: starts the OS's updater (Sparkle, WinSparkle), or on Linux
//! runs `crate::updates`' own check. Draws the badge in the status bar, the sheet that says how to
//! update on Linux, and the Updates part of the About sheet. The rules (feed parsing, versions,
//! when a check is due, how this copy was installed) live in `crate::updates`.

use std::sync::OnceLock;

use flexdrum_session::remote::compat::Install;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::prefs::AppSettings;
use super::scanner_access::command_box;
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::platform::{self, UpdaterEvent};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::updates::{self, Found, Outcome, Release, Steps};
use crate::widgets::status::{Status, status_caption};
use crate::widgets::{ButtonKind, ButtonSize, button, switch};

/// What the window knows about updates.
#[derive(Default)]
pub(super) struct UpdateState {
    /// Sparkle or WinSparkle is running and owns checks, downloads and installs.
    native: bool,
    /// Our own check (Linux) is running.
    checking: bool,
    /// What our own check last found.
    last: Option<Outcome>,
    /// The update to show the badge for.
    found: Option<Found>,
    /// What the Update sheet shows, worked out when it opens. With its release, because a check
    /// can end while the sheet is open.
    steps: Option<(Release, Steps)>,
    /// Copy Command was clicked: its label says so.
    copied: bool,
    /// Test hook: the steps are as the test set them, not as this computer is.
    pinned: bool,
}

/// What the OS updater says, from its own thread.
static EVENTS: OnceLock<async_channel::Sender<UpdaterEvent>> = OnceLock::new();

fn updater_tell(event: UpdaterEvent) {
    if let Some(tx) = EVENTS.get() {
        let _ = tx.try_send(event);
    }
}

fn updater_event(event: UpdaterEvent, cx: &mut App) {
    let found = match event {
        UpdaterEvent::Quit => return super::tasks::request_quit(cx),
        UpdaterEvent::Found => Some(Found::new(None)),
        UpdaterEvent::NotFound => None,
    };
    match super::main_window::workspace(cx) {
        Some(ws) => ws.update(cx, |w, cx| w.set_update_found(found, cx)),
        // The window is closed (macOS): the next one reads it from the settings.
        None => {
            let mut settings = AppSettings::load();
            settings.update_found = found;
            settings.save();
        }
    }
}

impl Workspace {
    /// Starts the updater, when this build has a feed. Called from `Workspace::new`: the updater
    /// starts once, and a main window opened again only reads whether the OS updater checks.
    pub(super) fn start_updates(&mut self, cx: &mut Context<Self>) {
        static NATIVE: OnceLock<bool> = OnceLock::new();
        let (Some(feed), Some(key)) = (updates::feed_url(), updates::PUBLIC_KEY) else {
            return;
        };
        self.updates.found = self.settings.update_found.clone().filter(Found::is_current);
        if let Some(&native) = NATIVE.get() {
            self.updates.native = native;
            return;
        }
        let (tx, rx) = async_channel::unbounded();
        if EVENTS.set(tx).is_ok() {
            cx.spawn(async move |_, cx| {
                while let Ok(event) = rx.recv().await {
                    cx.update(|cx| updater_event(event, cx));
                }
            })
            .detach();
        }
        self.updates.native =
            platform::updater_start(&feed, key, self.settings.check_updates, updater_tell);
        let _ = NATIVE.set(self.updates.native);
        log::info!(
            "updates: {}",
            if self.updates.native {
                "the OS updater checks"
            } else {
                "checking the appcast ourselves"
            }
        );
        if self.updates.native {
            cx.on_app_quit(|_, _| async { platform::updater_stop() })
                .detach();
        } else if self.settings.check_updates
            && updates::check_due(
                self.settings.update_checked_at,
                chrono::Utc::now().timestamp(),
            )
        {
            self.check_for_updates(false, cx);
        }
    }

    /// Sparkle or WinSparkle runs the updates (else our own check, shown in About).
    pub(super) fn native_updater(&self) -> bool {
        self.updates.native
    }

    /// Whether this build can update at all (the menu item and About sheet read it).
    pub(super) fn updates_available(&self) -> bool {
        updates::feed_url().is_some() && updates::PUBLIC_KEY.is_some()
    }

    /// Check for Updates: the updater's own window, or our check. `user`: asked for, so the
    /// result is shown even when there is nothing new.
    pub(super) fn check_for_updates(&mut self, user: bool, cx: &mut Context<Self>) {
        if self.updates.native {
            platform::updater_check();
            return;
        }
        let Some(feed) = updates::feed_url() else {
            return;
        };
        if self.updates.checking {
            return;
        }
        self.updates.checking = true;
        cx.notify();
        let task = cx.background_spawn(async move { updates::check(&feed, &updates::linux_os()) });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |w, cx| {
                w.updates.checking = false;
                if !matches!(outcome, Outcome::Failed(_)) {
                    w.settings.update_checked_at = Some(chrono::Utc::now().timestamp());
                    w.settings.save();
                }
                match &outcome {
                    Outcome::Available(r) => {
                        w.set_update_found(Some(Found::new(Some(r.clone()))), cx);
                        w.status = t!("updates-available-status", version = r.version.to_string());
                        if user && w.sheet.is_none() {
                            w.show_update(cx);
                        }
                    }
                    Outcome::UpToDate => {
                        w.set_update_found(None, cx);
                        if user {
                            w.tell_done(t!("updates-up-to-date-status"));
                        }
                    }
                    Outcome::Failed(e) => {
                        log::warn!("updates: {e}");
                        if user {
                            w.tell_failed(t!("updates-failed-status", error = e.to_string()));
                        }
                    }
                }
                w.updates.last = Some(outcome);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_update_found(&mut self, found: Option<Found>, cx: &mut Context<Self>) {
        if self.updates.found == found {
            return;
        }
        self.settings.update_found = found.clone();
        self.settings.save();
        self.updates.found = found;
        cx.notify();
    }

    /// The green badge at the right end of the status bar, while there is an update.
    pub(super) fn update_badge(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        self.updates.found.as_ref()?;
        let p = palette(cx);
        Some(tid(
            "update-badge",
            div()
                .id("update-badge")
                .flex_shrink_0()
                .h_flex()
                .gap_1()
                .px_1p5()
                .rounded(px(4.))
                .cursor_pointer()
                // Every theme keeps its green readable on a panel, so the reverse is too.
                .bg(p.ok)
                .text_color(p.panel)
                .hover(|d| d.bg(p.ok.opacity(0.85)))
                .child(icon(IconName::ArrowDownToLine).xsmall())
                .child(t!("updates-badge"))
                .on_click(cx.listener(|this, _, _, cx| this.show_update(cx))),
        ))
    }

    /// Opens the way to update: the OS updater's window, or on Linux the Update sheet.
    fn show_update(&mut self, cx: &mut Context<Self>) {
        if self.updates.native {
            platform::updater_check();
            return;
        }
        let release = self.updates.found.as_ref().and_then(|f| f.release.as_ref());
        let Some(release) = release else { return };
        if !self.updates.pinned {
            self.updates.steps = Some((release.clone(), updates::steps_here(release)));
        }
        self.updates.copied = false;
        self.sheet = Some(Sheet::Update);
        cx.notify();
    }

    /// The sheet that says how to update a copy that no updater updates.
    pub(super) fn update_sheet(&self, cx: &mut Context<Self>) -> Div {
        let Some((release, steps)) = self.updates.steps.clone() else {
            return div();
        };
        let how = match steps.install {
            Install::Homebrew => t!("updates-how-homebrew"),
            Install::SystemPackage => t!("updates-how-deb"),
            Install::AppImage => t!("updates-how-appimage"),
            _ => t!("updates-how-other"),
        };
        let text = |s: String| div().text_role(TextRole::Body, cx).child(s);
        // The first step is the main button: the download, else the command, else the page.
        let kind = |first: bool| match first {
            true => ButtonKind::Primary,
            false => ButtonKind::Secondary,
        };
        let page = release.url.clone();
        let mut buttons = div().h_flex().justify_end().gap_2().pt_2().child(tid(
            "update-page",
            button(
                "update-page",
                kind(steps.command.is_none()),
                ButtonSize::Small,
                cx,
            )
            .label(t!("updates-page"))
            .on_click(move |_, _, cx| cx.open_url(&page)),
        ));
        if let Some(command) = steps.command.clone() {
            let (glyph, label) = match self.updates.copied {
                true => (IconName::Check, t!("host-compat-copied")),
                false => (IconName::Copy, t!("host-compat-copy")),
            };
            buttons = buttons.child(tid(
                "update-copy",
                button(
                    "update-copy",
                    kind(steps.download.is_none()),
                    ButtonSize::Small,
                    cx,
                )
                .icon(icon(glyph))
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                    this.updates.copied = true;
                    this.status = t!("host-compat-copied");
                    cx.notify();
                })),
            ));
        }
        if let Some(url) = steps.download {
            buttons = buttons.child(tid(
                "update-download",
                button(
                    "update-download",
                    ButtonKind::Primary,
                    ButtonSize::Small,
                    cx,
                )
                .icon(icon(IconName::ArrowDownToLine))
                .label(t!("updates-download"))
                .on_click(move |_, _, cx| cx.open_url(&url)),
            ));
        }
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(text(t!(
                "updates-versions",
                version = release.version,
                ours = updates::VERSION
            )))
            .child(text(how))
            .when_some(steps.command, |d, command| {
                d.child(command_box("update-command", command, cx))
                    .child(text(t!("updates-then-restart")))
            })
            .child(buttons)
    }

    /// Test hook: as if a check found an update, for a copy installed as `how` says.
    pub fn pin_update_found(&mut self, how: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let install = match how {
            "none" => {
                self.set_update_found(None, cx);
                return Ok(());
            }
            "homebrew" => Install::Homebrew,
            "deb" => Install::SystemPackage,
            "appimage" => Install::AppImage,
            "other" => Install::Unknown,
            _ => return Err("update-found none|homebrew|deb|appimage|other".into()),
        };
        let at = "https://github.com/narrowstacks/flexdrum/releases";
        let release = Release {
            version: "9.0.0".into(),
            url: format!("{at}/tag/v9.0.0"),
            file: Some(format!(
                "{at}/download/v9.0.0/Flexdrum-9.0.0-linux-x86_64.AppImage"
            )),
        };
        let old = std::path::Path::new("/home/ana/Applications/Flexdrum.AppImage");
        let steps = updates::steps(&release, install, Some(old), "x86_64");
        self.updates.steps = Some((release.clone(), steps));
        self.updates.pinned = true;
        self.set_update_found(Some(Found::new(Some(release))), cx);
        Ok(())
    }

    /// The part of the state dump about updates.
    pub(super) fn update_state(&self) -> String {
        let steps = self.updates.steps.as_ref();
        format!(
            "update: found={} install={:?} copied={}\n",
            self.updates.found.is_some(),
            steps.map(|(_, s)| s.install),
            self.updates.copied
        )
    }

    fn toggle_auto_updates(&mut self, cx: &mut Context<Self>) {
        self.settings.check_updates = !self.settings.check_updates;
        platform::updater_set_auto(self.settings.check_updates);
        self.save_settings(cx);
    }

    /// The Updates part of the About sheet.
    pub(super) fn updates_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        if !self.updates_available() {
            return div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(t!("updates-none"))
                .into_any_element();
        }
        let found = self.updates.found.as_ref().and_then(|f| f.release.clone());
        let note = match &self.updates.last {
            _ if self.updates.checking => Some((Status::Busy, t!("updates-checking"))),
            Some(Outcome::Available(r)) => Some((
                Status::Ok,
                t!("updates-available", version = r.version.to_string()),
            )),
            Some(Outcome::UpToDate) => Some((Status::Ok, t!("updates-up-to-date"))),
            Some(Outcome::Failed(e)) => {
                Some((Status::Error, t!("updates-failed", error = e.to_string())))
            }
            None => found.as_ref().map(|r| {
                (
                    Status::Ok,
                    t!("updates-available", version = r.version.to_string()),
                )
            }),
        };
        div()
            .v_flex()
            .items_center()
            .gap_2()
            .pt_2()
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(tid(
                        "about-check-updates",
                        button(
                            "about-check-updates",
                            ButtonKind::Secondary,
                            ButtonSize::Small,
                            cx,
                        )
                        .icon(icon(IconName::RefreshCw))
                        .label(t!("updates-check"))
                        .on_click(cx.listener(|this, _, _, cx| this.check_for_updates(true, cx))),
                    ))
                    .when_some(found, |d, r| {
                        d.child(tid(
                            "about-download-update",
                            button(
                                "about-download-update",
                                ButtonKind::Primary,
                                ButtonSize::Small,
                                cx,
                            )
                            .icon(icon(IconName::ArrowDownToLine))
                            .label(t!("updates-get", version = r.version.to_string()))
                            .on_click(cx.listener(|this, _, _, cx| this.show_update(cx))),
                        ))
                    }),
            )
            .when_some(note, |d, (mark, text)| {
                d.child(status_caption(mark, text, cx))
            })
            .child(tid(
                "about-auto-updates",
                switch("about-auto-updates", cx)
                    .label(t!("updates-auto"))
                    .checked(self.settings.check_updates)
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_auto_updates(cx))),
            ))
            .into_any_element()
    }
}
