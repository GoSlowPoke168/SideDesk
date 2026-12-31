//! One agent: its desk on Windows and on each Linux, the chat it works for, and what its tools do.

use crate::action::{self, Action, sentence};
use crate::calls::{Calls, Waited};
use crate::chat::{self, Chat, Variable};
use crate::open_apps::{self, OpenApp, OpenApps, WINDOWS};
use crate::runs_commands;
use serde_json::{Value, json};
use sidedesk_shared::agent_tools::{self, AgentTool};
use sidedesk_shared::client::{self, AgentClient};
use sidedesk_shared::linux_desktop::{self, Linux, LinuxDesktop};
use sidedesk_shared::{Json, agent_process, state};
use sidedesk_win::clock::ticks;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// An engine that hangs may not hang the tool for ever.
const LONGEST: Duration = Duration::from_secs(120);
/// For the agent process to start itself again after a crash.
const COMES_BACK: Duration = Duration::from_secs(3);
const STEPS_LIMIT: Duration = Duration::from_secs(40);
/// Codex gives up on a call after 60 seconds, and then never learns what was done.
const LAST_STEP_LIMIT: Duration = Duration::from_secs(50);
const LAST_PICTURE_LIMIT: Duration = Duration::from_secs(54);
/// Claude Desktop takes no answer over 1 MB, and base64 adds a third.
const PICTURE_BYTES: u64 = 700_000;
const ASK_LIMIT: Duration = Duration::from_secs(50);
const STEP_RESTS_MS: u64 = 600;
const LAUNCH_RESTS_MS: u64 = 1500;

const WINDOWS_OFF: &str =
    "The Windows desktop is switched off. You can't change that: ask the user to turn it on in SideDesk (Start menu), and go on once they have.";

/// Where the engines and the files are. Replaced in tests.
pub struct Place {
    pub pipe: String,
    pub linux: Arc<Linux>,
    /// Of the files about chats.
    pub chats: PathBuf,
    pub variable: Box<Variable>,
    /// The folder that this server was started in.
    pub folder: String,
}

impl Default for Place {
    fn default() -> Self {
        let variable = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        // For tests, which have engines of their own.
        let own = variable("SIDEDESK_TEST_PIPE");
        let mut linux = Linux::default();
        if let Some(own) = own.clone() {
            linux.pipe = Box::new(move |distro| format!("{own}-{}", linux_desktop::pipe_of(distro)));
        }
        Self {
            pipe: own.unwrap_or_else(|| client::PIPE.into()),
            linux: Arc::new(linux),
            chats: state::data_dir().join("chats"),
            variable: Box::new(variable),
            folder: std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned(),
        }
    }
}

/// What a tool answers.
#[derive(Debug, Default)]
pub struct Reply {
    pub text: String,
    /// In base64, and its MIME type.
    pub picture: Option<(Value, &'static str)>,
    pub failed: bool,
}

impl Reply {
    fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }

    fn failed(text: impl Into<String>) -> Self {
        Self { text: text.into(), failed: true, ..Self::default() }
    }
}

enum Trouble {
    /// Nobody waits for the answer any more.
    Stopped,
    /// The desktop is off.
    Off,
    /// The user has closed this agent's desktop.
    Shut,
    /// It has not answered in time, and may still be at it.
    Silent,
    /// In words for the agent.
    Said(String),
}

type Done<T> = Result<T, Trouble>;

enum Launched {
    /// `shown`: its window is there.
    Open {
        shown: bool,
        notice: Option<String>,
    },
    Ended(String),
    NotDone(NotDone),
}

/// The engine did nothing, which is no error.
struct NotDone {
    notice: String,
    /// Because of the user, who may have changed the screen. The agent has to ask for the next picture itself then.
    held: bool,
}

/// The times of a call of `steps`, counted from its beginning.
struct Limits {
    /// No step begins after this, and none waits longer for the user.
    steps: Instant,
    /// Nothing is waited for after this.
    end: Instant,
}

pub struct Agent {
    place: Arc<Place>,
    calls: Arc<Calls>,
    key: String,
    /// What the desk is called after in the app.
    label: String,
    tool: Option<&'static AgentTool>,
    owner: Option<(u32, i64)>,
    chat: Option<Chat>,
    apps: OpenApps,
    /// The desktop that the tools work on: "windows", or the name of a Linux.
    desk: String,
    links: HashMap<String, AgentClient>,
    /// Desktops whose connection broke, and when that was seen.
    lost: HashMap<String, Instant>,
    /// How often an engine was found started anew, and so its desk empty.
    restarts: u32,
    /// The desktop on which a chat worked that was just opened again, until the agent is told.
    back: Option<String>,
    /// The user closed the desktop, and nothing has been opened again since.
    was_shut: bool,
    /// For the next answer that arrives: what became of a chat that was opened again.
    news: Vec<String>,
    /// For the answer to this call.
    remarks: Vec<String>,
    /// Of this call, when it is one of `steps`.
    limits: Option<Limits>,
}

