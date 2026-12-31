//! Facts about processes, and ending them.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Duration;

use windows::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS, ProcessBasicInformation};
use windows::Win32::Foundation::{FILETIME, HANDLE, UNICODE_STRING, WAIT_OBJECT_0};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::RemoteDesktop::{ProcessIdToSessionId, WTS_PROCESS_INFOW, WTSEnumerateProcessesW, WTSFreeMemory};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, SetProcessWorkingSetSize, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::System::WindowsProgramming::{GetComputerNameW, GetUserNameW};
use windows_core::PWSTR;

/// What an AI tool's process looks like from outside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// Without ".exe", as .NET's ProcessName.
    pub name: String,
    pub parent: u32,
    /// .NET UTC ticks (100 ns since the year 1).
    pub started: i64,
    pub command_line: Option<String>,
}

/// One look at a process for `IdleMemory`.
#[derive(Clone, Copy, Debug)]
pub struct Use {
    pub started: i64,
    pub cpu: Duration,
    pub working_set: u64,
}

/// .NET ticks at the start of 1601, where Windows' own file times begin.
const TICKS_AT_1601: i64 = 504_911_232_000_000_000;

/// Asked of Windows, because a program that an AI tool starts may lack the variables.
pub fn computer_name() -> String {
    // SAFETY: the buffer and its size belong together.
    name_from(|buffer, size| unsafe { GetComputerNameW(Some(buffer), size) }.is_ok())
}

pub fn user_name() -> String {
    // SAFETY: the buffer and its size belong together.
    name_from(|buffer, size| unsafe { GetUserNameW(Some(buffer), size) }.is_ok())
}

fn name_from(ask: impl FnOnce(PWSTR, &mut u32) -> bool) -> String {
    let mut name = [0; 257];
    if !ask(PWSTR(name.as_mut_ptr()), &mut (name.len() as u32)) {
        return String::new();
    }
    String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())])
}

pub fn current_session() -> u32 {
    own_session().unwrap_or(0)
}

pub(crate) fn own_session() -> Option<u32> {
    let mut session = 0;
    // SAFETY: a place for the answer.
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }.ok().map(|()| session)
}

/// None when it can't be opened or is gone.
pub fn facts(id: u32) -> Option<Facts> {
    if id <= 4 {
        return None;
    }
    let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION)?;
    // Also tells whether it still runs: one that has ended can be opened while somebody holds a handle to it.
    let name = name(id)?;
    // PROCESS_BASIC_INFORMATION: exit status, PEB, affinity, priority, id, parent. Its type needs a whole other feature of `windows`.
    let mut basic = [0usize; 6];
    let mut needed = 0;
    let size = size_of_val(&basic) as u32;
    // SAFETY: the structure this class fills in, with its size.
    unsafe { NtQueryInformationProcess(raw(&process), ProcessBasicInformation, (&raw mut basic).cast(), size, &mut needed) }.ok().ok()?;
    let started = times(&process)?.0;
    Some(Facts { name, parent: basic[5] as u32, started, command_line: command_line(&process) })
}

/// The name without ".exe" of a process that still runs, whoever owns it. None when it is gone.
pub fn name(id: u32) -> Option<String> {
    list()?.into_iter().find(|p| p.0 == id).map(|p| p.2)
}

/// The full path of its program.
pub fn path(id: u32) -> Option<String> {
    let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buffer = vec![0u16; 32768];
    let mut length = buffer.len() as u32;
    // SAFETY: the buffer is as long as said.
    unsafe { QueryFullProcessImageNameW(raw(&process), PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length) }.ok()?;
    Some(String::from_utf16_lossy(&buffer[..length as usize]))
}

pub fn has_exited(id: u32) -> bool {
    match open(id, PROCESS_SYNCHRONIZE) {
        Some(process) => wait(&process, Duration::ZERO),
        // One of another account can't be opened, and still runs.
        None => gone(id),
    }
}

