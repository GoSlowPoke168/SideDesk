//! Turns the Windows desktop on and off, for the command line.

use crate::autostart::Entries;
use crate::client::{self, AgentClient};
use crate::{Failure, Json, linux_desktop, state};
use serde_json::json;
use sidedesk_win::{detached, process, wts};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

const LOOK: Duration = Duration::from_millis(100);
const REFUSED: &str = "The agent desktop is on, but it belongs to another user, or was started with administrator rights that this program lacks. \
Use it from a program that runs as the same user. Nothing was closed.";

/// SideDeskEngine.exe beside this program.
pub fn engine_file() -> std::io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(format!("{}.exe", state::ENGINE)))
}

/// It goes on when this program ends, and also when whoever started this program ends all that it started.
pub fn start_engine(arguments: &str) -> Result<(), Failure> {
    let engine = engine_file()?;
    detached::start(&engine, arguments).map(drop).map_err(|e| Failure::new(format!("{} couldn't be started: {e}", engine.display())))
}

/// How long things may take.
pub struct Limits {
    /// The host reports within a second, but a virus scanner can look at a new program for ten.
    pub sign_of_life: Duration,
    /// Until a session that is signed in, but whose agent says nothing, is given up. Its first start on a slow PC takes a minute.
    pub silence: Duration,
    /// Without the time that the user takes to sign in. Longer than the silence, or that would never be repaired.
    pub all: Duration,
    /// 3 s for the user's own programs to save, 5 s that Windows gives each to close, and some for it to end those that didn't.
    pub log_off: Duration,
    /// More, once Windows was told to end the session, for which it needs the same again.
    pub sign_out: Duration,
}

/// The desktop's parts, and what acts on them. Replaced in tests.
pub struct Desktop {
    pub file: PathBuf,
    pub pipe: String,
    pub entries: Entries,
    pub limits: Limits,
    pub start: Box<dyn Fn() -> Result<(), Failure> + Send + Sync>,
    pub allowed: Box<dyn Fn() -> bool + Send + Sync>,
    pub in_agent_desktop: Box<dyn Fn() -> bool + Send + Sync>,
    /// Whether the agents' session is there.
    pub has_session: Box<dyn Fn() -> bool + Send + Sync>,
    pub sign_out: Box<dyn Fn() + Send + Sync>,
    /// Whether the agent lets us in at this pipe.
    pub knock: fn(&str, Duration) -> io::Result<()>,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            file: state::file(),
            pipe: client::PIPE.into(),
            entries: Entries::default(),
            limits: Limits {
                sign_of_life: Duration::from_secs(15),
                silence: Duration::from_secs(75),
                all: Duration::from_secs(180),
                log_off: Duration::from_secs(15),
                sign_out: Duration::from_secs(15),
            },
            start: Box::new(|| start_engine("host")),
            allowed: Box::new(wts::child_sessions_enabled),
            in_agent_desktop: Box::new(linux_desktop::in_agent_desktop),
            has_session: Box::new(|| wts::child_session().is_some()),
            sign_out: Box::new(|| _ = wts::child_session().map(|session| wts::log_off(session, false))),
            knock: client::knock,
        }
    }
}

impl Desktop {
    pub fn state(&self) -> Option<Json> {
        state::read_from(&self.file)
    }

    pub fn reachable(&self) -> bool {
        self.door() == Door::Open
    }

    fn door(&self) -> Door {
        match (self.knock)(&self.pipe, Duration::from_millis(200)) {
            Ok(()) => Door::Open,
            Err(e) if e.kind() == ErrorKind::PermissionDenied => Door::Refused,
            Err(_) => Door::Closed,
        }
    }

    fn host(&self) -> Option<u32> {
        state::writer(&self.file, self.state().as_ref())
    }

