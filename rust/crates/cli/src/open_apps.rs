//! What one chat has open on its desktops, kept in a file, so that it can be opened again when the chat is.

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub const WINDOWS: &str = "windows";

/// A program can close its splash screen a while before its main window comes.
const SETTLE_MS: i64 = 15_000;
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenApp {
    /// "windows", or the name of a Linux in WSL.
    pub desk: String,
    pub command: String,
    pub args: String,
    pub cwd: Option<String>,
    /// It runs commands, so starting it again would do that work again.
    pub runs: bool,
}

impl OpenApp {
    pub fn name(&self) -> String {
        let text = format!("{} {}", self.command, self.args);
        let text = text.trim();
        if text.chars().count() > 100 { text.chars().take(99).chain(['\u{2026}']).collect() } else { text.into() }
    }

    fn json(&self) -> Value {
        json!({ "Desk": self.desk, "Command": self.command, "Args": self.args, "Cwd": self.cwd, "Runs": self.runs })
    }

    fn read(app: &Value) -> Option<Self> {
        let text = |name: &str| app.get(name)?.as_str().map(str::to_owned);
        let runs = app.get("Runs").and_then(Value::as_bool).unwrap_or(false);
        Some(Self { desk: text("Desk")?, command: text("Command")?, args: text("Args")?, cwd: text("Cwd"), runs })
    }
}

struct Entry {
    app: OpenApp,
    at: i64,
    windows: HashSet<i64>,
}

pub struct OpenApps {
    folder: PathBuf,
    open: Vec<Entry>,
    seen: HashMap<String, Vec<i64>>,
    /// Held open while the chat is, so that a second copy of the chat leaves it alone.
    file: Option<File>,
    chat: Option<String>,
    path: Option<PathBuf>,
    desk: String,
    /// What is in the file, or None when that was written by an earlier run.
    written: Option<String>,
    /// Another server of this chat has the file. It is tried again until then, for when that one is still ending.
    taken_until: Option<i64>,
    /// Left over from before the chat was closed, and not opened again yet.
    pub waiting: Vec<OpenApp>,
}

fn file_of(folder: &Path, tool: &str, chat: &str) -> PathBuf {
    folder.join(format!("{tool}-{chat}.json"))
}

/// Whether the chat has a list that no other server of it holds.
pub fn has(folder: &Path, tool: &str, chat: &str) -> bool {
    let file = file_of(folder, tool, chat);
    // Not while this same program takes it for good.
    let _one = one_at_a_time();
    file.is_file() && take(&file).is_ok()
}

fn one_at_a_time() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Others may read it or delete it.
fn take(file: &Path) -> io::Result<File> {
    const SHARE_READ_AND_DELETE: u32 = 1 | 4;
    OpenOptions::new().read(true).write(true).create(true).truncate(false).share_mode(SHARE_READ_AND_DELETE).open(file)
}

