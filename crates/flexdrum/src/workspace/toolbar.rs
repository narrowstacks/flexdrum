//! The toolbar above the workspace and the status bar below it.

use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::component::{Disableable, Sizable, StyledExt, TitleBar};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::help_panel::help_area;

use super::menus::{Open, Save, SaveForFlexColor};
use super::shortcuts;
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::session::Command;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{
    ButtonKind, ButtonSize, ToggleOn, Unavailable, button, compact_tabs, tab, tool_button,
};

/// The room that gpui-kit's title bar keeps at its left end: for the traffic lights on macOS.
const TITLE_BAR_INSET: Pixels = px(if crate::platform::MAC { 80. } else { 12. });

/// The buttons with an icon and a name lose the name in a window narrower than this, so that all
/// controls stay in the bar. A tooltip has the name too.
const NAMES_FROM: Pixels = px(1180. + LEFT_END);
/// The room that the bar's left end takes on macOS over other systems: more inset, and the name of
/// the app.
const LEFT_END: f32 = if crate::platform::MAC { 150. } else { 0. };

/// Whether the toolbar has room for the names on its buttons.
pub(super) fn has_names(window: &Window) -> bool {
    window.viewport_size().width >= NAMES_FROM
}

/// A clickable control in the toolbar, tagged like [`tid`]. The toolbar is the window's drag
/// area, and on Windows GPUI reports every point of it to the OS as the caption, buttons
/// included: a press there starts the OS move loop, which swallows the release, so clicks went
/// missing. Occluding the drag area under the control makes Windows see an ordinary click.
pub(super) fn control(id: impl std::fmt::Display, element: impl IntoElement) -> Div {
    div().occlude().child(tid(id, element))
}

