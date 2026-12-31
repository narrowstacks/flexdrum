//! Linux: nothing lets this user open a scanner until a udev rule does. The `.deb` installs it;
//! Homebrew, the AppImage and a build from source cannot, because that needs root. While it is
//! missing, the toolbar, the welcome guide and Settings > Connect show the command that installs it.

use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme, Sizable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// Installs what the `.deb` does. The same command as in `docs/help/troubleshooting.md`.
const COMMAND: &str = "curl -fsSL https://raw.githubusercontent.com/narrowstacks/flexdrum/main/packaging/linux/scanner-access.sh | sudo sh";

/// Width of the text in the toolbar's card.
const CARD_W: f32 = 380.;

#[derive(Default)]
pub(super) struct ScannerAccess {
    /// No udev rule lets this user open a scanner.
    missing: bool,
    /// Copy Command was clicked: its label says so.
    copied: bool,
    /// Test hook: `missing` is as the test set it, not as this computer is.
    pinned: bool,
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
            self.search.ended = Some(t!("scanner-access-done"));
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

    /// The command is of use: the rule is missing, and no scanner opened without it.
    fn needs_scanner_access(&self) -> bool {
        self.access.missing && !self.devices.iter().any(|d| !d.simulated)
    }

    fn copy_access_command(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(COMMAND.into()));
        self.access.copied = true;
        self.status = t!("host-compat-copied");
        cx.notify();
    }

    /// What to do, the command and Copy Command. `hide` adds the button that takes the reminder out
    /// of the toolbar.
    fn access_steps(&self, id: &str, hide: bool, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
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
                .on_click(cx.listener(|this, _, _, cx| this.copy_access_command(cx))),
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
                            .child(t!("scanner-access-title")),
                    ),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("scanner-access-body")),
            )
            .child(command_box(format!("{id}-command"), COMMAND, cx))
            .child(buttons)
    }

    /// The card for a page about scanners, while access is missing. `id` is unique in the window.
    pub(in crate::workspace) fn access_card(
        &self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = palette(cx);
        self.needs_scanner_access().then(|| {
            let steps = self.access_steps(id, false, cx);
            tid(id.to_string(), steps.p_3().rounded(px(8.)).bg(p.raised))
        })
    }

    /// The toolbar's button, where the scanners show, with the same steps in a popover. A person
    /// who scans on another computer does not need it, and it can be hidden.
    pub(super) fn access_toolbar_button(&self, cx: &mut Context<Self>) -> Option<Popover> {
        let network = self.settings.network.current_scanner().is_some();
        if !self.needs_scanner_access() || network || self.settings.scanner_access_hidden {
            return None;
        }
        let trigger = button(
            "access-button",
            ButtonKind::Secondary,
            ButtonSize::Small,
            cx,
        )
        .icon(icon(IconName::TriangleAlert).text_color(palette(cx).warn))
        .label(t!("scanner-access-title"));
        let this = cx.entity();
        Some(
            Popover::new("access-popover")
                .trigger(trigger)
                .content(move |_, _, cx| {
                    let steps = this.update(cx, |w, cx| w.access_steps("access", true, cx));
                    steps.w(px(CARD_W))
                }),
        )
    }

    /// The part of the state dump about access.
    pub(super) fn access_state(&self) -> String {
        format!(
            "scanner access: missing={} copied={}\n",
            self.access.missing, self.access.copied
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn help_gives_the_same_command() {
        let help = include_str!("../../../../docs/help/troubleshooting.md");
        assert!(help.lines().any(|line| line == super::COMMAND));
    }
}
