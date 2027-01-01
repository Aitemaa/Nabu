//! Ctrl+C stops between steps or chunks, so that no half copy is left behind.

use std::sync::atomic::{AtomicBool, Ordering};

static PRESSED: AtomicBool = AtomicBool::new(false);

pub fn pressed() -> bool {
    PRESSED.load(Ordering::Relaxed)
}

#[cfg(unix)]
pub fn listen() {
    extern "C" fn stop(_: libc::c_int) {
        if PRESSED.swap(true, Ordering::Relaxed) {
            // SAFETY: `_exit` is allowed in signal handlers.
            unsafe { libc::_exit(130) }
        }
    }
    // SAFETY: the handler only uses an atomic and `_exit`.
    unsafe { libc::signal(libc::SIGINT, stop as *const () as libc::sighandler_t) };
}

#[cfg(windows)]
pub fn listen() {
    use windows_sys::Win32::System::Console::{CTRL_C_EVENT, SetConsoleCtrlHandler};
    unsafe extern "system" fn stop(event: u32) -> i32 {
        (event == CTRL_C_EVENT && !PRESSED.swap(true, Ordering::Relaxed)).into()
    }
    // SAFETY: the handler only uses an atomic.
    unsafe { SetConsoleCtrlHandler(Some(stop), 1) };
}
