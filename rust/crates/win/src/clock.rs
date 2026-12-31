//! Windows' coarse clock and waits. std's own sleep is finer than the engine's timings were tuned with.

use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::Sleep;

/// Milliseconds since Windows started.
pub fn ticks() -> i64 {
    // SAFETY: a plain call.
    unsafe { GetTickCount64() as i64 }
}

/// Lasts up to a tick (15.6 ms) longer than asked, except while a `Precise` exists.
pub fn sleep(ms: u32) {
    // SAFETY: a plain call.
    unsafe { Sleep(ms) }
}

/// While it exists, short sleeps are really short.
pub struct Precise(());

impl Precise {
    pub fn start() -> Precise {
        // SAFETY: a plain call, undone in drop.
        unsafe { timeBeginPeriod(1) };
        Precise(())
    }
}

impl Drop for Precise {
    fn drop(&mut self) {
        // SAFETY: matches the call in `start`.
        unsafe { timeEndPeriod(1) };
    }
}
