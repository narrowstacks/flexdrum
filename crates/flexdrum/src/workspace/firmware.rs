//! Scanner firmware onboarding: the first-run sheet that sends the user to Hasselblad's FlexColor
//! download and imports the firmware from it, and the Scanner firmware rows in Settings >
//! Scanning. A real scanner connects only once a checked set is stored; the simulator needs none.
//! A scanner host keeps its own set: when it has none, the app sends the set it imported
//! (`Session::send_firmware`), and a real scanner on the host is usable once the host keeps one.

use std::path::PathBuf;

use flextight::firmware::Kit;
use flextight::firmware::import::{self, Installed, Role, model_names};
use flextight::model::Model;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::help_panel::help_area;
use super::pick::{PickKind, files_or_folders, mixes_files_and_folders, pick_path};
use super::prefs::config_dir;
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::session::HostFirmware;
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
    /// The stored sets, one for each kit, in [`Kit::ALL`] order.
    pub sets: Vec<(Kit, Installed)>,
    /// A stored set is damaged, or the last import failed.
    pub error: Option<String>,
    /// What a running import is reading.
    pub importing: Option<String>,
    /// What the scanner host last said about its firmware; None when no host is the scanner,
    /// or it keeps no firmware or is older than the firmware feature.
    pub host: Option<HostFirmware>,
    /// The set was sent to the host and its answer has not come yet.
    pub sending: bool,
}

impl FirmwareUi {
    pub fn load() -> FirmwareUi {
        let mut ui = FirmwareUi::default();
        ui.reload();
        ui
    }

    fn reload(&mut self) {
        self.sets.clear();
        self.error = None;
        let root = firmware_root();
        for kit in Kit::ALL {
            match import::installed(&root, kit) {
                Ok(i) => self.sets.extend(i.map(|i| (kit, i))),
                Err(e) => self.error = Some(t!("firmware-damaged", error = e.to_string())),
            }
        }
    }

    /// The stored set of `kit`.
    pub fn set(&self, kit: Kit) -> Option<&Installed> {
        self.sets.iter().find(|(k, _)| *k == kit).map(|(_, i)| i)
    }

    /// The kits `models` need that are not stored.
    pub fn missing(&self, models: &[Model]) -> Vec<Kit> {
        let mut kits = Kit::for_models(models);
        kits.retain(|k| self.set(*k).is_none());
        kits
    }

    /// Whether a real scanner of `model` may scan: with the host's set when a host is the
    /// scanner (`remote`), else with this computer's. A host that says nothing about its
    /// firmware is trusted.
    pub fn usable(&self, remote: bool, model: Model) -> bool {
        let kit = Kit::of(model);
        if remote {
            self.host.as_ref().is_none_or(|h| h.ready(kit))
        } else {
            self.set(kit).is_some()
        }
    }

    /// The scanner a host found, as far as it says: an older one without firmware cannot connect,
    /// so its model is known from here only.
    fn host_scanner(&self) -> Option<Model> {
        Model::from_key(self.host.as_ref()?.scanner.as_deref()?)
    }

    /// The host has no set for `model`, takes one, and this computer has one to send.
    pub fn can_send(&self, model: Model) -> bool {
        self.usable(false, model)
            && !self.sending
            && !self.usable(true, model)
            && self.host.as_ref().is_some_and(|h| h.accepts)
    }

    /// "Verified" when the sets of all `models` are, else what the first other one is. None when
    /// one is not stored.
    pub fn status(&self, models: &[Model]) -> Option<&'static str> {
        let sets: Vec<&Installed> = Kit::for_models(models)
            .into_iter()
            .map(|k| self.set(k))
            .collect::<Option<_>>()?;
        sets.iter()
            .find(|i| !i.manifest.verified())
            .or(sets.first())
            .map(|i| i.manifest.status())
    }

    /// One line for the harness's state text.
    pub fn debug_line(&self, models: &[Model]) -> String {
        let mut sets: Vec<String> = Vec::new();
        for (kit, i) in &self.sets {
            let m = &i.manifest;
            let versions: Vec<&str> = m.files.iter().map(|f| f.version.as_str()).collect();
            let set = format!("{} {}", m.status(), versions.join(" "));
            sets.push(match kit {
                Kit::P3 => set,
                kit => format!("{} {set}", kit.folder()),
            });
        }
        let set = if sets.is_empty() {
            "none".into()
        } else {
            sets.join("; ")
        };
        let host = match &self.host {
            Some(h) => format!(
                "{} accepts={} error={:?}",
                h.installed.as_ref().map_or("none", |m| m.status()),
                h.accepts,
                h.error
            ),
            None => "unknown".into(),
        };
        format!(
            "firmware: {set}\nfirmware importing: {:?}\nfirmware error: {:?}\nreal scanner: {}\n\
             host firmware: {host}\nhost firmware sending: {}\n",
            self.importing,
            self.error,
            if self.missing(models).is_empty() {
                "enabled"
            } else {
                "needs firmware"
            },
            self.sending
        )
    }
}

