//! Flexdrum: one window for previewing, batch scanning and converting Flextight scans.
//! Nothing in the app is OS specific; the transport crate chooses the SCSI backend per platform.
//!
//! Usage: `flexdrum [--simulator] [FILE...]`. `--simulator` connects the built-in Flextight 848
//! simulator and takes a preview; files (3F or TIFF) are opened as documents.

use std::path::PathBuf;

use flexdrum_app::workspace;
use gpui_kit::component::TitleBar;
use gpui_kit::*;

fn main() {
    env_logger::init();
    let mut simulator = false;
    let mut files = Vec::new();
    for arg in std::env::args_os().skip(1) {
        if arg == "--simulator" {
            simulator = true;
        } else {
            files.push(PathBuf::from(arg));
        }
    }
    gpui_kit::application()
        .with_assets(flexdrum_app::icons::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // The user's look (dark by default, like an image editor) before any window draws.
            let s = workspace::AppSettings::load();
            flexdrum_app::theme::apply(s.brightness, s.accent, s.text_size, cx);
            workspace::bind_keys(cx);
            cx.set_menus(workspace::menus());
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            // A transparent title bar: the toolbar is drawn in it, beside the traffic lights.
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Flexdrum".into()),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| {
                    let mut w = workspace::Workspace::new(window, cx);
                    if !files.is_empty() {
                        w.open_paths(files.clone(), cx);
                    }
                    if simulator {
                        w.demo(cx);
                    }
                    w
                })
            })
            .expect("open main window");
            cx.activate(true);
        });
}
