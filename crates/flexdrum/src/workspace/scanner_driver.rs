//! Windows: the driver that makes Windows open a Flextight. Hasselblad's is in the FlexColor
//! download, and the firmware import keeps it (`flextight::firmware::driver`). While Windows has
//! none, Settings > Connect, the firmware sheet and the welcome guide offer to add it.

use flextight::firmware::driver;
use flextight::transport::driver::{self as system, Install};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::firmware::firmware_root;
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Status, Unavailable, button};

#[derive(Default)]
pub(super) struct ScannerDriver {
    /// Windows has no driver package for a Flextight.
    missing: bool,
    /// An import kept Hasselblad's.
    stored: bool,
    /// Windows asks for permission, or adds the driver.
    adding: bool,
    /// Why the last try added nothing, or the import did not keep the driver.
    pub(super) problem: Option<String>,
    /// Test hook: what adding the driver does, in place of asking Windows.
    pinned: Option<Result<Install, String>>,
}

impl Workspace {
    /// Whether an import keeps the driver: on a computer that can use it.
    pub(super) fn imports_driver(&self) -> bool {
        self.driver.pinned.is_some() || system::supported()
    }

    /// Looks in the background whether Windows has a driver, and whether an import kept one.
    pub(super) fn check_scanner_driver(&self, cx: &mut Context<Self>) -> Task<()> {
        if !self.imports_driver() {
            return Task::ready(());
        }
        let pinned = self.driver.pinned.is_some().then_some(self.driver.missing);
        let check = cx.background_executor().spawn(async move {
            let stored = driver::stored(&firmware_root()).unwrap_or_else(|e| {
                log::warn!("the stored scanner driver: {e}");
                None
            });
            (pinned.unwrap_or_else(system::missing), stored.is_some())
        });
        cx.spawn(async move |this, cx| {
            let (missing, stored) = check.await;
            let _ = this.update(cx, |w, cx| {
                if pinned.is_none() && w.driver.pinned.is_some() {
                    return;
                }
                if (w.driver.missing, w.driver.stored) != (missing, stored) {
                    w.driver.missing = missing;
                    w.driver.stored = stored;
                    cx.notify();
                }
            });
        })
    }

    /// Windows has no driver, and no scanner opened without it.
    pub(super) fn needs_scanner_driver(&self) -> bool {
        self.driver.missing && !self.devices.iter().any(|d| !d.simulated)
    }

    /// Gives the stored driver to Windows, which asks for the permission of an administrator.
    fn add_scanner_driver(&mut self, cx: &mut Context<Self>) {
        if self.driver.adding {
            return;
        }
        self.driver.adding = true;
        self.driver.problem = None;
        let pinned = self.driver.pinned.clone();
        let add = cx.background_executor().spawn(async move {
            pinned.unwrap_or_else(|| driver::register(&firmware_root()).map_err(|e| e.to_string()))
        });
        cx.spawn(async move |this, cx| {
            let result = add.await;
            let _ = this.update(cx, |w, cx| w.scanner_driver_added(result, cx));
        })
        .detach();
        cx.notify();
    }

    fn scanner_driver_added(&mut self, result: Result<Install, String>, cx: &mut Context<Self>) {
        self.driver.adding = false;
        let done = match result {
            Ok(Install::Done) => Ok(t!("scanner-driver-done")),
            Ok(Install::RestartNeeded) => Ok(t!("scanner-driver-restart")),
            Ok(Install::NotTrusted) => Err(t!("scanner-driver-not-trusted")),
            Ok(Install::Refused) => Err(t!("scanner-driver-refused")),
            Err(e) => Err(t!("scanner-driver-failed", error = e)),
        };
        match done {
            Ok(text) => {
                self.driver.missing = false;
                self.search.ended = Some((Status::Ok, text.clone()));
                if self.connected.is_none() {
                    self.status = text;
                }
            }
            Err(e) => {
                log::warn!("adding the scanner driver: {e}");
                self.driver.problem = Some(e);
            }
        }
        cx.notify();
    }

    /// The card for a page about scanners, while the driver is missing. `id` is unique in the
    /// window.
    pub(in crate::workspace) fn driver_card(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.needs_scanner_driver() {
            return None;
        }
        let p = palette(cx);
        let add = SharedString::from(format!("{id}-add"));
        let body = match self.driver.stored {
            true => t!("scanner-driver-body"),
            false => t!("scanner-driver-import"),
        };
        let card = div()
            .v_flex()
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .bg(p.raised)
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(icon(IconName::TriangleAlert).small().text_color(p.warn))
                    .child(
                        div()
                            .text_role(TextRole::Label, cx)
                            .font_semibold()
                            .child(t!("scanner-driver-title")),
                    ),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(body),
            )
            .children(self.driver.problem.clone().map(|e| {
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.danger)
                    .child(e)
            }))
            .when(self.driver.stored, |d| {
                d.child(
                    div().h_flex().child(tid(
                        add.clone(),
                        button(add, ButtonKind::Primary, ButtonSize::Small, cx)
                            .label(match self.driver.adding {
                                true => t!("scanner-driver-adding"),
                                false => t!("scanner-driver-add"),
                            })
                            .unavailable(self.driver.adding)
                            .on_click(cx.listener(|this, _, _, cx| this.add_scanner_driver(cx))),
                    )),
                )
            });
        Some(tid(id, card))
    }

    /// Test hook: as if Windows had no scanner driver, and `added` came from adding one.
    pub fn pin_scanner_driver(
        &mut self,
        missing: bool,
        added: Result<Install, String>,
        cx: &mut Context<Self>,
    ) {
        self.driver.missing = missing;
        self.driver.pinned = Some(added);
        self.check_scanner_driver(cx).detach();
        cx.notify();
    }

    /// The part of the state dump about the driver.
    pub(super) fn driver_state(&self) -> String {
        format!(
            "scanner driver: missing={} stored={} problem={:?}\n",
            self.driver.missing, self.driver.stored, self.driver.problem
        )
    }
}
