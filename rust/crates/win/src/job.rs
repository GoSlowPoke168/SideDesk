//! Starting a program so that it, and all that it starts, can be told from others and ended together.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::time::Duration;

use crate::Point;
use crate::process::wait;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetExitCodeProcess, OpenProcess, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, ResumeThread, STARTF_USEPOSITION, STARTUPINFOW,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

/// Ends its programs when it is dropped, also when this program crashes.
pub struct Job(OwnedHandle);

/// A program that was started.
pub struct Started {
    pub id: u32,
    process: OwnedHandle,
}

impl Started {
    /// Its exit code once it has ended.
    pub fn ended(&self, within: Duration) -> Option<u32> {
        if !wait(&self.process, within) {
            return None;
        }
        let mut code = 0;
        // SAFETY: an open process and a place for the answer.
        unsafe { GetExitCodeProcess(raw(&self.process), &mut code) }.ok().map(|()| code)
    }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

impl Job {
    pub fn new() -> io::Result<Job> {
        // SAFETY: no name and no attributes; a new handle that nobody else owns.
        let job = Job(unsafe { OwnedHandle::from_raw_handle(CreateJobObjectW(None, PCWSTR::null())?.0) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of_val(&limits) as u32;
        // SAFETY: the structure of this class with its size.
        unsafe { SetInformationJobObject(raw(&job.0), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) }?;
        Ok(job)
    }

    pub fn has(&self, process: u32) -> bool {
        // SAFETY: a new handle that nobody else owns, and a place for the answer.
        unsafe {
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) else { return false };
            let process = OwnedHandle::from_raw_handle(process.0);
            let mut is = BOOL(0);
            IsProcessInJob(raw(&process), Some(raw(&self.0)), &mut is).is_ok() && is.as_bool()
        }
    }

    pub fn is_empty(&self) -> bool {
        let mut facts = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let size = size_of_val(&facts) as u32;
        // SAFETY: the structure of this class with its size.
        let asked =
            unsafe { QueryInformationJobObject(Some(raw(&self.0)), JobObjectBasicAccountingInformation, (&raw mut facts).cast(), size, None) };
        asked.is_ok() && facts.ActiveProcesses == 0
    }

    pub fn end(&self) {
        // SAFETY: an open job.
        unsafe { _ = TerminateJobObject(raw(&self.0), 1) };
    }

    /// Starts a program inside the job, before which it can do nothing. `at` is where Windows puts its first window when the
    /// program leaves that to Windows. A program that Windows refuses to have in a job runs without one, and `has` says so.
    pub fn start(&self, command_line: &str, folder: Option<&Path>, at: Point) -> io::Result<Started> {
        if command_line.contains('\0') {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut line: Vec<u16> = command_line.encode_utf16().chain([0]).collect();
        let folder = folder.map(|folder| HSTRING::from(folder.as_os_str()));
        let start = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USEPOSITION,
            dwX: at.x as u32,
            dwY: at.y as u32,
            ..Default::default()
        };
        let mut made = PROCESS_INFORMATION::default();
        // SAFETY: the texts live through the call, which may write to the command line; no handles are inherited.
        unsafe {
            CreateProcessW(
                None,
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                None,
                folder.as_ref().map_or(PCWSTR::null(), |folder| PCWSTR(folder.as_ptr())),
                &start,
                &mut made,
            )
        }?;
        // SAFETY: two new handles that nobody else owns. The thread was made suspended and is resumed once.
        unsafe {
            let (process, thread) = (OwnedHandle::from_raw_handle(made.hProcess.0), OwnedHandle::from_raw_handle(made.hThread.0));
            _ = AssignProcessToJobObject(raw(&self.0), raw(&process));
            ResumeThread(raw(&thread));
            Ok(Started { id: made.dwProcessId, process })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::has_exited;

    const WAIT: Duration = Duration::from_secs(10);

    fn start(job: &Job, line: &str) -> io::Result<Started> {
        job.start(line, None, Point::default())
    }

    #[test]
    fn children_belong_to_the_job_and_end_with_it() {
        let job = Job::new().unwrap();
        assert!(job.is_empty());
        // The inner ping has no window and would run for a minute.
        let started = start(&job, "cmd.exe /d /c ping -n 60 127.0.0.1 >nul").unwrap();
        assert!(job.has(started.id) && !job.has(std::process::id()) && !job.is_empty());
        assert_eq!(started.ended(Duration::from_millis(50)), None);
        job.end();
        assert_eq!(started.ended(WAIT), Some(1));
        let emptied = std::time::Instant::now();
        while !job.is_empty() {
            assert!(emptied.elapsed() < WAIT);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn dropping_it_ends_them_too() {
        let job = Job::new().unwrap();
        let started = start(&job, "cmd.exe /d /c ping -n 60 127.0.0.1 >nul").unwrap();
        drop(job);
        assert!(started.ended(WAIT).is_some());
        assert!(has_exited(started.id));
    }

    #[test]
    fn how_a_program_ended() {
        let job = Job::new().unwrap();
        assert_eq!(start(&job, "cmd.exe /d /c exit 7").unwrap().ended(WAIT), Some(7));
        assert_eq!(start(&job, "sidedesk-no-such-program.exe").err().unwrap().raw_os_error(), Some(2));
        let folder = std::env::temp_dir();
        let missing = folder.join("sidedesk-no-such-folder");
        assert!(job.start("cmd.exe /d /c exit 0", Some(&missing), Point::default()).is_err());
    }
}