    /// `old`: the process whose report was there before the host was started.
    fn look(&self, old: Option<u64>) -> Look {
        let report = self.state();
        let word = |name| state::word(report.as_ref(), name).map(str::to_owned);
        let state = word("state").filter(|_| pid(report.as_ref()) != old).unwrap_or_default();
        Look {
            alive: state::writer(&self.file, report.as_ref()).is_some(),
            door: if is_on(&state) { self.door() } else { Door::Closed },
            detail: word("detail").or_else(|| word("problem").as_deref().map(|code| in_words(code).to_owned())),
            state,
        }
    }

    pub fn ready(&self) -> bool {
        let look = self.look(None);
        look.alive && look.door == Door::Open
    }

    /// Returns once the desktop can be used, at once when it can already.
    pub fn ensure_up(&self) -> Result<(), Failure> {
        let now = self.look(None);
        if now.alive && now.door == Door::Open {
            return Ok(());
        }
        if now.alive && now.door == Door::Refused {
            return Err(Failure::new(REFUSED));
        }
        if (self.in_agent_desktop)() {
            return Err(Failure::new("The agent desktop can't be turned on from inside itself. Turn it on in SideDesk on your own desktop."));
        }
        if !(self.allowed)() {
            return Err(Failure::new("Windows doesn't allow a second desktop yet. Run \"SideDeskCli enable\" as administrator, then try again."));
        }
        let mut old = self.begin()?;
        let (mut watch, mut last) = (Watch::default(), Instant::now());
        loop {
            sleep(LOOK);
            // The PC may have slept.
            let passed = last.elapsed().min(Duration::from_secs(5));
            last = Instant::now();
            match watch.next(&self.look(old), passed, &self.limits) {
                Step::Wait => {}
                Step::Ready => return Ok(()),
                Step::Fail(why) => return Err(Failure(why)),
                Step::Repair => {
                    self.turn_off(Duration::ZERO)?;
                    old = self.begin()?;
                    watch = Watch { repaired: true, ..Watch::default() };
                }
            }
        }
    }

    /// Starts a host unless there is one. The process whose report is still there, if it is an old one.
    fn begin(&self) -> Result<Option<u64>, Failure> {
        let ending = || matches!(state::word(self.state().as_ref(), "state"), Some("stopped" | "error"));
        let start = Instant::now();
        while self.host().is_some() {
            if !ending() {
                return Ok(None);
            }
            if start.elapsed() > Duration::from_secs(5) {
                self.end_host();
            }
            sleep(LOOK);
        }
        let old = pid(self.state().as_ref());
        (self.start)()?;
        Ok(old)
    }

    /// Returns when nothing of it is left. Programs that are open there are closed.
    pub fn down(&self) -> Result<(), Failure> {
        let off = self.turn_off(self.limits.log_off);
        off.and(self.entries.remove())
    }

    /// Takes back the start entries that a host left behind when it crashed.
    pub fn tidy(&self) -> Result<(), Failure> {
        // One that runs may need them just now, and removes them itself.
        if self.host().is_some() { Ok(()) } else { self.entries.remove() }
    }

    fn turn_off(&self, friendly: Duration) -> Result<(), Failure> {
        let (start, mut asked) = (Instant::now(), false);
        while start.elapsed() < friendly {
            let door = self.door();
            let reachable = door == Door::Open;
            let host = self.host();
            if !reachable && host.is_none() {
                return Ok(());
            }
            if reachable && !asked {
                asked = self.ask_to_log_off();
            } else if !reachable {
                let signs_in = state::word(self.state().as_ref(), "state") == Some("credentials");
                // Without a session, there is nothing to sign out.
                if signs_in || !asked && !(self.has_session)() {
                    self.end_host();
                } else if door == Door::Refused && !asked {
                    // It would never hear the question.
                    break;
                }
            }
            sleep(LOOK);
        }
        (self.sign_out)();
        let start = Instant::now();
        while self.reachable() || self.host().is_some() {
            if start.elapsed() > self.limits.sign_out {
                self.end_host();
                if self.reachable() || self.host().is_some() {
                    return Err(Failure::new("The agent desktop did not turn off."));
                }
                break;
            }
            sleep(LOOK);
        }
        Ok(())
    }