impl OpenApps {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            open: Vec::new(),
            seen: HashMap::new(),
            file: None,
            chat: None,
            path: None,
            desk: WINDOWS.into(),
            written: Some(String::new()),
            taken_until: None,
            waiting: Vec::new(),
        }
    }

    pub fn any(&self, desk: &str) -> bool {
        self.open.iter().any(|e| e.app.desk == desk)
    }

    /// The desktop that this chat worked on when it was closed, or None when this isn't a chat that was opened again.
    /// `at`: the time.
    pub fn use_chat(&mut self, tool: &str, chat: &str, at: i64) -> Option<String> {
        const TRY_MS: i64 = 30_000;
        let same = self.chat.as_deref() == Some(chat);
        if same && self.taken_until.is_none_or(|until| at > until) {
            return None;
        }
        let until = self.taken_until.take().filter(|_| same).unwrap_or(at + TRY_MS);
        let path = file_of(&self.folder, tool, chat);
        (self.file, self.chat, self.written) = (None, Some(chat.into()), Some(String::new()));
        self.path = Some(path.clone());
        self.waiting.clear();
        if !path.is_file() {
            self.save();
            return None;
        }
        self.forget_old();
        let taken = {
            let _one = one_at_a_time();
            take(&path)
        };
        let Ok(file) = taken else {
            // Its list must not be written over by one that doesn't know it.
            (self.path, self.taken_until) = (None, Some(until));
            return None;
        };
        self.written = None;
        let mut text = String::new();
        self.file.insert(file).read_to_string(&mut text).ok()?;
        let saved: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let (desk, apps) = (saved.get("Desk")?.as_str()?, saved.get("Apps")?.as_array()?);
        for app in apps.iter().filter_map(OpenApp::read) {
            // Those that are open came along from the chat before.
            if !self.waiting.contains(&app) && !self.open.iter().any(|e| e.app == app) {
                self.waiting.push(app);
            }
        }
        self.desk = desk.into();
        Some(desk.into())
    }

    fn forget_old(&self) {
        for file in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let old = file.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEPT));
            if old && file.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
                _ = fs::remove_file(file.path());
            }
        }
    }

    /// `before`: the windows from before it was started. `now`: those there are now, the one in front first. `at`: the time.
    pub fn started(&mut self, app: OpenApp, before: &[i64], now: &[i64], at: i64) {
        let mut windows: HashSet<i64> = now.iter().filter(|w| !before.contains(w)).copied().collect();
        if windows.is_empty() {
            // A copy that was running already took the work, in the window that came to the front.
            windows.extend(now.first());
        }
        self.open.retain(|e| e.app != app);
        self.seen.insert(app.desk.clone(), now.into());
        self.open.push(Entry { app, at, windows });
        self.save();
    }

    /// Forgets what has been closed since.
    pub fn look(&mut self, desk: &str, now: &[i64], at: i64) {
        let seen = self.seen.insert(desk.into(), now.into()).unwrap_or_default();
        if let Some(newest) = self.open.iter_mut().rfind(|e| e.app.desk == desk) {
            newest.windows.extend(now.iter().filter(|w| !seen.contains(w)));
        }
        let before = self.open.len();
        self.open.retain(|e| e.app.desk != desk || at - e.at <= SETTLE_MS || now.iter().any(|w| e.windows.contains(w)));
        if self.open.len() < before {
            self.save();
        }
    }

    /// The user closed that desktop, so what was open there waits for the next one.
    pub fn put_off(&mut self, desk: &str) {
        let (there, other) = std::mem::take(&mut self.open).into_iter().partition(|e| e.app.desk == desk);
        self.open = other;
        let there: Vec<Entry> = there;
        self.waiting.extend(there.into_iter().map(|e| e.app));
        self.seen.remove(desk);
        self.save();
    }

    pub fn closed(&mut self, desk: &str) {
        self.open.retain(|e| e.app.desk != desk);
        self.seen.remove(desk);
        self.save();
    }

    pub fn works_on(&mut self, desk: &str) {
        if self.desk != desk {
            self.desk = desk.into();
            self.save();
        }
    }

    pub fn save(&mut self) {
        let Some(path) = &self.path else { return };
        let text = if self.desk == WINDOWS && self.open.is_empty() && self.waiting.is_empty() {
            String::new()
        } else {
            let apps: Vec<Value> = self.waiting.iter().chain(self.open.iter().map(|e| &e.app)).map(OpenApp::json).collect();
            dotnet_json(&json!({ "Desk": self.desk, "Apps": apps }))
        };
        if self.written.as_ref() == Some(&text) {
            return;
        }
        let folder = &self.folder;
        let held = &mut self.file;
        let mut write = || -> io::Result<()> {
            let file = match held {
                Some(file) => file,
                None => {
                    fs::create_dir_all(folder)?;
                    held.insert(take(path)?)
                }
            };
            file.set_len(0)?;
            file.rewind()?;
            file.write_all(text.as_bytes())
        };
        // Nothing the agent asked for depends on it.
        if write().is_ok() {
            self.written = Some(text);
        }
    }
}

