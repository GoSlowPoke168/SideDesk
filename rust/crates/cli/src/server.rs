//! The MCP server: JSON-RPC, one message per line.

use crate::agent::{Place, Reply};
use crate::agents::Agents;
use crate::calls::Calls;
use crate::tools;
use serde_json::{Value, json};
use sidedesk_shared::{Json, whole_characters};
use std::io::{BufRead, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const PROTOCOL: &str = "2025-06-18";
/// How long, and how often, a tool that says which chat is open is asked for one that was closed before.
const LOOK_FOR_CHAT: Duration = Duration::from_secs(30);
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// Until the input ends. The desks close with the connections, when this program ends.
pub fn serve(place: Place, input: impl BufRead + Send + 'static, output: impl Write + Send + 'static) {
    let calls = Arc::new(Calls::default());
    let (tell, told) = channel();
    let output = Arc::new(Mutex::new(output));
    let (reading, pongs) = (calls.clone(), output.clone());
    std::thread::spawn(move || read(input, &reading, &tell, &pongs));
    let mut agents = Agents::new(place, calls.clone());
    let mut look = LookForChat::default();
    while let Some(message) = look.next(&told, &mut agents) {
        if !answer(&message, &mut agents, &calls, &output, &mut look) {
            return;
        }
    }
}

/// Goes on while a tool works, so that it can be cancelled, and so that the client hears that the server lives.
fn read(mut input: impl BufRead, calls: &Calls, tell: &Sender<Json>, output: &Mutex<impl Write>) {
    let mut line = Vec::new();
    loop {
        line.clear();
        if !matches!(input.read_until(b'\n', &mut line), Ok(1..)) {
            break;
        }
        let text = whole_characters(&String::from_utf8_lossy(&line));
        let Ok(message) = serde_json::from_str::<Json>(text.trim_start_matches('\u{feff}')) else { continue };
        if message.get("method").and_then(Value::as_str) == Some("notifications/cancelled") {
            if let Some(id) = message.get("params").and_then(|params| params.get("requestId")) {
                calls.cancel(&id.to_string());
            }
        } else if let Some(id) = id_of(&message) {
            if message["method"] == "ping" {
                if send(output, &json!({ "jsonrpc": "2.0", "id": id, "result": {} })) {
                    continue;
                }
                break;
            }
            calls.arrived(&id.to_string());
            if tell.send(message).is_err() {
                break;
            }
        }
    }
    calls.end();
}

/// One whole line, whichever thread it comes from. False when nobody reads them any more.
fn send(output: &Mutex<impl Write>, message: &Value) -> bool {
    let line = format!("{message}\n");
    let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
    output.write_all(line.as_bytes()).and_then(|()| output.flush()).is_ok()
}

/// Of a request. A notification has none, and an answer has no method.
fn id_of(message: &Json) -> Option<&Value> {
    message.get("method")?.as_str()?;
    message.get("id").filter(|id| id.is_string() || id.is_number())
}

/// Claude Code says in a file which chat is open. What that chat had open is started again before the first call.
#[derive(Default)]
struct LookForChat {
    until: Option<Instant>,
    /// Not before it knows the tools: opening programs takes a while.
    listed: bool,
}

impl LookForChat {
    /// The next request, or None when there will be none.
    fn next(&mut self, told: &Receiver<Json>, agents: &mut Agents) -> Option<Json> {
        while self.listed && self.until.is_some_and(|until| Instant::now() < until) {
            if agents.of(None).come_back() {
                self.until = None;
                break;
            }
            match told.recv_timeout(LOOK_EVERY) {
                Ok(message) => return Some(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
        told.recv().ok()
    }
}

/// False when nobody reads the answers any more.
fn answer(message: &Json, agents: &mut Agents, calls: &Calls, output: &Mutex<impl Write>, look: &mut LookForChat) -> bool {
    let (Some(id), method) = (id_of(message), message["method"].as_str().unwrap_or_default()) else { return true };
    let key = id.to_string();
    let empty = Json::new();
    let params = message.get("params").and_then(Value::as_object).unwrap_or(&empty);
    let mut has_news = None;
    let result = match method {
        "initialize" => {
            let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
            agents.introduce(&text(params.get("clientInfo").and_then(|client| client.get("name"))).unwrap_or_default());
            look.until = agents.of(None).knows_its_chat().then(|| Instant::now() + LOOK_FOR_CHAT);
            Ok(json!({
                "protocolVersion": text(params.get("protocolVersion")).unwrap_or_else(|| PROTOCOL.into()),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "sidedesk", "version": env!("CARGO_PKG_VERSION") },
                "instructions": tools::INSTRUCTIONS,
            }))
        }
        "tools/list" => {
            look.listed = true;
            Ok(json!({ "tools": tools::list() }))
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            if tools::is_tool(name) {
                look.until = None;
                let fields = params.get("arguments").and_then(Value::as_object).unwrap_or(&empty);
                calls.work_on(Some(&key));
                let meta = params.get("_meta").and_then(Value::as_object);
                let agent = agents.of(meta);
                let reply = if calls.stopped() { None } else { Some(agent.call(name, fields, meta)) };
                calls.work_on(None);
                let Some(reply) = reply else { return true };
                let news = agent.news();
                has_news = news.is_some().then_some(agent);
                Ok(content(reply, news))
            } else {
                Err((-32602, format!("Unknown tool: {name}")))
            }
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    if !calls.answer(&key) {
        return true;
    }
    let message = match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, why)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": why } }),
    };
    let sent = send(output, &message);
    if let Some(agent) = has_news.filter(|_| sent) {
        agent.told();
    }
    sent
}

fn content(reply: Reply, news: Option<String>) -> Value {
    let text = |text: String| json!({ "type": "text", "text": text });
    let mut content = Vec::new();
    content.extend(reply.picture.map(|(data, kind)| json!({ "type": "image", "data": data, "mimeType": kind })));
    content.push(text(reply.text));
    content.extend(news.map(text));
    json!({ "content": content, "isError": reply.failed })
}
