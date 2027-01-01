//! Nabu is a command as well as a window, so Windows may give it a console.

use std::env;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::ptr::null_mut;

use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
use windows_sys::core::w;

use super::wide;

/// Leaves the console. Returns whether another process opens the window, so that a terminal
/// does not have to wait for it.
pub fn leave() -> Result<bool, String> {
    let mut ids = [0; 2];
    // SAFETY: `ids` is as long as stated.
    let users = unsafe { GetConsoleProcessList(ids.as_mut_ptr(), 2) };
    match users {
        0 => Ok(false),
        1 => {
            // SAFETY: a plain call.
            unsafe { FreeConsole() };
            Ok(false)
        }
        _ => {
            let program = env::current_exe().map_err(|e| e.to_string())?;
            Command::new(program)
                .args(env::args_os().skip(1))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map(|_| true)
                .map_err(|e| format!("cannot open the window: {e}"))
        }
    }
}

pub fn report(text: &str) {
    let text = wide(text);
    // SAFETY: both texts end with a zero and outlive the call.
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), w!("Nabu Files"), MB_ICONERROR) };
}
