//! The main window: opened at launch, and again after the user closed it. On macOS the app keeps
//! running with no window, and a click on the Dock icon or Window > Main Window opens it again.
//! On Windows and Linux, closing the last window quits (GPUI's default), after the quit guard.

use std::path::PathBuf;

use gpui_kit::component::TitleBar;
use gpui_kit::*;

use super::Workspace;

/// The smallest size of the main window, points. On macOS the toolbar also has the traffic lights and
/// the name of the app.
const MIN_SIZE: (f32, f32) = (if crate::platform::MAC { 860. } else { 800. }, 560.);

/// Requests to open the main window while one is already opening (it opens asynchronously):
/// files that arrive meanwhile wait for it, so a launch with Open With never makes two windows.
#[derive(Debug, Default)]
struct Opener {
    opening: bool,
    pending: Vec<PathBuf>,
}

impl Opener {
    /// A request to open the window with `files`: the files to open it with now, or None when a
    /// window is already opening (the files then go to it).
    fn request(&mut self, files: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
        if self.opening {
            self.pending.extend(files);
            return None;
        }
        self.opening = true;
        Some(files)
    }

    /// The window opened (or could not): the files that arrived while it opened.
    fn opened(&mut self) -> Vec<PathBuf> {
        self.opening = false;
        std::mem::take(&mut self.pending)
    }
}

/// The main window and its workspace, while they exist.
#[derive(Default)]
struct MainWindow {
    window: Option<AnyWindowHandle>,
    workspace: Option<WeakEntity<Workspace>>,
    opener: Opener,
}

impl Global for MainWindow {}

/// The main window's workspace, when the window is open.
pub(super) fn workspace(cx: &App) -> Option<Entity<Workspace>> {
    cx.try_global::<MainWindow>()?.workspace.as_ref()?.upgrade()
}

/// The main window, when it is open.
pub(super) fn window(cx: &App) -> Option<AnyWindowHandle> {
    workspace(cx)?;
    cx.try_global::<MainWindow>()?.window
}

/// Notes the main window's workspace, from `Workspace::new` (so the UI test harness, which
/// builds its own window, has one too).
pub(super) fn register(workspace: WeakEntity<Workspace>, window: AnyWindowHandle, cx: &mut App) {
    let main = cx.default_global::<MainWindow>();
    main.window = Some(window);
    main.workspace = Some(workspace);
}

/// Opens the main window with `files` (3F or TIFF). `simulator` connects the built-in simulator
/// and takes a preview.
pub fn open_main_window(files: Vec<PathBuf>, simulator: bool, cx: &mut App) {
    let Some(files) = cx.default_global::<MainWindow>().opener.request(files) else {
        return;
    };
    let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
    // A transparent title bar: the toolbar is drawn in it, beside the traffic lights.
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Smaller, and the toolbar's last buttons do not fit.
        window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
        app_id: Some(crate::platform::APP_ID.into()),
        titlebar: Some(TitlebarOptions {
            title: Some("Flexdrum".into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let mut w = Workspace::new(window, cx);
            if !files.is_empty() {
                w.open_paths(files, cx);
            }
            if simulator {
                w.demo(cx);
            }
            w
        })
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            let late = cx.default_global::<MainWindow>().opener.opened();
            match opened {
                Ok((_, ws)) if !late.is_empty() => ws.update(cx, |w, cx| w.open_paths(late, cx)),
                Ok(_) => {}
                Err(e) => log::error!("main window: {e:#}"),
            }
        })
    })
    .detach();
    cx.activate(true);
}

/// Brings the main window to the front, or opens it again when the user closed it (the Dock
/// icon, Window > Main Window).
pub fn show_main_window(cx: &mut App) {
    let shown = workspace(cx).is_some()
        && cx
            .try_global::<MainWindow>()
            .and_then(|m| m.window)
            .is_some_and(|w| {
                w.update(cx, |_, window, _| window.activate_window())
                    .is_ok()
            });
    if shown {
        cx.activate(true);
    } else {
        open_main_window(Vec::new(), false, cx);
    }
}

/// Files the OS asked the app to open: to the main window, which opens first when it is closed.
pub(super) fn open_files(paths: Vec<PathBuf>, cx: &mut App) {
    match workspace(cx) {
        Some(ws) => {
            ws.update(cx, |w, cx| w.open_paths(paths, cx));
            cx.activate(true);
        }
        None => open_main_window(paths, false, cx),
    }
}

/// With no window left (macOS keeps the app running), the menu bar goes back to the menus that
/// work without one: Quit, and Window > Main Window.
pub fn reset_menus_when_closed(cx: &mut App) {
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.set_menus(super::menus());
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::Opener;
    use std::path::PathBuf;

    #[test]
    fn files_that_arrive_while_the_window_opens_wait_for_it() {
        let mut o = Opener::default();
        let a = vec![PathBuf::from("a.fff")];
        assert_eq!(o.request(a.clone()), Some(a));
        assert_eq!(o.request(vec![PathBuf::from("b.fff")]), None);
        assert_eq!(o.request(Vec::new()), None);
        assert_eq!(o.opened(), vec![PathBuf::from("b.fff")]);
        // Closed and opened again: a new window, with nothing left over.
        assert_eq!(o.request(Vec::new()), Some(Vec::new()));
        assert!(o.opened().is_empty());
    }
}
