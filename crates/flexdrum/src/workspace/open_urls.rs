//! Files the OS asks the running app to open (Open With, Lightroom's Edit In, a drop on the Dock
//! icon): macOS hands them over as `file://` URLs, possibly before the window exists. A second
//! launch on any OS hands its files over through `crate::single_instance`.

use std::path::PathBuf;

use gpui_kit::*;

type OpenQueue = (
    async_channel::Sender<Vec<PathBuf>>,
    async_channel::Receiver<Vec<PathBuf>>,
);

fn open_queue() -> &'static OpenQueue {
    static QUEUE: std::sync::OnceLock<OpenQueue> = std::sync::OnceLock::new();
    QUEUE.get_or_init(async_channel::unbounded)
}

/// Files the OS asked the app to open (Open With, Lightroom's Edit In, a drop on the Dock icon),
/// as `file://` URLs. They wait until the window exists and then open like the Open command.
pub fn queue_open_urls(urls: Vec<String>) {
    let paths: Vec<PathBuf> = urls
        .iter()
        .filter_map(|u| flexdrum_imaging::roundtrip::file_url_path(u))
        .collect();
    if !paths.is_empty() {
        let _ = open_queue().0.try_send(paths);
    }
}

/// Files a second launch of the app handed to this one (see `crate::single_instance`); none
/// only brings the main window to the front. Callable from any thread.
pub fn queue_open_paths(paths: Vec<PathBuf>) {
    let _ = open_queue().0.try_send(paths);
}

/// Opens the files the OS hands the running app (see [`queue_open_urls`] and
/// [`queue_open_paths`]) in the main window, which opens first when the user closed it; with no
/// files, brings the main window to the front. Called once, at launch.
pub fn listen_for_open_requests(cx: &mut App) {
    let rx = open_queue().1.clone();
    cx.spawn(async move |cx| {
        while let Ok(paths) = rx.recv().await {
            cx.update(|cx| {
                if paths.is_empty() {
                    super::main_window::show_main_window(cx);
                } else {
                    super::main_window::open_files(paths, cx);
                }
            });
        }
    })
    .detach();
}
