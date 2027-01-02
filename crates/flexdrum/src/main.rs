//! Flexdrum: one window for previewing, batch scanning and converting Flextight scans.
//! Nothing in the app is OS specific; the transport crate chooses the SCSI backend per platform.
//!
//! Usage: `flexdrum [--simulator] [--new-instance] [FILE...]`. `--simulator` connects the
//! built-in Flextight 848 simulator and takes a preview; files (3F or TIFF) are opened as
//! documents. When Flexdrum already runs, the files go to that copy and this one exits, unless
//! `--new-instance` is given (see `flexdrum_app::single_instance`).

// Release builds on Windows are GUI programs, so Explorer and the Start menu open no console
// window beside the app. Debug builds keep the console for the log. This attribute must be at
// the crate root, so it cannot live in `platform/`.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;

use flexdrum_app::{platform, single_instance, workspace};
use flexdrum_session::remote::share::{APPIMAGE_ARG, HELPER};

fn main() {
    // An AppImage starts its sharing program through the app, which is its one entry point.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == APPIMAGE_ARG)
    {
        let why = platform::become_host(&platform::host_program(HELPER));
        eprintln!("cannot start {HELPER}: {why}");
        std::process::exit(1);
    }
    let config = flexdrum_library::ConfigDir::resolve();
    flexdrum_app::logging::init(Some(config.logs()));
    let mut simulator = false;
    let mut new_instance = false;
    let mut files = Vec::new();
    for arg in std::env::args_os().skip(1) {
        if arg == "--simulator" {
            simulator = true;
        } else if arg == single_instance::NEW_INSTANCE_FLAG {
            new_instance = true;
        } else {
            files.push(PathBuf::from(arg));
        }
    }
    // A double-click on a scan while Flexdrum runs: the running copy opens it.
    if !new_instance && !single_instance::claim(&files, config.root(), workspace::queue_open_paths)
    {
        return;
    }
    let control_root = config.root().to_path_buf();
    let app = gpui_kit::application().with_assets(flexdrum_app::icons::Assets);
    // Open With, Lightroom's Edit In and drops on the Dock icon arrive as URLs.
    app.on_open_urls(workspace::queue_open_urls);
    // macOS: a click on the Dock icon with no window open opens the main window again.
    app.on_reopen(workspace::show_main_window);
    app.run(move |cx| {
        // A UI font GPUI can draw with, before anything measures text.
        flexdrum_app::fonts::ensure_ui_font(cx);
        gpui_kit::init(cx);
        flexdrum_app::fonts::name_ui_font(cx);
        // The user's look (dark by default, like an image editor) before any window draws.
        let s = workspace::AppSettings::load();
        // The UI language before any menu or window is built.
        flexdrum_app::i18n::init(s.language.as_deref());
        // The System theme needs the OS appearance; the window corrects it when it opens.
        flexdrum_app::theme::set_system_dark(cx.window_appearance(), cx);
        workspace::apply_look(&s, cx);
        workspace::bind_keys(cx);
        cx.set_menus(workspace::menus());
        workspace::listen_for_open_requests(cx);
        workspace::control::serve_control(control_root, cx);
        workspace::reset_menus_when_closed(cx);
        workspace::open_main_window(files, simulator, cx);
    });
}
