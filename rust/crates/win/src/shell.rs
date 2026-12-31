//! Starting things the way Explorer does, and other small services of the shell.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::UI::Shell::{
    ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_COMMAND, AssocQueryStringW, FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{SHOW_WINDOW_CMD, SW_HIDE, SW_SHOWNORMAL};
use windows_core::{HSTRING, PCWSTR, PWSTR};

/// Shell-executes a program with a hidden window and waits for it to end. It inherits none of our handles.
pub fn run_hidden(program: &str, arguments: &str, wait: Duration) -> io::Result<()> {
    if let Some(process) = execute(program, arguments, SW_HIDE)? {
        // One that takes longer is left running.
        crate::process::wait(&process, wait);
    }
    Ok(())
}

/// Opens a program or document as a double click would.
pub fn open(file: &str) -> io::Result<()> {
    execute(file, "", SW_SHOWNORMAL).map(drop)
}

/// The command line registered for opening a kind of file (".txt") or address ("https"), with %1 where that goes. None when there
/// is none, as for a Store app.
pub fn registered(kind: &str) -> Option<String> {
    if kind.contains('\0') {
        return None;
    }
    let kind = HSTRING::from(kind);
    let mut command = vec![0u16; 2048];
    let mut length = command.len() as u32;
    // SAFETY: the buffer has the length said; the texts live through the call.
    let asked = unsafe {
        AssocQueryStringW(
            ASSOCF_INIT_IGNOREUNKNOWN,
            ASSOCSTR_COMMAND,
            &kind,
            windows_core::w!("open"),
            Some(PWSTR(command.as_mut_ptr())),
            &mut length,
        )
    };
    let text = String::from_utf16_lossy(&command[..command.iter().position(|&unit| unit == 0)?]);
    (asked.is_ok() && !text.trim().is_empty()).then_some(text)
}

/// The process it started, when it started one. On a thread of its own, because the shell wants one set up its way.
fn execute(file: &str, arguments: &str, show: SHOW_WINDOW_CMD) -> io::Result<Option<OwnedHandle>> {
    if file.contains('\0') || arguments.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (file, arguments) = (HSTRING::from(file), HSTRING::from(arguments));
    let run = move || {
        // SAFETY: a new thread, set up once and taken down below.
        let initialised = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(arguments.as_ptr()),
            nShow: show.0,
            ..Default::default()
        };
        // SAFETY: the strings live until the call returns, which with NOASYNC is when it is done with them.
        let started = unsafe { ShellExecuteExW(&mut info) }.map_err(io::Error::from);
        if initialised.is_ok() {
            // SAFETY: pairs with the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        // SAFETY: a new handle that nobody else owns, when there is one.
        started.map(|()| (!info.hProcess.is_invalid()).then(|| unsafe { OwnedHandle::from_raw_handle(info.hProcess.0) }))
    };
    std::thread::spawn(run).join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The user's folder for data of this computer.
pub fn local_app_data() -> Option<PathBuf> {
    // SAFETY: the text is copied before it is freed, once.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None).ok()?;
        let copy = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Some(copy.into())
    }
}

/// Fills in the %variables% of a path. An unknown one stays as it is.
pub fn expand(text: &str) -> String {
    if text.contains('\0') {
        return text.to_owned();
    }
    let source = HSTRING::from(text);
    let mut buffer = vec![0u16; 260];
    loop {
        // SAFETY: the source lives through the call, and the buffer's length goes with it.
        let needed = unsafe { ExpandEnvironmentStringsW(&source, Some(&mut buffer)) } as usize;
        match needed {
            0 => return text.to_owned(),
            n if n <= buffer.len() => return String::from_utf16_lossy(&buffer[..n - 1]),
            n => buffer.resize(n, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables() {
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(expand(r"%SystemRoot%\x"), format!(r"{root}\x"));
        assert_eq!(expand("%no such variable% 100%"), "%no such variable% 100%");
        assert_eq!(expand(""), "");
        let long = "é".repeat(1000);
        assert_eq!(expand(&long), long);
    }

    #[test]
    fn runs_hidden_and_waits() {
        let file = std::env::temp_dir().join(format!("sidedesk-test-shell-{}.txt", std::process::id()));
        run_hidden("cmd.exe", &format!("/d /c echo done> \"{}\"", file.display()), Duration::from_secs(20)).unwrap();
        let written = std::fs::read_to_string(&file);
        let _ = std::fs::remove_file(&file);
        assert_eq!(written.unwrap().trim(), "done");
    }

    #[test]
    fn what_opens_a_kind_of_file() {
        assert!(registered(".bat").unwrap().contains("%1"));
        assert_eq!(registered(".sidedesk-test-no-such-kind"), None);
    }

    #[test]
    fn what_is_not_there() {
        assert!(open(r"C:\sidedesk-test-no-such-file.exe").is_err());
        assert!(run_hidden("sidedesk-test-no-such-program", "", Duration::ZERO).is_err());
    }
}
