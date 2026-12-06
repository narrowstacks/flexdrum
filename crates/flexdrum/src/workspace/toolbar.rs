//! The toolbar above the workspace and the status bar below it.

use flexdrum_imaging::document::Flavor;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Disableable, Selectable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::session::{Command, Source};
use crate::theme::{icon, palette, tool_button};

impl Workspace {
    pub(in crate::workspace) fn divider(cx: &App) -> Div {
        div().w(px(1.)).h(px(20.)).mx_1().bg(palette(cx).border)
    }

    pub(in crate::workspace) fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let can_scan = self.can_scan();
        let doc = self.selected.is_some();
        let mut bar = div()
            .h_flex()
            .gap_1()
            .px_2()
            .py_1p5()
            .border_b_1()
            .border_color(p.border)
            .bg(p.panel)
            .items_center();
        let in_library = self.library.open;
        bar = bar
            .child(tid(
                "library",
                Button::new("library")
                    .small()
                    .when(in_library, |b| b.primary())
                    .when(!in_library, |b| b.ghost())
                    .icon(icon(IconName::LibraryBig))
                    .label(if in_library {
                        "Back to scanning"
                    } else {
                        "Library"
                    })
                    .tooltip("Browse every scan you made or opened")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_library(cx))),
            ))
            .child(Self::divider(cx));
        match &self.connected {
            Some((name, serial)) => {
                bar = bar
                    .child(
                        div()
                            .h_flex()
                            .gap_1p5()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .bg(p.raised)
                            .text_xs()
                            .child(div().size(px(7.)).rounded_full().bg(if self.busy {
                                p.warn
                            } else {
                                p.ok
                            }))
                            .child(format!("{name} {serial}")),
                    )
                    .child(tid(
                        "disconnect",
                        tool_button("disconnect", IconName::Unplug, "Disconnect").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.session.send(Command::Disconnect);
                                cx.notify();
                            }),
                        ),
                    ));
            }
            None => {
                for (i, d) in self.devices.iter().enumerate() {
                    let info = d.clone();
                    bar = bar.child(tid(
                        format_args!("dev-{i}"),
                        Button::new(("dev", i))
                            .small()
                            .primary()
                            .icon(icon(IconName::Cable))
                            .label(format!("Connect {} {}", d.vendor, d.product))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.connect_device(info.clone(), window, cx)
                            })),
                    ));
                }
                bar = bar
                    .child(tid(
                        "sim",
                        Button::new("sim")
                            .small()
                            .icon(icon(IconName::Cpu))
                            .label("Use simulator")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.session.send(Command::Connect(Source::Simulator));
                                cx.notify();
                            })),
                    ))
                    .child(tid(
                        "rescan",
                        tool_button("rescan", IconName::ScanSearch, "Find scanners")
                            .on_click(cx.listener(|this, _, _, cx| this.find_scanners(cx))),
                    ));
            }
        }
        bar = bar
            .child(Self::divider(cx))
            .child(tid(
                "preview",
                Button::new("preview")
                    .small()
                    .icon(icon(IconName::Eye))
                    .label("Preview")
                    .tooltip("Preview (Cmd/Ctrl P)")
                    .disabled(!can_scan)
                    .on_click(cx.listener(|this, _, _, cx| this.start_preview(cx))),
            ))
            .child(tid(
                "scan",
                Button::new("scan")
                    .small()
                    .primary()
                    .icon(icon(IconName::ScanLine))
                    .label(self.scan_label())
                    .tooltip("Scan (Cmd/Ctrl R)")
                    .disabled(!can_scan)
                    .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
            ))
            .when(self.busy, |b| {
                b.child(tid(
                    "cancel",
                    Button::new("cancel")
                        .small()
                        .danger()
                        .label("Cancel")
                        .tooltip("Cancel (Esc)")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.session.cancel();
                            this.status = "Canceling...".into();
                            cx.notify();
                        })),
                ))
            })
            .child(div().flex_1())
            .child(tid(
                "open",
                tool_button(
                    "open",
                    IconName::FolderOpen,
                    "Open 3F or TIFF... (Cmd/Ctrl O)",
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_files(cx))),
            ))
            .child(tid(
                "save",
                tool_button("save", IconName::Save, "Save 3F (Cmd/Ctrl S)")
                    .disabled(!doc)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            ))
            .child(tid(
                "save-fc",
                tool_button(
                    "save-fc",
                    IconName::HardDriveDownload,
                    "Save for FlexColor 4.8...",
                )
                .disabled(!doc)
                .on_click(cx.listener(|this, _, _, cx| this.save_selected(Flavor::FlexColor, cx))),
            ))
            .child(tid(
                "export",
                tool_button("export", IconName::ImageDown, "Export... (Cmd/Ctrl E)")
                    .disabled(!doc)
                    .on_click(cx.listener(|this, _, _, cx| this.export_selected(cx))),
            ))
            .child(Self::divider(cx))
            .child(tid(
                "toggle-left",
                tool_button("toggle-left", IconName::PanelLeft, "Frames panel")
                    .selected(self.settings.show_left)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.show_left = !this.settings.show_left;
                        this.save_settings(cx);
                    })),
            ))
            .child(tid(
                "toggle-strip",
                tool_button("toggle-strip", IconName::PanelBottom, "Filmstrip")
                    .selected(self.settings.show_filmstrip)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.show_filmstrip = !this.settings.show_filmstrip;
                        this.save_settings(cx);
                    })),
            ))
            .child(tid(
                "toggle-right",
                tool_button("toggle-right", IconName::PanelRight, "Adjustments panel")
                    .selected(self.settings.show_right)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.show_right = !this.settings.show_right;
                        this.save_settings(cx);
                    })),
            ))
            .child(tid(
                "settings",
                tool_button("settings", IconName::Settings, "Settings (Cmd/Ctrl ,)").on_click(
                    cx.listener(|this, _, window, cx| {
                        this.open_sheet(Sheet::Preferences, window, cx)
                    }),
                ),
            ));
        bar
    }

    pub(in crate::workspace) fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut bar = div()
            .h_flex()
            .px_3()
            .py_1()
            .gap_3()
            .text_xs()
            .border_t_1()
            .border_color(p.border)
            .bg(p.panel)
            .child(
                div()
                    .h_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .bg(if self.connected.is_some() {
                                p.ok
                            } else {
                                p.muted.opacity(0.5)
                            }),
                    )
                    .child(match &self.connected {
                        Some((n, s)) => format!("{n} {s}"),
                        None => "Not connected".to_string(),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(p.muted)
                    .child(self.status.clone()),
            );
        if let Some((f, msg)) = &self.progress {
            bar = bar
                .child(div().child(format!("{msg} {:.0}%", f * 100.0)))
                .child(
                    div()
                        .w(px(160.))
                        .h(px(6.))
                        .rounded_full()
                        .bg(p.raised)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(p.accent)
                                .w(px(160. * f.clamp(0.0, 1.0))),
                        ),
                );
        }
        bar
    }
}
