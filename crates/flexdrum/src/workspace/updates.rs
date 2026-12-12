//! Software updates in the window: starts the OS's updater (Sparkle, WinSparkle), or on Linux
//! runs `crate::updates`' own check, and draws the Updates part of the About sheet. The rules
//! (feed parsing, versions, when a check is due) live in `crate::updates`.

use std::sync::OnceLock;

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::platform;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::updates::{self, Outcome};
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
}

/// The updater asked the app to quit (WinSparkle, from its own thread).
static QUIT: OnceLock<async_channel::Sender<()>> = OnceLock::new();

fn updater_quit() {
    if let Some(tx) = QUIT.get() {
        let _ = tx.try_send(());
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
        if let Some(&native) = NATIVE.get() {
            self.updates.native = native;
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        if QUIT.set(tx).is_ok() {
            cx.spawn(async move |_, cx| {
                while rx.recv().await.is_ok() {
                    cx.update(super::tasks::request_quit);
                }
            })
            .detach();
        }
        self.updates.native =
            platform::updater_start(&feed, key, self.settings.check_updates, updater_quit);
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
                        w.status = t!("updates-available-status", version = r.version.to_string());
                    }
                    Outcome::UpToDate if user => w.status = t!("updates-up-to-date-status"),
                    Outcome::Failed(e) => {
                        log::warn!("updates: {e}");
                        if user {
                            w.status = t!("updates-failed-status", error = e.to_string());
                        }
                    }
                    Outcome::UpToDate => {}
                }
                w.updates.last = Some(outcome);
                cx.notify();
            })
            .ok();
        })
        .detach();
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
        let found = match &self.updates.last {
            Some(Outcome::Available(r)) => Some(r.clone()),
            _ => None,
        };
        let note = match &self.updates.last {
            _ if self.updates.checking => Some(t!("updates-checking")),
            Some(Outcome::Available(r)) => {
                Some(t!("updates-available", version = r.version.to_string()))
            }
            Some(Outcome::UpToDate) => Some(t!("updates-up-to-date")),
            Some(Outcome::Failed(e)) => Some(t!("updates-failed", error = e.to_string())),
            None => None,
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
                            .label(t!("updates-download", version = r.version.to_string()))
                            .tooltip(r.url.clone())
                            .on_click(move |_, _, cx| cx.open_url(&r.url)),
                        ))
                    }),
            )
            .when_some(note, |d, n| {
                d.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(n),
                )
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