enum Msg {
    Progress(String),
    /// With why the scanner driver was not kept.
    Done(Result<Option<String>, String>),
}

impl Workspace {
    /// Opens the welcome guide at launch (not under the harness) until the user agrees to its
    /// notice. Someone who saw the guide in an earlier version, or has the firmware already, gets
    /// the notice alone: Help and Settings open the guide.
    pub(super) fn first_run_firmware(&mut self) {
        if self.settings.beta_notice_agreed || skip_onboarding() {
            return;
        }
        if self.settings.firmware_intro_seen || !self.fw.sets.is_empty() {
            self.setup.show_notice_alone();
        }
        self.sheet = Some(Sheet::Setup);
    }

    /// The firmware of every scanner the person plans to use is stored.
    pub(super) fn firmware_ready(&self) -> bool {
        self.fw.missing(&self.settings.scanner_models()).is_empty()
    }

    /// The model whose firmware matters: the connected scanner's, else the one a scanner host
    /// found and cannot connect yet, else the one the app plans for.
    pub(super) fn firmware_model(&self) -> Model {
        if self.connected.is_none()
            && self.session.is_remote()
            && let Some(model) = self.fw.host_scanner()
        {
            return model;
        }
        self.model()
    }

    /// The scanner in use has the firmware it needs. The simulator needs none.
    pub(super) fn firmware_usable(&self) -> bool {
        self.simulated
            || self
                .fw
                .usable(self.session.is_remote(), self.firmware_model())
    }

    pub(super) fn can_send_firmware(&self) -> bool {
        self.fw.can_send(self.firmware_model())
    }

    /// Connects a real scanner, or asks for the firmware first when none is stored.
    pub(super) fn connect_device(
        &mut self,
        scanner: flextight::Candidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It is the person's scanner from here on, so an import must have its firmware.
        self.select_connecting(&scanner, cx);
        if self.fw.usable(false, scanner.model) {
            self.connect_when_free(scanner, cx);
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

    /// What the scanner host says about its firmware. On the host's first report for a real
    /// scanner without firmware, the firmware sheet opens (see [`Self::host_firmware_needed`]).
    pub(super) fn host_firmware(&mut self, f: HostFirmware) {
        let answer = std::mem::take(&mut self.fw.sending);
        if answer {
            self.status = match (&f.error, f.set(Kit::of(self.firmware_model()))) {
                (Some(e), _) => t!("firmware-host-refused", error = e.clone()),
                (None, Some(m)) => t!("status-firmware-sent", status = m.status()),
                (None, None) => t!("firmware-host-none"),
            };
        }
        self.fw.host = Some(f);
        // An older scanner cannot connect before it has its firmware.
        if !answer && self.connected.is_none() && self.fw.host_scanner().is_some() {
            self.simulated = false;
            self.host_firmware_needed();
        }
    }

    /// A host's real scanner connects, or the host found one: when the host has no firmware for
    /// it, say so and open the firmware sheet, where the user sends this computer's set (or imports one first).
    pub(super) fn host_firmware_needed(&mut self) {
        let needed = !self.fw.usable(true, self.firmware_model());
        if !needed || self.simulated || !self.session.is_remote() {
            return;
        }
        self.status = t!("status-host-firmware-needed");
        if self.sheet.is_none() {
            self.sheet = Some(Sheet::Firmware);
        }
    }

    /// Sending the set failed before the host answered.
    pub(super) fn send_firmware_failed(&mut self, why: String) {
        self.fw.sending = false;
        self.status = why;
    }

    /// Sends the stored set to the scanner host, which checks and keeps it.
    pub fn send_firmware_to_host(&mut self, cx: &mut Context<Self>) {
        let Some(inst) = self.fw.set(Kit::of(self.firmware_model())).cloned() else {
            return;
        };
        match import::installed_files(&inst) {
            Ok(files) => {
                if self.session.send_firmware(&inst.manifest.source, &files) {
                    self.fw.sending = true;
                    self.status = t!("firmware-sending");
                }
            }
            Err(e) => self.fw.error = Some(t!("firmware-damaged", error = e.to_string())),
        }
        cx.notify();
    }

    /// The scanner host's set, or that it has none, with an icon. None when the host said
    /// nothing.
    pub(super) fn host_firmware_status(&self, cx: &App) -> Option<Div> {
        let h = self.fw.host.as_ref()?;
        let p = palette(cx);
        let (name, color, text) = if self.fw.sending {
            (IconName::LoaderCircle, p.muted, t!("firmware-sending"))
        } else {
            match h.set(Kit::of(self.firmware_model())) {
                Some(m) => {
                    let files: Vec<String> = m
                        .files
                        .iter()
                        .map(|f| format!("{} {}", f.name, f.version))
                        .collect();
                    (
                        if m.verified() {
                            IconName::CircleCheck
                        } else {
                            IconName::TriangleAlert
                        },
                        if m.verified() { p.ok } else { p.warn },
                        t!(
                            "firmware-host-installed",
                            scanner = self.firmware_model().name(),
                            status = m.status().to_lowercase(),
                            files = files.join(", ")
                        ),
                    )
                }
                None => (IconName::Info, p.muted, t!("firmware-host-none")),
            }
        };
        let mut out = div().v_flex().gap_1().child(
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
                ),
        );
        if let Some(e) = h.error.as_ref().filter(|_| !self.fw.sending) {
            out = out.child(
                div()
                    .pl_6()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.danger)
                    .child(e.clone()),
            );
        }
        Some(out)
    }

