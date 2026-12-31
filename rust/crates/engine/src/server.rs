//! The pipe: connections, each with a thread of its own, and lines on them.

use crate::engine::{Caller, Engine};
use sidedesk_win::pipe::{self, PipeStream};
use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread;
use std::time::Duration;

/// A client that comes while one is being let in finds another open door.
const DOORS: usize = 3;
/// A picture is about 3 MB.
const BUFFER: usize = 1 << 16;

/// Never returns.
pub fn serve(name: &str, engine: &Arc<Engine>) {
    thread::scope(|scope| {
        scope.spawn(|| engine.watch());
        for _ in 0..DOORS {
            scope.spawn(|| {
                loop {
                    match pipe::accept(name) {
                        Ok(stream) => welcome(stream, engine.clone()),
                        // Such as a client that left at once.
                        Err(_) => thread::sleep(Duration::from_millis(20)),
                    }
                }
            });
        }
    });
}

fn welcome(stream: PipeStream, engine: Arc<Engine>) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let connection = NEXT.fetch_add(1, Relaxed);
    let talk = move || {
        let _end = End { engine: &engine, connection };
        converse(&stream, &engine, connection);
    };
    // Without a thread the connection just ends, which the client sees.
    _ = thread::Builder::new().name(format!("connection {connection}")).spawn(talk);
}

/// Whatever ends the conversation, the client's desks are closed.
struct End<'a> {
    engine: &'a Engine,
    connection: u64,
}

impl Drop for End<'_> {
    fn drop(&mut self) {
        self.engine.gone(self.connection);
    }
}

fn converse(stream: &PipeStream, engine: &Engine, connection: u64) {
    let mut reader = BufReader::with_capacity(BUFFER, stream);
    let caller = Caller { connection, is_there: &|| stream.is_connected() };
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).is_ok_and(|_| line.last() == Some(&b'\n')) {
        if !line.trim_ascii().is_empty() {
            let mut answer = engine.answer(&line, &caller);
            answer.push(b'\n');
            let mut stream = stream;
            if stream.write_all(&answer).is_err() {
                return;
            }
        }
        line.clear();
        // One long text shouldn't take its room for the rest of the day.
        line.shrink_to(BUFFER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::lock;
    use crate::pretend::Pretend;
    use serde_json::{Value, json};
    use std::time::Instant;

    const WAIT: Duration = Duration::from_secs(5);

    struct Client(BufReader<PipeStream>);

    impl Client {
        fn send(&mut self, line: &str) {
            self.0.get_mut().write_all(format!("{line}\n").as_bytes()).unwrap();
        }

        fn ask(&mut self, request: Value) -> Value {
            self.send(&request.to_string());
            self.hear()
        }

        fn hear(&mut self) -> Value {
            let mut line = String::new();
            self.0.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap()
        }
    }

    fn start() -> (impl Fn() -> Client, Arc<Pretend>) {
        let mut random = [0; 8];
        sidedesk_win::crypto::random(&mut random);
        let name = format!("sidedesk-test-engine-{}", u64::from_le_bytes(random));
        let platform = Arc::new(Pretend::default());
        let engine = Arc::new(Engine::new(platform.clone()));
        let pipe = name.clone();
        thread::spawn(move || serve(&pipe, &engine));
        (move || Client(BufReader::new(pipe::connect(&name, WAIT).unwrap())), platform)
    }

    fn until(mut done: impl FnMut() -> bool) {
        let begin = Instant::now();
        while !done() {
            assert!(begin.elapsed() < WAIT);
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_connection_stays_usable_after_nonsense() {
        let (connect, _) = start();
        let mut client = connect();
        for line in ["{oops", "[1]", r#"{"op":"nonsense"}"#] {
            client.send(line);
            assert_eq!(client.hear()["ok"], false);
        }
        client.send("");
        client.send("{\"op\":\"type\",\"text\":\"\\u00e9 \\ud83d\"}\r");
        assert_eq!(client.hear()["ok"], true);
        assert!(client.ask(json!({ "op": "screenshot" }))["png"].as_str().unwrap().len() > 1000);
    }

    #[test]
    fn a_long_wait_blocks_nobody_else_and_ends_with_its_client() {
        let (connect, platform) = start();
        let mut waiting = connect();
        waiting.send(r#"{"op":"wait"}"#);
        let mut other = connect();
        assert_eq!(other.ask(json!({ "op": "ping" }))["ok"], true);
        drop(waiting);
        until(|| lock(&platform.done).contains(&"asker left".to_owned()));
    }

    #[test]
    fn a_client_that_leaves_takes_its_desk_along() {
        let (connect, _) = start();
        let (mut owner, mut newer, mut watch) = (connect(), connect(), connect());
        let mut layers = || watch.ask(json!({ "op": "ping" }))["layers"].clone();
        owner.ask(json!({ "op": "screenshot", "layer": "a", "owner": true }));
        newer.ask(json!({ "op": "screenshot", "layer": "a", "owner": true }));
        drop(owner);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(layers(), json!(["a"]));
        drop(newer);
        until(|| layers() == json!([]));
    }

    #[test]
    fn many_clients_at_once() {
        let (connect, _) = start();
        thread::scope(|scope| {
            for _ in 0..30 {
                scope.spawn(|| assert_eq!(connect().ask(json!({ "op": "ping" }))["ok"], true));
            }
        });
    }
}
