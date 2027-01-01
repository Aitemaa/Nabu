use std::time::{SystemTime, UNIX_EPOCH};

use nabu_ui::Clock;

pub fn now() -> Clock {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    local(now.map_or(0, |d| d.as_secs()))
}

#[cfg(unix)]
pub fn local(seconds: u64) -> Clock {
    let mut out = std::mem::MaybeUninit::<libc::tm>::zeroed();
    let seconds = seconds as libc::time_t;
    // SAFETY: both pointers are valid for the call, and a zeroed `tm` is a valid value.
    let tm = unsafe {
        libc::localtime_r(&raw const seconds, out.as_mut_ptr());
        out.assume_init()
    };
    Clock {
        year: tm.tm_year + 1900,
        month: tm.tm_mon as u8 + 1,
        day: tm.tm_mday as u8,
        hour: tm.tm_hour as u8,
        minute: tm.tm_min as u8,
    }
}

#[cfg(windows)]
pub fn local(seconds: u64) -> Clock {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    const SECONDS_TO_1970: u64 = 11_644_473_600;
    let ticks = seconds
        .saturating_add(SECONDS_TO_1970)
        .saturating_mul(10_000_000);
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: every pointer is valid for its call. Null means the time zone of the user.
    unsafe {
        FileTimeToSystemTime(&raw const time, &raw mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &raw const utc, &raw mut local);
    }
    Clock {
        year: local.wYear.into(),
        month: local.wMonth as u8,
        day: local.wDay as u8,
        hour: local.wHour as u8,
        minute: local.wMinute as u8,
    }
}
