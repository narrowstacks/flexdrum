//! When the scanner host and this app cannot work together: the sheet that says which one to
//! update and how (the host's command, Update Host, or this app's Check for Updates). The rules
//! are in `flextight_remote::compat`; [`advice`] picks what the sheet offers.

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use flexdrum_session::remote::compat::{Install, Mismatch, Update};
use flexdrum_session::remote::update::{self, Refusal, UpdateError};

use super::testid::tid;
use super::{Sheet, Workspace};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// What the sheet offers for a mismatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Advice {
    /// Run this command on the host; with `remote`, Update Host can run it from here.
    Command { command: &'static str, remote: bool },
    /// The host's flexctl is in Flexdrum there: its Check for Updates.
    HostApp,
    /// A package (.deb or AppImage) on the host: install the new one from the releases page.
    HostPackage,
    /// A host too old to say how it was installed.
    HostUnknown,
    /// This app is the older one: its own Check for Updates.
    ThisApp,
}

/// What to offer for `m`.
pub(in crate::workspace) fn advice(m: &Mismatch) -> Advice {
    if m.update() == Update::App {
        return Advice::ThisApp;
    }
    match m.host.as_ref().map(|h| h.install) {
        Some(Install::Standalone) => Advice::Command {
            command: "flexctl self-update",
            remote: true,
        },
        Some(i @ Install::Homebrew) => Advice::Command {
            command: i.update_command().unwrap_or_default(),
            remote: false,
        },
        Some(Install::App) => Advice::HostApp,
        Some(Install::SystemPackage | Install::AppImage) => Advice::HostPackage,
        Some(Install::Unknown) | None => Advice::HostUnknown,
    }
}

/// The status line for a mismatch.
pub(in crate::workspace) fn status(m: &Mismatch) -> String {
    match (m.update(), &m.feature) {
        (Update::Host, Some(_)) => t!("host-compat-status-feature"),
        (Update::Host, None) => t!("host-compat-status-host-old"),
        (Update::App, _) => t!("host-compat-status-app-old"),
    }
}

/// The text for Update Host's outcome.
fn outcome_text(r: &Result<String, UpdateError>) -> String {
    match r {
        Ok(_) => t!("host-compat-updated"),
        Err(UpdateError::Refused(r)) => match r.why {
            Refusal::Off => t!("host-compat-refused-off"),
            Refusal::Busy => t!("host-compat-refused-busy"),
            Refusal::Managed | Refusal::Other => t!("host-compat-refused-managed"),
        },
        Err(UpdateError::NotSupported) => t!("host-compat-not-supported"),
        Err(e) => t!("host-compat-update-failed", error = e.to_string()),
    }
}

/// The sheet's state.
#[derive(Default)]
pub(in crate::workspace) struct HostCompat {
    pub mismatch: Option<Mismatch>,
    /// Update Host is running.
    updating: bool,
    /// What Update Host said last.
    outcome: Option<String>,
}

impl Workspace {
    /// Shows the sheet for `m` (a connection the host and this app cannot make).
    pub(in crate::workspace) fn host_incompatible(&mut self, m: Mismatch) {
        self.status = status(&m);
        self.host_compat = HostCompat {
            mismatch: Some(m),
            ..HostCompat::default()
        };
        self.sheet = Some(Sheet::HostCompat);
    }

