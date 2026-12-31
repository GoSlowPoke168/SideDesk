//! Starting a program that outlives this one: it gets none of our handles and isn't in our job, which an AI tool or a terminal
//! may end together with everything in it.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
use windows_core::{PCWSTR, PWSTR};

/// The id of the new process. It works in the program's own folder.
pub fn start(program: &Path, arguments: &str) -> io::Result<u32> {
    let mut line = OsString::from("\"");
    line.push(program);
    line.push("\" ");
    line.push(arguments);
    if line.encode_wide().any(|c| c == 0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let folder = program.parent().unwrap_or(program);
    // A child of Explorer has Explorer's job, which is none. Without Explorer, a job may let us out, or there is none.
    if let Some(shell) = shell()
        && let Ok(id) = create(program, &line, folder, PROCESS_CREATION_FLAGS(0), Some(&shell))
    {
        return Ok(id);
    }
    create(program, &line, folder, CREATE_BREAKAWAY_FROM_JOB, None).or_else(|_| create(program, &line, folder, PROCESS_CREATION_FLAGS(0), None))
}

/// The user's Explorer, opened so that it can be made a parent.
fn shell() -> Option<OwnedHandle> {
    let mut id = 0;
    // SAFETY: plain calls and a place for the answer. Without a shell window the id stays 0, which can't be opened.
    let handle = unsafe {
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut id));
        OpenProcess(PROCESS_CREATE_PROCESS, false, id).ok()?
    };
    // SAFETY: a new handle that nobody else owns.
    Some(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

fn create(program: &Path, line: &OsString, folder: &Path, flags: PROCESS_CREATION_FLAGS, parent: Option<&OwnedHandle>) -> io::Result<u32> {
    let wide = |text: &std::ffi::OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let (program, mut line, folder) = (wide(program.as_os_str()), wide(line), wide(folder.as_os_str()));
    let mut start =
        STARTUPINFOEXW { StartupInfo: STARTUPINFOW { cb: size_of::<STARTUPINFOEXW>() as u32, ..Default::default() }, ..Default::default() };
    let mut started = PROCESS_INFORMATION::default();
    let parent = parent.map(|p| HANDLE(p.as_raw_handle()));
    // u64 for the alignment of the pointers in it.
    let mut room = Vec::<u64>::new();
    let count = u32::from(parent.is_some());
    if count > 0 {
        let mut bytes = 0;
        // SAFETY: only asks for the size, which it does by failing.
        _ = unsafe { InitializeProcThreadAttributeList(None, count, None, &mut bytes) };
        room.resize(bytes.div_ceil(8), 0);
        start.lpAttributeList = LPPROC_THREAD_ATTRIBUTE_LIST(room.as_mut_ptr().cast());
        // SAFETY: `room` has the size that was asked for.
        unsafe { InitializeProcThreadAttributeList(Some(start.lpAttributeList), count, None, &mut bytes) }?;
    }
    let made = (|| {
        if let Some(parent) = &parent {
            let attribute = PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize;
            // SAFETY: an initialised list; the handle's value lives until the process was made.
            unsafe {
                UpdateProcThreadAttribute(start.lpAttributeList, 0, attribute, Some((&raw const *parent).cast()), size_of::<HANDLE>(), None, None)
            }?;
        }
        // SAFETY: terminated strings that live through the call, the line writable, and a start structure with its true size.
        unsafe {
            CreateProcessW(
                PCWSTR(program.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                flags | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                None,
                PCWSTR(folder.as_ptr()),
                (&raw const start).cast(),
                &mut started,
            )
        }
    })();
    if count > 0 {
        // SAFETY: initialised above and not used again.
        unsafe { DeleteProcThreadAttributeList(start.lpAttributeList) };
    }
    made?;
    // SAFETY: new handles that nobody else owns.
    unsafe {
        _ = CloseHandle(started.hThread);
        _ = CloseHandle(started.hProcess);
    }
    Ok(started.dwProcessId)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    fn ping() -> std::path::PathBuf {
        Path::new(&std::env::var("SystemRoot").unwrap()).join(r"System32\PING.EXE")
    }

    /// Not a test: what the next one runs inside a job.
    #[test]
    #[ignore]
    fn inside_the_job() {
        std::io::stdin().read_line(&mut String::new()).unwrap();
        println!("\nid {}", start(&ping(), "-n 60 127.0.0.1").unwrap());
        _ = std::io::stdin().read_line(&mut String::new());
    }

    fn job_with(child: &Child) -> OwnedHandle {
        // SAFETY: a new job that the caller owns, told to end its processes when it is closed; the structure has the size said.
        unsafe {
            let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None).unwrap().0);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let handle = HANDLE(job.as_raw_handle());
            SetInformationJobObject(handle, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32).unwrap();
            AssignProcessToJobObject(handle, HANDLE(child.as_raw_handle())).unwrap();
            job
        }
    }

    #[test]
    fn outlives_the_job_of_its_starter_and_holds_none_of_its_pipes() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture", "detached::tests::inside_the_job"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let job = job_with(&child);
        child.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
        let mut said = BufReader::new(child.stdout.take().unwrap()).lines();
        let id: u32 = said.find_map(|line| line.unwrap().strip_prefix("id ")?.parse().ok()).unwrap();
        assert!(!crate::process::has_exited(id));
        drop(job);
        child.wait().unwrap();
        // The output ends although the new process lives.
        assert_eq!(said.count(), 0);
        assert_eq!(crate::process::name(id).unwrap().to_lowercase(), "ping");
        assert!(crate::process::kill(id, Duration::from_secs(5)));
    }

    #[test]
    fn what_is_not_there() {
        assert!(start(Path::new(r"C:\sidedesk-test-no-such.exe"), "").is_err());
    }
}
