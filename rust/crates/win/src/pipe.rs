//! Named pipes that only the current user can use, on both ends, as .NET's PipeOptions.CurrentUserOnly does.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_INFORMATION_CLASS, TOKEN_OWNER,
    TOKEN_QUERY, TOKEN_USER, TokenOwner, TokenUser,
};
use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    PeekNamedPipe, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_core::{HSTRING, PWSTR};

/// A picture is about 3 MB, which takes most of a second in the usual pieces of 1 KB.
const BUFFER: u32 = 65536;

/// One end of a pipe. Its I/O is synchronous: while one thread waits in a read, a write or `is_connected` on another waits too.
/// Closing it, as .NET's Dispose does, neither flushes nor disconnects: the other end can still read what was written.
pub struct PipeStream {
    file: File,
}

/// Makes one more instance of the pipe (byte mode, unlimited instances) and waits until a client connects to it.
pub fn accept(name: &str) -> io::Result<PipeStream> {
    let server = create(name)?;
    // An instance added to a pipe that is already there gets that pipe's security, not ours: somebody else could have made it first.
    if owner(&server)? != own_sid()? {
        return Err(foreign());
    }
    // SAFETY: a pipe handle that `server` keeps open, used synchronously.
    match unsafe { ConnectNamedPipe(handle(&server), None) } {
        // A client can be there before we ask for one.
        Err(e) if e.code() != ERROR_PIPE_CONNECTED.to_hresult() => Err(e.into()),
        _ => Ok(PipeStream { file: server }),
    }
}

/// Waits for an instance to be free or to appear. A pipe that another user owns or that we have no right to is `PermissionDenied`.
pub fn connect(name: &str, timeout: Duration) -> io::Result<PipeStream> {
    let path = path(name)?;
    let start = Instant::now();
    loop {
        // Lets the server see who we are, but not act as us.
        let opened = OpenOptions::new().read(true).write(true).share_mode(0).security_qos_flags(SECURITY_IDENTIFICATION.0).open(&path);
        let error = match opened {
            Ok(file) => {
                // Run as administrator, we are the same user, but what we make belongs to the administrators.
                if !is_ours(&owner(&file)?, &[own_sid()?, user_sid()?]) {
                    return Err(foreign());
                }
                return Ok(PipeStream { file });
            }
            Err(error) => error,
        };
        let code = error.raw_os_error().unwrap_or(0) as u32;
        if code != ERROR_PIPE_BUSY.0 && code != ERROR_FILE_NOT_FOUND.0 {
            return Err(error);
        }
        let left = timeout.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "no pipe to connect to in time"));
        }
        if code == ERROR_PIPE_BUSY.0 {
            // 0 would mean the server's default time, and u32::MAX for ever.
            let milliseconds = left.as_millis().clamp(1, u128::from(u32::MAX - 1)) as u32;
            // SAFETY: a string that lives through the call. Its answer doesn't matter: the next open tells.
            let _ = unsafe { WaitNamedPipeW(&HSTRING::from(path.as_str()), milliseconds) };
        } else {
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
    }
}

impl PipeStream {
    pub fn is_connected(&self) -> bool {
        // SAFETY: an open handle and no buffers.
        unsafe { PeekNamedPipe(handle(&self.file), None, 0, None, None, None) }.is_ok()
    }
}

impl Read for &PipeStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // std already answers Ok(0) for a broken pipe.
        match (&self.file).read(buffer) {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_NOT_CONNECTED.0 as i32) => Ok(0),
            read => read,
        }
    }
}

impl Write for &PipeStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (&self.file).write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for PipeStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buffer)
    }
}

impl Write for PipeStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (&*self).write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn is_ours(owner: &str, ours: &[String]) -> bool {
    ours.iter().any(|sid| sid == owner)
}

fn foreign() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "the pipe belongs to another user")
}

fn path(name: &str) -> io::Result<String> {
    if name.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(format!(r"\\.\pipe\{name}"))
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

fn create(name: &str) -> io::Result<File> {
    let path = HSTRING::from(path(name)?);
    let sid = own_sid()?;
    // Owner and the only one let in: the current user.
    let sddl = HSTRING::from(format!("O:{sid}D:(A;;FA;;;{sid})"));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the string outlives the call; the descriptor is freed below.
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut descriptor, None) }?;
    let attributes =
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor.0, bInheritHandle: false.into() };
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // SAFETY: the name, the attributes and the descriptor live through the call.
    let pipe = unsafe { CreateNamedPipeW(&path, PIPE_ACCESS_DUPLEX, mode, PIPE_UNLIMITED_INSTANCES, BUFFER, BUFFER, 0, Some(&attributes)) };
    let pipe = if pipe.is_invalid() { Err(io::Error::last_os_error()) } else { Ok(pipe) };
    // SAFETY: allocated by the conversion above and not used again.
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    // SAFETY: a new handle that nobody else owns.
    Ok(File::from(unsafe { OwnedHandle::from_raw_handle(pipe?.0) }))
}

/// The SID that new objects of ours are owned by, which is what .NET compares. It is the user's own, except in an elevated process.
fn own_sid() -> io::Result<String> {
    // SAFETY: a TOKEN_OWNER is what Windows gives for this.
    unsafe { token_sid(TokenOwner, |answer| (*answer.cast::<TOKEN_OWNER>()).Owner) }
}

/// The user's own, whatever the rights of this process.
fn user_sid() -> io::Result<String> {
    // SAFETY: a TOKEN_USER is what Windows gives for this.
    unsafe { token_sid(TokenUser, |answer| (*answer.cast::<TOKEN_USER>()).User.Sid) }
}

