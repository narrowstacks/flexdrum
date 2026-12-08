//! The app context `flexdrum-uitest` drives its offscreen window with.
//!
//! On macOS it is GPUI's `VisualTestAppContext`: the real platform under a test dispatcher,
//! drawing through Metal. GPUI builds that context for macOS only, so elsewhere the runner uses
//! GPUI's `HeadlessAppContext` with the platform's real text system (so layout and text measure
//! as in the app) and the platform's headless renderer where GPUI has one (Linux). Windows has
//! none: `shot` is skipped there, commands that check pixels (`expect-seamless-tiles`, `record`,
//! `check-stale`) fail with an error, and everything else (clicks, keys, layout, state) runs.
//!
//! [`UiTestExt`] gives the headless context the calls the runner makes that only the visual
//! context has, with the same names and signatures, so the runner has no OS checks.

use std::sync::Arc;

use gpui_kit::AssetSource;

#[cfg(target_os = "macos")]
pub use gpui_kit::VisualTestAppContext as UiTestContext;

#[cfg(not(target_os = "macos"))]
pub use gpui_kit::HeadlessAppContext as UiTestContext;

#[cfg(not(target_os = "macos"))]
pub use headless::UiTestExt;

/// A context on this OS's platform, loading icons and images from `assets`.
#[cfg(target_os = "macos")]
pub fn ui_test_context(assets: Arc<dyn AssetSource>) -> UiTestContext {
    UiTestContext::with_asset_source(gpui_kit::platform::current_platform(false), assets)
}

/// A context on this OS's platform, loading icons and images from `assets`.
#[cfg(not(target_os = "macos"))]
pub fn ui_test_context(assets: Arc<dyn AssetSource>) -> UiTestContext {
    // A headless platform has no real text system on Windows: take a windowed one's.
    let text_system = gpui_kit::platform::current_platform(false).text_system();
    UiTestContext::with_platform(
        text_system,
        assets,
        gpui_kit::platform::current_headless_renderer,
    )
}

/// Whether the context can read the window's pixels (`capture_screenshot`).
#[cfg(target_os = "macos")]
pub fn captures_pixels() -> bool {
    true
}

/// Whether the context can read the window's pixels (`capture_screenshot`).
#[cfg(not(target_os = "macos"))]
pub fn captures_pixels() -> bool {
    gpui_kit::platform::current_headless_renderer().is_ok_and(|r| r.is_some())
}

#[cfg(not(target_os = "macos"))]
mod headless {
    use gpui_kit::*;

    /// What `VisualTestAppContext` has and `HeadlessAppContext` lacks, as the runner calls it.
    pub trait UiTestExt {
        fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R;

        fn open_offscreen_window<V: Render + 'static>(
            &mut self,
            size: Size<Pixels>,
            build_root: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
        ) -> Result<WindowHandle<V>>;

        fn simulate_event<E: InputEvent>(&mut self, window: AnyWindowHandle, event: E);

        fn simulate_keystrokes(&mut self, window: AnyWindowHandle, keystrokes: &str);

        fn simulate_input(&mut self, window: AnyWindowHandle, input: &str);

        fn simulate_mouse_move(
            &mut self,
            window: AnyWindowHandle,
            position: Point<Pixels>,
            button: impl Into<Option<MouseButton>>,
            modifiers: Modifiers,
        ) {
            self.simulate_event(
                window,
                MouseMoveEvent {
                    position,
                    modifiers,
                    pressed_button: button.into(),
                },
            );
        }

        fn simulate_mouse_down(
            &mut self,
            window: AnyWindowHandle,
            position: Point<Pixels>,
            button: MouseButton,
            modifiers: Modifiers,
        ) {
            self.simulate_event(
                window,
                MouseDownEvent {
                    position,
                    modifiers,
                    button,
                    click_count: 1,
                    first_mouse: false,
                },
            );
        }

        fn simulate_mouse_up(
            &mut self,
            window: AnyWindowHandle,
            position: Point<Pixels>,
            button: MouseButton,
            modifiers: Modifiers,
        ) {
            self.simulate_event(
                window,
                MouseUpEvent {
                    position,
                    modifiers,
                    button,
                    click_count: 1,
                },
            );
        }

        fn simulate_click(
            &mut self,
            window: AnyWindowHandle,
            position: Point<Pixels>,
            modifiers: Modifiers,
        ) {
            self.simulate_mouse_down(window, position, MouseButton::Left, modifiers);
            self.simulate_mouse_up(window, position, MouseButton::Left, modifiers);
        }
    }

    impl UiTestExt for HeadlessAppContext {
        fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R {
            f(&self.app.borrow())
        }

        fn open_offscreen_window<V: Render + 'static>(
            &mut self,
            size: Size<Pixels>,
            build_root: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
        ) -> Result<WindowHandle<V>> {
            self.open_window(size, build_root)
        }

        fn simulate_event<E: InputEvent>(&mut self, window: AnyWindowHandle, event: E) {
            let _ = self.update_window(window, |_, window, cx| {
                window.dispatch_event(event.to_platform_input(), cx);
            });
            self.run_until_parked();
        }

        fn simulate_keystrokes(&mut self, window: AnyWindowHandle, keystrokes: &str) {
            let os = self.read(|cx| cx.platform_info().os);
            for text in keystrokes.split_whitespace() {
                let keystroke = Keystroke::parse_with_os(text, os)
                    .unwrap_or_else(|_| panic!("invalid keystroke: {text}"));
                let _ = self.update_window(window, |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                });
            }
            self.run_until_parked();
        }

        fn simulate_input(&mut self, window: AnyWindowHandle, input: &str) {
            for c in input.chars() {
                let keystroke = Keystroke {
                    modifiers: Modifiers::default(),
                    key: c.to_string(),
                    key_char: Some(c.to_string()),
                };
                let _ = self.update_window(window, |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                });
            }
            self.run_until_parked();
        }
    }
}
