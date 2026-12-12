//! Scanner firmware onboarding: the first-run sheet that sends the user to Hasselblad's FlexColor
//! download and imports the firmware from it, and the Scanner firmware rows in Settings >
//! Scanning. A real scanner connects only once a checked set is stored; the simulator needs none.

use std::path::PathBuf;

use flextight::firmware::import::{self, Installed};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::pick::{PickKind, pick_path};
use super::prefs::config_dir;
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::session::{Command, Source};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button};

/// Where the imported firmware is kept (Firmware in the config folder).
pub(super) fn firmware_root() -> PathBuf {
    config_dir().firmware_root()
}

/// `FLEXDRUM_SKIP_ONBOARDING` (any value but 0) keeps the first-run sheet closed; the UI test
/// harness sets it so scripts start on the bare window.
fn skip_onboarding() -> bool {
    std::env::var_os("FLEXDRUM_SKIP_ONBOARDING").is_some_and(|v| v != "0")
}

/// What the app knows about the stored firmware and a running import.
#[derive(Default)]
pub(super) struct FirmwareUi {
    pub installed: Option<Installed>,
    /// The stored set is damaged, or the last import failed.
    pub error: Option<String>,
    /// What a running import is reading.
    pub importing: Option<String>,
}

impl FirmwareUi {
    pub fn load() -> FirmwareUi {
        let mut ui = FirmwareUi::default();
        ui.reload();
        ui
    }

    fn reload(&mut self) {
        match import::installed(&firmware_root()) {
            Ok(i) => {
                self.installed = i;
                self.error = None;
            }
            Err(e) => {
                self.installed = None;
                self.error = Some(t!("firmware-damaged", error = e.to_string()));
            }
        }
    }

    /// A checked set is stored, so a real scanner may connect.
    pub fn ready(&self) -> bool {
        self.installed.is_some()
    }

    /// One line for the harness's state text.
    pub fn debug_line(&self) -> String {
        let set = match &self.installed {
            Some(i) => {
                let m = &i.manifest;
                let versions: Vec<&str> = m.files.iter().map(|f| f.version.as_str()).collect();
                format!("{} {}", m.status(), versions.join(" "))
            }
            None => "none".into(),
        };
        format!(
            "firmware: {set}\nfirmware importing: {:?}\nfirmware error: {:?}\nreal scanner: {}\n",
            self.importing,
            self.error,
            if self.ready() {
                "enabled"
            } else {
                "needs firmware"
            }
        )
    }
}

enum Msg {
    Progress(String),
    Done(Result<(), String>),
}

impl Workspace {
    /// Opens the welcome guide on the first launch without firmware (not under the harness).
    /// Someone who saw the firmware sheet before does not get the guide on their own: Help and
    /// Settings open it.
    pub(super) fn first_run_firmware(&mut self) {
        if self.fw.ready() || self.settings.firmware_intro_seen || skip_onboarding() {
            return;
        }
        self.settings.firmware_intro_seen = true;
        self.settings.save();
        self.sheet = Some(Sheet::Setup);
    }

    /// Connects a real scanner, or asks for the firmware first when none is stored.
    pub(super) fn connect_device(
        &mut self,
        scanner: flextight::Candidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fw.ready() {
            self.session.send(Command::Connect(Source::Device(scanner)));
        } else {
            self.status = t!("status-firmware-needed");
            self.open_sheet(Sheet::Firmware, window, cx);
        }
        cx.notify();
    }

    /// The simulator needs no firmware: connecting it closes the firmware sheet.
    pub(super) fn simulator_connected(&mut self) {
        if self.sheet == Some(Sheet::Firmware) {
            self.sheet = None;
        }
    }