    /// Update Host: asks the host in the settings to update its flexctl.
    fn update_host(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(host)) = super::network::remote_host(&self.settings.network) else {
            return;
        };
        if self.host_compat.updating {
            return;
        }
        self.host_compat.updating = true;
        self.host_compat.outcome = None;
        self.status = t!("host-compat-updating");
        cx.notify();
        let task = cx.background_spawn(async move { update::update_host(&host) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            if let Err(e) = &r {
                log::warn!("Update Host: {e}");
            }
            this.update(cx, |w, cx| {
                let text = outcome_text(&r);
                w.host_compat.updating = false;
                w.host_compat.outcome = Some(text.clone());
                w.status = text;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The sheet that says which end to update, and how.
    pub(in crate::workspace) fn host_compat_sheet(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(m) = &self.host_compat.mismatch else {
            return div();
        };
        let host_version = m.host_version().to_string();
        let what = match (m.update(), &m.feature) {
            (Update::Host, Some(_)) => t!("host-compat-feature", version = host_version),
            (Update::Host, None) => t!("host-compat-host-old", version = host_version),
            (Update::App, _) => t!(
                "host-compat-app-old",
                version = host_version,
                ours = crate::updates::VERSION
            ),
        };
        let advice = advice(m);
        let how = match advice {
            Advice::Command { remote: true, .. } => t!("host-compat-how-command-remote"),
            Advice::Command { remote: false, .. } => t!("host-compat-how-command"),
            Advice::HostApp => t!("host-compat-how-host-app"),
            Advice::HostPackage => t!("host-compat-how-package"),
            Advice::HostUnknown => t!("host-compat-how-unknown"),
            Advice::ThisApp => t!("host-compat-how-this-app"),
        };
        let mut buttons = div().h_flex().justify_end().gap_2().pt_2();
        if let Advice::Command { command, .. } = advice {
            buttons = buttons.child(tid(
                "host-compat-copy",
                button(
                    "host-compat-copy",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("host-compat-copy"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()));
                    this.status = t!("host-compat-copied");
                    cx.notify();
                })),
            ));
        }
        if matches!(advice, Advice::HostPackage | Advice::HostUnknown)
            && let Some(url) = crate::updates::releases_page()
        {
            buttons = buttons.child(tid(
                "host-compat-releases",
                button(
                    "host-compat-releases",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("host-compat-releases"))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
            ));
        }
        if let Advice::Command { remote: true, .. } = advice {
            let updating = self.host_compat.updating;
            buttons = buttons.child(tid(
                "host-compat-update-host",
                button(
                    "host-compat-update-host",
                    ButtonKind::Primary,
                    ButtonSize::Small,
                    cx,
                )
                .label(if updating {
                    t!("host-compat-updating-label")
                } else {
                    t!("host-compat-update-host")
                })
                .on_click(cx.listener(|this, _, _, cx| this.update_host(cx))),
            ));
        }
        if advice == Advice::ThisApp && self.updates_available() {
            buttons = buttons.child(tid(
                "host-compat-check-updates",
                button(
                    "host-compat-check-updates",
                    ButtonKind::Primary,
                    ButtonSize::Small,
                    cx,
                )
                .label(t!("host-compat-check-updates"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.check_for_updates(true, cx);
                    // Without the OS updater, the About sheet shows what the check found.
                    if !this.native_updater() {
                        this.open_sheet(Sheet::About, window, cx);
                    }
                })),
            ));
        }
        div()
            .v_flex()
            .gap_2()
            .pt_2()
            .child(div().text_role(TextRole::Body, cx).child(what))
            .child(div().text_role(TextRole::Body, cx).child(how))
            .when_some(
                match advice {
                    Advice::Command { command, .. } => Some(command),
                    _ => None,
                },
                |d, command| {
                    d.child(
                        tid("host-compat-command", div())
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(p.raised)
                            .text_role(TextRole::Body, cx)
                            .child(command),
                    )
                },
            )
            .when_some(self.host_compat.outcome.clone(), |d, o| {
                d.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .child(o),
                )
            })
            .child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::{Advice, advice};
    use flexdrum_session::remote::compat::{HostInfo, Install, Mismatch};

    fn m(theirs: u16, install: Option<Install>) -> Mismatch {
        Mismatch {
            ours: 6,
            theirs,
            host: install.map(|install| HostInfo {
                version: "0.1.0".into(),
                install,
            }),
            feature: None,
        }
    }

    #[test]
    fn the_sheet_offers_what_fits_the_host() {
        assert_eq!(
            advice(&m(5, Some(Install::Standalone))),
            Advice::Command {
                command: "flexctl self-update",
                remote: true
            }
        );
        assert_eq!(
            advice(&m(5, Some(Install::Homebrew))),
            Advice::Command {
                command: "brew upgrade --cask flexctl",
                remote: false
            }
        );
        assert_eq!(advice(&m(5, Some(Install::App))), Advice::HostApp);
        assert_eq!(advice(&m(5, Some(Install::AppImage))), Advice::HostPackage);
        assert_eq!(advice(&m(5, None)), Advice::HostUnknown);
        // A newer host: this app is the one to update, however the host was installed.
        assert_eq!(advice(&m(7, Some(Install::Standalone))), Advice::ThisApp);
    }
}
