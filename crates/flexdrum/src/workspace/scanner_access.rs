//! Linux: nothing lets this user open a scanner until a udev rule does. The `.deb` installs it;
//! Homebrew, the AppImage and a build from source cannot, because that needs root. While it is
//! missing, the toolbar, the welcome guide and Settings > Connect show the command that installs it.
//! A scanner host on Linux can lack the same, and they show the command to run there.

use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme, Sizable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::session::StepError;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Status, button};

/// Installs what the `.deb` does. The same command as in `docs/help/troubleshooting.md`.
const COMMAND: &str = "curl -fsSL https://raw.githubusercontent.com/narrowstacks/flexdrum/main/packaging/linux/scanner-access.sh | sudo sh";

/// The same on a scanner host, also for a `flexctl serve` over SSH or as a service. The same
/// command as in `docs/help/network-host.md`.
const HOST_COMMAND: &str = "curl -fsSL https://raw.githubusercontent.com/narrowstacks/flexdrum/main/packaging/linux/scanner-access.sh | sudo sh -s -- --host";

/// Width of the text in the toolbar's card.
const CARD_W: f32 = 380.;

#[derive(Default)]
pub(super) struct ScannerAccess {
    /// No udev rule lets this user open a scanner.
    missing: bool,
    /// The scanner host said that Linux does not let it search for its scanner or use it.
    host: bool,
    /// Copy Command was clicked: its label says so.
    copied: bool,
    /// Test hook: `missing` is as the test set it, not as this computer is.
    pinned: bool,
    /// Why the last connection to a scanner or a scanner host failed, until another starts.
    pub(super) failed: Option<String>,
    /// It failed because the scanner host found no scanner.
    pub(super) no_scanner: bool,
}

/// A command for a terminal, in a frame.
pub(super) fn command_box(
    id: impl std::fmt::Display,
    command: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    let p = palette(cx);
    tid(id, div())
        .px_2()
        .py_1p5()
        .rounded(px(6.))
        .bg(p.app)
        .border_1()
        .border_color(p.border)
        .font_family(cx.theme().mono_font_family.clone())
        .text_role(TextRole::Caption, cx)
        .child(command.into())
        .into_any_element()
}

impl Workspace {
    /// Looks for the udev rule again, in the background.
    pub(super) fn check_scanner_access(&self, cx: &mut Context<Self>) {
        if self.access.pinned {
            return;
        }
        let check = cx
            .background_executor()
            .spawn(async { flextight::transport::access_rule_missing() });
        cx.spawn(async move |this, cx| {
            let missing = check.await;
            let _ = this.update(cx, |w, cx| {
                if !w.access.pinned {
                    w.set_access_missing(missing, cx);
                }
            });
        })
        .detach();
    }

    /// The person comes back to the window, possibly from the terminal.
    pub(super) fn recheck_scanner_access(&self, cx: &mut Context<Self>) {
        if self.access.missing {
            self.check_scanner_access(cx);
        }
    }

    fn set_access_missing(&mut self, missing: bool, cx: &mut Context<Self>) {
        if self.access.missing == missing {
            return;
        }
        self.access.missing = missing;
        self.access.copied = false;
        // A search that runs, or that found a scanner, has its own message.
        if !missing && !self.search.looking && self.devices.is_empty() {
            self.search.ended = Some((Status::Ok, t!("scanner-access-done")));
            if self.connected.is_none() {
                self.status = t!("scanner-access-done");
            }
        }
        cx.notify();
    }

    /// Test hook: as if the udev rule was missing, or not.
    pub fn pin_scanner_access(&mut self, missing: bool, cx: &mut Context<Self>) {
        if !self.access.pinned {
            // Forget what the check at the start found on this computer.
            self.access = ScannerAccess {
                pinned: true,
                ..ScannerAccess::default()
            };
        }
        self.set_access_missing(missing, cx);
    }

    /// A connection starts or is there, or failed with `error`.
    pub(super) fn host_access(&mut self, error: Option<&StepError>) {
        self.access.failed =
            error.map(|e| crate::labels::step_error(crate::session::Step::Connect, e));
        self.access.no_scanner = matches!(error, Some(StepError::NoScannerOnHost));
        self.access.host = matches!(
            error,
            Some(StepError::HostMayNotSearch | StepError::HostMayNotUse)
        );
        self.access.copied = false;
    }

    /// The command is for the scanner host, which is the scanner in Settings.
    fn host_needs_access(&self) -> bool {
        self.access.host && !self.sharing.used && self.settings.network.current_scanner().is_some()
    }

    /// Test hook: as if the scanner host refused the connection with `error`.
    pub fn refuse_host_access(&mut self, error: StepError, cx: &mut Context<Self>) {
        let during = crate::session::Step::Connect;
        self.on_event(crate::session::Event::Error { during, error }, cx);
    }

