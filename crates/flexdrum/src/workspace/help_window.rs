//! The help panel in a window of its own: Settings remembers whether help opens docked beside the
//! inspector or in this window (`Settings::help_window`). The window shows the same topic, list
//! and search as the docked panel; the workspace keeps the state and renders the content, so F1
//! in the main window still picks the topic for the part under the pointer.

use gpui_kit::component::TitleBar;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::Workspace;
use super::menus::ToggleHelp;
use crate::theme::palette;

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
            |this: &mut Self, input, ev: &InputEvent, _, cx| {
                let enter = match ev {
                    InputEvent::Change => false,
                    InputEvent::PressEnter { .. } => true,
                    _ => return,
                };
                let query = input.read(cx).value().to_string();
                this.ws
                    .update(cx, |w, cx| w.help_search(query, enter, cx))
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
}

impl Render for HelpWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let search = self.search.clone();
        let content = self
            .ws
            .update(cx, |w, cx| w.help_view(true, Some(&search), cx))
            .map(IntoElement::into_any_element)
            .unwrap_or_else(|_| div().into_any_element());
        div()
            .id("help-window")
            .key_context("HelpWindow")
            .track_focus(&self.focus)
            .size_full()
            .bg(p.panel)
            .text_color(p.fg)
            // F1 here closes the window, as it closes the docked panel.
            .on_action(cx.listener(|this, _: &ToggleHelp, window, cx| {
                this.ws.update(cx, |w, cx| w.help_window_closed(cx)).ok();
                window.remove_window();
            }))
            .child(content)
    }
}

/// Opens the help window for the workspace `ws`. The window opens asynchronously; the workspace
/// notes its handle when it is open.
pub(super) fn open(ws: Entity<Workspace>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(440.), px(680.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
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
