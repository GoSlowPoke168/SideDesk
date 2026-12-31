//! Child sessions.

use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SESSION, WTSConnectState, WTSDisconnected, WTSEnableChildSessions, WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSGetChildSessionId,
    WTSIsChildSessionsEnabled, WTSLogoffSession, WTSQuerySessionInformationW,
};
use windows_core::{BOOL, Error, PWSTR, Result};

use crate::process::own_session;

pub fn child_sessions_enabled() -> bool {
    let mut enabled = BOOL(0);
    // SAFETY: a place for the answer.
    unsafe { WTSIsChildSessionsEnabled(&mut enabled).as_bool() && enabled.as_bool() }
}

/// Needs an elevated process.
pub fn enable_child_sessions(on: bool) -> Result<()> {
    // SAFETY: no pointers.
    if unsafe { WTSEnableChildSessions(on) }.as_bool() { Ok(()) } else { Err(Error::from_thread()) }
}

/// None when this session has no child, which Windows also says with the id u32::MAX.
pub fn child_session() -> Option<u32> {
    let mut id = u32::MAX;
    // SAFETY: a place for the answer.
    (unsafe { WTSGetChildSessionId(&mut id) }.as_bool() && id != u32::MAX).then_some(id)
}

/// This process runs in the session at the PC's own screen and keyboard, which is never the agents'.
pub fn at_console() -> bool {
    // SAFETY: a plain call.
    own_session() == Some(unsafe { WTSGetActiveConsoleSessionId() })
}

/// The session this process runs in has no screen, as after the PC has slept.
pub fn disconnected() -> bool {
    let (mut answer, mut bytes) = (PWSTR::null(), 0);
    // SAFETY: places for the answer, which is a number for this question and is freed after its only use.
    unsafe {
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSConnectState, &mut answer, &mut bytes).is_err() {
            return false;
        }
        let state = answer.0.cast::<i32>().read_unaligned();
        WTSFreeMemory(answer.0.cast());
        state == WTSDisconnected.0
    }
}

/// Refuses the session this process runs in.
pub fn log_off(session: u32, wait: bool) -> bool {
    // SAFETY: this computer, and a session that is not ours.
    may_log_off(session, own_session()) && unsafe { WTSLogoffSession(None, session, wait) }.is_ok()
}

/// 0 is the services' session and u32::MAX means the current one. Without knowing our own, none is safe.
fn may_log_off(session: u32, own: Option<u32>) -> bool {
    session != 0 && session != u32::MAX && own.is_some_and(|own| own != session)
}

#[cfg(test)]
mod tests {
    use super::*;

    // `log_off` itself is never called with a session here: a broken guard would log the user off.
    #[test]
    fn never_the_own_session() {
        assert!(may_log_off(3, Some(2)));
        for (session, own) in [(2, Some(2)), (0, Some(2)), (u32::MAX, Some(2)), (3, None)] {
            assert!(!may_log_off(session, own), "{session} {own:?}");
        }
    }

    #[test]
    fn asking_changes_nothing() {
        let enabled = child_sessions_enabled();
        assert_ne!(child_session(), Some(u32::MAX));
        assert_eq!(child_sessions_enabled(), enabled);
    }
}
