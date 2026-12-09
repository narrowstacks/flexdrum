//! Ctrl-C and termination during `scan` and `convert`: the first SIGINT or SIGTERM (Ctrl-C,
//! Ctrl-Break or closing the console on Windows) only sets a flag. The scan's observer reads it,
//! so the driver stops the scanner cleanly, and the outputs check it between files and remove
//! what they wrote. The process then exits with [`EXIT_CANCELED`]. A second signal ends it at
//! once.

use std::sync::atomic::{AtomicBool, Ordering};

/// Exit code of a run stopped by SIGINT or SIGTERM (128 + SIGINT, as shells report Ctrl-C).
pub const EXIT_CANCELED: u8 = 130;

static REQUESTED: AtomicBool = AtomicBool::new(false);

/// Whether a stop was asked for.
pub fn requested() -> bool {
    REQUESTED.load(Ordering::Relaxed)
}

/// The error a canceled run returns up to `main`.
pub fn error() -> crate::Error {
    flextight::Error::Canceled.into()
}

/// `Err` once a stop was asked for.
pub fn check() -> crate::Result<()> {
    if requested() { Err(error()) } else { Ok(()) }
}

/// Catches the signals for the rest of the run.
pub fn install() {
    imp::install();
}

#[cfg(unix)]
mod imp {
    use super::{Ordering, REQUESTED};

    extern "C" fn on_signal(_: libc::c_int) {
        // Only an atomic store: safe in a signal handler.
        REQUESTED.store(true, Ordering::Relaxed);
    }

    pub fn install() {
        for sig in [libc::SIGINT, libc::SIGTERM] {
            // SAFETY: a zeroed sigaction is valid; the handler only stores an atomic, and
            // SA_RESETHAND puts the default back so a second signal ends the process.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
                action.sa_flags = libc::SA_RESETHAND | libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(sig, &action, std::ptr::null_mut());
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{Ordering, REQUESTED};
    use windows_sys::Win32::Foundation::{FALSE, TRUE};
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    use windows_sys::core::BOOL;

    unsafe extern "system" fn on_ctrl(_: u32) -> BOOL {
        // The second event goes on to the default handler, which ends the process.
        if REQUESTED.swap(true, Ordering::Relaxed) {
            FALSE
        } else {
            TRUE
        }
    }

    pub fn install() {
        // SAFETY: registers a handler that only touches an atomic.
        unsafe {
            SetConsoleCtrlHandler(Some(on_ctrl), TRUE);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    pub fn install() {}
}
