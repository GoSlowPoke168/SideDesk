//! The MCP server through its real input and output.

mod common;

use common::{Act, Engine, Home, Json, LinuxEngine, until};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::thread::sleep;
use std::time::{Duration, Instant};

const HELD: &str = "The user is working on this desktop. This was not done.";

fn is(asked: &Json, op: &str) -> bool {
    asked["op"] == op
}

fn held() -> Option<Act> {
    Some(Act::Say(json!({"ok": true, "held": true, "notice": HELD})))
}

fn say(answer: Value) -> Option<Act> {
    Some(Act::Say(answer))
}

#[test]
fn speaks_the_protocol() {
    let home = Home::new();
    let mut server = home.server("test");
    server.write("this is no JSON");
    server.write("[1, 2]");
    server.write(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#);
    server.write("");
    assert_eq!(server.request("ping", json!({}))["result"], json!({}));
    assert_eq!(server.request("resources/list", json!({}))["error"]["code"], -32601);
    assert_eq!(server.request("tools/call", json!({"name": "fly"}))["error"]["code"], -32602);
    let tools = server.request("tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 15);
    server.write(r#"{"jsonrpc":"2.0","id":"a\ud83d","method":"initialize","params":{}}"#);
    let answer = server.answer();
    let result = &answer["result"];
    assert_eq!((&result["protocolVersion"], &result["serverInfo"]["name"]), (&json!("2025-06-18"), &json!("sidedesk")));
    assert!(result["capabilities"]["tools"].is_object() && result["instructions"].as_str().unwrap().contains("launch"));
    assert_eq!(answer["id"], "a\u{fffd}");
    assert!(server.leave() < Duration::from_secs(5));
}

#[test]
fn every_tool_reaches_the_engine_and_answers() {
    let home = Home::new();
    let engine = Engine::usual(&home.pipe);
    let mut server = home.server("some client");
    for (tool, fields, ops, text, pictures) in [
        (
            "launch",
            json!({"command": "notepad", "args": "a.txt", "cwd": r"C:\x"}),
            "launch settle screenshot",
            "It is open. Screen 1440x900, mouse at 7,8.",
            1,
        ),
        ("screenshot", json!({}), "screenshot", "Screen 1440x900, mouse at 7,8.", 1),
        ("click", json!({"x": 5, "y": 6, "button": "right", "count": 2, "modifiers": "ctrl", "input": "real"}), "click", "Clicked.", 0),
        ("mouse_move", json!({"x": 5, "y": 6}), "mouse_move", "The mouse is there.", 0),
        ("drag", json!({"path": [[1, 2], [3, 4]]}), "drag", "Dragged.", 0),
        ("scroll", json!({"x": 5, "y": 6, "direction": "up", "amount": 2}), "scroll", "Scrolled.", 0),
        ("key", json!({"keys": "ctrl+s"}), "key", "Pressed.", 0),
        ("type", json!({"text": "héllo"}), "type", "Typed.", 0),
        ("clipboard_read", json!({}), "clipboard_read", "copied é", 0),
        ("clipboard_write", json!({"text": "x"}), "clipboard_write", "The clipboard has it.", 0),
        ("ask_user", json!({"message": "Sign in, please"}), "ask_user", "The user is done.", 0),
        ("list_windows", json!({}), "windows", r#"[{"title":"W1","hwnd":1}]"#, 0),
        ("steps", json!({"steps": [{"do": "wait", "ms": 1}]}), "screenshot", "All steps are done. Screen 1440x900, mouse at 7,8.", 1),
        ("switch_desktop", json!({"to": "windows"}), "", "Your tools now work on the Windows desktop.", 0),
        ("desktop_stop", json!({}), "release", "The desktop is closed. If you need one again, launch opens a new one.", 0),
    ] {
        engine.forget();
        let told = server.tool(tool, fields.clone());
        assert_eq!((told.text.as_str(), told.pictures, told.failed, told.more.len()), (text, pictures, false, 0), "{tool}");
        assert_eq!(engine.ops().join(" "), ops, "{tool}");
        for asked in engine.asked() {
            let key = asked["layer"].as_str().unwrap().strip_prefix("agent-").unwrap();
            assert!(key.len() == 8 && key.chars().all(|c| c.is_ascii_hexdigit()));
            assert_eq!(asked.get("owner"), (tool != "desktop_stop").then_some(&json!(true)));
            assert_eq!((&asked["agent"], &asked["agentChat"]), (&json!("some client"), &Value::Null));
            assert_eq!(asked["agentFolder"], home.folder.to_str().unwrap());
        }
        if let Some(first) = engine.asked().first().filter(|_| tool != "steps") {
            for (name, value) in fields.as_object().unwrap() {
                assert_eq!(&first[name], value, "{tool} {name}");
            }
        }
    }
    assert_eq!(engine.connections(), 1);
    drop(server);
    until(|| engine.connections() == 0);
}

#[test]
fn a_wrong_call_is_explained_and_not_sent() {
    let home = Home::new();
    let engine = Engine::usual(&home.pipe);
    let mut server = home.server("test");
    for (tool, fields, why) in [
        ("click", json!({"x": 1440, "y": 1}), "x can be 0 to 1439"),
        ("screenshot", json!({"x": 1}), "screenshot has no fields; call it with {}"),
        ("ask_user", json!({"message": " "}), "message is missing: say what the user should do"),
        ("switch_desktop", json!({"to": "mac"}), "to can only be windows or linux"),
        ("launch", json!({"command": "x", "desktop": "mac"}), "desktop can only be windows or linux"),
        (
            "steps",
            json!({"steps": [{"do": "click", "x": 1, "y": 1}, {"do": "key"}]}),
            "No step was done, because of step 2: keys is missing for key. Correct that and send them all again.",
        ),
    ] {
        let told = server.tool(tool, fields);
        assert_eq!((told.text.as_str(), told.failed), (why, true));
    }
    assert!(engine.ops().is_empty());
}

#[test]
fn what_the_engine_says_reaches_the_model() {
    let home = Home::new();
    let _engine = Engine::start(&home.pipe, |asked| match asked["op"].as_str().unwrap() {
        "click" => say(json!({"ok": true, "route": "in-place", "changed": false})),
        "key" => say(json!({"ok": false, "error": "alt+tab is not for here"})),
        "type" => say(json!({"ok": true, "changed": true, "notice": "The menu was closed."})),
        "launch" if asked["command"] == "whoami" => say(json!({"ok": true, "note": "whoami has ended without showing a window.", "shown": false})),
        "launch" => say(json!({"ok": true, "note": null, "shown": false, "console": null})),
        "clipboard_read" => say(json!({"ok": true, "text": ""})),
        "windows" => say(json!({"ok": true, "windows": [], "notice": "The desktop ended."})),
        _ => None,
    });
    let mut server = home.server("test");
    let told = server.tool("click", json!({"x": 1, "y": 1}));
    assert!(!told.failed && told.text.starts_with("Clicked. The screen looks the same") && told.text.contains("input \"real\""), "{}", told.text);
    let told = server.tool("key", json!({"keys": "alt+tab"}));
    assert_eq!((told.text.as_str(), told.failed), ("alt+tab is not for here", true));
    assert!(server.tool("type", json!({"text": "x"})).text.ends_with("The menu was closed."));
    let told = server.tool("launch", json!({"command": "whoami"}));
    assert_eq!((told.text.as_str(), told.failed, told.pictures), ("whoami has ended without showing a window.", true, 0));
    let told = server.tool("launch", json!({"command": "notepad"}));
    assert!(!told.failed && told.pictures == 1 && told.text.contains("has shown no window yet") && told.text.contains("Store apps"), "{}", told.text);
    assert_eq!(server.tool("clipboard_read", json!({})).text, "The clipboard holds no text.");
    assert_eq!(server.tool("list_windows", json!({})).text, "[] The desktop ended.");
}

#[test]
fn what_is_held_back_is_passed_on_without_looking() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| if is(asked, "click") || is(asked, "launch") { held() } else { None });
    let mut server = home.server("test");
    for (tool, fields) in [("click", json!({"x": 1, "y": 1})), ("launch", json!({"command": "x"}))] {
        let told = server.tool(tool, fields);
        assert_eq!((told.text.as_str(), told.failed, told.pictures), (HELD, false, 0));
    }
    let told = server.tool("steps", json!({"steps": [{"do": "key", "keys": "a"}, {"do": "click", "x": 1, "y": 1}, {"do": "key", "keys": "b"}]}));
    assert_eq!(told.text, format!("Stopped at step 2 (click): {HELD} Done: 1. Not done: 3."));
    assert_eq!((told.failed, told.pictures), (false, 0));
    // Looking would count as having seen what the user did.
    assert_eq!(engine.ops(), ["click", "launch", "key", "settle", "click"]);
}

#[test]
fn what_the_engine_ignored_is_not_said_to_be_done() {
    const NOTICE: &str = "The menu was closed, so this was not done.";
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| {
        let ignored = is(asked, "click") || is(asked, "launch");
        ignored.then(|| Act::Say(json!({"ok": true, "route": "ignored", "notice": NOTICE})))
    });
    let mut server = home.server("codex-mcp-client");
    assert_eq!(server.tool_in("c1", "click", json!({"x": 1, "y": 1})).text, NOTICE);
    assert_eq!(server.tool_in("c1", "launch", json!({"command": "notepad"})).text, NOTICE);
    assert!(home.chat_apps("codex-c1").is_empty());
    let told = server.tool_in("c1", "steps", json!({"steps": [{"do": "click", "x": 1, "y": 1}, {"do": "key", "keys": "a"}]}));
    assert!(told.text.starts_with(&format!("Stopped at step 1 (click): {NOTICE} Done: none. Not done: 2.")), "{}", told.text);
    // The user did nothing here, so the picture does no harm.
    assert_eq!((told.pictures, told.failed, engine.ops().join(" ")), (1, false, "click launch click screenshot".into()));
}

#[test]
fn steps_go_one_after_another_with_one_picture() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| match asked["op"].as_str().unwrap() {
        "scroll" => say(json!({"ok": true, "changed": false})),
        "type" => say(json!({"ok": true, "notice": "Look out."})),
        _ => None,
    });
    let mut server = home.server("test");
    let steps = json!([
        {"do": "launch", "command": "app"}, {"do": "click", "x": 1, "y": 2}, {"do": "mouse_move", "x": 1, "y": 2},
        {"do": "drag", "path": [[1, 2], [3, 4]]}, {"do": "scroll", "x": 1, "y": 2}, {"do": "key", "keys": "enter"},
        {"do": "type", "text": "t"}, {"do": "clipboard_write", "text": "c"}, {"do": "wait", "ms": 300}
    ]);
    let start = Instant::now();
    let told = server.tool("steps", json!({"steps": steps}));
    assert!(start.elapsed() >= Duration::from_millis(300));
    assert!(told.text.starts_with("All steps are done. Step 7: Look out. Without a visible change: step 5. If "), "{}", told.text);
    assert_eq!((told.pictures, told.failed), (1, false));
    let ops: Vec<String> = engine.ops().into_iter().filter(|op| op != "settle").collect();
    assert_eq!(ops, ["launch", "click", "mouse_move", "drag", "scroll", "key", "type", "clipboard_write", "screenshot"]);
    let rests: Vec<Json> = engine.asked().into_iter().filter(|asked| is(asked, "settle")).collect();
    assert_eq!(rests.len(), 7, "none after typing");
    assert!(rests.iter().all(|rest| rest["most_ms"] == 600));
}

