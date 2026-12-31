//! What an engine says about itself in a file, for the app and the command line.

use crate::Json;
use serde_json::{Value, json};
use sidedesk_win::{Size, Window, process, shell};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const ENGINE: &str = "SideDeskEngine";

/// From the variable, so that a test can have a folder of its own.
pub fn local_app_data() -> PathBuf {
    let set = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|folder| folder.is_absolute());
    set.or_else(shell::local_app_data).unwrap_or_else(std::env::temp_dir)
}

pub fn data_dir() -> PathBuf {
    local_app_data().join("SideDesk")
}

/// Of the Windows desktop.
pub fn file() -> PathBuf {
    data_dir().join("host.json")
}

/// Why the Windows desktop isn't on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// For programs: `cancelled`, `wrong-password`, `unknown-user`, `not-started` or `lost`.
    pub code: &'static str,
    /// A sentence for the user.
    pub detail: String,
}

pub fn describe(state: &str, detail: Option<&str>, size: Size, window: Window) -> Value {
    json!({
        "pid": std::process::id(),
        "parentSession": process::current_session(),
        "state": state,
        "detail": detail,
        "width": size.width,
        "height": size.height,
        "hwnd": window.0,
    })
}

pub fn write(state: &str, problem: Option<&Problem>, size: Size, window: Window) -> io::Result<()> {
    write_to(&file(), &of_host(state, problem, size, window))
}

fn of_host(state: &str, problem: Option<&Problem>, size: Size, window: Window) -> Value {
    let mut report = describe(state, problem.map(|problem| problem.detail.as_str()), size, window);
    report["problem"] = problem.map(|problem| problem.code).into();
    report
}

pub fn write_to(file: &Path, report: &Value) -> io::Result<()> {
    replace(file, report.to_string().as_bytes())
}

/// Readers see the old text or the new one, never a part.
pub fn replace(file: &Path, bytes: &[u8]) -> io::Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut new = file.as_os_str().to_owned();
    new.push(format!(".{}.new", std::process::id()));
    fs::write(&new, bytes)?;
    // Refused while somebody reads the file.
    let mut result = fs::rename(&new, file);
    for _ in 0..50 {
        if result.is_ok() {
            return result;
        }
        sleep(Duration::from_millis(20));
        result = fs::rename(&new, file);
    }
    if result.is_err() {
        _ = fs::remove_file(&new);
    }
    result
}

pub fn read() -> Option<Json> {
    read_from(&file())
}

pub fn read_from(file: &Path) -> Option<Json> {
    let mut text = crate::read_text(file);
    for _ in 0..25 {
        // Somebody can keep it from being read for a moment, which must not look like a dead host.
        if text.as_ref().map_or_else(|e| e.kind() == io::ErrorKind::NotFound, |_| true) {
            break;
        }
        sleep(Duration::from_millis(20));
        text = crate::read_text(file);
    }
    serde_json::from_str(&text.ok()?).ok()
}

pub fn word<'a>(state: Option<&'a Json>, name: &str) -> Option<&'a str> {
    state?.get(name)?.as_str()
}

/// The process that wrote it, while that runs. After an update it goes on under a name such as SideDeskEngine.old-1.exe.
pub fn host_id(state: Option<&Json>) -> Option<u32> {
    let id = u32::try_from(state?.get("pid")?.as_u64()?).ok()?;
    // Not `process::name`: Windows' list of processes now and then lacks one that runs.
    let path = process::path(id).filter(|_| !process::has_exited(id))?;
    let name = path.rsplit('\\').next()?;
    name.get(..ENGINE.len()).is_some_and(|start| start.eq_ignore_ascii_case(ENGINE)).then_some(id)
}

pub fn host_alive(state: Option<&Json>) -> bool {
    host_id(state).is_some()
}

/// As `host_id`, but surely the one that wrote `file`: the id can have been given to another engine since.
pub fn writer(file: &Path, state: Option<&Json>) -> Option<u32> {
    /// The time of a file can lie some ms before that of a process which began earlier.
    const CLOCK_STEP: i64 = 100 * 10_000;
    let id = host_id(state)?;
    let written = fs::metadata(file).ok()?.modified().ok()?;
    (process::usage(id)?.started <= ticks(written)? + CLOCK_STEP).then_some(id)
}

/// .NET UTC ticks, as `process` counts.
fn ticks(time: SystemTime) -> Option<i64> {
    const AT_1970: i64 = 621_355_968_000_000_000;
    i64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_nanos() / 100).ok().map(|since| since + AT_1970)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scratch;

    #[test]
    fn a_problem_has_a_code_and_a_sentence() {
        let of = |problem: Option<&Problem>| {
            let report = of_host("error", problem, Size { width: 1, height: 1 }, Window(0));
            (report["problem"].clone(), report["detail"].clone())
        };
        assert_eq!(of(Some(&Problem { code: "cancelled", detail: "It was.".into() })), (json!("cancelled"), json!("It was.")));
        assert_eq!(of(None), (Value::Null, Value::Null));
    }

    #[test]
    fn what_is_written_can_be_read() {
        let folder = Scratch::new();
        let file = folder.0.join(r"new\host.json");
        assert_eq!(read_from(&file), None);
        let report = describe("connecting", None, Size { width: 1680, height: 1188 }, Window(77));
        write_to(&file, &report).unwrap();
        let state = read_from(&file).unwrap();
        assert_eq!(word(Some(&state), "state"), Some("connecting"));
        assert_eq!((state["detail"].clone(), state["width"].as_i64(), state["hwnd"].as_i64()), (Value::Null, Some(1680), Some(77)));
        // This test isn't an engine.
        assert_eq!((host_id(Some(&state)), host_alive(None)), (None, false));
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        fs::write(&file, "{ half").unwrap();
        assert_eq!(read_from(&file), None);
    }

    #[test]
    fn a_file_that_is_locked_for_a_moment_is_read_afterwards() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = Scratch::new();
        let file = folder.0.join("host.json");
        fs::write(&file, r#"{"pid":5}"#).unwrap();
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        let holder = std::thread::spawn(move || {
            sleep(Duration::from_millis(100));
            drop(lock);
        });
        assert_eq!(read_from(&file).unwrap()["pid"], 5);
        holder.join().unwrap();
    }

    #[test]
    fn a_reader_never_sees_half_a_file_nor_stops_the_writer() {
        let folder = Scratch::new();
        let file = folder.0.join("host.json");
        write_to(&file, &json!({ "n": 0 })).unwrap();
        let (path, done) = (file.clone(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let stop = done.clone();
        let reader = std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                if let Ok(text) = fs::read_to_string(&path) {
                    serde_json::from_str::<Value>(&text).unwrap();
                }
            }
        });
        for n in 1..200 {
            write_to(&file, &json!({ "n": n, "long": "x".repeat(n * 50) })).unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        reader.join().unwrap();
    }
}
