use std::path::Path;
use std::process::Command;
use std::time::Duration;

use tray_icon::menu::{MenuEvent, MenuEventReceiver};
use windows_sys::Win32::System::Threading::INFINITE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MSG, MWMO_INPUTAVAILABLE,
    MessageBoxW, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    TranslateMessage,
};

pub const TEMPLATE_ICON: bool = false;
pub const TITLE: Option<&str> = None;
/// A click opens the menu.
pub const CLICK_OPENS_APP: bool = false;

pub use super::plain::{set_icon, with_icon};

pub fn init() {}

/// Runs the message loop, which the icon and its menu need, until a click or `time` is over.
pub fn next_event(menu: &MenuEventReceiver, time: Duration) -> Option<MenuEvent> {
    let wait = u32::try_from(time.as_millis()).unwrap_or(INFINITE);
    // SAFETY: waits for this thread's messages and hands them on; `msg` is ours.
    unsafe {
        MsgWaitForMultipleObjectsEx(0, std::ptr::null(), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    menu.try_recv().ok()
}

pub fn tell(title: &str, text: &str) {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let (title, text) = (wide(title), wide(text));
    // SAFETY: two texts that end in zero and live until the call returns.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND,
        );
    }
}

pub fn app_command(exe: &Path) -> Command {
    super::sibling_app(exe)
}