#[test]
fn steps_stop_at_the_first_that_fails() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| match asked["op"].as_str().unwrap() {
        "type" => say(json!({"ok": false, "error": "no window has the keyboard"})),
        "launch" => say(json!({"ok": true, "note": "x has ended without showing a window.", "shown": false})),
        _ => None,
    });
    let mut server = home.server("test");
    let told = server.tool("steps", json!({"steps": [{"do": "key", "keys": "a"}, {"do": "type", "text": "t"}, {"do": "key", "keys": "b"}]}));
    assert!(told.text.starts_with("Step 2 (type) failed: no window has the keyboard. Done: 1. Not done: 3."), "{}", told.text);
    assert_eq!((told.failed, told.pictures, engine.ops().join(" ")), (true, 1, "key settle type screenshot".into()));
    let told = server.tool("steps", json!({"steps": [{"do": "launch", "command": "x"}, {"do": "key", "keys": "b"}]}));
    assert!(told.text.starts_with("Step 1 (launch) failed: x has ended without showing a window. Done: none. Not done: 2."), "{}", told.text);
}

#[test]
fn what_was_done_counts_also_without_a_picture() {
    let home = Home::new();
    let _engine = Engine::start(&home.pipe, |asked| is(asked, "screenshot").then(|| Act::Say(json!({"ok": false, "error": "The PC is locked."}))));
    let mut server = home.server("test");
    for (tool, fields) in [("steps", json!({"steps": [{"do": "key", "keys": "a"}]})), ("launch", json!({"command": "x"}))] {
        let told = server.tool(tool, fields);
        assert!(!told.failed && told.pictures == 0 && told.text.ends_with("A picture couldn't be taken: The PC is locked."), "{}", told.text);
    }
    assert!(server.tool("screenshot", json!({})).failed);
}

