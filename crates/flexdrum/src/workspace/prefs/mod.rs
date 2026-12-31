//! The sheets over the window (Settings, About, Shortcuts, Firmware) and the Settings sidebar.
//! The settings file is in `model`, each Settings pane in a file of its own, and the rows they
//! are built from in `rows`.

mod developer;
mod model;
mod notifications;
mod output;
mod performance;
mod profiles;
mod rows;
mod scanner;
mod scanning;
pub(in crate::workspace) mod search;
mod viewer;

use std::collections::HashMap;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::t;
use crate::theme::{self, TextRole, TextRoleExt, palette};
use crate::widgets::{SelectionExt, sheet_header, sheet_surface, tool_button};
use crate::workspace::testid::tid;
use crate::workspace::{Sheet, Workspace};

pub use model::{
    AppSettings, NetworkSettings, NeutralPreset, PerfOverlay, SavedScanner, SettingsPane,
    speed_label,
};
pub(super) use model::{CACHE_GB, config_dir, load_input_profile};
pub(super) use profiles::CreditInputs;
pub(super) use rows::SearchHit;
pub(super) use viewer::live_effect_name;

/// The search field at the top of the Settings sidebar, and each pane's scroll (a search result
/// scrolls its pane to the row).
#[derive(Default)]
pub(in crate::workspace) struct SettingsSearch {
    input: Option<Entity<InputState>>,
    query: String,
    scrolls: HashMap<SettingsPane, ScrollHandle>,
    /// Settings > Connect: the list of holder names is open.
    pub(in crate::workspace) holders_open: bool,
}

actions!(settings_sheet, [PreviousPane, NextPane]);

/// Up and Down step through the Settings sidebar while it has focus. The actions live outside the
/// `flexdrum` namespace, so the shortcut editor neither lists nor replaces them.
pub(super) fn bind_pane_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", PreviousPane, Some("SettingsPanes")),
        KeyBinding::new("down", NextPane, Some("SettingsPanes")),
    ]);
}

/// The height of one title bar row (gpui-kit's `TITLE_BAR_HEIGHT`, which it does not export).
const TITLE_ROW: Pixels = px(34.);
/// How close to the window's edge a press can start a resize in a window that draws its own frame
/// (Linux).
const EDGE: Pixels = px(8.);

/// A click beside the sheet closes it. A drag of the window's edge or title bar starts with a press
/// there too, and must not: the window's bounds then differ from those at the press. Nor does it
/// close a sheet that needs an answer.
fn closes_on_scrim(
    press: Option<Bounds<Pixels>>,
    release: Bounds<Pixels>,
    needs_answer: bool,
) -> bool {
    press == Some(release) && !needs_answer
}

impl Workspace {
    pub(super) fn open_sheet(&mut self, sheet: Sheet, window: &mut Window, cx: &mut Context<Self>) {
        if sheet == Sheet::Preferences {
            self.ensure_name_inputs(window, cx);
            self.ensure_credit_inputs(window, cx);
            self.ensure_network_inputs(window, cx);
            self.ensure_settings_search(window, cx);
        }
        if sheet != Sheet::Preferences && self.sheet == Some(Sheet::Preferences) {
            // The Settings sidebar goes away with its focus, and Esc must still close the sheet.
            window.focus(&self.focus, cx);
        }
        // Settings opens the firmware import over itself, and closing it returns there.
        self.sheet_returns = sheet == Sheet::Firmware && self.sheet == Some(Sheet::Preferences);
        if sheet == Sheet::Preferences {
            if shows_usage(self.settings.settings_pane) {
                self.request_usage();
            }
            if self.settings.settings_pane == SettingsPane::Export {
                self.check_scan_default(cx);
            }
            if self.settings.settings_pane == SettingsPane::Application {
                self.check_cli_tool(cx);
            }
            self.open_key_editor(window, cx);
            // The sidebar takes the keys, so Up and Down move between panes at once.
            window.focus(&self.pane_focus, cx);
        }
        self.sheet = Some(sheet);
        cx.notify();
    }

