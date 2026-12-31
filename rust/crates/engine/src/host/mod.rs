//! Shows the agents' Windows session in a window that nobody sees, for as long as the desktop is on.

mod flow;
mod sign_in;

use crate::fault::lock;
use flow::{Flow, Proof, Sign, Step};
use serde_json::json;
use sidedesk_shared::autostart::Entries;
use sidedesk_shared::client::{self, AgentClient};
use sidedesk_shared::desktop::Desktop;
use sidedesk_shared::secret_box::Login;
use sidedesk_shared::state::Problem;
use sidedesk_shared::{Json, idle_memory, sharpness, state, tiling};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::detached;
use sidedesk_win::host_window::{self, HostWindow, Message, Tray, Waker};
use sidedesk_win::rdp::{self, Event, RdpControl};
use sidedesk_win::registry::{self, Hive};
use sidedesk_win::{Size, Window, mutex, process, screen, wts};
use sign_in::Outcome;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MUTEX: &str = r"Local\sidedesk-host";
const SESSIONS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo";
/// The agent answers `display` after 30 s at the latest.
const DISPLAY: Duration = Duration::from_secs(45);
const PING: Duration = Duration::from_secs(5);

/// What the other threads tell the window's one.
pub enum Heard {
    Sign(Sign),
    Account(Login),
    /// The agent wants this size and scaling.
    Wish(Size, u32),
}

#[derive(Clone)]
struct Mail {
    letters: Arc<Mutex<Vec<Heard>>>,
    waker: Waker,
}

impl Mail {
    fn send(&self, heard: Heard) {
        lock(&self.letters).push(heard);
        self.waker.wake();
    }
}

struct Host {
    // Before the window, which is dropped after it.
    control: RdpControl,
    window: HostWindow,
    flow: Flow,
    entries: Entries,
    engine: PathBuf,
    size: Size,
    scale: u32,
    viewers: Vec<Window>,
    said: Option<(&'static str, Option<Problem>)>,
    mail: Mail,
    sign_in: Sender<Outcome>,
    is_connected: Arc<AtomicBool>,
    is_over: bool,
}

pub fn run() -> i32 {
    screen::use_physical_pixels();
    let Some(_only) = mutex::first(MUTEX) else { return 0 };
    let entries = Entries::default();
    // What a host left behind that crashed.
    _ = entries.remove();
    let scale = if sharpness::is_sharp(&state::data_dir()) { tiling::SHARP } else { tiling::STANDARD };
    let size = tiling::screen_for(1, scale);
    let mut host = match open(size, scale as u32, entries) {
        Ok(host) => host,
        Err(error) => {
            let problem = Problem { code: "not-started", detail: flow::not_started(&error.to_string()) };
            _ = state::write("error", Some(&problem), size, Window(0));
            return 1;
        }
    };
    let tray = Tray::new(&host.window, "Agent desktop is on");
    idle_memory::watch_self();
    while !host.is_over {
        match host_window::next() {
            Message::TrayMenu => host.menu(&tray),
            message => host.hear(message),
        }
    }
    i32::from(matches!(host.said, Some(("error", _))))
}

fn open(size: Size, scale: u32, entries: Entries) -> std::io::Result<Host> {
    let window = HostWindow::new(size)?;
    window.place(false, size);
    let handle = window.window();
    window.at_sign_out(Box::new(move || {
        _ = Entries::default().remove();
        _ = state::write("stopped", None, size, handle);
    }));
    let waker = window.waker();
    // The control tells of things while it is being used, so they wait for their turn as messages.
    let control = RdpControl::new(window.window(), size, move |event| waker.control(event))?;
    if !rdp::leave_pointer_alone() {
        return Err(std::io::Error::other("the Remote Desktop control isn't as expected, and would move your mouse pointer"));
    }
    control.configure(size, scale)?;
    let mail = Mail { letters: Arc::default(), waker };
    let is_connected = Arc::new(AtomicBool::new(false));
    let (post, connected) = (mail.clone(), is_connected.clone());
    thread::spawn(move || talk(&post, &connected));
    let post = mail.clone();
    let mut host = Host {
        window,
        control,
        flow: Flow::new(),
        entries,
        engine: std::env::current_exe()?,
        size,
        scale,
        viewers: Vec::new(),
        said: None,
        sign_in: sign_in::start(move |heard| post.send(heard)),
        mail,
        is_connected,
        is_over: false,
    };
    host.say("connecting", None);
    Ok(host)
}

impl Host {
    fn hear(&mut self, message: Message) {
        match message {
            Message::Second => {
                let before = self.viewers.len();
                self.viewers.retain(|viewer| host_window::is_window(*viewer));
                if self.viewers.len() != before {
                    self.place();
                }
                if self.flow.is_connected() {
                    self.control.check_size(self.size);
                }
                self.sign(Sign::Second);
            }
            Message::Viewer(viewer, is_watching) => {
                self.viewers.retain(|other| *other != viewer);
                if is_watching {
                    self.viewers.push(viewer);
                }
                self.place();
            }
            Message::DisplayChanged => self.place(),
            Message::Control(event) => self.control_says(event),
            Message::Close => {
                let steps = self.flow.over("stopped", None);
                self.take(steps);
            }
            Message::Woken => {
                let letters = std::mem::take(&mut *lock(&self.mail.letters));
                for heard in letters {
                    self.read(heard);
                }
            }
            Message::TrayMenu => {}
        }
    }