#[test]
fn a_large_picture_comes_as_jpeg() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| {
        is(asked, "screenshot").then(|| Act::Say(json!({"ok": true, "jpeg": "/9j/", "width": 1440, "height": 900, "cursor": [7, 8]})))
    });
    let mut server = home.server("test");
    for (tool, fields) in [("screenshot", json!({})), ("launch", json!({"command": "x"})), ("steps", json!({"steps": [{"do": "key", "keys": "a"}]}))]
    {
        let answer = server.request("tools/call", json!({"name": tool, "arguments": fields}));
        assert_eq!(answer["result"]["content"][0], json!({"type": "image", "data": "/9j/", "mimeType": "image/jpeg"}), "{tool}");
    }
    assert!(engine.asked().iter().filter(|asked| is(asked, "screenshot")).all(|asked| asked["most_bytes"] == 700_000));
}

#[test]
fn a_program_without_a_window_is_told_and_store_apps_only_on_windows() {
    let home = Home::new();
    let hides = |asked: &Json| is(asked, "launch").then(|| Act::Say(json!({"ok": true, "note": null, "shown": false})));
    let _windows = Engine::start(&home.pipe, hides);
    let _linux = LinuxEngine::start(&home, "kali");
    let _kali = Engine::start(&home.linux_pipe("kali"), hides);
    let mut server = home.server("test");
    for desk in ["windows", "linux"] {
        server.tool("switch_desktop", json!({"to": desk}));
        for (tool, fields) in [("launch", json!({"command": "x"})), ("steps", json!({"steps": [{"do": "launch", "command": "x"}]}))] {
            let told = server.tool(tool, fields);
            assert!(!told.failed && told.pictures == 1 && told.text.contains("has shown no window yet"), "{}", told.text);
            assert_eq!(told.text.contains("Store apps"), desk == "windows", "{}", told.text);
        }
    }
}

#[test]
fn nothing_is_typed_while_a_window_is_still_to_come() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| is(asked, "launch").then(|| Act::Say(json!({"ok": true, "note": null, "shown": false}))));
    let mut server = home.server("test");
    let told = server.tool("steps", json!({"steps": [{"do": "launch", "command": "x"}, {"do": "type", "text": "a"}, {"do": "key", "keys": "enter"}]}));
    assert!(told.text.starts_with("Stopped after step 1, because its window is still to come. Done: 1. Not done: 2-3."), "{}", told.text);
    assert!(!told.failed && told.pictures == 1 && told.text.contains("has shown no window yet"), "{}", told.text);
    assert!(!engine.asked().iter().any(|asked| is(asked, "type") || is(asked, "key")));
}

#[test]
fn a_ping_is_answered_while_a_tool_works() {
    let home = Home::new();
    let _engine = Engine::start(&home.pipe, |asked| {
        if is(asked, "click") {
            sleep(Duration::from_secs(2));
        }
        None
    });
    let mut server = home.server("test");
    let click = server.start("click", json!({"x": 1, "y": 1}));
    let start = Instant::now();
    for _ in 0..50 {
        assert_eq!(server.request("ping", json!({}))["result"], json!({}));
    }
    assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
    assert_eq!(server.answer()["id"], click);
}

#[test]
fn steps_wait_for_the_user_no_longer_than_they_have_time() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| if is(asked, "click") { held() } else { None });
    let mut server = home.server("test");
    let told = server.tool("steps", json!({"steps": [{"do": "wait", "ms": 500}, {"do": "key", "keys": "a"}, {"do": "click", "x": 1, "y": 1}]}));
    assert_eq!(told.text, format!("Stopped at step 3 (click): {HELD} Done: 1-2. Not done: none."));
    let waits: Vec<u64> = engine.asked().iter().map(|asked| asked["wait_ms"].as_u64().unwrap()).collect();
    assert!(waits.len() == 3 && waits[0] <= 39_500 && waits[2] > 30_000 && waits.is_sorted_by(|a, b| a >= b), "{waits:?}");
    engine.forget();
    server.tool("click", json!({"x": 1, "y": 1}));
    assert!(engine.asked()[0].get("wait_ms").is_none());
}