impl Agent {
    pub fn new(place: Arc<Place>, calls: Arc<Calls>) -> Self {
        let mut random = [0; 4];
        sidedesk_win::crypto::random(&mut random);
        Self {
            apps: OpenApps::new(place.chats.clone()),
            place,
            calls,
            key: format!("agent-{:08x}", u32::from_le_bytes(random)),
            label: String::new(),
            tool: None,
            owner: None,
            chat: None,
            desk: WINDOWS.into(),
            links: HashMap::new(),
            lost: HashMap::new(),
            restarts: 0,
            back: None,
            was_shut: false,
            news: Vec::new(),
            remarks: Vec::new(),
            limits: None,
        }
    }

    /// For another chat of the same tool.
    pub fn another(&self) -> Self {
        Self { label: self.label.clone(), tool: self.tool, owner: self.owner, ..Self::new(self.place.clone(), self.calls.clone()) }
    }

    pub fn chat_id(&self) -> Option<&str> {
        self.chat.as_ref()?.0.as_deref()
    }

    /// The chat that a call names.
    pub fn chat_in(&self, meta: Option<&Json>) -> Option<String> {
        chat::sent(self.tool, meta)
    }

    /// `client_name`: what the AI tool calls itself.
    pub fn introduce(&mut self, client_name: &str) {
        self.tool = agent_tools::by_label(client_name);
        // Its app and the program for the terminal give the same name.
        let is_chatgpt = self.tool.is_some_and(|tool| tool.id == "codex") && agent_process::is_under("ChatGPT");
        self.label = if is_chatgpt { "chatgpt" } else { client_name }.into();
        // Asked twice, because Windows' list of processes now and then lacks one that runs.
        self.owner = agent_process::find_owner().or_else(agent_process::find_owner);
    }

    /// Whether this tool says by itself which chat is open, before the first call.
    pub fn knows_its_chat(&self) -> bool {
        self.tool.is_some_and(|tool| tool.id == "claude")
    }

    /// Opens what a chat had open that was closed. False while there is no such chat.
    pub fn come_back(&mut self) -> bool {
        let found = self.find_chat(None);
        let (Some(tool), Some(id)) = (self.tool, &found.0) else { return false };
        if !open_apps::has(&self.place.chats, &tool.id, id) {
            return false;
        }
        self.follow(found);
        // The agent hears of it with its next call.
        _ = self.open_again();
        true
    }

    pub fn call(&mut self, tool: &str, fields: &Json, meta: Option<&Json>) -> Reply {
        self.remarks.clear();
        let now = Instant::now();
        self.limits = (tool == "steps").then(|| Limits { steps: now + STEPS_LIMIT, end: now + LAST_STEP_LIMIT });
        let found = self.find_chat(meta);
        self.follow(found);
        if tool == "desktop_stop" {
            let desk = &self.desk;
            self.apps.waiting.retain(|app| app.desk != *desk);
        }
        let mut reply = self.open_again().and_then(|()| self.run(tool, fields)).unwrap_or_else(|trouble| match trouble {
            Trouble::Said(words) => Reply::failed(words),
            Trouble::Off => Reply::failed(self.off()),
            Trouble::Shut => Reply::text(self.shut()),
            Trouble::Silent => Reply::failed(SILENT),
            Trouble::Stopped => Reply::default(),
        });
        self.look();
        self.limits = None;
        for remark in self.remarks.drain(..) {
            join(&mut reply.text, &remark);
        }
        reply
    }

    /// One more text for an answer that is about to go out. Call `told` once it did.
    pub fn news(&self) -> Option<String> {
        (!self.news.is_empty()).then(|| self.news.join("\n"))
    }

    pub fn told(&mut self) {
        self.news.clear();
    }