    fn read(&mut self, heard: Heard) {
        match heard {
            Heard::Sign(sign) => self.sign(sign),
            Heard::Account(login) => {
                let (domain, name) = sign_in::split(&login.user);
                let result = self.control.set_account(domain, name, &login.password.0);
                self.sign(result.map_or_else(|error| Sign::NotStarted(error.message()), |()| Sign::HasAccount));
            }
            Heard::Wish(size, scale) => {
                (self.size, self.scale) = (size, scale);
                self.place();
                self.control.fill(size);
                if self.flow.is_connected() {
                    // Refused early in a session. The agent then wishes again.
                    _ = self.control.resize_session(size, scale);
                }
                if let Some((state, problem)) = self.said.clone() {
                    self.say(state, problem);
                }
            }
        }
    }

    fn control_says(&mut self, event: Event) {
        let (reason, extended) = match event {
            Event::Connected => return self.sign(Sign::Connected),
            Event::LoginComplete => return self.sign(Sign::LoggedIn),
            // Only `Disconnected` tells that a sign-in failed.
            Event::LogonError(_) => return,
            Event::Disconnected(reason) => (reason, self.control.extended_reason().unwrap_or(0)),
            Event::FatalError(code) => (code, 0),
        };
        let words = self.control.describe(reason, extended).unwrap_or_default();
        self.sign(Sign::Ended { reason, extended, words });
    }

    fn sign(&mut self, sign: Sign) {
        let steps = self.flow.hear(sign, ticks(), wts::child_session().is_some());
        self.is_connected.store(self.flow.is_connected(), SeqCst);
        self.take(steps);
    }

    fn take(&mut self, steps: Vec<Step>) {
        for step in steps {
            match step {
                Step::Say(state, problem) => self.say(state, problem),
                Step::Connect => {
                    if wts::child_session().is_none() {
                        self.prepare_logon();
                    }
                    let result = self.control.connect();
                    self.begun(result);
                }
                Step::ConnectAgain => {
                    let result = self.control.connect_again(self.size);
                    self.begun(result);
                }
                Step::Accepted => _ = self.sign_in.send(Outcome::Accepted),
                Step::Refused => _ = self.sign_in.send(Outcome::Refused),
                Step::RemoveEntries => _ = self.entries.remove(),
                Step::End => self.is_over = true,
            }
        }
    }

    fn begun(&mut self, result: windows_core::Result<()>) {
        if let Err(error) = result {
            self.sign(Sign::NotStarted(error.message()));
        }
    }

    /// One of the two is enough to start the agent, so a failure of the other doesn't matter.
    fn prepare_logon(&self) {
        forget_old_sessions(SESSIONS, |session| !process::in_session(session).is_empty());
        _ = self.entries.add_script(&self.engine);
        _ = self.entries.add_run(&self.engine);
    }

    fn say(&mut self, state: &'static str, problem: Option<Problem>) {
        _ = state::write(state, problem.as_ref(), self.size, self.window.window());
        self.said = Some((state, problem));
    }

    fn place(&self) {
        self.window.place(!self.viewers.is_empty(), self.size);
    }