/// Takes 50 seconds, since that is what it is about.
#[test]
fn a_step_that_takes_too_long_is_told_in_time() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| {
        if is(asked, "type") {
            sleep(Duration::from_secs(56));
        }
        None
    });
    let mut server = home.server("codex-mcp-client");
    server.tool_in("c1", "launch", json!({"command": "notepad"}));
    let start = Instant::now();
    let steps = json!({"steps": [{"do": "key", "keys": "a"}, {"do": "type", "text": "t"}, {"do": "key", "keys": "b"}]});
    let told = server.tool_in("c1", "steps", steps);
    assert!(start.elapsed() < Duration::from_secs(55), "{:?}", start.elapsed());
    assert!(told.text.starts_with("Step 2 (type) was begun but took too long, so it may still get done. Done: 1. Not done: 3."), "{}", told.text);
    // That it couldn't be asked for its windows doesn't mean that they are gone.
    assert_eq!((told.failed, home.chat_apps("codex-c1")), (true, vec!["notepad".to_owned()]));
    assert_eq!(server.tool_in("c1", "screenshot", json!({})).pictures, 1);
    assert!(!engine.asked().iter().any(|asked| asked.get("keys") == Some(&json!("b"))));
}

/// Takes 40 seconds, since that is what it is about.
#[test]
fn steps_stop_after_40_seconds_with_what_is_done() {
    let home = Home::new();
    let engine = Engine::usual(&home.pipe);
    let mut server = home.server("test");
    let wait = json!({"do": "wait", "ms": 10000});
    let told = server.tool("steps", json!({"steps": [wait, wait, wait, wait, {"do": "key", "keys": "a"}]}));
    assert!(told.text.starts_with("40 seconds are over, so this stopped here. Done: 1-4. Not done: 5."), "{}", told.text);
    assert_eq!((told.failed, told.pictures, engine.ops().join(" ")), (false, 1, "screenshot".into()));
}

#[test]
fn a_cancelled_call_gets_no_answer_and_the_next_one_its_own() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| {
        if is(asked, "click") {
            sleep(Duration::from_millis(1500));
            return say(json!({"ok": false, "error": "too late"}));
        }
        None
    });
    let mut server = home.server("test");
    let first = server.start("click", json!({"x": 1, "y": 1}));
    // Not even begun.
    let second = server.start("type", json!({"text": "never"}));
    until(|| engine.ops() == ["click"]);
    server.cancel(second);
    server.cancel(first);
    // This one doesn't need the engine, and so shows that the wait has ended.
    let start = Instant::now();
    assert!(server.request("tools/list", json!({}))["result"].is_object());
    assert!(start.elapsed() < Duration::from_millis(1000), "{:?}", start.elapsed());
    assert_eq!(server.tool("clipboard_read", json!({})).text, "copied é");
    assert_eq!(engine.ops(), ["click", "clipboard_read"]);
    assert_eq!(engine.connections(), 1);
    // Cancelling what is over does nothing.
    server.cancel(first);
    assert!(server.says_nothing(Duration::from_millis(200)));
}

#[test]
fn cancelled_steps_and_waits_stop() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| {
        is(asked, "ask_user").then(|| {
            sleep(Duration::from_millis(300));
            Act::Say(json!({"ok": true, "note": "Nobody came.", "waiting": true}))
        })
    });
    let mut server = home.server("test");
    let steps = server.start("steps", json!({"steps": [{"do": "key", "keys": "a"}, {"do": "wait", "ms": 10000}, {"do": "key", "keys": "b"}]}));
    until(|| engine.ops().len() == 2);
    sleep(Duration::from_millis(100));
    server.cancel(steps);
    let start = Instant::now();
    let ask = server.start("ask_user", json!({"message": "Sign in"}));
    until(|| engine.ops().iter().filter(|op| *op == "ask_user").count() == 3);
    server.cancel(ask);
    assert!(server.request("tools/list", json!({}))["result"].is_object());
    assert!(start.elapsed() < Duration::from_secs(8));
    assert!(!engine.asked().iter().any(|asked| asked.get("keys") == Some(&json!("b"))));
    assert!(
        engine.asked().iter().filter(|asked| is(asked, "ask_user")).all(|a| a["message"] == "Sign in" && a["wait_seconds"].as_i64().unwrap() <= 5)
    );
}

#[test]
fn ask_user_waits_on_until_there_is_an_answer() {
    let home = Home::new();
    let count = AtomicU32::new(0);
    let _engine = Engine::start(&home.pipe, move |asked| {
        let waiting = is(asked, "ask_user") && count.fetch_add(1, SeqCst) < 2;
        waiting.then(|| Act::Say(json!({"ok": true, "note": "Nobody came.", "waiting": true})))
    });
    assert_eq!(home.server("test").tool("ask_user", json!({"message": "Sign in"})).text, "The user is done.");
}

#[test]
fn a_client_that_goes_away_ends_everything_at_once() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| {
        if is(asked, "click") {
            sleep(Duration::from_secs(3));
        }
        None
    });
    let mut server = home.server("test");
    server.start("click", json!({"x": 1, "y": 1}));
    server.start("type", json!({"text": "never"}));
    until(|| engine.ops() == ["click"]);
    assert!(server.leave() < Duration::from_secs(2));
    until(|| engine.connections() == 0);
    assert_eq!(engine.ops(), ["click"]);
}