impl Workspace {
    /// Save 3F, with Open and Save for FlexColor in the menu next to it.
    fn save_split(&self, doc: bool, cx: &mut Context<Self>) -> Div {
        let focus = self.focus.clone();
        div()
            .h_flex()
            .child(control(
                "save",
                help_area(
                    "save",
                    tool_button(
                        "save",
                        IconName::Save,
                        shortcuts::with_hint(&t!("toolbar-save"), "Save", cx),
                    )
                    .disabled(!doc)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                ),
            ))
            .child(control(
                "save-menu",
                help_area(
                    "save-menu",
                    button("save-menu", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::ChevronDown))
                        .tooltip(t!("toolbar-open-and-save"))
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                            menu.action_context(focus.clone())
                                .menu(t!("toolbar-open-file"), Box::new(Open))
                                .menu_with_disabled(t!("toolbar-save"), Box::new(Save), !doc)
                                .menu_with_disabled(
                                    t!("toolbar-save-for-flexcolor"),
                                    Box::new(SaveForFlexColor),
                                    !doc,
                                )
                        }),
                ),
            ))
    }

    /// The app's name at the left of the toolbar, after the traffic lights. macOS only: on
    /// Windows and Linux the menus already fill the row above, and the window title still names
    /// the app for the taskbar and screen readers.
    fn wordmark(cx: &App) -> impl IntoElement {
        tid(
            "wordmark",
            div()
                .px_2()
                .text_role(TextRole::Title, cx)
                .font_semibold()
                .text_color(palette(cx).fg)
                .child(t!("app-wordmark")),
        )
    }

    pub(in crate::workspace) fn divider(cx: &App) -> Div {
        div().w(px(1.)).h(px(20.)).mx_1().bg(palette(cx).border)
    }

    pub(in crate::workspace) fn toolbar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let doc = self.selected.is_some();
        let names = has_names(window);
        // Without the word mark, the tabs keep the same inset from the window edge as its padding.
        let mut bar = div()
            .h_flex()
            .flex_1()
            .min_w_0()
            // The title bar lets its content grow past the window: keep the last buttons in it.
            .max_w(window.viewport_size().width - TITLE_BAR_INSET)
            .gap_1()
            .pr_2()
            .when(!crate::platform::MAC, |bar| bar.pl_2())
            .items_center();
        let in_library = self.in_library();
        let mode = self.mode();
        let mut modes = compact_tabs(cx).occlude();
        for m in super::Mode::ALL {
            // "library" keeps the id the UI tests had before Edit existed.
            let id = match m {
                super::Mode::Library => "library",
                super::Mode::Scan => "mode-scan",
                super::Mode::Edit => "mode-edit",
            };
            let glyph = match m {
                super::Mode::Scan => IconName::ScanLine,
                super::Mode::Library => IconName::LibraryBig,
                super::Mode::Edit => IconName::SlidersHorizontal,
            };
            modes = modes.child(help_area(
                id,
                tab(id, &m.label(), Some(glyph), mode == m, cx)
                    .px_3()
                    .tooltip({
                        let tip = shortcuts::with_hint(
                            &m.label(),
                            match m {
                                super::Mode::Scan => "ModeScan",
                                super::Mode::Library => "ModeLibrary",
                                super::Mode::Edit => "ModeEdit",
                            },
                            cx,
                        );
                        move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                .build(window, cx)
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.set_mode(m, cx))),
            ));
        }
        bar = bar
            .when(crate::platform::MAC, |bar| bar.child(Self::wordmark(cx)))
            .child(modes)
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
                            .text_role(TextRole::Caption, cx)
                            .child(
                                div()
                                    .size(px(7.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(if self.busy { p.warn } else { p.ok }),
                            )
                            // In a narrow window the scanner's name gives way to the buttons.
                            .min_w_0()
                            .child(div().min_w_0().truncate().child(format!("{name} {serial}"))),
                    )
                    .child(control(
                        "disconnect",
                        tool_button("disconnect", IconName::Unplug, t!("toolbar-disconnect"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.session.send(Command::Disconnect);
                                cx.notify();
                            })),
                    ));
            }
            None => {
                // A lost connection: connect again now (after a power cycle, or without waiting).
                if let Some(watching) = self.lost {
                    bar = bar.child(control(
                        "reconnect",
                        button("reconnect", ButtonKind::Primary, ButtonSize::Small, cx)
                            .icon(icon(IconName::RefreshCw))
                            .label(t!("toolbar-reconnect"))
                            .tooltip(if watching {
                                t!("toolbar-reconnect-waiting")
                            } else {
                                t!("toolbar-reconnect-power-cycle")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.status = t!("status-reconnecting");
                                this.session.send(Command::Reconnect);
                                cx.notify();
                            })),
                    ));
                }
                if let Some(label) = self.lost_device_label() {
                    bar = bar.child(tid(
                        "dev-lost",
                        div()
                            .h_flex()
                            .gap_1p5()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .opacity(0.5)
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(icon(IconName::Cable))
                            .child(label),
                    ));
                }
                for (i, d) in self.devices.iter().enumerate() {
                    let scanner = d.clone();
                    bar = bar.child(control(
                        format_args!("dev-{i}"),
                        button(("dev", i), ButtonKind::Primary, ButtonSize::Small, cx)
                            .icon(icon(IconName::Cable))
                            .label(t!("toolbar-connect", scanner = d.name.as_str()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.connect_device(scanner.clone(), window, cx)
                            })),
                    ));
                }
                bar = bar.children(self.shared_toolbar_button(cx));
                bar = bar.children(
                    self.access_toolbar_button(cx)
                        .map(|b| control("access-button", help_area("access-button", b))),
                );
                // Scanner hosts on the network, paired or not, and the host in Settings.
                bar = bar.children(self.network_toolbar_buttons(cx));
                // The start card has its own, bigger "Use simulator". While a lost scanner is
                // waited for, it stays in the Scanner menu only, so a click meant for Reconnect
                // does not connect the simulator (issue 739).
                bar = bar
                    .when(!self.shows_start_card() && self.lost.is_none(), |b| {
                        b.child(control(
                            "sim",
                            self.simulator_button(
                                "sim",
                                ButtonKind::Secondary,
                                t!("toolbar-use-simulator"),
                                false,
                                cx,
                            ),
                        ))
                    })
                    .child(control(
                        "rescan",
                        help_area(
                            "rescan",
                            tool_button(
                                "rescan",
                                IconName::ScanSearch,
                                t!("toolbar-find-scanners"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.find_scanners(cx))),
                        ),
                    ));
            }
        }
        bar = bar
            .child(div().flex_1())
            .children(self.regions.as_ref().map(|r| r.job_pill()))
            .child(self.save_split(doc, cx))
            .when(mode == super::Mode::Edit, |b| {
                b.child(self.find_button(names, cx))
                    .child(self.side_buttons(names, cx))
            })
            .child(control(
                "export",
                help_area(
                    "export",
                    button("export", ButtonKind::Secondary, ButtonSize::Small, cx)
                        .icon(icon(IconName::ImageDown))
                        .when(names, |b| b.label(t!("toolbar-export")))
                        .tooltip(shortcuts::with_hint(
                            &t!("toolbar-export-tooltip"),
                            "ExportTiff",
                            cx,
                        ))
                        .unavailable(!doc)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.export_selected(window, cx)),
                        ),
                ),
            ))
            // The panels and histogram these toggle are not in the Library.
            .when(!in_library, |b| {
                b.child(Self::divider(cx))
                    .child(control(
                        "toggle-histogram",
                        tool_button(
                            "toggle-histogram",
                            IconName::ChartColumn,
                            shortcuts::with_hint(&t!("toolbar-histogram"), "ToggleHistogram", cx),
                        )
                        .toggle_on(self.settings.show_histogram, IconName::ChartColumn, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_histogram(cx))),
                    ))
                    .child(control(
                        "toggle-strip",
                        tool_button(
                            "toggle-strip",
                            IconName::PanelBottom,
                            shortcuts::with_hint(&t!("toolbar-filmstrip"), "ToggleFilmstrip", cx),
                        )
                        .toggle_on(self.settings.show_filmstrip, IconName::PanelBottom, cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.show_filmstrip = !this.settings.show_filmstrip;
                            this.save_settings(cx);
                        })),
                    ))
                    .child(control(
                        "toggle-right",
                        tool_button(
                            "toggle-right",
                            IconName::PanelRight,
                            shortcuts::with_hint(
                                &t!("toolbar-adjustments-panel"),
                                "ToggleRightPanel",
                                cx,
                            ),
                        )
                        .toggle_on(self.settings.show_right, IconName::PanelRight, cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.show_right = !this.settings.show_right;
                            this.save_settings(cx);
                        })),
                    ))
            })
            .child(control(
                "toolbar-help",
                tool_button(
                    "toolbar-help",
                    IconName::CircleQuestionMark,
                    shortcuts::with_hint(&t!("toolbar-help"), "ToggleHelp", cx),
                )
                .toggle_on(self.help.is_open(), IconName::CircleQuestionMark, cx)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_help(window, cx))),
            ))
            .child(control(
                "settings",
                tool_button(
                    "settings",
                    IconName::Settings,
                    shortcuts::with_hint(&t!("toolbar-settings"), "Preferences", cx),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_sheet(Sheet::Preferences, window, cx)
                })),
            ));
        // The toolbar is the window's title bar: the traffic lights sit at its left end, and
        // dragging its empty parts moves the window.
        // On the window's ground, which the workspace paints (a gradient in Rich).
        let title_bar = || {
            TitleBar::new()
                .bg(transparent_black())
                .border_color(transparent_black())
        };
        match &self.menu_bar {
            None => title_bar().child(bar).into_any_element(),
            // Windows and Linux: the menus get a title bar row of their own above the toolbar,
            // with the window controls at its right end. Occluded like the controls (see
            // `control`) so a press opens a menu instead of moving the window.
            Some(menus) => div()
                .v_flex()
                .child(tid(
                    "menu-row",
                    title_bar().child(div().occlude().h_full().child(menus.clone())),
                ))
                .child(title_bar().window_controls(false).child(bar))
                .into_any_element(),
        }
    }

    /// The status line as shown. Right after a preview it says to draw crops; once the preview
    /// has crops, it names the Scan button instead, until another message takes the line
    /// (issue 714).
    pub(in crate::workspace) fn status_line(&self) -> String {
        if self.status_is_elsewhere() {
            return String::new();
        }
        // The sentence the preview set, still first: detection or any other message that
        // replaced the line does not start with it.
        let Some(notes) = self
            .preview_status
            .as_ref()
            .and_then(|ps| self.status.strip_prefix(ps.base.as_str()))
        else {
            return self.status.clone();
        };
        let crops = self
            .target_preview()
            .map_or(0, |i| self.docs[i].crops().len());
        if crops == 0 || self.busy {
            return self.status.clone();
        }
        let button = self.footer_scan_label();
        t!("status-crops-ready", count = crops, button = button) + notes
    }

    pub(in crate::workspace) fn status_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let tools_off = self.tools_off_note(cx);
        let progress = self.progress(cx);
        // The Details link shows when the text is probably cut short; a click on the text
        // opens the same card either way (issue 755).
        let status = self.status_line();
        let mark = self.status_mark();
        let cut = super::message_details::status_cut(
            &status,
            f32::from(window.viewport_size().width),
            progress.is_some() && self.batch_progress(cx).is_none(),
        );
        // A fixed height (what 10.5 px text and `py_1` made), so the caption's taller line does
        // not take a point from the viewer above.
        let mut bar = div()
            .h_flex()
            .h(px(23.))
            .flex_shrink_0()
            .px_3()
            .gap_3()
            .text_role(TextRole::Caption, cx)
            .numeric()
            .child(
                div()
                    .h_flex()
                    .gap_1p5()
                    .child(div().size(px(7.)).rounded_full().bg(
                        match (&self.connected, self.lost) {
                            (Some(_), _) => p.ok,
                            (None, Some(_)) => p.warn,
                            (None, None) => p.muted.opacity(0.5),
                        },
                    ))
                    .child(match &self.connected {
                        Some((n, s)) => format!("{n} {s}"),
                        None if self.lost.is_some() => t!("status-connection-lost"),
                        None => t!("status-not-connected"),
                    }),
            )
            .child(tid(
                "status-text",
                div()
                    .id("status-text")
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .gap_1()
                    // A result reads stronger than routine feedback, and has its mark.
                    .text_color(if mark.is_some() { p.fg } else { p.muted })
                    .cursor_pointer()
                    .hover(|d| d.text_color(p.fg))
                    .children(mark.map(|m| {
                        icon(m.icon())
                            .xsmall()
                            .flex_shrink_0()
                            .text_color(m.color(&p))
                    }))
                    .child(div().min_w_0().truncate().child(status))
                    .on_click(cx.listener(|this, _, _, cx| this.open_status_details(cx))),
            ))
            .when(cut, |bar| {
                bar.child(tid(
                    "status-details",
                    button("status-details", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .label(t!("details-open"))
                        .on_click(cx.listener(|this, _, _, cx| this.open_status_details(cx))),
                ))
            });
        bar = bar.children(tools_off);
        if let Some((f, msg)) = progress {
            // A batch's percentage is on the Scan button; previews only show it here.
            if self.batch_progress(cx).is_none() {
                let percent = (f * 100.0).round();
                bar = bar.child(div().child(t!("status-progress", task = msg, percent = percent)));
            }
            bar = bar.child(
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
        bar.child(self.drawer_toggle(cx))
            .children(self.update_badge(cx))
    }
}

impl Workspace {
    /// The device list's greyed entry for a scanner whose connection was lost and has not come
    /// back; None once it is connected again, another source is picked, or it is listed live.
    pub(super) fn lost_device_label(&self) -> Option<String> {
        let (name, serial) = self.last_scanner.as_ref()?;
        let listed = self.devices.iter().any(|d| &d.name == name);
        lost_device_label(name, serial, self.lost?, listed)
    }
}

/// "Name serial (not responding)" while the session waits for the scanner, "(disconnected)"
/// when it needs Reconnect.
fn lost_device_label(name: &str, serial: &str, watching: bool, listed: bool) -> Option<String> {
    if listed {
        return None;
    }
    Some(if watching {
        t!(
            "toolbar-scanner-not-responding",
            scanner = name,
            serial = serial
        )
    } else {
        t!(
            "toolbar-scanner-disconnected",
            scanner = name,
            serial = serial
        )
    })
}

#[cfg(test)]
mod lost_device_tests {
    use super::lost_device_label;

    #[test]
    fn notes_why_the_scanner_is_unavailable() {
        assert_eq!(
            lost_device_label("Flextight 848", "123", true, false).as_deref(),
            Some("Flextight 848 123 (not responding)")
        );
        assert_eq!(
            lost_device_label("Flextight 848", "123", false, false).as_deref(),
            Some("Flextight 848 123 (disconnected)")
        );
        assert_eq!(lost_device_label("Flextight 848", "123", true, true), None);
    }
}
