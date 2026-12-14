//! Help in a window of its own: Settings remembers whether help opens docked beside the
//! inspector or in this window (`Settings::help_window`). The window has a title bar (it moves
//! the window, and holds Back, Forward and the button that docks help again), the topic list with
//! the search field in a sidebar, and the topic beside it. The workspace keeps the state and
//! renders the content, so F1 in the main window still picks the topic for the part under the
//! pointer.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{StyledExt, TitleBar};
use gpui_kit::*;

use super::Workspace;
use super::help_panel::FindInHelp;
use super::menus::ToggleHelp;
use super::testid::tid;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::tool_button;

/// The window's size when it opens, and the smallest it can be: room for the sidebar and a
/// column of text.
const SIZE: (f32, f32) = (860., 640.);
const MIN_SIZE: (f32, f32) = (600., 400.);

/// The root view of the help window.
pub(super) struct HelpWindow {
    ws: WeakEntity<Workspace>,
    /// The search field of this window: an input belongs to the window it was made in.
    search: Entity<InputState>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl HelpWindow {
    fn new(ws: &Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::t!("help-search-placeholder"))
        });
        let typed = cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, input, ev: &InputEvent, window, cx| {
                let enter = match ev {
                    InputEvent::Change => false,
                    InputEvent::PressEnter { .. } => true,
                    _ => return,
                };
                let query = input.read(cx).value().to_string();
                this.ws
                    .update(cx, |w, cx| w.help_search(query, enter, window, cx))
                    .ok();
            },
        );
        // The main window closed (its workspace is gone): help goes with it.
        let gone = cx.observe_release_in(ws, window, |_, _, window, _| window.remove_window());
        let weak = ws.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |w, cx| w.help_window_closed(cx)).ok();
            true
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            ws: ws.downgrade(),
            search,
            focus,
            _subscriptions: vec![typed, gone],
        }
    }

    /// The title bar: it moves the window (and on Windows and Linux it has the window buttons).
    /// Back and Forward sit after the traffic lights, the dock button at the other end.
    fn title_bar(&self, nav: AnyElement, cx: &mut Context<Self>) -> TitleBar {
        let p = palette(cx);
        let ws = self.ws.clone();
        let dock = tid(
            "help-dock",
            tool_button("help-dock", IconName::PanelRight, crate::t!("help-dock")).on_click(
                cx.listener(|this, _, _, cx| {
                    this.ws.update(cx, |w, cx| w.dock_help(cx)).ok();
                }),
            ),
        );
        TitleBar::new()
            .bg(p.app)
            .border_color(p.border)
            // Linux draws its own close button: tell the workspace, as the system close does.
            .on_close_window(move |_, window, cx| {
                ws.update(cx, |w, cx| w.help_window_closed(cx)).ok();
                window.remove_window();
            })
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .pr_2()
                    // Occluded, so a press on a button never moves the window.
                    .child(div().occlude().child(nav))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_role(TextRole::Body, cx)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.muted)
                            .child(crate::t!("help-window-title")),
                    )
                    .child(div().occlude().child(dock)),
            )
    }
}

impl Render for HelpWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let search = self.search.clone();
        let parts = self
            .ws
            .update(cx, |w, cx| {
                (
                    w.help_nav_buttons(cx).into_any_element(),
                    w.help_sidebar(&search, cx).into_any_element(),
                    w.help_window_page(cx).into_any_element(),
                )
            })
            .ok();
        let Some((nav, sidebar, page)) = parts else {
            return div().into_any_element();
        };
        let title_bar = self.title_bar(nav, cx);
        let body = div()
            .id("help-window-body")
            // "Help", inside "Workspace" below: Back, Forward and Find. The inner context wins
            // over the app's shortcuts on the same keys (Cmd+[ rotates in the main window).
            .key_context("Help HelpWindow")
            .track_focus(&self.focus)
            .size_full()
            .v_flex()
            .bg(p.panel)
            .text_color(p.fg)
            .on_action(cx.listener(|this, _: &FindInHelp, window, cx| {
                let handle = this.search.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }))
            .child(title_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .h_flex()
                    .items_start()
                    .child(sidebar)
                    .child(page),
            );
        // Back and Forward keys and mouse buttons, handled by the workspace.
        let ws = self.ws.clone();
        let back = ws.clone();
        let body = body
            .on_action(move |_: &super::help_panel::HelpBack, _, cx| {
                back.update(cx, |w, cx| w.help_back(cx)).ok();
            })
            .on_action(move |_: &super::help_panel::HelpForward, _, cx| {
                ws.update(cx, |w, cx| w.help_forward(cx)).ok();
            })
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), {
                let ws = self.ws.clone();
                move |_, _, cx| {
                    ws.update(cx, |w, cx| w.help_back(cx)).ok();
                }
            })
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), {
                let ws = self.ws.clone();
                move |_, _, cx| {
                    ws.update(cx, |w, cx| w.help_forward(cx)).ok();
                }
            });
        // "Workspace": the app's shortcuts reach this window too, so F1 (as the user set it)
        // closes it, as it closes the docked panel.
        div()
            .id("help-window")
            .key_context("Workspace")
            .size_full()
            .on_action(cx.listener(|this, _: &ToggleHelp, window, cx| {
                this.ws.update(cx, |w, cx| w.help_window_closed(cx)).ok();
                window.remove_window();
            }))
            .child(body)
            .into_any_element()
    }
}

/// Opens the help window for the workspace `ws`. The window opens asynchronously; the workspace
/// notes its handle when it is open.
pub(super) fn open(ws: Entity<Workspace>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(SIZE.0), px(SIZE.1)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
        app_id: Some(crate::platform::APP_ID.into()),
        titlebar: Some(TitlebarOptions {
            title: Some(crate::t!("help-window-title").into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    let owner = ws.clone();
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| HelpWindow::new(&owner, window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| match opened {
            Ok((handle, view)) => ws.update(cx, |w, cx| {
                w.help_window_opened(handle, view.downgrade(), cx)
            }),
            Err(e) => log::error!("help window: {e:#}"),
        })
    })
    .detach();
}

/// Closes the help window `handle`, if it is still open.
pub(super) fn close(handle: AnyWindowHandle, cx: &mut App) {
    handle
        .update(cx, |_, window, _| window.remove_window())
        .ok();
}

/// Brings the help window `handle` to the front.
pub(super) fn activate(handle: AnyWindowHandle, cx: &mut App) {
    handle
        .update(cx, |_, window, _| window.activate_window())
        .ok();
}