#[test]
fn an_engine_that_was_restarted_is_connected_to_again() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| is(asked, "key").then(|| Act::SayAndEnd(json!({"ok": true}))));
    let mut server = home.server("test");
    server.tool("key", json!({"keys": "a"}));
    engine.is_over();
    // The next one ends in the middle of a click.
    let engine = Engine::start(&home.pipe, |asked| is(asked, "click").then_some(Act::End));
    let told = server.tool("type", json!({"text": "x"}));
    assert!(!told.failed && told.text.starts_with("Typed. Note: the desktop has restarted"), "{}", told.text);
    assert_eq!(server.tool("type", json!({"text": "x"})).text, "Typed.");
    let told = server.tool("click", json!({"x": 1, "y": 1}));
    assert!(told.failed && told.text.contains("may have been done or not"), "{}", told.text);
    assert_eq!(engine.ops().iter().filter(|op| *op == "click").count(), 1);
    engine.is_over();
    // In the middle of a picture, which can be asked for again.
    let ended = Engine::start(&home.pipe, |asked| is(asked, "screenshot").then_some(Act::End));
    let pipe = home.pipe.clone();
    let next = std::thread::spawn(move || {
        ended.is_over();
        Engine::usual(&pipe)
    });
    let told = server.tool("screenshot", json!({}));
    assert_eq!(told.pictures, 1, "{}", told.text);
    assert_eq!(next.join().unwrap().ops(), ["screenshot"]);
}

#[test]
fn steps_do_not_go_on_after_a_restart() {
    let home = Home::new();
    let ended = Engine::start(&home.pipe, |asked| is(asked, "settle").then(|| Act::SayAndEnd(json!({"ok": true}))));
    let pipe = home.pipe.clone();
    let next = std::thread::spawn(move || {
        ended.is_over();
        Engine::start(&pipe, |asked| is(asked, "screenshot").then(|| Act::SayAndEnd(json!({"ok": true, "png": common::PNG}))))
    });
    let mut server = home.server("test");
    let steps = |first: Value| json!({"steps": [first, {"do": "type", "text": "x"}, {"do": "key", "keys": "enter"}]});
    let told = server.tool("steps", steps(json!({"do": "click", "x": 1, "y": 1})));
    assert!(told.text.starts_with("Step 2 (type) failed: the desktop had to restart"), "{}", told.text);
    assert!(told.failed && told.pictures == 1 && told.text.contains("Done: 1. Not done: 3."), "{}", told.text);
    let next = next.join().unwrap();
    assert_eq!(next.ops(), ["type", "screenshot"]);
    // A program that is started first needs nothing from before.
    next.is_over();
    let engine = Engine::usual(&home.pipe);
    let told = server.tool("steps", steps(json!({"do": "launch", "command": "app"})));
    assert!(told.text.starts_with("All steps are done.") && engine.ops().contains(&"key".into()), "{}", told.text);
}

#[test]
fn steps_with_a_shortcut_that_reaches_others_are_refused_on_windows_only() {
    let home = Home::new();
    let windows = Engine::usual(&home.pipe);
    let mut server = home.server("test");
    let steps = json!({"steps": [{"do": "click", "x": 1, "y": 1}, {"do": "key", "keys": "ctrl+s win+d"}]});
    let told = server.tool("steps", steps.clone());
    assert!(told.text.starts_with("No step was done, because of step 2: win+d can't be used here: "), "{}", told.text);
    assert!(told.failed && windows.ops().is_empty());
    let _linux = LinuxEngine::start(&home, "kali");
    let kali = Engine::usual(&home.linux_pipe("kali"));
    server.tool("switch_desktop", json!({"to": "linux"}));
    assert!(server.tool("steps", steps).text.starts_with("All steps are done.") && kali.ops().contains(&"key".into()));
}

#[test]
fn a_desktop_that_is_off_is_the_users_to_turn_on() {
    let home = Home::new();
    let mut server = home.server("test");
    let off =
        "The Windows desktop is switched off. You can't change that: ask the user to turn it on in SideDesk (Start menu), and go on once they have.";
    for (tool, fields) in [("screenshot", json!({})), ("launch", json!({"command": "x"})), ("switch_desktop", json!({"to": "windows"}))] {
        let told = server.tool(tool, fields);
        assert_eq!((told.text.as_str(), told.failed), (off, true));
    }
    assert!(server.tool("steps", json!({"steps": [{"do": "key", "keys": "a"}]})).text.contains(off));
    let linux = LinuxEngine::start(&home, "kali");
    let _kali = Engine::usual(&home.linux_pipe("kali"));
    assert_eq!(server.tool("screenshot", json!({})).text, format!("{off} Linux is on: for a Linux program, set desktop to linux in launch."));
    let _engine = Engine::usual(&home.pipe);
    let told = server.tool("screenshot", json!({}));
    assert_eq!((told.text.as_str(), told.pictures), ("Screen 1440x900, mouse at 7,8.", 1));
    drop(linux);
}

#[test]
fn launch_can_choose_the_desktop() {
    let home = Home::new();
    let windows = Engine::usual(&home.pipe);
    let mut server = home.server("test");
    let on = |desktop: Value| json!({"command": "app", "desktop": desktop});
    let told = server.tool("launch", on(json!("linux")));
    assert!(told.failed && told.text.starts_with("Linux is off, ") && windows.ops().is_empty(), "{}", told.text);
    let _kali_engine = LinuxEngine::start(&home, "kali");
    let kali = Engine::usual(&home.linux_pipe("kali"));
    assert_eq!(server.tool("launch", on(json!("linux"))).pictures, 1);
    server.tool("launch", on(Value::Null));
    server.tool("click", json!({"x": 1, "y": 1}));
    assert_eq!((kali.ops().iter().filter(|op| *op == "launch").count(), windows.ops().len()), (2, 0));
    assert!(kali.asked().iter().all(|asked| asked.get("desktop").is_none()));
    server.tool("switch_desktop", json!({"to": "windows"}));
    let steps = json!({"steps": [{"do": "launch", "command": "app", "desktop": "linux"}, {"do": "key", "keys": "win+d"}]});
    assert!(server.tool("steps", steps).text.starts_with("All steps are done."));
    assert_eq!((kali.ops().iter().filter(|op| *op == "launch").count(), windows.ops().len()), (3, 0));
    // With several on, the one that was chosen stays.
    let _ubuntu_engine = LinuxEngine::start(&home, "Ubuntu");
    let _ubuntu = Engine::usual(&home.linux_pipe("ubuntu"));
    assert!(!server.tool("launch", on(json!("linux"))).failed);
    let steps = |desktop: &str| json!({"steps": [{"do": "launch", "command": "app", "desktop": desktop}, {"do": "key", "keys": "win+d"}]});
    assert!(server.tool("steps", steps("windows")).text.starts_with("No step was done, because of step 2: win+d "));
    server.tool("launch", on(json!("windows")));
    assert!(windows.ops().contains(&"launch".into()));
    assert!(server.tool("launch", on(json!("linux"))).text.starts_with("More than one Linux is on: "));
}