    fn run(&mut self, tool: &str, fields: &Json) -> Done<Reply> {
        let none = || if fields.is_empty() { Ok(()) } else { Err(Trouble::Said(format!("{tool} has no fields; call it with {{}}"))) };
        let text = |name: &str| fields.get(name).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty());
        match tool {
            "screenshot" => {
                none()?;
                self.picture()
            }
            "steps" => {
                let steps = action::read_steps(fields).map_err(Trouble::Said)?;
                self.steps(&steps)
            }
            "list_windows" => {
                none()?;
                let mut answer = self.ask(request("windows"))?;
                let mut text = answer.remove("windows").unwrap_or(json!([])).to_string();
                join(&mut text, &words(&answer, "notice").unwrap_or_default());
                Ok(Reply::text(text))
            }
            "clipboard_read" => {
                none()?;
                let answer = self.ask(request("clipboard_read"))?;
                let text = answer.get("text").and_then(Value::as_str).unwrap_or_default();
                Ok(Reply::text(if text.is_empty() { "The clipboard holds no text." } else { text }))
            }
            "ask_user" => {
                let message = text("message").ok_or_else(|| Trouble::Said("message is missing: say what the user should do".into()))?;
                self.ask_user(message)
            }
            "switch_desktop" => match text("to") {
                Some("windows") => Ok(self.switch_to_windows()),
                Some("linux") => Ok(self.switch_to_linux(text("distro"))),
                _ => Err(Trouble::Said("to can only be windows or linux".into())),
            },
            "desktop_stop" => {
                none()?;
                self.ask(request("release"))?;
                let desk = self.desk.clone();
                self.apps.closed(&desk);
                Ok(Reply::text("The desktop is closed. If you need one again, launch opens a new one."))
            }
            _ => match action::read(tool, fields).map_err(Trouble::Said)? {
                Action::Ask(ask) if tool == "launch" => self.launch_and_look(&ask),
                Action::Ask(ask) => self.act(&ask),
                Action::Wait(_) => Err(Trouble::Said("wait works only inside steps".into())),
            },
        }
    }

    fn act(&mut self, ask: &Json) -> Done<Reply> {
        let answer = self.ask(ask.clone())?;
        let notice = words(&answer, "notice");
        if let Some(not) = not_done(&answer) {
            return Ok(Reply::text(not.notice));
        }
        let mut reply = Reply::text(action::done(&words(ask, "op").unwrap_or_default()));
        if changed_nothing(&answer) {
            join(&mut reply.text, UNCHANGED);
        }
        if let Some(notice) = notice {
            join(&mut reply.text, &notice);
        }
        Ok(reply)
    }

    fn picture(&mut self) -> Done<Reply> {
        let mut ask = request("screenshot");
        ask.insert("most_bytes".into(), PICTURE_BYTES.into());
        let mut answer = self.ask(ask)?;
        // An older engine knows no limit and always sends a PNG.
        let picture = [("png", "image/png"), ("jpeg", "image/jpeg")].into_iter().find_map(|(name, kind)| Some((answer.remove(name)?, kind)));
        let Some(picture @ (Value::String(_), _)) = picture else {
            return Err(Trouble::Said(words(&answer, "notice").unwrap_or_else(|| "The desktop returned no picture. Call this once more.".into())));
        };
        let number = |value: Option<&Value>| value.and_then(Value::as_i64).unwrap_or(0);
        let pointer = |at: usize| number(answer.get("cursor").and_then(|cursor| cursor.get(at)));
        let (width, height) = (number(answer.get("width")), number(answer.get("height")));
        let mut text = format!("Screen {width}x{height}, mouse at {},{}.", pointer(0), pointer(1));
        if let Some(notice) = words(&answer, "notice") {
            join(&mut text, &notice);
        }
        Ok(Reply { text, picture: Some(picture), failed: false })
    }

    /// Adds a picture to what is said. Without one, what was done is still said.
    fn with_picture(&mut self, mut reply: Reply) -> Done<Reply> {
        match self.picture() {
            Ok(picture) => {
                join(&mut reply.text, &picture.text);
                reply.picture = picture.picture;
            }
            Err(trouble @ (Trouble::Stopped | Trouble::Shut)) => return Err(trouble),
            Err(Trouble::Said(why)) => join(&mut reply.text, &format!("A picture couldn't be taken: {why}")),
            Err(Trouble::Off) => join(&mut reply.text, &format!("A picture couldn't be taken: {}", self.off())),
            Err(Trouble::Silent) => join(&mut reply.text, "A picture couldn't be taken in time. Call screenshot."),
        }
        Ok(reply)
    }

    /// Waits until the picture is still, at most so long.
    fn rest(&mut self, most_ms: u64) -> Done<()> {
        let mut settle = request("settle");
        settle.insert("most_ms".into(), most_ms.into());
        match self.ask(settle) {
            Err(trouble @ (Trouble::Stopped | Trouble::Shut)) => Err(trouble),
            // It only makes the next action or picture come at a better time.
            _ => Ok(()),
        }
    }

    fn launch_and_look(&mut self, ask: &Json) -> Done<Reply> {
        let ask = &self.go_where_it_says(ask)?;
        let desk = self.desk.clone();
        let (shown, notice) = match self.launch(&desk, ask, false)? {
            Launched::NotDone(not) => return Ok(Reply::text(not.notice)),
            Launched::Ended(note) => return Ok(Reply::failed(note)),
            Launched::Open { shown, notice } => (shown, notice),
        };
        self.rest(LAUNCH_RESTS_MS)?;
        let mut text = if shown { "It is open.".to_owned() } else { self.not_shown() };
        if let Some(notice) = notice {
            join(&mut text, &notice);
        }
        self.with_picture(Reply::text(text))
    }

    fn not_shown(&self) -> String {
        format!("{NOT_SHOWN}{}", if self.desk == WINDOWS { STORE_APPS } else { "" })
    }

    /// `lasting`: goes on although the call was cancelled.
    fn launch(&mut self, desk: &str, ask: &Json, lasting: bool) -> Done<Launched> {
        let before = self.windows(desk, lasting)?.unwrap_or_default();
        let answer = self.ask_on(desk, ask.clone(), lasting)?;
        let notice = words(&answer, "notice");
        if let Some(not) = not_done(&answer) {
            return Ok(Launched::NotDone(not));
        }
        if let Some(note) = words(&answer, "note") {
            return Ok(Launched::Ended(note));
        }
        let (command, args) = (words(ask, "command").unwrap_or_default(), words(ask, "args").unwrap_or_default());
        let runs = if desk == WINDOWS {
            runs_commands::on_windows(&command, &args, answer.get("console").and_then(Value::as_bool))
        } else {
            runs_commands::on_linux(&command, &args)
        };
        let app = OpenApp { desk: desk.into(), command, args, cwd: words(ask, "cwd"), runs };
        // It is open, so it is noted also when nobody waits any more.
        let now = self.windows(desk, true)?.unwrap_or_default();
        self.apps.started(app, &before, &now, ticks());
        Ok(Launched::Open { shown: answer.get("shown").and_then(Value::as_bool) != Some(false), notice })
    }

    fn steps(&mut self, steps: &[Action]) -> Done<Reply> {
        let desk = |step: &Action| if let Action::Ask(ask) = step { words(ask, "desktop") } else { None };
        if steps.first().and_then(desk).map_or(self.desk == WINDOWS, |to| to == "windows")
            && let Some(why) = action::refusal(steps)
        {
            return Err(Trouble::Said(why));
        }
        let all = steps.len();
        let mut hints = Hints::default();
        for (at, step) in steps.iter().enumerate() {
            if self.limits.as_ref().is_some_and(|limits| Instant::now() >= limits.steps) {
                let text = format!("{} seconds are over, so this stopped here. {}", STEPS_LIMIT.as_secs(), so_far(at, all, false));
                return self.last_picture(Reply::text(hints.after(text)));
            }
            match self.step(step, at, at + 1 == all, &mut hints) {
                // The next one would go to whatever window is there instead.
                Ok(None) if hints.no_window && at + 1 < all => {
                    let text = format!("Stopped after step {}, because its window is still to come. {}", at + 1, so_far(at + 1, all, false));
                    return self.last_picture(Reply::text(hints.after(text)));
                }
                Ok(None) => {}
                Ok(Some(not)) => {
                    let text = hints.after(format!(
                        "Stopped at step {} ({}): {} {}",
                        at + 1,
                        action::name(step),
                        sentence(&not.notice),
                        so_far(at, all, true)
                    ));
                    // With a picture, the agent would count as having seen what the user did.
                    return if not.held { Ok(Reply::text(text)) } else { self.last_picture(Reply::text(text)) };
                }
                // The connection is busy with it, so there is no picture to be had either.
                Err(Trouble::Silent) => {
                    return Ok(Reply::failed(hints.after(format!(
                        "Step {} ({}) was begun but took too long, so it may still get done. {} Look with screenshot before you go on.",
                        at + 1,
                        action::name(step),
                        so_far(at, all, true)
                    ))));
                }
                Err(trouble @ (Trouble::Stopped | Trouble::Shut)) => return Err(trouble),
                Err(trouble) => {
                    let why = match trouble {
                        Trouble::Said(why) => why,
                        _ => self.off(),
                    };
                    let text = hints.after(format!("Step {} ({}) failed: {} {}", at + 1, action::name(step), sentence(&why), so_far(at, all, true)));
                    return self.last_picture(Reply::failed(text));
                }
            }
        }
        self.last_picture(Reply::text(hints.after("All steps are done.".into())))
    }

    /// That of `steps`, which has a little more time.
    fn last_picture(&mut self, reply: Reply) -> Done<Reply> {
        if let Some(limits) = &mut self.limits {
            limits.end += LAST_PICTURE_LIMIT - LAST_STEP_LIMIT;
        }
        self.with_picture(reply)
    }

    /// None when it was done.
    fn step(&mut self, step: &Action, at: usize, is_last: bool, hints: &mut Hints) -> Done<Option<NotDone>> {
        let ask = match step {
            Action::Ask(ask) => ask,
            Action::Wait(ms) => return if self.calls.sleep(Duration::from_millis(*ms)) { Ok(None) } else { Err(Trouble::Stopped) },
        };
        let anew = || {
            Err(Trouble::Said(
                "the desktop had to restart and is empty now, so what the steps before did there is lost. Begin again with launch".into(),
            ))
        };
        let (launches, restarts) = (words(ask, "op").as_deref() == Some("launch"), self.restarts);
        let notice = if launches {
            let ask = &self.go_where_it_says(ask)?;
            let desk = self.desk.clone();
            match self.launch(&desk, ask, false)? {
                Launched::NotDone(not) => return Ok(Some(not)),
                Launched::Ended(note) => return Err(Trouble::Said(note)),
                Launched::Open { shown, notice } => {
                    if !shown {
                        hints.no_window = true;
                        hints.say(at, &self.not_shown());
                    }
                    notice
                }
            }
        } else {
            let answer = self.ask(ask.clone())?;
            let notice = words(&answer, "notice");
            if let Some(not) = not_done(&answer) {
                return Ok(Some(not));
            }
            if changed_nothing(&answer) {
                hints.unchanged.push(at + 1);
            }
            notice
        };
        if let Some(notice) = notice {
            hints.say(at, &notice);
        }
        // Only a program that is started first needs nothing from before.
        if self.restarts != restarts && !(at == 0 && launches) {
            return anew();
        }
        let restarts = self.restarts;
        // What is typed waits in line with what comes next.
        if is_last || words(ask, "op").as_deref() != Some("type") {
            self.rest(STEP_RESTS_MS)?;
        }
        if self.restarts != restarts { anew() } else { Ok(None) }
    }

    fn ask_user(&mut self, message: &str) -> Done<Reply> {
        let start = Instant::now();
        loop {
            let mut ask = request("ask_user");
            // In short parts: one that was given up keeps the connection busy to its end.
            let left = ASK_LIMIT.saturating_sub(start.elapsed()).as_secs().clamp(1, 5);
            ask.insert("message".into(), message.into());
            ask.insert("wait_seconds".into(), left.into());
            let answer = self.ask(ask)?;
            let waiting = answer.get("waiting").and_then(Value::as_bool) == Some(true);
            if !waiting || start.elapsed() + Duration::from_secs(1) >= ASK_LIMIT {
                return Ok(Reply::text(
                    words(&answer, "note")
                        .unwrap_or_else(|| "There is no word on what the user did. Take a screenshot to see whether it is done.".into()),
                ));
            }
        }
    }

    // Several desktops.

    /// Goes to the desktop that a launch names. The engine isn't told about it.
    fn go_where_it_says(&mut self, launch: &Json) -> Done<Json> {
        let mut ask = launch.clone();
        let moved = match ask.remove("desktop") {
            Some(to) if to == "windows" => self.switch_to_windows(),
            // One of several Linux systems may have been chosen before.
            Some(_) if self.desk == WINDOWS => self.switch_to_linux(None),
            _ => return Ok(ask),
        };
        if moved.failed { Err(Trouble::Said(moved.text)) } else { Ok(ask) }
    }

    fn switch_to_windows(&mut self) -> Reply {
        if self.is_on(WINDOWS) {
            self.move_to(WINDOWS);
            return Reply::text("Your tools now work on the Windows desktop.");
        }
        if self.desk == WINDOWS { Reply::failed(self.off()) } else { self.stay(WINDOWS_OFF.into()) }
    }

    fn switch_to_linux(&mut self, distro: Option<&str>) -> Reply {
        let on = self.linux_on();
        let names = || on.iter().map(|linux| linux.distro.as_str()).collect::<Vec<_>>().join(", ");
        let wanted = match (distro, on.as_slice()) {
            (_, []) => return self.stay(linux_desktop::OFF.into()),
            (Some(name), _) => match on.iter().find(|linux| linux.distro.to_lowercase() == name.to_lowercase()) {
                Some(linux) => linux,
                None => return self.stay(format!("{name} isn't on, and only the user can turn it on in SideDesk. On now: {}.", names())),
            },
            (None, [only]) => only,
            (None, _) => {
                return self.stay(format!("More than one Linux is on: {}. Call switch_desktop again with distro set to one of them.", names()));
            }
        };
        self.move_to(&wanted.distro);
        Reply::text(format!("Your tools now work on a Linux desktop in {}. launch takes a Linux command, path or URL.", wanted.distro))
    }

    fn move_to(&mut self, desk: &str) {
        self.desk = desk.into();
        self.apps.works_on(desk);
    }

    fn stay(&self, mut why: String) -> Reply {
        if self.is_on(&self.desk) {
            join(&mut why, &format!("Your tools still work on {}.", if self.desk == WINDOWS { "the Windows desktop" } else { &self.desk }));
        }
        Reply::failed(why)
    }

    fn linux_on(&self) -> Vec<LinuxDesktop> {
        self.place.linux.running().into_iter().filter(LinuxDesktop::ready).collect()
    }

    fn pipe_of(&self, desk: &str) -> String {
        if desk == WINDOWS { self.place.pipe.clone() } else { self.place.linux.named(desk).pipe() }
    }

    fn is_on(&self, desk: &str) -> bool {
        client::reachable_at(&self.pipe_of(desk), Duration::from_millis(200))
    }

    /// For any tool on a desktop that is off.
    fn off(&self) -> String {
        if self.desk != WINDOWS {
            return linux_desktop::OFF.replacen("Linux", &self.desk, 1);
        }
        let linux = if self.linux_on().is_empty() { "" } else { " Linux is on: for a Linux program, set desktop to linux in launch." };
        format!("{WINDOWS_OFF}{linux}")
    }

    /// For the call that finds out. It opens nothing, since the user has only just closed it.
    fn shut(&self) -> String {
        let there = || self.apps.waiting.iter().filter(|app| app.desk == self.desk);
        let names = |runs: bool| there().filter(|app| app.runs == runs).map(OpenApp::name).collect::<Vec<_>>().join("; ");
        let (comes, stays) = (names(false), names(true));
        let mut text = "The user closed your desktop, so this was not done or not finished. If you no longer need it, leave it closed. ".to_owned();
        text += &if comes.is_empty() {
            "If you do, begin with launch, which opens a new one.".into()
        } else {
            format!("If you do, begin with screenshot: that opens it again, and starts {comes} there by itself, so don't launch that a second time.")
        };
        if !stays.is_empty() {
            text += &format!(" Not started again, because they run commands: {stays}.");
        }
        text
    }

    // Chats.

    fn find_chat(&self, meta: Option<&Json>) -> Chat {
        chat::find(self.tool, meta, self.owner.map(|owner| owner.0), &self.place.variable, &self.place.folder, self.chat.as_ref())
    }

    fn follow(&mut self, found: Chat) {
        if let (Some(tool), Some(id)) = (self.tool, &found.0)
            && let Some(desk) = self.apps.use_chat(&tool.id, id, ticks())
        {
            if self.is_on(&desk) {
                self.desk = desk.clone();
            }
            self.back = Some(desk);
        }
        self.chat = Some(found);
    }

    /// Starts again what the chat had open, on the desktops that are on.
    fn open_again(&mut self) -> Done<()> {
        let was_shut = self.was_shut;
        if self.back.is_none() && self.apps.waiting.is_empty() {
            self.was_shut = false;
            return Ok(());
        }
        let mut on: HashMap<String, bool> = HashMap::new();
        let (mut opened, mut runs, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        let mut at = 0;
        while let Some(app) = self.apps.waiting.get(at).cloned() {
            if !*on.entry(app.desk.clone()).or_insert_with_key(|desk| self.is_on(desk)) {
                at += 1;
                continue;
            }
            // A saved false means that `console` was false then, or didn't matter.
            let harmless = !app.runs
                && if app.desk == WINDOWS {
                    !runs_commands::on_windows(&app.command, &app.args, Some(false))
                } else {
                    !runs_commands::on_linux(&app.command, &app.args)
                };
            if !harmless {
                runs.push(self.apps.waiting.remove(at).name());
                continue;
            }
            let mut ask = request("launch");
            ask.insert("command".into(), app.command.clone().into());
            ask.insert("args".into(), app.args.clone().into());
            ask.insert("cwd".into(), json!(app.cwd));
            match self.launch(&app.desk, &ask, true) {
                Ok(Launched::Open { .. }) => {
                    self.apps.waiting.remove(at);
                    opened.push(app.name());
                }
                Ok(Launched::Ended(_)) | Err(Trouble::Said(_)) => {
                    self.apps.waiting.remove(at);
                    failed.push(app.name());
                }
                Ok(Launched::NotDone(_)) => at += 1,
                Err(Trouble::Off) => _ = on.insert(app.desk, false),
                // Its window may still come, and starting it twice is worse. The others wait for the next call.
                Err(Trouble::Silent) => {
                    opened.push(self.apps.waiting.remove(at).name());
                    break;
                }
                // One who closes it once more doesn't want it back.
                Err(trouble @ (Trouble::Stopped | Trouble::Shut)) => return Err(trouble),
            }
        }
        self.apps.save();
        self.was_shut = was_shut && !self.apps.waiting.is_empty();
        let back = self.back.take();
        let lists = [("Opened again", opened), ("Not started again, because they run commands", runs), ("Could not be opened again", failed)];
        let lists: Vec<String> =
            lists.into_iter().filter(|(_, names)| !names.is_empty()).map(|(what, names)| format!(" {what}: {}.", names.join("; "))).collect();
        let place = |desk: &str| if desk == WINDOWS { "the Windows desktop".to_owned() } else { format!("a Linux desktop in {desk}") };
        match back {
            Some(desk) if lists.is_empty() && !*on.entry(desk.clone()).or_insert_with_key(|desk| self.is_on(desk)) => self.news.push(format!(
                "This chat was closed and has been opened again. Your tools worked on {} before, which is off now.",
                place(&desk)
            )),
            None if lists.is_empty() => {}
            None if was_shut => self.news.push(format!(
                "The desktop that the user closed is there again.{} The screen looks different than before.",
                lists.concat()
            )),
            _ => self.news.push(format!(
                "This chat was closed and has been opened again, and its desktop with it.{} Your tools work on {}. The screen looks different than before.",
                lists.concat(),
                place(&self.desk)
            )),
        }
        Ok(())
    }

    /// Notes which of the programs have been closed since.
    fn look(&mut self) {
        let desk = self.desk.clone();
        if self.apps.any(&desk)
            && !self.calls.stopped()
            && let Ok(Some(now)) = self.windows(&desk, true)
        {
            self.apps.look(&desk, &now, ticks());
        }
    }

    /// The handles of its windows. Takes no turn and makes no desk; None when that can't be told now.
    fn windows(&mut self, desk: &str, lasting: bool) -> Done<Option<Vec<i64>>> {
        match self.ask_on(desk, request("workplace.windows"), lasting) {
            Ok(answer) => {
                let windows = answer.get("windows").and_then(Value::as_array);
                Ok(windows.map(|all| all.iter().filter_map(|window| window.get("hwnd")?.as_i64()).collect()))
            }
            // There is no such desk yet, or no longer.
            Err(Trouble::Said(_)) if self.links.contains_key(desk) => Ok(Some(Vec::new())),
            Err(trouble @ (Trouble::Stopped | Trouble::Shut)) => Err(trouble),
            Err(_) => Ok(None),
        }
    }

    // The connection.

    fn ask(&mut self, ask: Json) -> Done<Json> {
        let desk = self.desk.clone();
        self.ask_on(&desk, ask, false)
    }

    /// The engine's answer to a request on this agent's desk there.
    fn ask_on(&mut self, desk: &str, mut ask: Json, lasting: bool) -> Done<Json> {
        let op = words(&ask, "op").unwrap_or_default();
        let (chat, folder) = self.chat.clone().unwrap_or_else(|| (None, self.place.folder.clone()));
        ask.insert("layer".into(), self.key.clone().into());
        if op != "release" {
            ask.insert("owner".into(), true.into());
        }
        ask.insert("agent".into(), self.label.clone().into());
        if let Some((pid, started)) = self.owner {
            ask.insert("agentPid".into(), pid.into());
            ask.insert("agentStarted".into(), started.into());
        }
        ask.insert("agentChat".into(), json!(chat));
        ask.insert("agentFolder".into(), folder.into());
        if let Some(limits) = &self.limits {
            let left = limits.steps.saturating_duration_since(Instant::now());
            ask.insert("wait_ms".into(), (left.as_millis() as u64).into());
        }
        let only_reads = matches!(op.as_str(), "screenshot" | "windows" | "workplace.windows" | "clipboard_read" | "settle");
        let mut again = true;
        loop {
            self.connect(desk, lasting)?;
            let link = &self.links[desk];
            let limit = self.limits.as_ref().map_or(LONGEST, |limits| limits.end.saturating_duration_since(Instant::now()));
            let waited = self.calls.wait(limit, lasting, |tell| link.begin(&ask, move |answer| _ = tell.send(Some(answer))));
            let error = match waited {
                Waited::Got(Ok(answer)) if answer.get("closed").and_then(Value::as_bool) == Some(true) => {
                    self.apps.put_off(desk);
                    self.was_shut = true;
                    return Err(Trouble::Shut);
                }
                Waited::Got(Ok(answer)) => return client::good(answer).map_err(|failure| Trouble::Said(failure.0)),
                Waited::Got(Err(error)) => error,
                Waited::Stopped => return Err(Trouble::Stopped),
                Waited::TimeIsOver => return Err(Trouble::Silent),
            };
            self.links.remove(desk);
            self.lost.insert(desk.into(), Instant::now());
            // A click that may have arrived is not done a second time.
            if again && (only_reads || error.kind() == ErrorKind::NotConnected) {
                again = false;
                continue;
            }
            let why = match only_reads {
                true => "The connection to the desktop was lost. Call this once more.",
                false => {
                    "The connection to the desktop was lost before it answered, so this may have been done or not. Look with screenshot before you repeat it."
                }
            };
            return Err(Trouble::Said(why.into()));
        }
    }

    fn connect(&mut self, desk: &str, lasting: bool) -> Done<()> {
        if self.links.contains_key(desk) {
            return Ok(());
        }
        let pipe = self.pipe_of(desk);
        let least = Instant::now() + Duration::from_millis(400);
        let until = self.lost.get(desk).map_or(least, |lost| (*lost + COMES_BACK).max(least));
        let until = self.limits.as_ref().map_or(until, |limits| until.min(limits.end));
        loop {
            let mut why = None;
            match AgentClient::connect(&pipe, Duration::from_millis(200)) {
                Ok(link) => {
                    self.links.insert(desk.into(), link);
                    if self.lost.remove(desk).is_some() {
                        self.restarts += 1;
                        self.apps.closed(desk);
                        let remark =
                            "Note: the desktop has restarted since your last call, and what was open on it is gone. Open what you need with launch.";
                        self.remarks.retain(|other| other != remark);
                        self.remarks.push(remark.into());
                    }
                    return Ok(());
                }
                Err(e) if e.kind() == ErrorKind::TimedOut => {}
                // Such as an engine that ends at this moment.
                Err(e) => {
                    why = Some(format!("There is no connection to the desktop ({e}). Try once more; if that fails too, tell the user."));
                    sidedesk_win::clock::sleep(50);
                }
            }
            if if lasting { self.calls.gone() } else { self.calls.stopped() } {
                return Err(Trouble::Stopped);
            }
            if Instant::now() >= until {
                return Err(why.map_or(Trouble::Off, Trouble::Said));
            }
        }
    }
}