    pub(super) fn choose_firmware_source(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::FilesOrFolders,
            &t!("library-import-button"),
            |w, path, cx| w.import_firmware(path, cx),
        );
    }

    /// Imports the firmware from a FlexColor download or install in the background.
    pub fn import_firmware(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.fw.importing.is_some() {
            return;
        }
        self.fw.importing = Some(t!("firmware-starting"));
        self.fw.error = None;
        let (tx, rx) = async_channel::unbounded();
        let root = firmware_root();
        cx.background_executor()
            .spawn(async move {
                let done = import::import(&path, &root, &mut |m: &str| {
                    let _ = tx.send_blocking(Msg::Progress(m.into()));
                })
                .map(|_| ())
                .map_err(|e| e.to_string());
                let _ = tx.send_blocking(Msg::Done(done));
            })
            .detach();
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                let _ = this.update(cx, |w, cx| {
                    match msg {
                        Msg::Progress(m) => w.fw.importing = Some(m),
                        Msg::Done(result) => {
                            w.fw.importing = None;
                            w.fw.reload();
                            match result {
                                Ok(()) => {
                                    w.status = match &w.fw.installed {
                                        Some(i) => {
                                            t!("status-firmware", status = i.manifest.status())
                                        }
                                        None => t!("status-firmware-imported"),
                                    };
                                }
                                Err(e) => w.fw.error = Some(e),
                            }
                            w.setup_firmware_imported(cx);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// The stored set, a running import or the last error, with an icon.
    pub(super) fn firmware_status(&self, cx: &App) -> Div {
        let p = palette(cx);
        let line = |name: IconName, color: Hsla, text: String| {
            div()
                .h_flex()
                .items_start()
                .gap_2()
                .child(icon(name).small().text_color(color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_role(TextRole::Body, cx)
                        .child(text),
                )
        };
        let mut out = div().v_flex().gap_1p5();
        if let Some(step) = &self.fw.importing {
            return out.child(line(
                IconName::LoaderCircle,
                p.muted,
                t!("firmware-step", step = step.clone()),
            ));
        }
        if let Some(e) = &self.fw.error {
            out = out.child(line(IconName::CircleX, p.danger, e.clone()));
        }
        match &self.fw.installed {
            Some(inst) => {
                let m = &inst.manifest;
                let color = if m.verified() { p.ok } else { p.warn };
                let files: Vec<String> = m
                    .files
                    .iter()
                    .map(|f| format!("{} {}", f.name, f.version))
                    .collect();
                out = out
                    .child(line(
                        if m.verified() {
                            IconName::CircleCheck
                        } else {
                            IconName::TriangleAlert
                        },
                        color,
                        t!(
                            "firmware-installed",
                            status = m.status().to_lowercase(),
                            files = files.join(", ")
                        ),
                    ))
                    .child(
                        div()
                            .pl_6()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(t!("firmware-from", source = m.source.to_string())),
                    );
                for w in &m.warnings {
                    out = out.child(
                        div()
                            .pl_6()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.warn)
                            .child(w.clone()),
                    );
                }
            }
            None if self.fw.error.is_none() => {
                out = out.child(line(IconName::Info, p.muted, t!("firmware-none")));
            }
            None => {}
        }
        out
    }

    pub(super) fn download_button(id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        tid(
            id,
            button(id, ButtonKind::Secondary, ButtonSize::Small, cx)
                .icon(icon(IconName::HardDriveDownload))
                .label(t!("firmware-open-downloads"))
                .tooltip(import::DOWNLOAD_PAGE)
                .on_click(cx.listener(|_, _, _, cx| cx.open_url(import::DOWNLOAD_PAGE))),
        )
    }

    /// The onboarding sheet: where to get FlexColor, importing it, and the result.
    pub(super) fn firmware_sheet(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let busy = self.fw.importing.is_some();
        let step = |n: &str, title: &str, body: &str, control: AnyElement| {
            div()
                .h_flex()
                .items_start()
                .gap_3()
                .py_2()
                .child(
                    div()
                        .size(px(22.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(p.accent_soft)
                        .text_color(p.accent_text)
                        .text_role_with(TextRole::Caption, &p)
                        .numeric()
                        .font_semibold()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(n.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_role_with(TextRole::Title, &p)
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .text_role_with(TextRole::Caption, &p)
                                .text_color(p.muted)
                                .child(body.to_string()),
                        )
                        .child(div().pt_1().h_flex().child(control)),
                )
        };
        let ready = self.fw.ready();
        div()
            .v_flex()
            .gap_1()
            .pt_3()
            .child(
                div()
                    .text_role(TextRole::Body, cx)
                    .child(t!("firmware-intro")),
            )
            .child(step(
                "1",
                &t!("firmware-download"),
                &t!("firmware-download-note"),
                Self::download_button("fw-download", cx).into_any_element(),
            ))
            .child(step(
                "2",
                &t!("firmware-import"),
                &t!("firmware-import-note"),
                tid(
                    "fw-choose",
                    button("fw-choose", ButtonKind::Primary, ButtonSize::Small, cx)
                        .icon(icon(IconName::FolderOpen))
                        .label(if ready {
                            t!("firmware-import-again")
                        } else {
                            t!("firmware-choose-installer")
                        })
                        .unavailable(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.choose_firmware_source(cx))),
                )
                .into_any_element(),
            ))
            .child(
                div()
                    .mt_1()
                    .p_3()
                    .rounded(px(8.))
                    .bg(p.raised)
                    .child(self.firmware_status(cx)),
            )
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .pt_3()
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(t!("firmware-simulator-note")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .when(!ready, |d| {
                                d.child(tid(
                                    "fw-sim",
                                    button("fw-sim", ButtonKind::Secondary, ButtonSize::Small, cx)
                                        .icon(icon(IconName::Cpu))
                                        .label(t!("firmware-use-simulator"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.session.send(Command::Connect(Source::Simulator));
                                            this.close_sheet(window, cx);
                                        })),
                                ))
                            })
                            .child(tid(
                                "fw-done",
                                button(
                                    "fw-done",
                                    if ready {
                                        ButtonKind::Primary
                                    } else {
                                        ButtonKind::Secondary
                                    },
                                    ButtonSize::Small,
                                    cx,
                                )
                                .label(if ready {
                                    t!("firmware-done")
                                } else {
                                    t!("firmware-later")
                                })
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                                ),
                            )),
                    ),
            )
    }

    /// Settings > Scanning: what is stored, with import, reveal and download.
    pub(super) fn firmware_prefs(&mut self, cx: &mut Context<Self>) -> Div {
        let dir = self.fw.installed.as_ref().map(|i| i.dir.clone());
        // Three buttons once a set is stored: wrap them, or the last one is cut off in a narrow pane.
        let buttons = div()
            .h_flex()
            .flex_wrap()
            .gap_2()
            .child(tid(
                "pref-fw-import",
                button(
                    "pref-fw-import",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .icon(icon(IconName::FolderOpen))
                .label(if self.fw.ready() {
                    t!("firmware-reimport")
                } else {
                    t!("library-import")
                })
                .on_click(
                    cx.listener(|this, _, window, cx| this.open_sheet(Sheet::Firmware, window, cx)),
                ),
            ))
            .when_some(dir, |d, dir| {
                d.child(tid(
                    "pref-fw-reveal",
                    button(
                        "pref-fw-reveal",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(crate::i18n::reveal_label())
                    .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&dir))),
                ))
            })
            .child(Self::download_button("pref-fw-download", cx));
        div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-firmware-group"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-scanner-firmware"),
                Some(t!("prefs-firmware-group", "info")),
                self.firmware_status(cx),
                Some(buttons.into_any_element()),
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-welcome-guide"),
                Some(t!("prefs-welcome-guide", "info")),
                div().h_flex().child(tid(
                    "pref-welcome-guide",
                    button(
                        "pref-welcome-guide",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .label(t!("prefs-welcome-guide-button"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_setup(window, cx))),
                )),
                None,
                cx,
            ))
    }
}