#[test]
fn switches_between_desktops() {
    let home = Home::new();
    let windows = Engine::usual(&home.pipe);
    let mut server = home.server("test");
    let mut to = |fields: Value| {
        let told = server.tool("switch_desktop", fields);
        (told.text, told.failed)
    };
    let linux = || json!({"to": "linux"});
    let off = "Linux is off, and only the user can turn it on. Ask them to turn it on in SideDesk, then try again.";
    assert_eq!(to(linux()), (format!("{off} Your tools still work on the Windows desktop."), true));
    let kali_engine = LinuxEngine::start(&home, "kali");
    let kali = Engine::start(&home.linux_pipe("kali"), |asked| is(asked, "key").then(|| Act::SayAndEnd(json!({"ok": true}))));
    let on_kali = "Your tools now work on a Linux desktop in kali. launch takes a Linux command, path or URL.";
    assert_eq!(to(linux()), (on_kali.into(), false));
    let _ubuntu_engine = LinuxEngine::start(&home, "Ubuntu");
    let _ubuntu = Engine::usual(&home.linux_pipe("ubuntu"));
    let several = "More than one Linux is on: Ubuntu, kali. Call switch_desktop again with distro set to one of them.";
    let (text, failed) = to(linux());
    assert!(
        failed && (text == format!("{several} Your tools still work on kali.") || text.starts_with("More than one Linux is on: kali, Ubuntu.")),
        "{text}"
    );
    let (text, _) = to(json!({"to": "linux", "distro": "Debian"}));
    assert!(
        text.starts_with("Debian isn't on, and only the user can turn it on in SideDesk. On now: ")
            && text.ends_with(". Your tools still work on kali."),
        "{text}"
    );
    assert_eq!(to(json!({"to": "linux", "distro": "KALI"})), (on_kali.into(), false));
    server.tool("click", json!({"x": 1, "y": 1}));
    assert_eq!((kali.ops(), windows.ops().len()), (vec!["click".to_owned()], 0));
    // It ends, and is off.
    server.tool("key", json!({"keys": "a"}));
    kali.is_over();
    drop(kali_engine);
    let told = server.tool("screenshot", json!({}));
    assert_eq!((told.text, told.failed), (off.replace("Linux is off", "kali is off"), true));
    assert_eq!(server.tool("switch_desktop", json!({"to": "windows"})).text, "Your tools now work on the Windows desktop.");
    server.tool("click", json!({"x": 1, "y": 1}));
    assert_eq!(windows.ops(), ["click"]);
}

// Chats that are opened again.

const BACK: &str = "This chat was closed and has been opened again, and its desktop with it.";
const HERE: &str = "Your tools work on the Windows desktop. The screen looks different than before.";

#[test]
fn a_chat_that_is_opened_again_gets_its_programs_back() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| match asked.get("command").and_then(Value::as_str) {
        Some("cmd") => say(json!({"ok": true, "note": null, "shown": true, "console": true})),
        Some("whoami") => say(json!({"ok": true, "note": "whoami has ended without showing a window."})),
        _ => None,
    });
    let mut server = home.server("codex-mcp-client");
    server.tool_in("c1", "launch", json!({"command": "notepad", "args": "a.txt", "cwd": r"C:\x"}));
    server.tool_in("c1", "launch", json!({"command": "https://example.com"}));
    server.tool_in("c1", "launch", json!({"command": "cmd", "args": "/c make"}));
    server.tool_in("c1", "launch", json!({"command": "whoami"}));
    assert_eq!(home.chat_apps("codex-c1"), ["notepad", "https://example.com", "cmd"]);
    assert_eq!(engine.asked().last().unwrap()["agentChat"], "c1");
    server.leave();

    engine.forget();
    let mut server = home.server("codex-mcp-client");
    let told = server.tool_in("c1", "click", json!({"x": 1, "y": 1}));
    let same = format!("{BACK} Opened again: notepad a.txt; https://example.com. Not started again, because they run commands: cmd /c make. {HERE}");
    assert_eq!((told.text.as_str(), told.more), ("Clicked.", vec![same]));
    assert_eq!(engine.ops(), ["launch", "launch", "click"]);
    assert_eq!((&engine.asked()[0]["args"], &engine.asked()[0]["cwd"]), (&json!("a.txt"), &json!(r"C:\x")));
    assert!(server.tool_in("c1", "click", json!({"x": 1, "y": 1})).more.is_empty());
    assert_eq!(home.chat_apps("codex-c1"), ["notepad", "https://example.com"]);

    // To another chat and back: nothing was closed, so there is nothing to say.
    engine.forget();
    assert!(server.tool_in("c2", "click", json!({"x": 1, "y": 1})).more.is_empty());
    assert!(home.chat_apps("codex-c2").is_empty());
    assert!(server.tool_in("c1", "click", json!({"x": 1, "y": 1})).more.is_empty() && engine.launched().is_empty());
    server.tool_in("c1", "desktop_stop", json!({}));
    assert_eq!(std::fs::read_to_string(home.chat("codex-c1")).unwrap(), "");
    server.leave();
    let mut server = home.server("codex-mcp-client");
    assert!(server.tool_in("c1", "click", json!({"x": 1, "y": 1})).more.is_empty());
}

