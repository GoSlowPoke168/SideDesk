//! The real SideDeskCli.exe as an MCP server, and a stand-in for the engine on a pipe of the test's own.
#![allow(dead_code)]

use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub type Json = Map<String, Value>;

/// A folder in place of the user's own, and a name for the pipes.
pub struct Home {
    pub folder: PathBuf,
    pub pipe: String,
}

impl Home {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let mut random = [0; 8];
        sidedesk_win::crypto::random(&mut random);
        let pipe = format!("sidedesk-test-mcp-{:x}-{}", u64::from_le_bytes(random), NEXT.fetch_add(1, SeqCst));
        let folder = std::env::temp_dir().join(&pipe);
        std::fs::create_dir_all(folder.join(r"SideDesk\chats")).unwrap();
        Self { folder, pipe }
    }

    pub fn linux_pipe(&self, distro: &str) -> String {
        format!("{}-sidedesk-linux-{distro}", self.pipe)
    }

    /// The file of a chat.
    pub fn chat(&self, name: &str) -> PathBuf {
        self.folder.join(r"SideDesk\chats").join(format!("{name}.json"))
    }

    pub fn write_chat(&self, name: &str, desk: &str, apps: &[(&str, &str, bool)]) {
        let apps: Vec<Value> =
            apps.iter().map(|(desk, command, runs)| json!({"Desk": desk, "Command": command, "Args": "", "Cwd": null, "Runs": runs})).collect();
        std::fs::write(self.chat(name), json!({"Desk": desk, "Apps": apps}).to_string()).unwrap();
    }

    pub fn chat_apps(&self, name: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.chat(name)).unwrap_or_default();
        let saved: Value = serde_json::from_str(&text).unwrap_or_default();
        saved["Apps"].as_array().into_iter().flatten().map(|app| app["Command"].as_str().unwrap().to_owned()).collect()
    }

    pub fn server(&self, client: &str) -> Server {
        self.server_with(client, &[])
    }

    pub fn server_with(&self, client: &str, variables: &[(&str, &str)]) -> Server {
        let mut command = Command::new(env!("CARGO_BIN_EXE_SideDeskCli"));
        command.arg("mcp").current_dir(&self.folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        // Nothing of the user's: not their settings, nor the AI tool that runs this test.
        for name in ["CLAUDE_CODE_SESSION_ID", "CLAUDE_PROJECT_DIR"] {
            command.env_remove(name);
        }
        for name in ["LOCALAPPDATA", "APPDATA", "USERPROFILE", "CLAUDE_CONFIG_DIR", "CODEX_HOME"] {
            command.env(name, &self.folder);
        }
        command.env("SIDEDESK_TEST_PIPE", &self.pipe).envs(variables.iter().copied());
        let mut child = command.spawn().unwrap();
        let (tell, answers) = channel();
        let output = BufReader::new(child.stdout.take().unwrap());
        thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if tell.send(serde_json::from_str(&line).unwrap()).is_err() {
                    return;
                }
            }
        });
        let input = child.stdin.take();
        let mut server = Server { child, input, answers, next: 0 };
        let hello = json!({"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": client, "version": "1"}});
        assert_eq!(server.request("initialize", hello)["result"]["protocolVersion"], "2025-03-26");
        server.write(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        server
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        for _ in 0..40 {
            if std::fs::remove_dir_all(&self.folder).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

pub struct Server {
    pub child: Child,
    input: Option<ChildStdin>,
    answers: Receiver<Value>,
    next: i64,
}

/// What a tool answered.
#[derive(Debug)]
pub struct Told {
    pub text: String,
    pub pictures: usize,
    pub failed: bool,
    /// The texts after the first.
    pub more: Vec<String>,
}

const WAIT: Duration = Duration::from_secs(60);

impl Server {
    pub fn write(&mut self, line: &str) {
        writeln!(self.input.as_mut().unwrap(), "{line}").unwrap();
    }

    /// Without waiting for the answer. The id.
    pub fn send(&mut self, method: &str, params: Value) -> i64 {
        self.next += 1;
        let line = json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params}).to_string();
        self.write(&line);
        self.next
    }

    pub fn answer(&self) -> Value {
        self.answers.recv_timeout(WAIT).expect("an answer")
    }

    pub fn says_nothing(&self, time: Duration) -> bool {
        self.answers.recv_timeout(time).is_err()
    }

    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let answer = self.answer();
        assert_eq!((&answer["id"], &answer["jsonrpc"]), (&json!(id), &json!("2.0")), "{answer}");
        answer
    }

    pub fn start(&mut self, tool: &str, fields: Value) -> i64 {
        self.send("tools/call", json!({"name": tool, "arguments": fields}))
    }

    pub fn tool(&mut self, tool: &str, fields: Value) -> Told {
        told(&self.request("tools/call", json!({"name": tool, "arguments": fields})))
    }

    /// As Codex does it: the chat goes along with the call.
    pub fn tool_in(&mut self, chat: &str, tool: &str, fields: Value) -> Told {
        told(&self.request("tools/call", json!({"name": tool, "arguments": fields, "_meta": {"sessionId": chat}})))
    }

    pub fn cancel(&mut self, id: i64) {
        let line = json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id, "reason": "no"}}).to_string();
        self.write(&line);
    }

    /// Ends the input. How long the server took to end.
    pub fn leave(mut self) -> Duration {
        let start = Instant::now();
        drop(self.input.take());
        while self.child.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(20), "it didn't end");
            thread::sleep(Duration::from_millis(5));
        }
        start.elapsed()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        _ = self.child.kill();
        _ = self.child.wait();
    }
}