    fn ask_to_log_off(&self) -> bool {
        let wait = Duration::from_secs(5);
        let request = Json::from_iter([("op".to_owned(), json!("logoff"))]);
        AgentClient::connect(&self.pipe, wait).and_then(|agent| agent.call(&request, wait)).is_ok()
    }

    fn end_host(&self) {
        let Some(id) = self.host() else { return };
        if process::kill(id, Duration::from_secs(5))
            && let Some(mut report) = self.state()
        {
            // For others who wait for it to come on.
            report.extend(
                [("state", json!("stopped")), ("problem", json!(null)), ("detail", json!(null))].map(|(name, value)| (name.to_owned(), value)),
            );
            _ = state::write_to(&self.file, &report.into());
        }
    }
}

fn pid(report: Option<&Json>) -> Option<u64> {
    report?.get("pid")?.as_u64()
}

/// For the codes in `problem` that come without a `detail`.
fn in_words(problem: &str) -> &'static str {
    match problem {
        "cancelled" => "You cancelled signing in, so the desktop stays off.",
        "wrong-password" => "Windows didn't accept the password. Turn the desktop on again to try another.",
        "unknown-user" => "Windows knows no account with that name on this PC.",
        "not-started" => "Windows couldn't begin a session for the desktop. Restarting the PC may help.",
        "lost" => "The connection to the desktop's session was lost while it was starting. Try again.",
        _ => "The desktop didn't start.",
    }
}

fn is_on(state: &str) -> bool {
    matches!(state, "connected" | "logged-in")
}

/// How it stands now. `state` is empty until the new host has said something.
struct Look {
    alive: bool,
    state: String,
    detail: Option<String>,
    door: Door,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Door {
    Open,
    /// Nobody listens there, or all are busy.
    Closed,
    /// Somebody does, but the pipe isn't ours or we lack the rights.
    Refused,
}

#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    Ready,
    /// End the session and start again.
    Repair,
    Fail(String),
}

#[derive(Default)]
struct Watch {
    waited: Duration,
    silent: Duration,
    repaired: bool,
}

impl Watch {
    /// `passed`: the time since the last look.
    fn next(&mut self, look: &Look, passed: Duration, limits: &Limits) -> Step {
        let fail = |why: &str| Step::Fail(why.into());
        if look.state != "credentials" {
            self.waited += passed;
        }
        match look.state.as_str() {
            "" if self.waited < limits.sign_of_life => return Step::Wait,
            "" => return fail("The agent desktop didn't start."),
            "error" => return fail(look.detail.as_deref().unwrap_or("The agent desktop didn't start.")),
            "stopped" => return fail("The agent desktop was turned off."),
            _ if !look.alive => return fail("The agent desktop closed while it was starting."),
            _ if look.door == Door::Refused => return fail(REFUSED),
            state if is_on(state) && look.door == Door::Open => return Step::Ready,
            "logged-in" => self.silent += passed,
            _ => self.silent = Duration::ZERO,
        }
        if self.silent >= limits.silence {
            return if self.repaired { fail("The agent desktop is signed in, but doesn't answer.") } else { Step::Repair };
        }
        if self.waited >= limits.all {
            return Step::Fail(format!("Windows took more than {} seconds to start the agent desktop.", limits.all.as_secs()));
        }
        Step::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scratch;
    use crate::autostart::tests::Own;
    use crate::linux_desktop::tests::Engine;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};

    fn limits() -> Limits {
        Desktop::default().limits
    }

    fn look(state: &str, alive: bool, reachable: bool) -> Look {
        Look { alive, state: state.into(), detail: None, door: if reachable { Door::Open } else { Door::Closed } }
    }

    /// What comes after the same look for so many seconds.
    fn after(watch: &mut Watch, look: &Look, seconds: u32) -> Step {
        for _ in 1..seconds {
            let step = watch.next(look, Duration::from_secs(1), &limits());
            if step != Step::Wait {
                return step;
            }
        }
        watch.next(look, Duration::from_secs(1), &limits())
    }