const UNCHANGED: &str = "The screen looks the same as before, though. That can be right, as with a slow page or a field that already had the \
cursor, so look with screenshot. Only if the program ignored it, repeat it with input \"real\".";
const SILENT: &str = "The desktop has been silent for 2 minutes and may hang. If screenshot doesn't work either, tell the user.";
const NOT_SHOWN: &str = "The program runs, but has shown no window yet. If the picture has none either, take a screenshot in a few seconds.";
const STORE_APPS: &str = " Some Store apps, Notepad among them, take half a minute here or don't come at all while the user has them open; then use another program.";

/// What the answer to steps says besides how far they came.
#[derive(Default)]
struct Hints {
    said: Vec<String>,
    /// Numbers of steps after which the screen looked the same.
    unchanged: Vec<usize>,
    /// The last program has shown none yet.
    no_window: bool,
}

impl Hints {
    fn say(&mut self, at: usize, what: &str) {
        self.said.push(format!("Step {}: {what}", at + 1));
    }

    fn after(&self, mut text: String) -> String {
        self.said.iter().for_each(|hint| join(&mut text, hint));
        if !self.unchanged.is_empty() {
            let steps: Vec<String> = self.unchanged.iter().map(usize::to_string).collect();
            let hint = "If the picture shows that the program ignored it, repeat that one with input \"real\".";
            join(&mut text, &format!("Without a visible change: step {}. {hint}", steps.join(", ")));
        }
        text
    }
}

