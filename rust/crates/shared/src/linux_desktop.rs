//! Turns the desktops of one Linux on and off, for the command line.

use crate::client::{self, AgentClient};
use crate::{Failure, Json, desktop, state, tiling};
use sidedesk_win::{Size, Window, mutex, process};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

pub const OFF: &str = "Linux is off, and only the user can turn it on. Ask them to turn it on in SideDesk, then try again.";

type Start = dyn Fn(&str) -> Result<(), Failure> + Send + Sync;

/// Where the engines of all Linux are looked for, and how one is started. Replaced in tests.
pub struct Linux {
    pub folder: PathBuf,
    pub pipe: Box<dyn Fn(&str) -> String + Send + Sync>,
    pub start: Box<Start>,
    pub in_agent_desktop: Box<dyn Fn() -> bool + Send + Sync>,
    pub log_off: Duration,
}

pub struct LinuxDesktop {
    pub distro: String,
    linux: Arc<Linux>,
}

/// WSL takes a name in any case, a mutex doesn't.
pub fn pipe_of(distro: &str) -> String {
    format!("sidedesk-linux-{}", distro.to_lowercase())
}

pub fn file_of(distro: &str, kind: &str) -> String {
    format!("linux-{}.{kind}", distro.to_lowercase())
}

/// What the engine of a Linux says about itself: the same as that of the Windows agent desktop, which Linux it is, and whether
/// that can have a taskbar and menu.
pub fn write(distro: &str, full: bool, state: &str, detail: Option<&str>, window: Window) -> std::io::Result<()> {
    let mut report = state::describe(state, detail, Size { width: tiling::WIDTH, height: tiling::HEIGHT }, window);
    (report["distro"], report["full"]) = (distro.into(), full.into());
    state::write_to(&state::data_dir().join(file_of(distro, "json")), &report)
}

impl Default for Linux {
    fn default() -> Self {
        Self {
            folder: state::data_dir(),
            pipe: Box::new(pipe_of),
            start: Box::new(|distro| {
                let _ = std::fs::remove_file(state::data_dir().join(file_of(distro, "json")));
                desktop::start_engine(&format!("linux {distro}"))
            }),
            in_agent_desktop: Box::new(in_agent_desktop),
            log_off: Duration::from_secs(15),
        }
    }
}

impl Linux {
    pub fn named(self: &Arc<Self>, distro: &str) -> LinuxDesktop {
        LinuxDesktop { distro: distro.into(), linux: self.clone() }
    }

    /// Those that have been on.
    pub fn known(self: &Arc<Self>) -> Vec<LinuxDesktop> {
        let is_one = |name: &str| name.starts_with("linux-") && name.ends_with(".json");
        let files = std::fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|f| f.path());
        let mut files: Vec<PathBuf> = files.filter(|f| f.file_name().and_then(|n| n.to_str()).is_some_and(is_one)).collect();
        files.sort();
        files.iter().filter_map(|f| Some(self.named(state::read_from(f)?.get("distro")?.as_str()?))).collect()
    }

    /// Those whose engine runs, whether it is ready or not.
    pub fn running(self: &Arc<Self>) -> Vec<LinuxDesktop> {
        self.known().into_iter().filter(|l| l.engine(l.state().as_ref()).is_some()).collect()
    }
}

impl LinuxDesktop {
    pub fn pipe(&self) -> String {
        (self.linux.pipe)(&self.distro)
    }

    fn file(&self) -> PathBuf {
        self.linux.folder.join(file_of(&self.distro, "json"))
    }

    pub fn state(&self) -> Option<Json> {
        state::read_from(&self.file())
    }

    fn reachable(&self, milliseconds: u64) -> bool {
        client::reachable_at(&self.pipe(), Duration::from_millis(milliseconds))
    }

    /// The id of its engine, while that runs. The Windows engine has the same name, so the id must not have been given to a
    /// younger process since the file was written.
    fn engine(&self, state: Option<&Json>) -> Option<u32> {
        state::writer(&self.file(), state)
    }

    pub fn ready(&self) -> bool {
        self.is_on(self.state().as_ref()) && self.reachable(500)
    }

    fn is_on(&self, state: Option<&Json>) -> bool {
        state::word(state, "state") == Some("logged-in") && self.engine(state).is_some()
    }