    #[test]
    fn it_is_ready_when_the_agent_answers() {
        for state in ["connected", "logged-in"] {
            assert_eq!(after(&mut Watch::default(), &look(state, true, true), 1), Step::Ready);
        }
        assert_eq!(after(&mut Watch::default(), &look("connecting", true, false), 60), Step::Wait);
    }

    #[test]
    fn every_way_to_fail_ends_early() {
        let fails = |look: Look, seconds| match after(&mut Watch::default(), &look, seconds) {
            Step::Fail(why) => why,
            step => panic!("{step:?}"),
        };
        assert_eq!(after(&mut Watch::default(), &look("", false, false), 14), Step::Wait);
        assert_eq!(fails(look("", false, false), 15), "The agent desktop didn't start.");
        assert_eq!(fails(Look { detail: Some("You closed it.".into()), ..look("error", true, false) }, 1), "You closed it.");
        assert_eq!(fails(look("stopped", false, false), 1), "The agent desktop was turned off.");
        assert_eq!(fails(look("connecting", false, false), 1), "The agent desktop closed while it was starting.");
        assert_eq!(fails(look("connecting", true, false), 180), "Windows took more than 180 seconds to start the agent desktop.");
    }

    #[test]
    fn a_pipe_that_refuses_us_is_no_silent_agent() {
        let refused = Look { door: Door::Refused, ..look("logged-in", true, false) };
        assert_eq!(after(&mut Watch::default(), &refused, 1), Step::Fail(REFUSED.into()));
    }

    #[test]
    fn the_time_that_signing_in_takes_does_not_count() {
        let mut watch = Watch::default();
        assert_eq!(after(&mut watch, &look("credentials", true, false), 3600), Step::Wait);
        assert_eq!(after(&mut watch, &look("connecting", true, false), 179), Step::Wait);
    }

    #[test]
    fn a_silent_agent_is_replaced_once() {
        let mut watch = Watch::default();
        assert_eq!(after(&mut watch, &look("logged-in", true, false), 74), Step::Wait);
        assert_eq!(after(&mut watch, &look("disconnected", true, false), 1), Step::Wait);
        assert_eq!(after(&mut watch, &look("logged-in", true, false), 75), Step::Repair);
        let mut watch = Watch { repaired: true, ..Watch::default() };
        assert!(matches!(after(&mut watch, &look("logged-in", true, false), 75), Step::Fail(_)));
    }

    /// A desktop whose host is a harmless process, and whose agent is a thread.
    struct Stage {
        // Ended before its folder is removed.
        engine: Arc<Mutex<Option<Engine>>>,
        folder: Scratch,
        own: Own,
    }

    impl Stage {
        fn new() -> Self {
            Self { folder: Scratch::new(), own: Own::new(), engine: Arc::default() }
        }

        fn desktop(&self) -> Desktop {
            let ms = Duration::from_millis;
            Desktop {
                file: self.folder.0.join("host.json"),
                pipe: self.folder.0.file_name().unwrap().to_str().unwrap().into(),
                entries: Entries { environment: self.own.0.environment.clone(), run: self.own.0.run.clone(), kept: self.own.0.kept.clone() },
                limits: Limits { sign_of_life: ms(900), silence: ms(1500), all: ms(9000), log_off: ms(900), sign_out: ms(900) },
                start: Box::new(|| panic!("started")),
                allowed: Box::new(|| true),
                in_agent_desktop: Box::new(|| false),
                has_session: Box::new(|| true),
                sign_out: Box::new(|| {}),
                knock: client::knock,
            }
        }

        /// The host as a function that starts it with this state.
        fn host(&self, state: &'static str, then: impl Fn() + Send + Sync + 'static) -> Box<dyn Fn() -> Result<(), Failure> + Send + Sync> {
            let (folder, engine) = (self.folder.0.clone(), self.engine.clone());
            Box::new(move || {
                let new = Engine::start_in(&folder);
                std::fs::write(folder.join("host.json"), json!({ "pid": new.0.id(), "state": state, "detail": null }).to_string()).unwrap();
                *engine.lock().unwrap() = Some(new);
                then();
                Ok(())
            })
        }
    }

