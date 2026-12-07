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