    /// Returns once it can be used. `limit`: how long that may take.
    pub fn ensure_up(&self, limit: Duration) -> Result<(), Failure> {
        // The name goes into a command line.
        if self.distro.is_empty() || !self.distro.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-')) {
            return Err(Failure::new(format!("\"{}\" isn't the name of a Linux on this PC.", self.distro)));
        }
        if self.ready() {
            return Ok(());
        }
        if (self.linux.in_agent_desktop)() {
            return Err(Failure::new("Linux can't be turned on from inside the Windows desktops. Turn it on in SideDesk on your own desktop."));
        }
        // One that is just ending would keep the new one from starting.
        let is_ending = |state: Option<&Json>| matches!(state::word(state, "state"), Some("stopped" | "error"));
        let runs = |state: Option<&Json>| self.engine(state).is_some();
        self.wait(Duration::from_secs(2), || Some(self.state()).filter(|s| !runs(s.as_ref()) || !is_ending(s.as_ref())));
        let state = self.state();
        if !runs(state.as_ref()) || is_ending(state.as_ref()) {
            (self.linux.start)(&self.distro)?;
        }
        let done = self.wait(limit, || {
            let state = self.state();
            let fail = |why: &str| Some(Err(Failure::new(why)));
            match state::word(state.as_ref(), "state")? {
                "error" => fail(state::word(state.as_ref(), "detail").unwrap_or("Linux did not start.")),
                "stopped" => fail("Linux was turned off."),
                _ if !runs(state.as_ref()) => fail("Linux closed while it was starting."),
                "logged-in" if self.reachable(100) => Some(Ok(())),
                _ => None,
            }
        });
        done.unwrap_or_else(|| Err(Failure::new(format!("Linux was not ready after {} seconds.", limit.as_secs()))))
    }

    /// Returns when its engine has ended. Does nothing when there is none.
    pub fn down(&self) -> Result<(), Failure> {
        let state = self.state();
        let Some(id) = self.engine(state.as_ref()) else { return Ok(()) };
        let limit = if self.ask_to_end().is_ok() { self.linux.log_off } else { Duration::from_secs(2) };
        let ended = self.wait(limit, || process::has_exited(id).then_some(())).is_some();
        if ended || process::kill(id, Duration::from_secs(5)) { Ok(()) } else { Err(Failure::new("Linux did not turn off.")) }
    }

    fn ask_to_end(&self) -> std::io::Result<Json> {
        let request = Json::from_iter([("op".to_owned(), "logoff".into())]);
        AgentClient::connect(&self.pipe(), Duration::from_secs(2))?.call(&request, Duration::from_secs(5))
    }

    /// Looks until there is an answer or the time is over.
    fn wait<T>(&self, limit: Duration, mut look: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        loop {
            let found = look();
            if found.is_some() || start.elapsed() >= limit {
                return found;
            }
            sleep(Duration::from_millis(50));
        }
    }
}