/// JSON as .NET writes it by default. Older versions wrote these files that way.
fn dotnet_json(value: &Value) -> String {
    let quoted = |text: &str| {
        let mut out = String::from('"');
        for c in text.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '\u{8}' => out.push_str("\\b"),
                '\t' => out.push_str("\\t"),
                '\n' => out.push_str("\\n"),
                '\u{c}' => out.push_str("\\f"),
                '\r' => out.push_str("\\r"),
                ' '..='~' if !matches!(c, '"' | '<' | '>' | '&' | '\'' | '+' | '`') => out.push(c),
                _ => {
                    for unit in c.encode_utf16(&mut [0; 2]) {
                        out.push_str(&format!("\\u{unit:04X}"));
                    }
                }
            }
        }
        out.push('"');
        out
    };
    let list = |items: Vec<String>| items.join(",");
    match value {
        Value::String(text) => quoted(text),
        Value::Array(items) => format!("[{}]", list(items.iter().map(dotnet_json).collect())),
        Value::Object(members) => {
            format!("{{{}}}", list(members.iter().map(|(k, v)| format!("{}:{}", quoted(k), dotnet_json(v))).collect()))
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("sidedesk-apps-{}-{name}", std::process::id())))
        }

        fn open(&self, chat: &str) -> OpenApps {
            let mut apps = OpenApps::new(self.0.clone());
            assert_eq!(apps.use_chat("claude", chat, 0), None);
            apps
        }

        fn left(&self, chat: &str) -> Vec<String> {
            let mut next = OpenApps::new(self.0.clone());
            next.use_chat("claude", chat, 0);
            next.waiting.iter().map(|a| a.command.clone()).collect()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    fn app(name: &str) -> OpenApp {
        OpenApp { desk: WINDOWS.into(), command: name.into(), args: String::new(), cwd: None, runs: false }
    }

    #[test]
    fn only_what_is_still_open_is_left() {
        let folder = Folder::new("open");
        let mut apps = folder.open("c1");
        assert!(!folder.0.exists(), "nothing to keep yet");
        apps.started(app("a"), &[], &[1], 0);
        apps.started(app("b"), &[1], &[2, 1], 0);
        apps.look(WINDOWS, &[2], 20_000);
        drop(apps);
        assert_eq!(folder.left("c1"), ["b"]);
    }

    #[test]
    fn the_main_window_may_come_after_the_splash_screen() {
        let folder = Folder::new("splash");
        let mut apps = folder.open("c1");
        apps.started(app("a"), &[], &[1], 0);
        apps.look(WINDOWS, &[], 5000);
        apps.look(WINDOWS, &[7], 9000);
        apps.look(WINDOWS, &[7], 60_000);
        drop(apps);
        assert_eq!(folder.left("c1"), ["a"]);
    }

    #[test]
    fn work_taken_by_a_running_copy_lasts_as_long_as_its_window() {
        let folder = Folder::new("copy");
        let mut apps = folder.open("c1");
        apps.started(app("browser"), &[], &[1], 0);
        apps.started(app("page"), &[1], &[1], 0);
        apps.look(WINDOWS, &[1], 20_000);
        drop(apps);
        assert_eq!(folder.left("c1"), ["browser", "page"]);
        // What was not opened again yet is not lost.
        assert_eq!(folder.left("c1"), ["browser", "page"]);
    }

    #[test]
    fn a_second_copy_of_an_open_chat_leaves_it_alone() {
        let folder = Folder::new("second");
        let mut apps = folder.open("c1");
        apps.started(app("a"), &[], &[1], 0);
        let mut copy = folder.open("c1");
        assert!(copy.waiting.is_empty());
        copy.started(app("b"), &[], &[2], 0);
        drop((apps, copy));
        assert_eq!(folder.left("c1"), ["a"]);
        assert!(folder.left("c2").is_empty(), "another chat has its own");
    }

    #[test]
    fn a_chat_whose_old_server_still_ends_gets_its_list_a_moment_later() {
        let folder = Folder::new("ending");
        let mut old = folder.open("c1");
        old.started(app("a"), &[], &[1], 0);
        let (mut next, mut late) = (folder.open("c1"), folder.open("c1"));
        assert!(!has(&folder.0, "claude", "c1"));
        next.started(app("b"), &[], &[2], 0);
        drop(old);
        assert!(has(&folder.0, "claude", "c1") && !has(&folder.0, "claude", "c9"));
        assert_eq!(late.use_chat("claude", "c1", 60_000), None, "a second copy, not one that takes over");
        assert_eq!(next.use_chat("claude", "c1", 5000).as_deref(), Some(WINDOWS));
        assert_eq!(next.waiting, [app("a")]);
        next.save();
        drop((next, late));
        assert_eq!(folder.left("c1"), ["a", "b"]);
    }

    #[test]
    fn going_back_to_a_chat_does_not_open_again_what_is_still_open() {
        let folder = Folder::new("back");
        let mut apps = folder.open("c1");
        apps.started(app("a"), &[], &[1], 0);
        apps.use_chat("claude", "c2", 0);
        assert_eq!(apps.use_chat("claude", "c1", 0).as_deref(), Some(WINDOWS));
        assert!(apps.waiting.is_empty());
    }

    #[test]
    fn a_list_of_which_nothing_came_back_is_emptied() {
        let folder = Folder::new("emptied");
        let mut apps = folder.open("c1");
        apps.started(app("a"), &[], &[1], 0);
        drop(apps);
        let mut next = OpenApps::new(folder.0.clone());
        next.use_chat("claude", "c1", 0);
        next.waiting.clear();
        next.save();
        drop(next);
        assert!(folder.left("c1").is_empty());
    }

    #[test]
    fn the_file_is_the_same_as_the_other_engines() {
        let folder = Folder::new("file");
        let mut apps = folder.open("c1");
        apps.started(OpenApp { args: "é+".into(), cwd: Some(r"C:\x".into()), runs: true, ..app("a") }, &[], &[1], 0);
        let kept = |chat: &str| fs::read_to_string(folder.0.join(format!("claude-{chat}.json"))).unwrap();
        let same = r#"{"Desk":"windows","Apps":[{"Desk":"windows","Command":"a","Args":"\u00E9\u002B","Cwd":"C:\\x","Runs":true}]}"#;
        assert_eq!(kept("c1"), same);
        // An app that is in it twice is opened once.
        let entry = &same[same.find('[').unwrap() + 1..same.len() - 2];
        fs::write(folder.0.join("claude-c4.json"), format!(r#"{{"Desk":"windows","Apps":[{entry},{entry}]}}"#)).unwrap();
        assert_eq!(folder.left("c4"), ["a"]);
        // The chat gets a new id (/clear), and what is open goes along.
        assert_eq!(apps.use_chat("claude", "c2", 0), None);
        assert_eq!(kept("c2"), same);
        apps.closed(WINDOWS);
        assert_eq!(kept("c2"), "");
        let linux = r#"{"Desk":"kali-linux","Apps":[{"Desk":"kali-linux","Command":"xterm","Args":"","Cwd":null,"Runs":false}]}"#;
        fs::write(folder.0.join("claude-c3.json"), linux).unwrap();
        assert_eq!(apps.use_chat("claude", "c3", 0).as_deref(), Some("kali-linux"));
        apps.started(app("b"), &[], &[1], 0);
        apps.closed(WINDOWS);
        assert_eq!(kept("c3"), linux);
    }

    #[test]
    fn a_damaged_file_is_as_none() {
        let folder = Folder::new("damaged");
        fs::create_dir_all(&folder.0).unwrap();
        for text in ["", "{", "null", "[]", r#"{"Desk":"windows"}"#, r#"{"Desk":1,"Apps":[]}"#] {
            fs::write(folder.0.join("claude-c1.json"), text).unwrap();
            let mut apps = folder.open("c1");
            apps.started(app("a"), &[], &[1], 0);
            drop(apps);
            assert_eq!(folder.left("c1"), ["a"], "{text}");
        }
        fs::write(folder.0.join("claude-c1.json"), r#"{"Desk":"windows","Apps":[null,{"Command":"x"}]}"#).unwrap();
        assert!(folder.left("c1").is_empty());
    }

    #[test]
    fn a_long_name_is_cut() {
        assert_eq!(OpenApp { args: "b".repeat(200), ..app("a") }.name(), format!("a {}\u{2026}", "b".repeat(97)));
        assert_eq!(app("a").name(), "a");
    }
}