    pub(super) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let closed = self.sheet.take();
        if closed == Some(Sheet::QuitWhileBusy) {
            self.keep_running();
        }
        clear_hit(cx);
        self.close_pending.clear();
        self.round.clear_prompts();
        self.open_key_editor(window, cx);
        window.focus(&self.focus, cx);
        // Esc has already taken the sheet away.
        let firmware = matches!(closed, None | Some(Sheet::Firmware));
        if std::mem::take(&mut self.sheet_returns) && firmware {
            self.open_sheet(Sheet::Preferences, window, cx);
        }
        cx.notify();
    }

    /// Settings is open at the Export pane (which has the Open .fff and .3f row).
    pub(super) fn output_pane_open(&self) -> bool {
        self.sheet == Some(Sheet::Preferences)
            && self.settings.settings_pane == SettingsPane::Export
    }

    /// Settings is open at the Application pane (which has the `flexctl` row).
    pub(super) fn application_pane_open(&self) -> bool {
        self.sheet == Some(Sheet::Preferences)
            && self.settings.settings_pane == SettingsPane::Application
    }

    /// Creates the search field the first time Settings opens.
    fn ensure_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_search.input.is_some() {
            return;
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("prefs-search-placeholder")));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, i, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    let query = i.read(cx).value().to_string();
                    if query != this.settings_search.query {
                        this.settings_search.query = query;
                        clear_hit(cx);
                        cx.notify();
                    }
                }
                // Enter shows the first match.
                InputEvent::PressEnter { .. } => {
                    if let Some(hit) = search::search(&this.settings_search.query).first() {
                        this.show_hit(hit.clone(), cx);
                    }
                }
                _ => {}
            },
        );
        self._subscriptions.push(sub);
        self.settings_search.input = Some(input);
    }

    /// Shows the pane of a search result, marks the result's row and scrolls to it.
    fn show_hit(&mut self, hit: search::Hit, cx: &mut Context<Self>) {
        self.show_pane(hit.pane, cx);
        let scroll = self
            .settings_search
            .scrolls
            .entry(hit.pane)
            .or_default()
            .clone();
        cx.set_global(SearchHit {
            label: hit.label,
            scroll,
            tries: Default::default(),
        });
        cx.notify();
    }

    /// The sidebar's list while a search is typed: the matches, each with its pane.
    fn search_results(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let hits = search::search(&self.settings_search.query);
        let shown = cx.try_global::<SearchHit>().map(|h| h.label.clone());
        if hits.is_empty() {
            return div()
                .px_2()
                .py_1()
                .child(Self::note(t!("prefs-search-none"), cx));
        }
        div()
            .v_flex()
            .gap_0p5()
            .children(hits.into_iter().enumerate().map(|(i, hit)| {
                let id = SharedString::from(format!("pref-hit-{i}"));
                let selected = shown.as_deref() == Some(hit.label.as_str())
                    && hit.pane == self.settings.settings_pane;
                let pane = hit.pane.label();
                tid(
                    &id,
                    div()
                        .id(id.clone())
                        .v_flex()
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .selected_row(selected, cx)
                        .when(!selected, |d| d.cursor_pointer().hover(|d| d.bg(p.hover)))
                        .child(
                            div()
                                .text_role(TextRole::Body, cx)
                                .text_color(p.fg)
                                .child(hit.label.clone()),
                        )
                        .child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .child(pane),
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.show_hit(hit.clone(), cx)),
                        ),
                )
            }))
    }

    /// Shows another Settings pane and remembers it for the next time Settings opens.
    fn show_pane(&mut self, pane: SettingsPane, cx: &mut Context<Self>) {
        if self.settings.settings_pane == pane {
            return;
        }
        self.settings.settings_pane = pane;
        if shows_usage(pane) {
            self.request_usage();
        }
        if pane == SettingsPane::Export {
            self.check_scan_default(cx);
        }
        if pane == SettingsPane::Application {
            self.check_cli_tool(cx);
        }
        // Keys being recorded belong to a row that is no longer shown.
        self.stop_recording(cx);
        self.settings.save();
        cx.notify();
    }

    /// The sheet over the window, if one is open.
    pub(super) fn sheet_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sheet = self.sheet?;
        let scrolled = |body: Div| {
            div()
                .id("sheet-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_4()
                .pb_4()
                .child(body)
                .into_any_element()
        };
        let (title, body, width) = match sheet {
            Sheet::Preferences => (
                t!("sheet-settings"),
                self.preferences(window, cx).into_any_element(),
                808.,
            ),
            Sheet::About => (t!("sheet-about"), scrolled(self.about(cx)), 420.),
            Sheet::Firmware => (
                t!("sheet-firmware"),
                scrolled(self.firmware_sheet(cx)),
                540.,
            ),
            // The question and the Status panel lay out on their own.
            Sheet::Setup => (
                if self.setup.notice_alone() {
                    t!("setup-kicker-notice")
                } else {
                    t!("sheet-welcome-guide")
                },
                self.setup_sheet(cx).into_any_element(),
                if self.setup.notice_alone() {
                    560.
                } else {
                    760.
                },
            ),
            Sheet::Shortcuts => (t!("sheet-shortcuts"), self.shortcuts_sheet(cx), 600.),
            Sheet::PasteSelected => (
                t!("sheet-paste-adjustments"),
                scrolled(self.paste_sheet(cx)),
                440.,
            ),
            Sheet::CloseUnsaved => (
                t!("sheet-unsaved-changes"),
                scrolled(self.close_unsaved_sheet(cx)),
                420.,
            ),
            Sheet::UpdateExport => (
                t!("sheet-update-export"),
                scrolled(self.update_export_sheet(cx)),
                460.,
            ),
            Sheet::SourceMissing => (
                t!("sheet-source-missing"),
                scrolled(self.source_missing_sheet(cx)),
                460.,
            ),
            Sheet::OtherScan => (
                t!("sheet-other-scan"),
                scrolled(self.other_scan_sheet(cx)),
                460.,
            ),
            // The preset list beside the settings, each scrolling on its own.
            Sheet::Export => (
                t!("sheet-export"),
                self.export_sheet(cx).into_any_element(),
                800.,
            ),
            Sheet::BatchExport => (
                if self.bx.scans.is_some() {
                    t!("sheet-export")
                } else {
                    t!("sheet-export-marked")
                },
                scrolled(self.batch_export_sheet(cx)),
                480.,
            ),
            Sheet::Contact => (
                t!("contact-title"),
                scrolled(self.contact_sheet_body(cx)),
                440.,
            ),
            Sheet::DiskSpace => (
                t!("sheet-disk-space"),
                scrolled(self.disk_space_sheet(cx)),
                460.,
            ),
            Sheet::RemoveScans => (
                t!("sheet-remove-scans"),
                scrolled(self.remove_scans_sheet(cx)),
                420.,
            ),
            Sheet::QuitWhileBusy => (
                t!("sheet-quit-while-busy"),
                scrolled(self.quit_sheet(cx)),
                460.,
            ),
            Sheet::HostCompat => (
                t!("sheet-host-compat"),
                scrolled(self.host_compat_sheet(cx)),
                480.,
            ),
            Sheet::Update => (t!("sheet-update"), scrolled(self.update_sheet(cx)), 480.),
            Sheet::Pair => (t!("sheet-pair"), scrolled(self.pairing_sheet(cx)), 440.),
            Sheet::RestoreScan => (
                t!("sheet-restore-scan"),
                scrolled(self.restore_sheet(cx)),
                460.,
            ),
        };
        // Nothing behind the card reacts to the pointer: not its scroll, nor a button that a click on
        // the card would press. The file drop is on the window under it, so the card needs its own.
        let card = self
            .file_drop_target(sheet_surface(cx).id("sheet-card"), cx)
            .occlude()
            .v_flex()
            .w(px(width))
            // Settings keeps one size, so switching panes does not make it jump.
            .when(sheet == Sheet::Preferences, |d| d.h(px(580.)))
            .when(sheet == Sheet::Export, |d| d.h(px(560.)))
            // The notice alone is as tall as its text; the guide keeps one size for its questions,
            // and is a little taller for its notice, which has more text.
            .when(sheet == Sheet::Setup && !self.setup.notice_alone(), |d| {
                d.h(px(if self.setup_at_notice() { 600. } else { 580. }))
            })
            .max_h(relative(0.88))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                sheet_header(sheet.icon(), &title, cx).child(tid(
                    "sheet-close",
                    tool_button("sheet-close", IconName::X, t!("sheet-close"))
                        .on_click(cx.listener(|this, _, window, cx| this.close_sheet(window, cx))),
                )),
            )
            .child(body);
        Some(
            div()
                .id("sheet-scrim")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.5))
                // The scrim does not occlude what is behind it, because the title bar must still
                // move the window. So a scroll beside the card stops here.
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_pinch(|_, _, cx| cx.stop_propagation())
                // Any new press forgets an earlier one whose release the system took (a window move).
                .capture_any_mouse_down(cx.listener(|this, _, _, _| this.scrim_press = None))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev, window, cx| this.press_scrim(ev, window, cx)),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    let press = this.scrim_press.take();
                    if closes_on_scrim(press, window.bounds(), this.setup_needs_answer()) {
                        this.close_sheet(window, cx);
                    }
                }))
                // Esc closes the sheet even while one of its text fields has focus, but not when
                // it only stopped a shortcut recording (GPUI still calls this listener then).
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" && !this.recorder_took_last_key() {
                        cx.stop_propagation();
                        this.close_sheet(window, cx);
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }

    /// A press beside the open sheet. It stops here, so that the controls behind the sheet do not
    /// react, but not on the title bar and the window's edges: those move and resize the window.
    fn press_scrim(&mut self, ev: &MouseDownEvent, window: &Window, cx: &mut Context<Self>) {
        // The second press of a double-click on the button that opened the sheet does not close it.
        self.scrim_press = (ev.click_count == 1).then(|| window.bounds());
        let rows = if self.menu_bar.is_some() { 2. } else { 1. };
        let edge = match window.window_decorations() {
            Decorations::Client { .. } => EDGE,
            Decorations::Server => px(0.),
        };
        let size = window.viewport_size();
        let inside = Bounds::from_corners(
            point(edge, TITLE_ROW * rows),
            point(size.width - edge, size.height - edge),
        );
        if inside.contains(&ev.position) {
            cx.stop_propagation();
        }
    }

    /// Settings: the pane list on the left, the chosen pane on the right.
    fn preferences(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let current = self.settings.settings_pane;
        // Set only on a change: a global set in every frame would tell its observers each time.
        if cx.try_global::<rows::ShownPane>().map(|s| s.0) != Some(current) {
            cx.set_global(rows::ShownPane(current));
        }

        let mut sidebar = div()
            .id("pref-panes")
            .track_focus(&self.pane_focus)
            .key_context("SettingsPanes")
            .on_action(cx.listener(|this, _: &PreviousPane, _, cx| {
                this.show_pane(this.settings.settings_pane.step(-1), cx)
            }))
            .on_action(cx.listener(|this, _: &NextPane, _, cx| {
                this.show_pane(this.settings.settings_pane.step(1), cx)
            }))
            .w(px(176.))
            .h_full()
            .flex_shrink_0()
            .v_flex()
            .gap_0p5()
            .p_2()
            .bg(p.app)
            .border_r_1()
            .border_color(p.border);
        sidebar = sidebar.children(self.settings_search.input.as_ref().map(|i| {
            div()
                .pb_1()
                .child(tid("pref-search", Input::new(i).small().cleanable(true)))
        }));
        let searching = !self.settings_search.query.trim().is_empty();
        if searching {
            sidebar = sidebar.child(self.search_results(cx));
        }
        for pane in SettingsPane::ALL.into_iter().filter(|_| !searching) {
            if let Some(heading) = pane.section() {
                sidebar = sidebar.child(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_0p5()
                        .text_role(TextRole::Caption, cx)
                        .font_semibold()
                        .text_color(p.muted)
                        .child(heading.to_uppercase()),
                );
            }
            let selected = pane == current;
            let id = SharedString::from(format!("pref-pane-{}", pane.key().to_lowercase()));
            sidebar = sidebar.child(tid(
                &id,
                div()
                    .id(id.clone())
                    .h_flex()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded(px(6.))
                    .text_role(TextRole::Body, cx)
                    .text_color(p.fg)
                    .selected_row(selected, cx)
                    .when(!selected, |d| d.cursor_pointer().hover(|d| d.bg(p.hover)))
                    .child(theme::icon(pane.icon()).small())
                    .child(pane.label())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.pane_focus, cx);
                        clear_hit(cx);
                        this.show_pane(pane, cx);
                    })),
            ));
        }

        let (fixed, body) = match current {
            SettingsPane::Connect => (None, self.connect_pane(cx)),
            SettingsPane::Scan => (None, self.scanning_pane(cx)),
            SettingsPane::View => (None, self.viewer_pane(cx).0),
            SettingsPane::Color => {
                let display = self.viewer_pane(cx).1;
                let export = self.output_pane(cx).1;
                (None, div().v_flex().child(display).child(export))
            }
            SettingsPane::Export => (None, self.output_pane(cx).0),
            SettingsPane::ScannerCare => (None, self.scanner_care_pane(cx)),
            SettingsPane::Application => (
                None,
                div()
                    .v_flex()
                    .child(Self::pref_group(&t!("prefs-group-appearance"), cx))
                    .child(self.appearance_pane(cx))
                    .child(self.performance_pane(cx))
                    .child(self.download_rows(cx))
                    .child(self.cli_tool_rows(cx))
                    .child(self.welcome_guide_rows(cx)),
            ),
            SettingsPane::Notifications => (None, self.notifications_pane(cx)),
            SettingsPane::Shortcuts => (Some(self.shortcut_toolbar(cx)), self.shortcut_list(cx)),
            SettingsPane::Developer => (None, self.developer_pane(cx)),
        };
        let scroll = self
            .settings_search
            .scrolls
            .entry(current)
            .or_default()
            .clone();
        let content = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .v_flex()
            .child(
                div()
                    .flex_shrink_0()
                    .px_5()
                    .pt_4()
                    // Rows that scroll under the title stop at a line. Fixed rows have their own.
                    .when(fixed.is_none(), |d| {
                        d.pb_2().border_b_1().border_color(p.border)
                    })
                    .child(div().text_role(TextRole::Title, cx).child(current.title()))
                    .children(fixed.map(|f| div().pt_2().child(f))),
            )
            .child(
                // Each pane keeps its own scroll position.
                div()
                    .id(SharedString::from(format!(
                        "pref-body-{}",
                        current.key().to_lowercase()
                    )))
                    .track_scroll(&scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .pb_5()
                    .child(body),
            );
        div()
            .flex_1()
            .min_h_0()
            .h_flex()
            .items_start()
            .child(sidebar)
            .child(content)
    }

    fn about(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        div()
            .v_flex()
            .items_center()
            .gap_2()
            .pt_4()
            .child(
                div()
                    .size(px(56.))
                    .rounded(px(14.))
                    .bg(p.accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        theme::icon(IconName::Aperture)
                            .size(px(32.))
                            .text_color(p.accent_fg),
                    ),
            )
            .child(
                div()
                    .text_role(TextRole::Title, cx)
                    .child(t!("app-wordmark")),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .text_color(p.muted)
                    .child(t!("about-version", version = env!("CARGO_PKG_VERSION"))),
            )
            .child(self.updates_section(cx))
            .child(
                div()
                    .text_role(TextRole::Body, cx)
                    .text_center()
                    .text_color(p.muted)
                    .child(t!("about-description")),
            )
            // GPL-3.0 section 0 "Appropriate Legal Notices" for an interactive program.
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_center()
                    .text_color(p.muted)
                    .child(t!("about-license")),
            )
            // jpeg-encoder's IJG license asks for this notice.
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_center()
                    .text_color(p.muted)
                    .child(t!("about-ijg")),
            )
    }
}

/// The panes that show the scanner's usage counters, read again when they open.
fn shows_usage(pane: SettingsPane) -> bool {
    matches!(pane, SettingsPane::Connect | SettingsPane::ScannerCare)
}

/// Takes the mark off the search result shown.
fn clear_hit(cx: &mut App) {
    if cx.has_global::<SearchHit>() {
        cx.remove_global::<SearchHit>();
    }
}

#[cfg(test)]
mod scrim_tests {
    use gpui_kit::{Bounds, point, px, size};

    use super::closes_on_scrim;

    #[test]
    fn a_window_resize_or_move_does_not_close_the_sheet() {
        let at = |x: f32, w: f32| Bounds::new(point(px(x), px(0.)), size(px(w), px(900.)));
        assert!(closes_on_scrim(Some(at(0., 1440.)), at(0., 1440.), false));
        assert!(!closes_on_scrim(Some(at(0., 1440.)), at(0., 1200.), false));
        assert!(!closes_on_scrim(Some(at(0., 1440.)), at(50., 1440.), false));
        assert!(!closes_on_scrim(None, at(0., 1440.), false));
        assert!(!closes_on_scrim(Some(at(0., 1440.)), at(0., 1440.), true));
    }
}