    /// The command is of use: the rule is missing, and no scanner opened without it.
    fn needs_scanner_access(&self) -> bool {
        self.access.missing && !self.devices.iter().any(|d| !d.simulated)
    }

    fn copy_access_command(&mut self, command: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(command.into()));
        self.access.copied = true;
        self.status = t!("host-compat-copied");
        cx.notify();
    }

    /// What to do, on the scanner host or on this computer, the command and Copy Command. `hide` adds the button that takes the reminder out
    /// of the toolbar.
    fn access_steps(&self, id: &str, host: bool, hide: bool, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let (title, body, command) = match host {
            true => (
                t!("scanner-access-host-title"),
                t!("scanner-access-host-body"),
                HOST_COMMAND,
            ),
            false => (
                t!("scanner-access-title"),
                t!("scanner-access-body"),
                COMMAND,
            ),
        };
        let copy = SharedString::from(format!("{id}-copy"));
        let label = match self.access.copied {
            true => t!("host-compat-copied"),
            false => t!("host-compat-copy"),
        };
        let mut buttons = div().h_flex().gap_2().child(tid(
            copy.clone(),
            button(copy, ButtonKind::Primary, ButtonSize::Small, cx)
                .icon(icon(match self.access.copied {
                    true => IconName::Check,
                    false => IconName::Copy,
                }))
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.copy_access_command(command, cx))),
        ));
        if hide {
            let id = SharedString::from(format!("{id}-hide"));
            buttons = buttons.child(tid(
                id.clone(),
                button(id, ButtonKind::Ghost, ButtonSize::Small, cx)
                    .label(t!("scanner-access-hide"))
                    .tooltip(t!("scanner-access-hide", "tooltip"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.scanner_access_hidden = true;
                        this.save_settings(cx);
                    })),
            ));
        }
        div()
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(icon(IconName::TriangleAlert).small().text_color(p.warn))
                    .child(
                        div()
                            .text_role(TextRole::Label, cx)
                            .font_semibold()
                            .child(title),
                    ),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(body),
            )
            .child(command_box(format!("{id}-command"), command, cx))
            .child(buttons)
    }

    /// The card for a page about scanners, while access is missing. `id` is unique in the window.
    /// With `network` the page is also about scanner hosts, and one that needs setup comes first.
    pub(in crate::workspace) fn access_card(
        &self,
        id: &str,
        network: bool,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = palette(cx);
        let host = network && self.host_needs_access();
        (host || self.needs_scanner_access()).then(|| {
            let steps = self.access_steps(id, host, false, cx);
            tid(id.to_string(), steps.p_3().rounded(px(8.)).bg(p.raised))
        })
    }

    /// The card for the scanner host alone, while it needs setup.
    pub(in crate::workspace) fn host_access_card(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        (self.host_needs_access())
            .then(|| self.access_card("setup-host-access", true, cx))
            .flatten()
    }

    /// The toolbar's button, where the scanners show, with the same steps in a popover. A person
    /// who scans on another computer does not need it, and it can be hidden; the one for the scanner
    /// host shows until the next connection.
    pub(super) fn access_toolbar_button(&self, cx: &mut Context<Self>) -> Option<Popover> {
        let host = self.host_needs_access();
        let network = self.settings.network.current_scanner().is_some();
        let local = self.needs_scanner_access() && !network && !self.settings.scanner_access_hidden;
        if !host && !local {
            return None;
        }
        let trigger = button(
            "access-button",
            ButtonKind::Secondary,
            ButtonSize::Small,
            cx,
        )
        .icon(icon(IconName::TriangleAlert).text_color(palette(cx).warn))
        .label(match host {
            true => t!("scanner-access-host-title"),
            false => t!("scanner-access-title"),
        });
        let this = cx.entity();
        Some(
            Popover::new("access-popover")
                .trigger(trigger)
                .content(move |_, _, cx| {
                    let steps = this.update(cx, |w, cx| w.access_steps("access", host, !host, cx));
                    steps.w(px(CARD_W))
                }),
        )
    }

    /// The part of the state dump about access.
    pub(super) fn access_state(&self) -> String {
        format!(
            "scanner access: missing={} copied={} host={}\n",
            self.access.missing,
            self.access.copied,
            self.host_needs_access()
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn help_gives_the_same_command() {
        let help = include_str!("../../../../docs/help/troubleshooting.md");
        assert!(help.lines().any(|line| line == super::COMMAND));
        let help = include_str!("../../../../docs/help/network-host.md");
        assert!(help.lines().any(|line| line.trim() == super::HOST_COMMAND));
    }
}