/// # Safety
/// `sid` reads the structure that belongs to `class`.
unsafe fn token_sid(class: TOKEN_INFORMATION_CLASS, sid: impl Fn(*const u64) -> PSID) -> io::Result<String> {
    let mut token = HANDLE::default();
    // SAFETY: the pseudo handle of this process, and a place for the token.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
    // SAFETY: a new handle that nobody else owns.
    let token = unsafe { OwnedHandle::from_raw_handle(token.0) };
    // The structure with the SID it points to behind it, aligned for the pointer.
    let mut buffer = [0u64; 16];
    let mut needed = 0;
    let size = size_of_val(&buffer) as u32;
    // SAFETY: the buffer is as large as said.
    unsafe { GetTokenInformation(HANDLE(token.as_raw_handle()), class, Some(buffer.as_mut_ptr().cast()), size, &mut needed) }?;
    // SAFETY: filled in by the call above, and its SID stays in `buffer`.
    unsafe { sid_text(sid(buffer.as_ptr())) }
}

fn owner(file: &File) -> io::Result<String> {
    let mut sid = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: an open handle; the SID points into the descriptor, which is freed below.
    unsafe { GetSecurityInfo(handle(file), SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut sid), None, None, None, Some(&mut descriptor)) }
        .ok()?;
    // SAFETY: the SID is valid until the descriptor is freed.
    let text = unsafe { sid_text(sid) };
    // SAFETY: allocated by GetSecurityInfo and not used again.
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    text
}

/// # Safety
/// `sid` points to a valid SID.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller's SID; the string is freed below.
    unsafe { ConvertSidToStringSidW(sid, &mut text) }?;
    // SAFETY: a terminated string from the call above.
    let owned = String::from_utf16_lossy(unsafe { text.as_wide() });
    // SAFETY: allocated by the call above and not used again.
    unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
    Ok(owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::thread;

    fn unique(tag: &str) -> String {
        let mut random = [0u8; 8];
        crate::crypto::random(&mut random);
        format!("sidedesk-test-{tag}-{}", u64::from_le_bytes(random))
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn lines_go_both_ways_on_one_connection() {
        let name = unique("lines");
        let server_name = name.clone();
        let server = thread::spawn(move || {
            let pipe = accept(&server_name).unwrap();
            let mut reader = BufReader::new(&pipe);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 {
                (&pipe).write_all(line.to_uppercase().as_bytes()).unwrap();
                line.clear();
            }
            assert!(!pipe.is_connected());
        });
        // The client is first: it waits for the pipe to appear.
        let pipe = connect(&name, WAIT).unwrap();
        assert!(pipe.is_connected());
        let mut reader = BufReader::new(&pipe);
        for text in ["one\n".to_owned(), "x".repeat(3_000_000) + "\n"] {
            (&pipe).write_all(text.as_bytes()).unwrap();
            let mut answer = String::new();
            reader.read_line(&mut answer).unwrap();
            assert!(answer == text.to_uppercase());
        }
        drop(pipe);
        server.join().unwrap();
    }

    #[test]
    fn what_was_written_survives_closing_the_server() {
        let name = unique("close");
        let server_name = name.clone();
        let server = thread::spawn(move || accept(&server_name).unwrap().write_all(&[7; 50_000]).unwrap());
        let mut pipe = connect(&name, WAIT).unwrap();
        server.join().unwrap();
        assert!(pipe.is_connected(), "there is still something to read");
        let mut all = Vec::new();
        pipe.read_to_end(&mut all).unwrap();
        assert_eq!(all, vec![7; 50_000]);
        assert!(!pipe.is_connected());
    }

    #[test]
    fn a_client_that_leaves_at_once_does_not_stop_the_next() {
        let name = unique("leaves");
        let server = create(&name).unwrap();
        drop(connect(&name, WAIT).unwrap());
        // SAFETY: an open pipe handle.
        let left = unsafe { ConnectNamedPipe(handle(&server), None) };
        assert!(left.is_err(), "accept reports it and the caller loops");
        drop(server);
        let server_name = name.clone();
        let server = thread::spawn(move || accept(&server_name).unwrap());
        // Kept until the server has it: accept fails for a client that has already left.
        let client = connect(&name, WAIT);
        assert!(client.is_ok());
        server.join().unwrap();
    }

    #[test]
    fn a_busy_pipe_is_waited_for() {
        let name = unique("busy");
        let first = create(&name).unwrap();
        let held = connect(&name, WAIT).unwrap();
        assert_eq!(connect(&name, Duration::from_millis(100)).err().unwrap().kind(), io::ErrorKind::TimedOut);
        let server_name = name.clone();
        let server = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            accept(&server_name).unwrap()
        });
        // Kept until the server has it: accept fails for a client that has already left.
        let client = connect(&name, WAIT);
        assert!(client.is_ok());
        server.join().unwrap();
        drop((first, held));
    }

    #[test]
    fn no_pipe_times_out() {
        let start = Instant::now();
        let error = connect(&unique("none"), Duration::from_millis(100)).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() >= Duration::from_millis(100));
        assert!(connect(&unique("none"), Duration::ZERO).is_err());
    }

    #[test]
    fn owned_by_the_current_user() {
        let name = unique("owner");
        let server = create(&name).unwrap();
        assert_eq!(owner(&server).unwrap(), own_sid().unwrap());
    }

    #[test]
    fn an_administrators_program_knows_its_users_pipe() {
        let (user, admins, other) = (user_sid().unwrap(), "S-1-5-32-544", "S-1-5-21-1-2-3-1001");
        assert!(user.starts_with("S-1-"));
        let elevated = [admins.to_owned(), user.clone()];
        assert!(is_ours(&user, &elevated) && is_ours(admins, &elevated) && !is_ours(other, &elevated));
        assert!(!is_ours(admins, &[user.clone(), user]), "without those rights, one of the administrators is somebody else");
    }
}
