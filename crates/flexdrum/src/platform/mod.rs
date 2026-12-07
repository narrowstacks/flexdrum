//! The app's per-OS code, laid out like `flextight-transport`: this file names the interface,
//! one file per OS implements it. Nothing outside this module checks the target OS for code
//! (only for labels and key choices).
//!
//! Each OS file provides:
//! - `display_icc(window)`: ICC data of the screen the window is on.
//! - `screen_fps(window)`: refresh rate of that screen.
//! - `system_accent()`: the OS accent color as 0xRRGGBB.
//! - `physical_memory()`: installed RAM in bytes.
//! - `reveal_label()`: the file manager's name in the "Show in ..." button.
//! - `thread_cpu_time()` / `process_cpu_time()`: CPU clocks for the UI test bench.

#[cfg(unix)]
mod posix;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(target_os = "windows")]
pub use windows::*;
