//! The session's screen, its input desktop, and its end.

use crate::{Rect, Size};
use windows::Win32::Foundation::{HANDLE, POINT};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::Shutdown::{EWX_LOGOFF, ExitWindowsEx, SHUTDOWN_REASON};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Makes coordinates physical pixels. Has to come before anything else that is about windows.
pub fn use_physical_pixels() {
    // SAFETY: a plain call. It fails only when the awareness is set already.
    _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// The primary monitor.
pub fn size() -> Size {
    // SAFETY: plain calls.
    unsafe { Size { width: GetSystemMetrics(SM_CXSCREEN), height: GetSystemMetrics(SM_CYSCREEN) } }
}

/// All monitors together.
pub fn whole() -> Rect {
    // SAFETY: plain calls.
    unsafe {
        Rect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/// Of the primary monitor; 96 is 100%.
pub fn dpi() -> u32 {
    let (mut x, mut y) = (0, 0);
    // SAFETY: both numbers are valid to write to.
    match unsafe { GetDpiForMonitor(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), MDT_EFFECTIVE_DPI, &mut x, &mut y) } {
        Ok(()) => x,
        Err(_) => 96,
    }
}

/// The desktop that gets input now: "Default", or another one while Windows shows its logon screen. Empty when it can't be opened.
pub fn input_desktop() -> String {
    let mut name = [0u16; 256];
    // SAFETY: the buffer's size is given in bytes, and the desktop is closed after its only use.
    unsafe {
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else { return String::new() };
        let read = GetUserObjectInformationW(HANDLE(desktop.0), UOI_NAME, Some(name.as_mut_ptr().cast()), size_of_val(&name) as u32, None);
        _ = CloseDesktop(desktop);
        if read.is_err() {
            return String::new();
        }
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end])
}

/// Logs off the session this process runs in, whichever that is: the caller has to know that it is the agents' own.
pub fn log_off_own_session() -> bool {
    // SAFETY: a plain call.
    !crate::hands_off() && unsafe { ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0)).is_ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_can_be_described() {
        assert!(size().width > 0 && whole().width >= size().width);
        assert!(dpi() >= 96);
        // While the session is locked or disconnected it is another one or none.
        assert!(["Default", "Winlogon", ""].contains(&input_desktop().as_str()));
    }
}