pub fn told(answer: &Value) -> Told {
    let content = answer["result"]["content"].as_array().unwrap_or_else(|| panic!("{answer}"));
    let mut texts = content.iter().filter(|c| c["type"] == "text").map(|c| c["text"].as_str().unwrap().to_owned());
    Told {
        text: texts.next().unwrap(),
        pictures: content.iter().filter(|c| c["type"] == "image" && c["data"] == PNG && c["mimeType"] == "image/png").count(),
        failed: answer["result"]["isError"] == true,
        more: texts.collect(),
    }
}

/// What the stand-in does with a request.
pub enum Act {
    Say(Value),
    /// The engine ends after its answer, or before it.
    SayAndEnd(Value),
    End,
}

pub const PNG: &str = "iVBORw0KGgo=";

type Handler = dyn Fn(&Json) -> Option<Act> + Send + Sync;

struct Inside {
    asked: Mutex<Vec<Json>>,
    windows: Mutex<Vec<i64>>,
    ended: AtomicBool,
    /// Nobody can connect any more.
    closed: AtomicBool,
    open: AtomicU32,
}

pub struct Engine {
    inside: Arc<Inside>,
}

impl Engine {
    /// `handler` decides first; None leaves it to the usual answers.
    pub fn start(pipe: &str, handler: impl Fn(&Json) -> Option<Act> + Send + Sync + 'static) -> Self {
        let inside = Arc::new(Inside {
            asked: Mutex::default(),
            windows: Mutex::default(),
            ended: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            open: AtomicU32::new(0),
        });
        let (name, me, handler): (_, _, Arc<Handler>) = (pipe.to_owned(), inside.clone(), Arc::new(handler));
        thread::spawn(move || {
            while !me.ended.load(SeqCst) {
                let Ok(stream) = sidedesk_win::pipe::accept(&name) else { continue };
                if me.ended.load(SeqCst) {
                    break;
                }
                let (me, handler, name) = (me.clone(), handler.clone(), name.clone());
                thread::spawn(move || {
                    let mut stream = BufReader::new(stream);
                    let mut line = String::new();
                    let mut counted = false;
                    while stream.read_line(&mut line).is_ok_and(|n| n > 0) {
                        if !std::mem::replace(&mut counted, true) {
                            me.open.fetch_add(1, SeqCst);
                        }
                        let asked: Json = serde_json::from_str(&line).unwrap();
                        line.clear();
                        me.asked.lock().unwrap().push(asked.clone());
                        let (answer, end) = match handler(&asked).unwrap_or_else(|| Act::Say(me.usual(&asked))) {
                            Act::Say(answer) => (Some(answer), false),
                            Act::SayAndEnd(answer) => (Some(answer), true),
                            Act::End => (None, true),
                        };
                        if end {
                            // All of a process goes at once: first nobody can connect any more.
                            me.ended.store(true, SeqCst);
                            until(|| {
                                _ = sidedesk_win::pipe::connect(&name, Duration::ZERO);
                                me.closed.load(SeqCst)
                            });
                        }
                        if let Some(answer) = answer {
                            _ = stream.get_mut().write_all(format!("{answer}\n").as_bytes());
                        }
                        if end {
                            break;
                        }
                    }
                    if counted {
                        me.open.fetch_sub(1, SeqCst);
                    }
                });
            }
            me.closed.store(true, SeqCst);
        });
        Self { inside }
    }

