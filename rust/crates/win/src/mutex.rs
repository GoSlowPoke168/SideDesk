//! Named mutexes, by which a second copy of a program notices the first.

use std::os::windows::io::{FromRawHandle, OwnedHandle};

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows_core::HSTRING;

/// Exists as long as this value.
pub struct NamedMutex {
    _handle: OwnedHandle,
}

/// None when another process already has a mutex of this name.
pub fn first(name: &str) -> Option<NamedMutex> {
    if name.contains('\0') {
        return None;
    }
    // Made here, so that nothing is freed between the call and asking what it said.
    let name = HSTRING::from(name);
    // Never owned: only whether it exists counts. Another account's refuses access, which is also not being first.
    // SAFETY: the name lives through the call.
    let handle = unsafe { CreateMutexW(None, false, &name) }.ok()?;
    // SAFETY: asked right after the call that says so here.
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // SAFETY: a new handle that nobody else owns.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    (!existed).then_some(NamedMutex { _handle: handle })
}

/// Whether another process has a mutex of this name. Makes none, which could look like that process to a third.
pub fn exists(name: &str) -> bool {
    if name.contains('\0') {
        return false;
    }
    let name = HSTRING::from(name);
    // SAFETY: the name lives through the call.
    let Ok(handle) = (unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) }) else {
        return false;
    };
    // SAFETY: a new handle that nobody else owns.
    drop(unsafe { OwnedHandle::from_raw_handle(handle.0) });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first() {
        let name = format!(r"Local\sidedesk-test-{}", std::process::id());
        assert!(!exists(&name));
        let one = first(&name);
        assert!(exists(&name));
        assert!(one.is_some());
        assert!(first(&name).is_none());
        assert!(first(&name).is_none(), "a refused attempt leaves nothing behind");
        drop(one);
        assert!(first(&name).is_some());
    }
}
