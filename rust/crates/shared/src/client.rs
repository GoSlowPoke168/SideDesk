//! Talks to an engine over its pipe.

use crate::{Failure, Json};
use sidedesk_win::pipe::{self, PipeStream};
use std::io::{self, BufRead, BufReader, ErrorKind, Write};
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::Duration;

/// Of the Windows desktop.
pub const PIPE: &str = "sidedesk-agent";

/// Whether an engine listens there. Says nothing to it.
pub fn reachable_at(pipe: &str, timeout: Duration) -> bool {
    knock(pipe, timeout).is_ok()
}

/// The same with the reason. `PermissionDenied`: something listens there, but not to us.
pub fn knock(pipe: &str, timeout: Duration) -> io::Result<()> {
    pipe::connect(pipe, timeout).map(drop)
}

/// What came back, also when it says that the engine refused. `NotConnected` as an error means that the request never arrived.
pub type Answer = io::Result<Json>;

type Then = Box<dyn FnOnce(Answer) + Send>;

/// A connection with a thread of its own: who asked can stop waiting, and the late answer is then thrown away, not taken for
/// that of the next question.
pub struct AgentClient {
    ask: Sender<(Vec<u8>, Then)>,
}

impl AgentClient {
    pub fn connect(pipe: &str, timeout: Duration) -> io::Result<Self> {
        let stream = pipe::connect(pipe, timeout)?;
        let (ask, asked) = channel::<(Vec<u8>, Then)>();
        thread::Builder::new().name("pipe".into()).spawn(move || {
            let mut stream = Some(BufReader::with_capacity(1 << 16, stream));
            for (line, then) in asked {
                let answer = stream.as_mut().map_or_else(|| Err(ErrorKind::NotConnected.into()), |stream| exchange(stream, &line));
                if answer.is_err() {
                    stream = None;
                }
                then(answer);
            }
        })?;
        Ok(Self { ask })
    }

    /// Sends the request once those before it are answered, and doesn't wait. `then` is always called, on the connection's thread.
    pub fn begin(&self, request: &Json, then: impl FnOnce(Answer) + Send + 'static) {
        let mut line = serde_json::to_vec(request).unwrap_or_default();
        line.push(b'\n');
        _ = self.ask.send((line, Box::new(then)));
    }

    /// Gives up waiting after `timeout`; the connection stays usable.
    pub fn call(&self, request: &Json, timeout: Duration) -> Answer {
        let (tell, told) = channel();
        self.begin(request, move |answer| _ = tell.send(answer));
        told.recv_timeout(timeout).unwrap_or_else(|_| Err(ErrorKind::TimedOut.into()))
    }
}

fn exchange(stream: &mut BufReader<PipeStream>, line: &[u8]) -> Answer {
    // The other end takes a request only with its line break, so a part of one was never done.
    stream.get_mut().write_all(line).map_err(|e| io::Error::new(ErrorKind::NotConnected, e))?;
    let mut answer = Vec::new();
    stream.read_until(b'\n', &mut answer)?;
    if answer.last() != Some(&b'\n') {
        return Err(io::Error::new(ErrorKind::BrokenPipe, "the desktop closed the connection"));
    }
    serde_json::from_slice(&answer).map_err(|_| io::Error::new(ErrorKind::InvalidData, "the desktop's answer can't be read"))
}

/// An answer with `ok: false` as the failure that it tells of.
pub fn good(answer: Json) -> Result<Json, Failure> {
    if answer.get("ok").and_then(|ok| ok.as_bool()) == Some(true) {
        return Ok(answer);
    }
    Err(Failure::new(answer.get("error").and_then(|e| e.as_str()).unwrap_or("the desktop didn't say what went wrong")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn unique() -> String {
        let mut random = [0; 8];
        sidedesk_win::crypto::random(&mut random);
        format!("sidedesk-test-client-{}", u64::from_le_bytes(random))
    }

    fn request(op: &str) -> Json {
        json!({ "op": op }).as_object().unwrap().clone()
    }

    /// Answers each request with its own `op`, "slow" after a while and "bye" with the end.
    fn echo(pipe: String) {
        thread::spawn(move || {
            let mut stream = BufReader::new(pipe::accept(&pipe).unwrap());
            let mut line = String::new();
            while stream.read_line(&mut line).unwrap() > 0 {
                let mut asked: Json = serde_json::from_str(&line).unwrap();
                match asked["op"].as_str() {
                    Some("slow") => thread::sleep(Duration::from_millis(300)),
                    Some("bye") => return,
                    _ => {}
                }
                asked.insert("ok".into(), true.into());
                writeln!(stream.get_mut(), "{}", json!(asked)).unwrap();
                line.clear();
            }
        });
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn a_late_answer_is_not_taken_for_the_next() {
        let pipe = unique();
        echo(pipe.clone());
        let client = AgentClient::connect(&pipe, WAIT).unwrap();
        assert_eq!(client.call(&request("one"), WAIT).unwrap()["op"], "one");
        assert_eq!(client.call(&request("slow"), Duration::from_millis(50)).unwrap_err().kind(), ErrorKind::TimedOut);
        assert_eq!(client.call(&request("two"), WAIT).unwrap()["op"], "two");
        assert_eq!(client.call(&request("bye"), WAIT).unwrap_err().kind(), ErrorKind::BrokenPipe);
        assert_eq!(client.call(&request("three"), WAIT).unwrap_err().kind(), ErrorKind::NotConnected);
        assert!(!reachable_at(&pipe, Duration::from_millis(50)));
    }

    #[test]
    fn a_refusal_is_told_in_the_engines_words() {
        let of = |answer: serde_json::Value| good(answer.as_object().unwrap().clone());
        assert!(of(json!({ "ok": true, "x": 1 })).is_ok());
        assert_eq!(of(json!({ "ok": false, "error": "no" })).unwrap_err().0, "no");
        assert!(of(json!({})).is_err());
    }
}