    pub fn usual(pipe: &str) -> Self {
        Self::start(pipe, |_| None)
    }

    /// The names of what was asked, without the looks at the windows that only serve the notes about chats.
    pub fn ops(&self) -> Vec<String> {
        self.asked().iter().map(|asked| asked["op"].as_str().unwrap().to_owned()).collect()
    }

    pub fn asked(&self) -> Vec<Json> {
        self.inside.asked.lock().unwrap().iter().filter(|asked| asked["op"] != "workplace.windows").cloned().collect()
    }

    pub fn launched(&self) -> Vec<String> {
        self.asked().iter().filter(|a| a["op"] == "launch").map(|a| a["command"].as_str().unwrap().to_owned()).collect()
    }

    pub fn forget(&self) {
        self.inside.asked.lock().unwrap().clear();
    }

    /// The connections over which something was asked and that are still open.
    pub fn connections(&self) -> u32 {
        self.inside.open.load(SeqCst)
    }

    pub fn is_over(&self) {
        until(|| self.inside.ended.load(SeqCst) && self.connections() == 0);
    }
}

impl Inside {
    fn usual(&self, asked: &Json) -> Value {
        let mut windows = self.windows.lock().unwrap();
        match asked["op"].as_str().unwrap() {
            "screenshot" => json!({"ok": true, "png": PNG, "width": 1440, "height": 900, "cursor": [7, 8]}),
            "launch" => {
                let next = windows.iter().max().unwrap_or(&0) + 1;
                windows.insert(0, next);
                json!({"ok": true, "pid": 1, "note": null, "shown": true, "console": false, "route": "real"})
            }
            "windows" | "workplace.windows" => {
                let list: Vec<Value> = windows.iter().map(|n| json!({"title": format!("W{n}"), "hwnd": n})).collect();
                json!({"ok": true, "windows": list})
            }
            "release" => {
                windows.clear();
                json!({"ok": true})
            }
            "clipboard_read" => json!({"ok": true, "text": "copied é"}),
            "ask_user" => json!({"ok": true, "note": "The user is done.", "waiting": false}),
            "click" | "key" | "type" | "scroll" | "drag" | "mouse_move" => json!({"ok": true, "route": "in-place", "changed": true}),
            "settle" | "clipboard_write" => json!({"ok": true}),
            other => json!({"ok": false, "error": format!("unknown op {other}")}),
        }
    }
}

/// A Linux that is on, as its engine's state file says. The engine is a harmless process with that name.
pub struct LinuxEngine(Child);

impl LinuxEngine {
    pub fn start(home: &Home, distro: &str) -> Self {
        let program = home.folder.join("SideDeskEngine.exe");
        if !program.exists() {
            std::fs::copy(r"C:\Windows\System32\cmd.exe", &program).unwrap();
        }
        let child = Command::new(&program).args(["/d", "/q", "/k"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        thread::sleep(Duration::from_millis(50));
        let state = json!({"pid": child.id(), "state": "logged-in", "detail": null, "distro": distro});
        std::fs::write(home.folder.join(format!(r"SideDesk\linux-{}.json", distro.to_lowercase())), state.to_string()).unwrap();
        Self(child)
    }
}

impl Drop for LinuxEngine {
    fn drop(&mut self) {
        _ = self.0.kill();
        _ = self.0.wait();
    }
}

pub fn until(test: impl Fn() -> bool) {
    let start = Instant::now();
    while !test() {
        assert!(start.elapsed() < Duration::from_secs(20), "it didn't come");
        thread::sleep(Duration::from_millis(10));
    }
}
