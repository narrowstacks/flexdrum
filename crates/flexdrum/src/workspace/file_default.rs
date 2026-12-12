//! The application that opens 3F scans on a double-click: the row in Settings > Export that shows
//! it and makes Flexdrum that application. The per-OS work is `platform::open_scans_here`; the
//! welcome guide (`setup_sheet.rs`) asks the same question.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::platform::{self, ScanDefault};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button};

/// What the app knows about the default application for 3F scans.
#[derive(Default)]
pub(super) struct ScanDefaultUi {
    /// Some(true) when the OS opens 3F scans in Flexdrum; None until checked or when the OS
    /// cannot tell.
    opens_here: Option<bool>,
    /// A check or a change runs in the background.
    busy: bool,
    /// The last change: what the user must do next, or why it failed.
    outcome: Option<Outcome>,
}

enum Outcome {
    UserMustChoose,
    Failed(String),
}

impl ScanDefaultUi {
    /// Some(true) when the OS opens 3F scans in Flexdrum.
    pub(super) fn opens_here(&self) -> Option<bool> {
        self.opens_here
    }

    /// A check or a change runs.
    pub(super) fn busy(&self) -> bool {
        self.busy
    }

    /// The line under the button, if there is one.
    fn note(&self) -> Option<(String, bool)> {
        match &self.outcome {
            Some(Outcome::Failed(e)) => {
                return Some((
                    t!("prefs-output-open-scans-failed", error = e.clone()),
                    true,
                ));
            }
            Some(Outcome::UserMustChoose) if self.opens_here != Some(true) => {
                return Some((t!("prefs-output-open-scans-choose"), false));
            }
            _ => {}
        }
        match self.opens_here {
            Some(true) => Some((t!("prefs-output-open-scans-yes"), false)),
            Some(false) => Some((t!("prefs-output-open-scans-no"), false)),
            None => None,
        }
    }
}

impl Workspace {
    /// Asks the OS again which application opens 3F scans (when Settings > Export shows, and
    /// when the window comes back to the front after the user changed it in the OS settings).
    pub(super) fn check_scan_default(&mut self, cx: &mut Context<Self>) {
        if self.scan_default.busy {
            return;
        }
        let task = cx
            .background_executor()
            .spawn(async { platform::opens_scans() });
        cx.spawn(async move |this, cx| {
            let opens_here = task.await;
            let _ = this.update(cx, |w, cx| {
                w.scan_default.opens_here = opens_here;
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes Flexdrum the application for 3F scans, or opens the OS settings where the user does.
    pub(super) fn open_scans_here(&mut self, cx: &mut Context<Self>) {
        if self.scan_default.busy {
            return;
        }
        self.scan_default.busy = true;
        self.scan_default.outcome = None;
        let task = cx
            .background_executor()
            .spawn(async { (platform::open_scans_here(), platform::opens_scans()) });
        cx.spawn(async move |this, cx| {
            let (result, opens_here) = task.await;
            let _ = this.update(cx, |w, cx| {
                let s = &mut w.scan_default;
                s.busy = false;
                s.opens_here = opens_here;
                s.outcome = match result {
                    Ok(ScanDefault::Set) => None,
                    Ok(ScanDefault::UserMustChoose) => Some(Outcome::UserMustChoose),
                    Err(e) => {
                        log::warn!("default application for 3F scans: {e}");
                        Some(Outcome::Failed(e))
                    }
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The button that makes Flexdrum open 3F scans, and the state under it.
    pub(super) fn scan_default_control(
        &self,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let s = &self.scan_default;
        let done = s.opens_here == Some(true);
        let control = tid(
            "pref-open-scans",
            button(
                "pref-open-scans",
                ButtonKind::Secondary,
                ButtonSize::Small,
                cx,
            )
            .label(if platform::DEFAULT_APP_IN_OS_SETTINGS {
                t!("prefs-output-open-scans-button-windows")
            } else {
                t!("prefs-output-open-scans-button")
            })
            .unavailable(s.busy || done)
            .on_click(cx.listener(|this, _, _, cx| this.open_scans_here(cx))),
        )
        .into_any_element();
        let p = palette(cx);
        let note = s.note().map(|(text, bad)| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(if bad { p.warn } else { p.muted })
                .child(text)
                .into_any_element()
        });
        (control, note)
    }

    /// The Settings > Export row.
    pub(super) fn scan_default_row(&self, cx: &mut Context<Self>) -> Div {
        let (control, note) = self.scan_default_control(cx);
        Self::pref_row_info(
            &t!("prefs-output-open-scans"),
            Some(t!("prefs-output-open-scans", "info")),
            div().h_flex().child(control),
            note,
            cx,
        )
    }
}
