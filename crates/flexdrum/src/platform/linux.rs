//! Linux: no display profile or accent color source yet (colord is on the roadmap).

use gpui_kit::Window;

pub use super::posix::{physical_memory, process_cpu_time, thread_cpu_time};

pub fn display_icc(_window: &Window) -> Option<Vec<u8>> {
    None
}

pub fn screen_fps(_window: &Window) -> Option<u32> {
    None
}

pub fn system_accent() -> Option<u32> {
    None
}

pub fn reveal_label() -> &'static str {
    "Show in folder"
}

pub fn prepare_notifications() {}

/// No desktop notification code on Linux yet.
pub fn post_notification(_n: &crate::notify::Notification, _sound: bool) -> super::Delivery {
    super::Delivery::Unavailable("desktop notifications are not available on Linux yet".into())
}

pub fn notification_events() -> Option<async_channel::Receiver<super::NotificationEvent>> {
    None
}

pub fn set_badge(_failed: u32) {}