#[test]
fn each_chat_of_one_server_has_a_desktop_of_its_own() {
    let home = Home::new();
    let engine = Engine::usual(&home.pipe);
    let mut server = home.server("codex-mcp-client");
    let click = || json!({"x": 1, "y": 1});
    let layers = |engine: &Engine| engine.asked().iter().map(|asked| asked["layer"].clone()).collect::<Vec<_>>();
    // Before the tool has named a chat: that belongs to the first one that it names.
    server.tool("launch", json!({"command": "notepad"}));
    server.tool_in("a", "click", click());
    assert_eq!(home.chat_apps("codex-a"), ["notepad"]);
    let a = layers(&engine)[0].clone();
    assert!(layers(&engine).iter().all(|layer| *layer == a));

    engine.forget();
    assert!(server.tool_in("b", "launch", json!({"command": "calc"})).more.is_empty());
    let b = layers(&engine)[0].clone();
    assert!(a != b && engine.connections() == 2);
    assert_eq!((home.chat_apps("codex-a"), home.chat_apps("codex-b")), (vec!["notepad".to_owned()], vec!["calc".to_owned()]));

    // Each also chooses its system. A call that names no chat goes to the one before it.
    let _linux = LinuxEngine::start(&home, "kali");
    let kali = Engine::usual(&home.linux_pipe("kali"));
    server.tool_in("b", "switch_desktop", json!({"to": "linux"}));
    engine.forget();
    assert!(server.tool_in("a", "click", click()).more.is_empty());
    server.tool("click", click());
    assert!(server.tool_in("b", "click", click()).more.is_empty());
    assert_eq!((layers(&engine), layers(&kali)), (vec![a.clone(), a.clone()], vec![b.clone()]));
    assert!(engine.asked().iter().all(|asked| asked["agentChat"] == "a") && kali.asked()[0]["agentChat"] == "b");

    // One that stops leaves the other alone.
    server.tool_in("b", "switch_desktop", json!({"to": "windows"}));
    engine.forget();
    server.tool_in("b", "desktop_stop", json!({}));
    assert_eq!((layers(&engine), home.chat_apps("codex-a"), home.chat_apps("codex-b")), (vec![b], vec!["notepad".to_owned()], vec![]));

    server.leave();
    until(|| engine.connections() == 0 && kali.connections() == 0);
    let mut server = home.server("codex-mcp-client");
    assert_eq!(server.tool_in("a", "click", click()).more, [format!("{BACK} Opened again: notepad. {HERE}")]);
    assert!(server.tool_in("b", "click", click()).more.is_empty());
}

#[test]
fn news_wait_for_their_own_chat() {
    let home = Home::new();
    let _engine = Engine::usual(&home.pipe);
    home.write_chat("codex-a", "windows", &[("windows", "notepad", false)]);
    home.write_chat("codex-b", "windows", &[("windows", "calc", false)]);
    let mut server = home.server("codex-mcp-client");
    assert_eq!(server.tool_in("a", "screenshot", json!({})).more, [format!("{BACK} Opened again: notepad. {HERE}")]);
    assert_eq!(server.tool_in("b", "screenshot", json!({})).more, [format!("{BACK} Opened again: calc. {HERE}")]);
    assert!(server.tool_in("a", "screenshot", json!({})).more.is_empty());
}

#[test]
fn a_desktop_that_the_user_closed_is_no_closed_chat_while_the_user_is_busy() {
    let home = Home::new();
    let (closed, busy) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (now, hold) = (closed.clone(), busy.clone());
    let _engine = Engine::start(&home.pipe, move |asked| match asked["op"].as_str().unwrap() {
        "launch" if hold.load(SeqCst) => held(),
        _ => now.swap(false, SeqCst).then(|| say(json!({"ok": false, "closed": true, "error": "closed"}))).flatten(),
    });
    let mut server = home.server("codex-mcp-client");
    server.tool("launch", json!({"command": "notepad"}));
    closed.store(true, SeqCst);
    busy.store(true, SeqCst);
    server.tool("screenshot", json!({}));
    assert!(server.tool("screenshot", json!({})).more.is_empty());
    busy.store(false, SeqCst);
    let news = server.tool("screenshot", json!({})).more;
    assert_eq!(news, ["The desktop that the user closed is there again. Opened again: notepad. The screen looks different than before."]);
}

