//! Windows' own box for an account and its password.

use crate::{crypto, hands_off};
use std::ffi::c_void;
use std::time::Duration;
use windows::Win32::Foundation::{E_ACCESSDENIED, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible};
use windows::Win32::Security::Credentials::{
    CRED_PACK_GENERIC_CREDENTIALS, CREDUI_INFOW, CREDUIWIN_GENERIC, CredPackAuthenticationBufferW, CredUIPromptForWindowsCredentialsW,
    CredUnPackAuthenticationBufferW,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HSTRING, PCWSTR, PWSTR, Result, w};

/// A window that nobody sees, in the middle of the main screen and in front, for Windows' boxes to belong to.
pub struct Owner(HWND);

impl Owner {
    /// Takes the foreground, so it is refused in a program that leaves the session alone.
    pub fn new() -> Result<Owner> {
        if hands_off() {
            return Err(Error::from_hresult(E_ACCESSDENIED));
        }
        unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            // SAFETY: the arguments are the ones Windows gave.
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        let middle = crate::screen::size();
        // SAFETY: the class is made again by each call, which Windows refuses harmlessly; the strings are constants.
        unsafe {
            let module = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module, lpszClassName: w!("SideDesk.Owner"), ..Default::default() };
            RegisterClassW(&class);
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
                class.lpszClassName,
                w!("SideDesk"),
                WS_POPUP | WS_VISIBLE,
                middle.width / 2,
                middle.height / 2,
                1,
                1,
                None,
                None,
                Some(module),
                None,
            )?;
            _ = SetForegroundWindow(window);
            Ok(Owner(window))
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: made by `new` on this thread, since Owner isn't Send.
        unsafe { _ = DestroyWindow(self.0) };
    }
}

/// The user's name as Windows wants it for signing in: the computer or domain, a backslash, the name.
pub fn account() -> String {
    let mut name = [0u16; 512];
    let mut length = name.len() as u32;
    // SAFETY: the buffer has the length said.
    if unsafe { GetUserNameExW(NameSamCompatible, Some(PWSTR(name.as_mut_ptr())), &mut length) } != 0 {
        return String::from_utf16_lossy(&name[..length as usize]);
    }
    format!(r"{}\{}", crate::process::computer_name(), crate::process::user_name())
}

/// The name and the password that were typed, or None when the user cancelled. Blocks. The caller wipes the password.
pub fn ask(account: &str, text: &str) -> Option<(String, Vec<u16>)> {
    let owner = Owner::new().ok()?;
    let (caption, text) = (HSTRING::from("SideDesk"), HSTRING::from(text));
    let info = CREDUI_INFOW {
        cbSize: size_of::<CREDUI_INFOW>() as u32,
        hwndParent: owner.0,
        pszMessageText: PCWSTR(text.as_ptr()),
        pszCaptionText: PCWSTR(caption.as_ptr()),
        ..Default::default()
    };
    let filled_in = packed(account)?;
    let (mut package, mut answer, mut size) = (0, std::ptr::null_mut::<c_void>(), 0);
    let error = std::thread::scope(|scope| {
        let (closed, wait) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || {
            // Windows can open this box behind the other windows when a program without the foreground asks for it.
            for _ in 0..50 {
                if wait.recv_timeout(Duration::from_millis(100)) != Err(std::sync::mpsc::RecvTimeoutError::Timeout) || bring_forward() {
                    return;
                }
            }
        });
        // SAFETY: everything pointed to lives through the call.
        let error = unsafe {
            CredUIPromptForWindowsCredentialsW(
                Some(&info),
                0,
                &mut package,
                Some(filled_in.as_ptr().cast()),
                filled_in.len() as u32,
                &mut answer,
                &mut size,
                None,
                CREDUIWIN_GENERIC,
            )
        };
        drop(closed);
        error
    });
    if error != 0 || answer.is_null() {
        return None;
    }
    let typed = unpacked(answer, size);
    // SAFETY: the box gave this memory with its size, to be wiped and freed by us once.
    unsafe {
        crypto::wipe(std::slice::from_raw_parts_mut(answer.cast::<u8>(), size as usize));
        CoTaskMemFree(Some(answer));
    }
    typed
}

fn bring_forward() -> bool {
    // SAFETY: plain calls.
    unsafe {
        let Ok(prompt) = FindWindowW(w!("Credential Dialog Xaml Host"), None) else { return false };
        GetForegroundWindow() == prompt || !hands_off() && SetForegroundWindow(prompt).as_bool()
    }
}

/// The name for the box to begin with, and no password.
fn packed(account: &str) -> Option<Vec<u8>> {
    let account = HSTRING::from(account);
    let mut size = 0;
    // SAFETY: the first call only asks for the size, the second has a buffer of that size; the texts live through both.
    unsafe {
        _ = CredPackAuthenticationBufferW(CRED_PACK_GENERIC_CREDENTIALS, &account, w!(""), None, &mut size);
        let mut buffer = vec![0u8; size as usize];
        CredPackAuthenticationBufferW(CRED_PACK_GENERIC_CREDENTIALS, &account, w!(""), Some(buffer.as_mut_ptr()), &mut size).ok()?;
        Some(buffer)
    }
}

fn unpacked(answer: *const c_void, size: u32) -> Option<(String, Vec<u16>)> {
    // The longest that Windows allows: 513 characters of a name, 256 of a password, each with its end.
    let (mut name, mut domain, mut password) = ([0u16; 515], [0u16; 515], [0u16; 515]);
    let lengths = [515u32; 3];
    let [mut name_length, mut domain_length, mut password_length] = lengths;
    // SAFETY: the buffers have the lengths said, and the answer has its size.
    let read = unsafe {
        CredUnPackAuthenticationBufferW(
            CRED_PACK_GENERIC_CREDENTIALS,
            answer,
            size,
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_length,
            Some(PWSTR(domain.as_mut_ptr())),
            Some(&mut domain_length),
            Some(PWSTR(password.as_mut_ptr())),
            &mut password_length,
        )
    };
    let until_end = |text: &[u16]| text.iter().position(|&unit| unit == 0).unwrap_or(text.len());
    let typed = read.is_ok().then(|| {
        let (name, domain) = [&name, &domain].map(|text| String::from_utf16_lossy(&text[..until_end(text)])).into();
        let name = if domain.is_empty() { name } else { format!(r"{domain}\{name}") };
        (name, password[..until_end(&password)].to_vec())
    });
    crypto::wipe_text(&mut password);
    typed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_goes_in_and_comes_out() {
        let packed = packed(r"PC\Jörg").unwrap();
        assert_eq!(unpacked(packed.as_ptr().cast(), packed.len() as u32), Some((r"PC\Jörg".to_owned(), Vec::new())));
        assert!(account().contains('\\'));
    }

    #[test]
    fn hands_off_shows_no_box() {
        crate::leave_session_alone();
        assert!(Owner::new().is_err() && ask("x", "y").is_none());
    }
}
