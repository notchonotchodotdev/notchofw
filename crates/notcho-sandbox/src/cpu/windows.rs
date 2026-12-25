//! The Windows thread CPU clock behind `ThreadCpuClock`.

use std::time::Duration;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

// shortcut: these times advance in scheduler ticks (about 15.6 ms), so a job may run up to a
// tick past its budget; use QueryThreadCycleTime if that proves too coarse.
pub fn thread_time() -> Duration {
    let [mut creation, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the current-thread pseudo-handle is always valid; the FILETIMEs are writable.
    unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &raw mut creation,
            &raw mut exit,
            &raw mut kernel,
            &raw mut user,
        )
    };
    super::kernel_plus_user(
        [kernel.dwHighDateTime, kernel.dwLowDateTime],
        [user.dwHighDateTime, user.dwLowDateTime],
    )
}