#[test]
fn a_desktop_that_the_user_closed_comes_back_when_it_is_needed() {
    let home = Home::new();
    let closed = Arc::new(AtomicBool::new(false));
    let now = closed.clone();
    let engine = Engine::start(&home.pipe, move |_| {
        now.swap(false, SeqCst).then(|| say(json!({"ok": false, "closed": true, "error": "the user closed this desktop"}))).flatten()
    });
    let mut server = home.server("codex-mcp-client");
    let click = || json!({"x": 1, "y": 1});
    server.tool("launch", json!({"command": "notepad", "args": "a.txt"}));

    // The call that finds out opens nothing, also when more would come after it.
    for (tool, fields) in [("click", click()), ("steps", json!({"steps": [{"do": "click", "x": 1, "y": 1}, {"do": "wait", "ms": 1}]}))] {
        engine.forget();
        closed.store(true, SeqCst);
        let told = server.tool(tool, fields);
        assert!(!told.failed && told.pictures == 0 && told.more.is_empty(), "{}", told.text);
        assert!(told.text.starts_with("The user closed your desktop") && told.text.contains("starts notepad a.txt there by itself"), "{}", told.text);
        assert_eq!(engine.ops(), ["click"]);

        engine.forget();
        let told = server.tool("screenshot", json!({}));
        assert_eq!(
            told.more,
            ["The desktop that the user closed is there again. Opened again: notepad a.txt. The screen looks different than before."]
        );
        assert_eq!((told.pictures, engine.ops()), (1, vec!["launch".to_owned(), "screenshot".to_owned()]));
        assert!(server.tool("click", click()).more.is_empty());
    }

    // Without programs there is nothing to bring back, and one that is given up stays closed.
    closed.store(true, SeqCst);
    server.tool("click", click());
    server.tool("desktop_stop", json!({}));
    engine.forget();
    assert!(server.tool("click", click()).more.is_empty() && engine.launched().is_empty());
    closed.store(true, SeqCst);
    let told = server.tool("click", click()).text;
    assert!(told.ends_with("begin with launch, which opens a new one."), "{told}");
    server.tool("launch", json!({"command": "cmd", "args": "/c make"}));
    closed.store(true, SeqCst);
    let told = server.tool("click", click()).text;
    assert!(told.contains("begin with launch") && told.ends_with("because they run commands: cmd /c make."), "{told}");
    engine.forget();
    let news = server.tool("click", click()).more;
    assert!(news[0].contains("Not started again, because they run commands: cmd /c make.") && engine.launched().is_empty(), "{news:?}");
}

#[test]
fn what_cannot_be_opened_again_is_named_and_a_second_copy_opens_nothing() {
    let home = Home::new();
    let engine = Engine::start(&home.pipe, |asked| match asked.get("command").and_then(Value::as_str) {
        Some("notepad") => say(json!({"ok": false, "error": "notepad can't be found"})),
        _ => None,
    });
    home.write_chat("codex-c1", "windows", &[("windows", "notepad", false), ("windows", "calc", false), ("windows", "setup.exe", false)]);
    let mut server = home.server("codex-mcp-client");
    let told = server.tool_in("c1", "screenshot", json!({}));
    let same =
        format!("{BACK} Opened again: calc. Not started again, because they run commands: setup.exe. Could not be opened again: notepad. {HERE}");
    assert_eq!(told.more, [same]);
    engine.forget();
    let mut copy = home.server("codex-mcp-client");
    assert!(copy.tool_in("c1", "screenshot", json!({})).more.is_empty());
    assert_eq!(engine.ops(), ["screenshot"]);
}

#[test]
fn claudes_chat_comes_back_before_the_first_call_but_after_the_tools_were_listed() {
    let home = Home::new();
    let engine = Engine::usual(&home.pipe);
    home.write_chat("claude-c1", "windows", &[("windows", "notepad", false)]);
    let mut server = home.server_with("claude-code", &[("CLAUDE_CODE_SESSION_ID", "c1"), ("CLAUDE_PROJECT_DIR", r"C:\project")]);
    sleep(Duration::from_millis(700));
    assert!(engine.ops().is_empty());
    server.request("tools/list", json!({}));
    until(|| engine.launched() == ["notepad"]);
    let told = server.tool("screenshot", json!({}));
    assert_eq!(told.more, [format!("{BACK} Opened again: notepad. {HERE}")]);
    assert_eq!((&engine.asked()[0]["agentChat"], &engine.asked()[0]["agentFolder"]), (&json!("c1"), &json!(r"C:\project")));
}

#[test]
fn programs_of_a_desktop_that_is_off_wait_until_it_is_on() {
    let home = Home::new();
    let windows = Engine::usual(&home.pipe);
    home.write_chat("codex-c1", "kali", &[("kali", "xterm", false)]);
    let mut server = home.server("codex-mcp-client");
    let told = server.tool_in("c1", "click", json!({"x": 1, "y": 1}));
    assert_eq!(told.more, ["This chat was closed and has been opened again. Your tools worked on a Linux desktop in kali before, which is off now."]);
    assert_eq!((windows.ops(), home.chat_apps("codex-c1")), (vec!["click".to_owned()], vec!["xterm".to_owned()]));
    let _linux = LinuxEngine::start(&home, "kali");
    let kali = Engine::usual(&home.linux_pipe("kali"));
    let told = server.tool_in("c1", "click", json!({"x": 1, "y": 1}));
    assert_eq!((told.more, kali.launched()), (vec![format!("{BACK} Opened again: xterm. {HERE}")], vec!["xterm".to_owned()]));
    server.leave();
    // Now it is on from the start.
    let mut server = home.server("codex-mcp-client");
    let told = server.tool_in("c1", "click", json!({"x": 1, "y": 1}));
    assert_eq!(
        told.more,
        [format!("{BACK} Opened again: xterm. Your tools work on a Linux desktop in kali. The screen looks different than before.")]
    );
    assert_eq!(kali.ops().last().unwrap(), "click");
}

#[test]
fn a_cancelled_call_leaves_the_news_to_the_next() {
    let home = Home::new();
    let slow = Arc::new(AtomicU32::new(0));
    let starts = slow.clone();
    let engine = Engine::start(&home.pipe, move |asked| {
        if is(asked, "launch") {
            starts.fetch_add(1, SeqCst);
            sleep(Duration::from_millis(400));
        }
        None
    });
    home.write_chat("codex-c1", "windows", &[("windows", "notepad", false), ("windows", "calc", false)]);
    let mut server = home.server("codex-mcp-client");
    let id = server.send("tools/call", json!({"name": "click", "arguments": {"x": 1, "y": 1}, "_meta": {"sessionId": "c1"}}));
    until(|| slow.load(SeqCst) == 1);
    server.cancel(id);
    let told = server.tool_in("c1", "screenshot", json!({}));
    assert_eq!(told.more, [format!("{BACK} Opened again: notepad; calc. {HERE}")]);
    assert_eq!(engine.ops(), ["launch", "launch", "screenshot"]);
}