pub(crate) fn in_agent_desktop() -> bool {
    // Windows only tells the user's session about the other one. Either sign can be missing after a crash.
    let host = state::read();
    let users = host.as_ref().and_then(|h| h.get("parentSession")?.as_u64());
    state::host_alive(host.as_ref()) && users.is_some_and(|s| s != u64::from(process::current_session())) || mutex::exists(r"Local\sidedesk-agent")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Scratch;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;
    use std::time::SystemTime;

    /// A process with the engine's name that waits for input until it is ended.
    pub(crate) struct Engine(pub(crate) Child);

    impl Engine {
        fn start(folder: &Scratch) -> Self {
            Self::start_in(&folder.0)
        }

        pub(crate) fn start_in(folder: &std::path::Path) -> Self {
            let program = folder.join("SideDeskEngine.exe");
            if !program.exists() {
                std::fs::copy(r"C:\Windows\System32\cmd.exe", &program).unwrap();
            }
            Self(Command::new(program).args(["/d", "/q", "/k"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap())
        }
    }

    impl Drop for Engine {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn write(folder: &std::path::Path, distro: &str, id: u32, state: &str, detail: Option<&str>) {
        std::fs::write(folder.join(file_of(distro, "json")), json!({ "pid": id, "state": state, "detail": detail, "distro": distro }).to_string())
            .unwrap();
    }

    fn linux(folder: &Scratch) -> Linux {
        let own = folder.0.file_name().unwrap().to_string_lossy().into_owned();
        Linux {
            folder: folder.0.clone(),
            pipe: Box::new(move |distro| format!("{own}-{}", distro.to_lowercase())),
            start: Box::new(|_| Err(Failure::new("started"))),
            in_agent_desktop: Box::new(|| false),
            log_off: Duration::from_secs(1),
        }
    }

    /// Answers on the pipe until it is told to log off, and then does what is given.
    fn listen(pipe: String, off: impl FnOnce() + Send + 'static) {
        std::thread::spawn(move || {
            loop {
                // An error is a client that left at once.
                let Ok(stream) = sidedesk_win::pipe::accept(&pipe) else { continue };
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                    assert!(line.contains("logoff"));
                    off();
                    let _ = reader.get_mut().write_all(b"{\"ok\":true}\n");
                    return;
                }
            }
        });
    }

    #[test]
    fn ready_needs_a_living_engine_that_is_on_and_answers() {
        let folder = Scratch::new();
        let linux = Arc::new(linux(&folder));
        let kali = linux.named("kali");
        assert!(!kali.ready());
        let engine = Engine::start(&folder);
        write(&folder.0, "kali", engine.0.id(), "logged-in", None);
        assert!(!kali.ready());
        listen(kali.pipe(), || {});
        assert!(kali.ready() && linux.named("KALI").ready());
        write(&folder.0, "kali", engine.0.id(), "starting", None);
        assert!(!kali.ready());
        write(&folder.0, "kali", std::process::id(), "logged-in", None);
        assert!(!kali.ready());
        drop(engine);
    }

    #[test]
    fn each_has_an_engine_of_its_own() {
        let folder = Scratch::new();
        let linux = Arc::new(linux(&folder));
        let engine = Engine::start(&folder);
        write(&folder.0, "Debian", 0, "stopped", None);
        write(&folder.0, "kali", engine.0.id(), "logged-in", None);
        write(&folder.0, "Ubuntu-24.04", engine.0.id(), "starting", None);
        let names = |all: Vec<LinuxDesktop>| all.into_iter().map(|l| l.distro).collect::<Vec<_>>();
        assert_eq!(names(linux.known()), ["Debian", "kali", "Ubuntu-24.04"]);
        assert_eq!(names(linux.running()), ["kali", "Ubuntu-24.04"]);
        assert_eq!(pipe_of("Ubuntu-24.04"), "sidedesk-linux-ubuntu-24.04");
        drop(engine);
    }

    #[test]
    fn says_why_it_did_not_start() {
        let folder = Scratch::new();
        let mut setting = linux(&folder);
        let (state, engine) = (Arc::new(Mutex::new(("error", Some("Xvnc is missing."), true))), Engine::start(&folder));
        let (next, path, id) = (state.clone(), folder.0.clone(), engine.0.id());
        setting.start = Box::new(move |distro| {
            let (state, detail, alive) = *next.lock().unwrap();
            write(&path, distro, if alive { id } else { 0 }, state, detail);
            Ok(())
        });
        let linux = Arc::new(setting);
        let up = |distro: &str| linux.named(distro).ensure_up(Duration::from_secs(1)).unwrap_err().0;
        assert_eq!(up("kali"), "Xvnc is missing.");
        *state.lock().unwrap() = ("stopped", None, false);
        assert_eq!(up("kali"), "Linux was turned off.");
        *state.lock().unwrap() = ("starting", None, false);
        assert_eq!(up("kali"), "Linux closed while it was starting.");
        *state.lock().unwrap() = ("starting", None, true);
        assert_eq!(up("kali"), "Linux was not ready after 1 seconds.");
        drop(engine);
    }

    #[test]
    fn only_a_plain_name_is_started_and_never_from_inside_the_agent_desktop() {
        let folder = Scratch::new();
        let mut setting = linux(&folder);
        setting.start = Box::new(|_| panic!("started"));
        let linux = Arc::new(setting);
        for name in ["a & calc", "a\"", "%PATH%", ""] {
            assert!(linux.named(name).ensure_up(Duration::from_secs(1)).unwrap_err().0.ends_with("isn't the name of a Linux on this PC."));
        }
        let mut setting = self::linux(&folder);
        setting.in_agent_desktop = Box::new(|| true);
        setting.start = Box::new(|_| panic!("started"));
        assert!(Arc::new(setting).named("kali").ensure_up(Duration::from_secs(1)).unwrap_err().0.contains("your own desktop"));
    }

    #[test]
    fn down_asks_first_and_ends_only_an_engine_that_stays() {
        let folder = Scratch::new();
        let linux = Arc::new(linux(&folder));
        // It ends itself.
        let kali = linux.named("kali");
        let mut engine = Engine::start(&folder);
        write(&folder.0, "kali", engine.0.id(), "logged-in", None);
        let input = engine.0.stdin.take();
        listen(kali.pipe(), move || drop(input));
        kali.down().unwrap();
        assert_ne!(engine.0.wait().unwrap().code(), Some(-1));
        // It hangs.
        let ubuntu = linux.named("Ubuntu");
        let mut engine = Engine::start(&folder);
        write(&folder.0, "Ubuntu", engine.0.id(), "logged-in", None);
        listen(ubuntu.pipe(), || {});
        ubuntu.down().unwrap();
        assert_eq!(engine.0.try_wait().unwrap().and_then(|s| s.code()), Some(-1));
    }

    #[test]
    fn down_leaves_a_process_alone_that_only_got_the_same_id() {
        let folder = Scratch::new();
        let kali = Arc::new(linux(&folder)).named("kali");
        let mut other = Engine::start(&folder);
        write(&folder.0, "kali", other.0.id(), "logged-in", None);
        let file = std::fs::File::options().write(true).open(kali.file()).unwrap();
        // As when it was written right after the start, which the clock of files can put before it.
        let started = process::usage(other.0.id()).unwrap().started - 621_355_968_000_000_000;
        let started = SystemTime::UNIX_EPOCH + Duration::from_micros(started as u64 / 10);
        file.set_modified(started - Duration::from_millis(16)).unwrap();
        assert!(kali.engine(kali.state().as_ref()).is_some());
        file.set_modified(started - Duration::from_secs(1)).unwrap();
        kali.down().unwrap();
        assert!(other.0.try_wait().unwrap().is_none());
    }
}