/// Ends a process and waits for it to be gone. False when it could not be ended.
pub fn kill(id: u32, wait_for: Duration) -> bool {
    let Some(process) = open(id, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) else {
        return gone(id);
    };
    // SAFETY: an open process handle. It fails for one that is already ending, which the wait then sees.
    let _ = unsafe { TerminateProcess(raw(&process), u32::MAX) };
    wait(&process, wait_for)
}

/// The ids and names (without ".exe") of all processes in a session.
pub fn in_session(session: u32) -> Vec<(u32, String)> {
    list().unwrap_or_default().into_iter().filter(|p| p.1 == session).map(|p| (p.0, p.2)).collect()
}

/// The ids of all processes with this name (without ".exe"), in every session.
pub fn named(name: &str) -> Vec<u32> {
    list().unwrap_or_default().into_iter().filter(|p| p.2.eq_ignore_ascii_case(name)).map(|p| p.0).collect()
}

pub fn usage(id: u32) -> Option<Use> {
    let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (started, cpu) = times(&process)?;
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: the structure with its size.
    unsafe { GetProcessMemoryInfo(raw(&process), &mut memory, size_of_val(&memory) as u32) }.ok()?;
    Some(Use { started, cpu, working_set: memory.WorkingSetSize as u64 })
}

/// Has Windows take back the memory the process isn't using.
pub fn trim(id: u32) -> bool {
    let Some(process) = open(id, PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION) else {
        return false;
    };
    // SAFETY: an open process handle; -1 and -1 is the request to empty the working set.
    unsafe { SetProcessWorkingSetSize(raw(&process), usize::MAX, usize::MAX) }.is_ok()
}