fn request(op: &str) -> Json {
    Json::from_iter([("op".to_owned(), op.into())])
}

/// A text that is there and not empty.
fn words(answer: &Json, name: &str) -> Option<String> {
    answer.get(name)?.as_str().filter(|text| !text.is_empty()).map(Into::into)
}

fn not_done(answer: &Json) -> Option<NotDone> {
    let held = answer.get("held").and_then(Value::as_bool) == Some(true);
    let ignored = answer.get("route").and_then(Value::as_str) == Some("ignored");
    let notice = || words(answer, "notice").unwrap_or_else(|| "This was not done. Take a screenshot, then decide how to go on.".into());
    (held || ignored).then(|| NotDone { notice: notice(), held })
}

fn changed_nothing(answer: &Json) -> bool {
    answer.get("changed").and_then(Value::as_bool) == Some(false)
}

fn join(text: &mut String, more: &str) {
    if !text.is_empty() && !more.is_empty() {
        text.push(' ');
    }
    text.push_str(more);
}

/// Which steps were done when it ended at step `at`, counted from 0. `begun`: what became of that one is said elsewhere.
fn so_far(at: usize, all: usize, begun: bool) -> String {
    let list = |from: usize, to: usize| match to + 1 - from.min(to + 1) {
        0 => "none".to_owned(),
        1 => from.to_string(),
        _ => format!("{from}-{to}"),
    };
    format!("Done: {}. Not done: {}.", list(1, at), list(if begun { at + 2 } else { at + 1 }, all))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_clear_which_steps_were_done() {
        assert_eq!(so_far(2, 5, true), "Done: 1-2. Not done: 4-5.");
        assert_eq!(so_far(1, 3, true), "Done: 1. Not done: 3.");
        assert_eq!(so_far(1, 3, false), "Done: 1. Not done: 2-3.");
        assert_eq!(so_far(0, 1, true), "Done: none. Not done: none.");
        assert_eq!(so_far(4, 5, true), "Done: 1-4. Not done: none.");
    }

    #[test]
    fn hints_follow_what_was_done() {
        let mut hints = Hints::default();
        assert_eq!(hints.after("Done.".into()), "Done.");
        hints.say(0, "Look out.");
        hints.unchanged = vec![2, 5];
        assert!(hints.after("Done.".into()).starts_with("Done. Step 1: Look out. Without a visible change: step 2, 5. If "));
    }
}