    pub(super) fn send_to_host_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        tid(
            id,
            button(id, ButtonKind::Primary, ButtonSize::Small, cx)
                .icon(icon(IconName::ArrowUpToLine))
                .label(t!("firmware-send-to-host"))
                .unavailable(!self.can_send_firmware())
                .on_click(cx.listener(|this, _, _, cx| this.send_firmware_to_host(cx))),
        )
    }

    pub(super) fn choose_firmware_source(&mut self, cx: &mut Context<Self>) {
        self.pick_firmware(files_or_folders(cx), cx);
    }

    fn pick_firmware(&mut self, kind: PickKind, cx: &mut Context<Self>) {
        pick_path(cx, kind, &t!("library-import-button"), |w, path, cx| {
            w.import_firmware(path, cx)
        });
    }

    /// Selects a FlexColor folder, where the other button's dialog shows only files.
    pub(super) fn firmware_folder_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if mixes_files_and_folders(cx) {
            return None;
        }
        Some(tid(
            id,
            button(id, ButtonKind::Secondary, ButtonSize::Small, cx)
                .icon(icon(IconName::Folder))
                .label(t!("firmware-choose-folder"))
                .unavailable(self.fw.importing.is_some())
                .on_click(cx.listener(|this, _, _, cx| this.pick_firmware(PickKind::Folders, cx))),
        ))
    }

    /// Imports the firmware of every scanner from a FlexColor download or install in the
    /// background. It fails when the firmware of a chosen scanner is not there.
    pub fn import_firmware(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.fw.importing.is_some() {
            return;
        }
        self.fw.importing = Some(t!("firmware-starting"));
        self.fw.error = None;
        let (tx, rx) = async_channel::unbounded();
        let root = firmware_root();
        let models = self.settings.scanner_models();
        let driver = self.imports_driver();
        cx.background_executor()
            .spawn(async move {
                let done = import::import_with(&path, &root, &models, driver, &mut |m: &str| {
                    let _ = tx.send_blocking(Msg::Progress(m.into()));
                })
                .map(|done| done.driver_error.map(|e| e.to_string()))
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
                                Ok(driver_error) => {
                                    w.driver.problem = driver_error
                                        .map(|e| t!("scanner-driver-not-kept", error = e));
                                    let models = w.settings.scanner_models();
                                    w.status = match w.fw.status(&models) {
                                        Some(status) => t!("status-firmware", status = status),
                                        None => t!("status-firmware-imported"),
                                    };
                                }
                                Err(e) => w.fw.error = Some(e),
                            }
                            w.setup_firmware_imported(cx);
                            w.check_scanner_driver(cx).detach();
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// The stored sets of the chosen scanners, the ones they still need, a running import or the
    /// last error, with an icon. The sets of other scanners share one line.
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
        let chosen = self.settings.scanner_models();
        let needed = Kit::for_models(&chosen);
        let (own, other): (Vec<_>, Vec<_>) =
            self.fw.sets.iter().partition(|(k, _)| needed.contains(k));
        for (kit, inst) in own {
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
                        scanner = model_names(*kit, &chosen),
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
        for kit in self.fw.missing(&chosen) {
            let files: Vec<&str> = kit.roles().iter().map(|r| Role::file_name(*r)).collect();
            out = out.child(line(
                IconName::Info,
                p.muted,
                t!(
                    "firmware-missing",
                    scanner = model_names(kit, &chosen),
                    files = files.join(", ")
                ),
            ));
        }
        if !other.is_empty() {
            let text = if self.fw.sets.len() == Kit::ALL.len() {
                t!("firmware-all-scanners")
            } else {
                let names: Vec<String> = other
                    .iter()
                    .map(|(kit, _)| model_names(*kit, &Model::ALL))
                    .collect();
                t!("firmware-other-scanners", scanners = names.join(", "))
            };
            out = out.child(line(IconName::Info, p.muted, text));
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
        let ready = self.firmware_ready();
        // A scanner host that reported its firmware: step 3 sends this computer's set to it.
        let host = self.session.is_remote() && self.fw.host.is_some();
        let host_status = if host {
            self.host_firmware_status(cx)
        } else {
            None
        };
        // Done when the scanner in use can scan.
        let ready = if host { self.firmware_usable() } else { ready };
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
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(tid(
                        "fw-choose",
                        button("fw-choose", ButtonKind::Primary, ButtonSize::Small, cx)
                            .icon(icon(IconName::FolderOpen))
                            .label(if ready {
                                t!("firmware-import-again")
                            } else {
                                t!("firmware-choose-installer")
                            })
                            .unavailable(busy)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.choose_firmware_source(cx)),
                            ),
                    ))
                    .children(self.firmware_folder_button("fw-choose-folder", cx))
                    .into_any_element(),
            ))
            .when(host, |d| {
                let accepts = self.fw.host.as_ref().is_some_and(|h| h.accepts);
                d.child(step(
                    "3",
                    &t!("firmware-host-step"),
                    &if self.fw.usable(true, self.firmware_model()) {
                        t!("firmware-host-note-done")
                    } else if accepts {
                        t!("firmware-host-note")
                    } else {
                        t!("firmware-host-note-refuses")
                    },
                    self.send_to_host_button("fw-send-host", cx)
                        .into_any_element(),
                ))
            })
            .child(
                div()
                    .mt_1()
                    .p_3()
                    .rounded(px(8.))
                    .bg(p.raised)
                    .v_flex()
                    .gap_2()
                    .child(self.firmware_status(cx))
                    .when_some(host_status, |d, s| d.child(s)),
            )
            .children(
                self.driver_card("fw-driver", cx)
                    .map(|c| help_area("fw-driver", c)),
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
                                d.child(self.simulator_button(
                                    "fw-sim",
                                    ButtonKind::Secondary,
                                    t!("firmware-use-simulator"),
                                    true,
                                    cx,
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

    /// Settings > Connect: what is stored, with import, reveal and download.
    pub(super) fn firmware_prefs(&mut self, cx: &mut Context<Self>) -> Div {
        // One set: its folder. More: the folder they are in.
        let dir = match &self.fw.sets[..] {
            [] => None,
            [(_, set)] => Some(set.dir.clone()),
            _ => Some(firmware_root()),
        };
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
                .label(if self.firmware_ready() {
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
        let host = self
            .session
            .is_remote()
            .then(|| self.host_firmware_status(cx))
            .flatten();
        // In a row of its own, so the button keeps its own width.
        let send = if host.is_some() {
            Some(
                div()
                    .h_flex()
                    .child(self.send_to_host_button("pref-fw-send-host", cx))
                    .into_any_element(),
            )
        } else {
            None
        };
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
            .when_some(host, |d, status| {
                d.child(Self::pref_row(&t!("prefs-host-firmware"), status, send, cx))
            })
    }

    /// Settings > Application > Help: opens the Welcome guide again.
    pub(super) fn welcome_guide_rows(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-group-help"), cx))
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