fn open(id: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<OwnedHandle> {
    // SAFETY: no pointers.
    let handle = unsafe { OpenProcess(access, false, id) }.ok()?;
    // SAFETY: a new handle that nobody else owns.
    Some(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

fn raw(process: &OwnedHandle) -> HANDLE {
    HANDLE(process.as_raw_handle())
}

pub(crate) fn wait(process: &OwnedHandle, time: Duration) -> bool {
    // u32::MAX would be for ever.
    let milliseconds = time.as_millis().min(u128::from(u32::MAX - 1)) as u32;
    // SAFETY: an open handle with the right to wait.
    unsafe { WaitForSingleObject(raw(process), milliseconds) == WAIT_OBJECT_0 }
}

/// When it started, in .NET ticks, and the processor time it has had.
fn times(process: &OwnedHandle) -> Option<(i64, Duration)> {
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: four places for the answers.
    unsafe { GetProcessTimes(raw(process), &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    let value = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Some((value(created) as i64 + TICKS_AT_1601, Duration::from_nanos((value(kernel) + value(user)) * 100)))
}

fn command_line(process: &OwnedHandle) -> Option<String> {
    // A UNICODE_STRING followed by its text, which is at most 64 KB. u64 for the alignment.
    let mut buffer = vec![0u64; 70_000 / 8];
    let size = size_of_val(buffer.as_slice());
    let mut needed = 0;
    // 60 is ProcessCommandLineInformation.
    // SAFETY: the buffer is as large as said.
    unsafe { NtQueryInformationProcess(raw(process), PROCESSINFOCLASS(60), buffer.as_mut_ptr().cast(), size as u32, &mut needed) }.ok().ok()?;
    // SAFETY: the buffer starts with the structure the call wrote, and is aligned for it.
    let text = unsafe { buffer.as_ptr().cast::<UNICODE_STRING>().read() };
    let offset = (text.Buffer.0 as usize).checked_sub(buffer.as_ptr() as usize)?;
    let length = usize::from(text.Length);
    if offset % 2 != 0 || offset + length > size {
        return None;
    }
    // SAFETY: any bytes are valid u16, and the whole buffer is initialised.
    let units = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u16>(), size / 2) };
    Some(String::from_utf16_lossy(&units[offset / 2..(offset + length) / 2]))
}

/// Whether no process has this id. False when Windows won't say.
fn gone(id: u32) -> bool {
    list().is_some_and(|all| all.iter().all(|p| p.0 != id))
}

/// Id, session and name of every process. Unlike opening each one, this also shows those of other accounts.
fn list() -> Option<Vec<(u32, u32, String)>> {
    let mut entries: *mut WTS_PROCESS_INFOW = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: places for the answer; this computer, version 1.
    if unsafe { WTSEnumerateProcessesW(None, 0, 1, &mut entries, &mut count) }.is_err() {
        return None;
    }
    // SAFETY: the call gave `count` entries there.
    let all = unsafe { std::slice::from_raw_parts(entries, count as usize) }
        .iter()
        .map(|entry| {
            // SAFETY: a terminated string inside the same allocation, or null for the idle process.
            let name = if entry.pProcessName.is_null() { &[][..] } else { unsafe { entry.pProcessName.as_wide() } };
            (entry.ProcessId, entry.SessionId, process_name(&String::from_utf16_lossy(name)))
        })
        .collect();
    // SAFETY: allocated by the call above and not used again.
    unsafe { WTSFreeMemory(entries.cast()) };
    Some(all)
}

fn process_name(file: &str) -> String {
    if file.is_empty() {
        return "Idle".to_owned();
    }
    match file.len().checked_sub(4).and_then(|at| file.split_at_checked(at)) {
        Some((name, end)) if end.eq_ignore_ascii_case(".exe") => name.to_owned(),
        _ => file.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_are_those_of_the_variables() {
        assert_eq!(computer_name(), std::env::var("COMPUTERNAME").unwrap());
        assert_eq!(user_name(), std::env::var("USERNAME").unwrap());
    }
    use std::process::{Command, Stdio};
    use std::time::SystemTime;

    fn now_ticks() -> i64 {
        // The year 1 is 621355968000000000 ticks before 1970.
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos() as i64 / 100 + 621_355_968_000_000_000
    }

    #[test]
    fn names() {
        assert_eq!(process_name("claude.EXE"), "claude");
        assert_eq!(process_name("System"), "System");
        assert_eq!(process_name("a.exe.exe"), "a.exe");
        assert_eq!(process_name("é€"), "é€");
    }

    #[test]
    fn a_child_is_seen_and_ended() {
        let before = now_ticks();
        // Waits on its input, which stays open until it is killed.
        let mut child = Command::new("cmd.exe").args(["/d", "/c", "set /p x="]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let id = child.id();
        let facts = facts(id).unwrap();
        assert_eq!(facts.name.to_lowercase(), "cmd");
        assert_eq!(facts.parent, std::process::id());
        assert!((before - 10_000_000..=now_ticks() + 10_000_000).contains(&facts.started), "{}", facts.started);
        assert!(facts.command_line.unwrap().contains("set /p x="));
        assert!(path(id).unwrap().to_lowercase().ends_with(r"\cmd.exe"));
        assert!(in_session(current_session()).iter().any(|p| p.0 == id));
        let used = usage(id).unwrap();
        assert!(used.started == facts.started && used.working_set > 0);
        assert!(trim(id));
        assert!(!has_exited(id));
        assert!(kill(id, Duration::from_secs(5)));
        // The handle that `child` holds keeps the id from being reused.
        assert!(has_exited(id) && name(id).is_none() && super::facts(id).is_none() && kill(id, Duration::ZERO));
        child.wait().unwrap();
    }

    #[test]
    fn other_accounts_processes_are_named() {
        let services = in_session(0);
        assert!(services.iter().any(|p| p.1 == "services"), "{}", services.len());
        let id = services.iter().find(|p| p.1 == "services").unwrap().0;
        assert!(!has_exited(id));
    }

    #[test]
    fn what_is_not_there() {
        for id in [0, 4, u32::MAX] {
            assert_eq!(facts(id), None);
        }
        assert!(name(u32::MAX).is_none() && path(u32::MAX).is_none() && usage(u32::MAX).is_none() && !trim(u32::MAX));
        assert!(has_exited(u32::MAX));
    }
}