    fn menu(&mut self, tray: &Tray) {
        const OPEN: &str = "Open SideDesk";
        let app = app_beside(&self.engine);
        let items: Vec<&str> = app.iter().map(|_| OPEN).chain(["Turn off agent desktop"]).collect();
        match tray.choose(&items).map(|chosen| items[chosen]) {
            Some(OPEN) => _ = app.map(|app| detached::start(&app, "")),
            Some(_) if self.flow.is_asking() && wts::child_session().is_none() => self.hear(Message::Close),
            // The session's end then ends this program.
            Some(_) => _ = thread::spawn(|| Desktop::default().down()),
            None => {}
        }
    }
}

fn app_beside(engine: &Path) -> Option<PathBuf> {
    let app = engine.parent()?.parent()?.join("SideDesk.exe");
    app.is_file().then_some(app)
}

/// Windows numbers sessions anew after each start and would skip the start entries in one whose number has a note.
fn forget_old_sessions(notes: &str, is_there: impl Fn(u32) -> bool) {
    for name in registry::key_names(Hive::User, notes) {
        if name.parse().is_ok_and(|session| !is_there(session)) {
            for note in ["UserInitHasBeenRun", "RunStuffHasBeenRun", "StartupHasBeenRun"] {
                _ = registry::delete_tree(&format!(r"{notes}\{name}\{note}"));
            }
        }
    }
}

/// Finds the agent in the new session, and then has it say how large the screen should be.
fn talk(mail: &Mail, is_connected: &AtomicBool) {
    loop {
        if is_connected.load(SeqCst)
            && let Ok(agent) = AgentClient::connect(client::PIPE, Duration::from_secs(1))
        {
            serve(mail, is_connected, &agent);
        }
        sleep(300);
    }
}

/// Until the connection to the agent is lost, or that to the session.
fn serve(mail: &Mail, is_connected: &AtomicBool, agent: &AgentClient) {
    let ask = |op: &str, wait| agent.call(&Json::from_iter([("op".to_owned(), json!(op))]), wait);
    let mut proof = Proof::default();
    loop {
        let answer = ask("ping", PING).ok().filter(|_| is_connected.load(SeqCst));
        if proof.hear(answer.as_ref(), std::process::id(), wts::child_session(), ticks()) {
            break;
        }
        if answer.is_none() {
            return;
        }
        sleep(500);
    }
    mail.send(Heard::Sign(Sign::Proof));
    while let Ok(answer) = ask("display", DISPLAY) {
        if let Some((size, scale)) = wish(&answer) {
            mail.send(Heard::Wish(size, scale));
        } else if answer.get("ok") != Some(&json!(true)) {
            return;
        }
    }
}

fn wish(answer: &Json) -> Option<(Size, u32)> {
    let number = |name: &str| answer.get(name)?.as_i64().and_then(|n| i32::try_from(n).ok()).filter(|n| (1..=20_000).contains(n));
    let scale = number("scale").filter(|scale| [tiling::STANDARD, tiling::SHARP].contains(scale))?;
    Some((Size { width: number("width")?, height: number("height")? }, scale as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_notes_of_sessions_that_are_gone_are_forgotten() {
        let mut random = [0; 8];
        sidedesk_win::crypto::random(&mut random);
        let key = format!(r"Software\SideDeskTest-{}", u64::from_le_bytes(random));
        for note in [r"3\UserInitHasBeenRun", r"3\Other", r"4\RunStuffHasBeenRun", r"x\StartupHasBeenRun"] {
            registry::create_volatile(&format!(r"{key}\{note}")).unwrap();
        }
        forget_old_sessions(&key, |session| session == 4);
        let left = ["3", "4", "x"].map(|session| registry::key_names(Hive::User, &format!(r"{key}\{session}")));
        registry::delete_tree(&key).unwrap();
        assert_eq!(left, [vec!["Other"], vec!["RunStuffHasBeenRun"], vec!["StartupHasBeenRun"]]);
    }

    #[test]
    fn a_wish_has_a_size_and_a_scaling() {
        let of = |answer: serde_json::Value| wish(answer.as_object().unwrap());
        assert_eq!(of(json!({ "ok": true, "width": 3240, "height": 1188, "scale": 100 })), Some((Size { width: 3240, height: 1188 }, 100)));
        assert_eq!(of(json!({ "ok": true })), None);
        assert_eq!(of(json!({ "width": 0, "height": 5, "scale": 100 })), None);
        assert_eq!(of(json!({ "width": 5, "height": 5, "scale": 7 })), None);
    }
}