    /// An agent that ends when it is told to log off, and then calls `off`.
    fn agent(pipe: String, off: impl Fn() + Send + 'static) {
        std::thread::spawn(move || {
            loop {
                // An error is a client that left at once.
                let Ok(stream) = sidedesk_win::pipe::accept(&pipe) else { continue };
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                    assert!(line.contains("logoff"));
                    _ = reader.get_mut().write_all(b"{\"ok\":true}\n");
                    return off();
                }
            }
        });
    }

    #[test]
    fn on_and_off_again() {
        let stage = Stage::new();
        let mut desktop = stage.desktop();
        desktop.limits.log_off = Duration::from_secs(10);
        let (pipe, engine) = (desktop.pipe.clone(), stage.engine.clone());
        desktop.start = stage.host("logged-in", move || {
            let engine = engine.clone();
            agent(pipe.clone(), move || drop(engine.lock().unwrap().take()));
        });
        desktop.ensure_up().unwrap();
        assert!(desktop.ready());
        // Another start would panic.
        desktop.start = Box::new(|| panic!("started"));
        desktop.ensure_up().unwrap();
        desktop.entries.add_script(&engine_file().unwrap()).unwrap();
        desktop.down().unwrap();
        assert!(!desktop.ready() && stage.engine.lock().unwrap().is_none());
        assert!(sidedesk_win::registry::value_names(sidedesk_win::registry::Hive::User, &desktop.entries.environment).is_empty());
        desktop.down().unwrap();
    }

    #[test]
    fn tidying_up_waits_for_the_host_to_be_gone() {
        use sidedesk_win::registry::{self, Hive};
        let stage = Stage::new();
        let desktop = stage.desktop();
        let names = |key: &str| registry::value_names(Hive::User, key);
        registry::set(Hive::User, &desktop.entries.environment, "UserInitMprLogonScript", "mine.cmd", false).unwrap();
        desktop.entries.add_script(&engine_file().unwrap()).unwrap();
        desktop.entries.add_run(&engine_file().unwrap()).unwrap();
        (stage.host("connecting", || {}))().unwrap();
        desktop.tidy().unwrap();
        assert!(names(&desktop.entries.run).len() == 1 && desktop.entries.kept.exists());
        // As after a crash, its report stays.
        stage.engine.lock().unwrap().take();
        desktop.tidy().unwrap();
        let script = registry::get(Hive::User, &desktop.entries.environment, "UserInitMprLogonScript");
        assert_eq!(script.as_deref(), Some("mine.cmd"));
        assert!(names(&desktop.entries.run).is_empty() && !desktop.entries.kept.exists());
        desktop.tidy().unwrap();
    }

    #[test]
    fn it_must_be_allowed_and_is_not_started_from_inside() {
        let stage = Stage::new();
        let mut desktop = stage.desktop();
        desktop.allowed = Box::new(|| false);
        assert!(desktop.ensure_up().unwrap_err().0.contains("SideDeskCli enable"));
        desktop.in_agent_desktop = Box::new(|| true);
        assert!(desktop.ensure_up().unwrap_err().0.contains("your own desktop"));
    }

    #[test]
    fn the_report_of_an_old_host_says_nothing_about_the_new_one() {
        let stage = Stage::new();
        let mut desktop = stage.desktop();
        std::fs::write(&desktop.file, r#"{"pid":1,"state":"error","detail":"old"}"#).unwrap();
        desktop.start = Box::new(|| Ok(()));
        assert_eq!(desktop.ensure_up().unwrap_err().0, "The agent desktop didn't start.");
    }

    #[test]
    fn a_code_is_put_in_words_unless_there_are_some() {
        let stage = Stage::new();
        let desktop = stage.desktop();
        let detail = |report: &str| {
            std::fs::write(&desktop.file, report).unwrap();
            desktop.look(None).detail
        };
        assert_eq!(detail(r#"{"pid":1,"state":"error","problem":"cancelled","detail":null}"#).unwrap(), in_words("cancelled"));
        assert_eq!(detail(r#"{"pid":1,"state":"error","problem":"lost","detail":"516"}"#).unwrap(), "516");
        assert_eq!(detail(r#"{"pid":1,"state":"error"}"#), None);
        let all = ["cancelled", "wrong-password", "unknown-user", "not-started", "lost"].map(in_words);
        assert!(all.iter().enumerate().all(|(at, words)| *words != in_words("new") && !all[..at].contains(words)));
    }

    #[test]
    fn a_silent_agents_session_is_ended_and_started_again() {
        let stage = Stage::new();
        let mut desktop = stage.desktop();
        let (starts, count, pipe) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)), desktop.pipe.clone());
        let started = starts.clone();
        desktop.start = stage.host("logged-in", move || {
            if started.fetch_add(1, SeqCst) == 1 {
                agent(pipe.clone(), || {});
            }
        });
        let (engine, outs) = (stage.engine.clone(), count.clone());
        desktop.sign_out = Box::new(move || {
            outs.fetch_add(1, SeqCst);
            engine.lock().unwrap().take();
        });
        desktop.ensure_up().unwrap();
        assert_eq!((starts.load(SeqCst), count.load(SeqCst)), (2, 1));
    }

    #[test]
    fn a_desktop_that_refuses_us_is_not_ended_by_turning_it_on() {
        let stage = Stage::new();
        let mut desktop = stage.desktop();
        desktop.knock = |_, _| Err(ErrorKind::PermissionDenied.into());
        desktop.sign_out = Box::new(|| panic!("signed out"));
        (stage.host("logged-in", || {}))().unwrap();
        let start = Instant::now();
        assert_eq!(desktop.ensure_up().unwrap_err().0, REFUSED);
        assert!(start.elapsed() < desktop.limits.silence && desktop.host().is_some());
        // Also when it only shows once the host has started.
        stage.engine.lock().unwrap().take();
        desktop.start = stage.host("logged-in", || {});
        assert_eq!(desktop.ensure_up().unwrap_err().0, REFUSED);
        assert!(desktop.host().is_some());
    }

    #[test]
    fn a_desktop_that_refuses_us_can_be_turned_off() {
        let stage = Stage::new();
        let mut desktop = stage.desktop();
        desktop.knock = |_, _| Err(ErrorKind::PermissionDenied.into());
        desktop.limits.log_off = Duration::from_secs(60);
        (stage.host("logged-in", || {}))().unwrap();
        let engine = stage.engine.clone();
        desktop.sign_out = Box::new(move || drop(engine.lock().unwrap().take()));
        let start = Instant::now();
        desktop.down().unwrap();
        assert!(start.elapsed() < Duration::from_secs(30) && desktop.host().is_none());
        // That of another user, while ours is off.
        desktop.sign_out = Box::new(|| panic!("signed out"));
        desktop.down().unwrap();
    }

    #[test]
    fn a_host_that_waits_for_the_password_is_ended() {
        let stage = Stage::new();
        let mut desktop = stage.desktop();
        desktop.sign_out = Box::new(|| panic!("signed out"));
        (stage.host("credentials", || {}))().unwrap();
        desktop.down().unwrap();
        assert_eq!(state::word(desktop.state().as_ref(), "state"), Some("stopped"));
    }

    #[test]
    fn an_agent_that_no_longer_answers_does_not_keep_it_on() {
        let stage = Stage::new();
        let mut desktop = stage.desktop();
        (stage.host("logged-in", || {}))().unwrap();
        let signed_out = Arc::new(AtomicU32::new(0));
        let count = signed_out.clone();
        desktop.sign_out = Box::new(move || _ = count.fetch_add(1, SeqCst));
        // The host stays too, and is ended.
        desktop.down().unwrap();
        assert_eq!((signed_out.load(SeqCst), desktop.host()), (1, None));
    }
}
