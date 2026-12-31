//! What each operation of the pipe does, for whichever system has the desks.

use crate::control::{self, Ended, Gate, Hearing};
use crate::deed::Deed;
use crate::desks::{Desk, Desks, is_own};
use crate::fault::{Fault, Result, failed, from_windows, lock};
use crate::fields::{UserInput, at_least, input, is_set, needed_text, number, text, user_input, wants_real};
use crate::history::{By, Event, HELD};
use crate::screen::{Actor, Asker, Done, Input, Launched, Order, Platform, Program, Route, Shot};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use sidedesk_shared::{Json, tiling};
use sidedesk_win::clock::ticks;
use sidedesk_win::picture::Picture;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, Thread};
use std::time::Duration;

/// Who sent a request.
pub struct Caller<'a> {
    pub connection: u64,
    pub is_there: &'a dyn Fn() -> bool,
}

pub struct Engine {
    platform: Arc<dyn Platform>,
    desks: Arc<Desks>,
    held_wait_ms: AtomicI64,
    control_idle_ms: AtomicI64,
    /// The user has one mouse, so what they do with it happens one after the other, on whichever desk.
    users_mouse: Mutex<()>,
    /// The thread of `watch`.
    watcher: OnceLock<Thread>,
}

/// What an action gives: the fields of its answer, and how it went.
type Outcome = (Json, Option<Route>);

/// AI tools give up on a call after 60 s at the earliest. Half of that leaves room for the action itself, such as a slow launch.
const HELD_WAIT_MS: i64 = 30_000;
/// Long enough to fetch a code from the phone. A user who forgot the desk blocks its agent only this long.
const CONTROL_IDLE_MS: i64 = 180_000;
/// Tried in this order until a picture is small enough. Letters stay sharp in the first, and can still be read in the last.
const QUALITIES: [u32; 7] = [92, 85, 75, 60, 45, 30, 15];
/// What an agent hears that goes on in a new desk without having heard that the old one is gone.
const ENDED: &str = "The desktop ended by itself, and what was open on it is gone. This is a new one; open what you need with launch.";
/// The usual one of JPEG: below it, letters get visible shadows; above it, files grow quickly.
const PREVIEW_QUALITY: i64 = 75;

fn object(fields: Value) -> Json {
    match fields {
        Value::Object(fields) => fields,
        _ => Json::new(),
    }
}

impl Engine {
    pub fn new(platform: Arc<dyn Platform>) -> Engine {
        Engine {
            platform,
            desks: Arc::default(),
            held_wait_ms: AtomicI64::new(HELD_WAIT_MS),
            control_idle_ms: AtomicI64::new(CONTROL_IDLE_MS),
            users_mouse: Mutex::default(),
            watcher: OnceLock::new(),
        }
    }

    /// Takes desks back from a user who has gone away without a word. Never returns.
    pub fn watch(&self) {
        _ = self.watcher.set(thread::current());
        loop {
            match catch_unwind(AssertUnwindSafe(|| self.take_back())) {
                Ok(None) => thread::park(),
                Ok(Some(ms)) => thread::park_timeout(Duration::from_millis(ms as u64)),
                Err(_) => thread::sleep(Duration::from_secs(1)),
            }
        }
    }

    /// In how many ms to look again. None while nobody has a desk.
    fn take_back(&self) -> Option<i64> {
        let idle = self.control_idle_ms.load(SeqCst);
        let mut next = None;
        for desk in self.desks.all() {
            let (left, is_back) = {
                let mut control = lock(&desk.control);
                (control.left(ticks(), idle), control.expire(ticks(), idle))
            };
            match left {
                None => {}
                Some(_) if is_back => self.came_back(&desk, Ended::Idle),
                // One of the user's own stays theirs, but nobody holds a button for that long.
                Some(0) => desk.end_drag(),
                Some(left) => next = Some(next.map_or(left, |next: i64| next.min(left))),
            }
        }
        next
    }

    fn look_again(&self) {
        _ = self.watcher.get().map(Thread::unpark);
    }

    fn came_back(&self, desk: &Desk, how: Ended) {
        desk.end_drag();
        lock(&desk.history).note(Event::Returned(how));
        desk.told.notify_all();
    }

    /// The answer to one line, without its end.
    pub fn answer(&self, line: &[u8], caller: &Caller) -> Vec<u8> {
        let request = serde_json::from_str::<Json>(&sidedesk_shared::whole_characters(&String::from_utf8_lossy(line)));
        let is_readable = request.is_ok();
        let request = request.unwrap_or_default();
        let op = request.get("op").and_then(Value::as_str).unwrap_or_default();
        let key = self.key(&request).ok().filter(|_| is_from_agent(&request));
        let goes_on = matches!(op, "launch" | "screenshot" | "windows") && key.is_some_and(|key| self.desks.take_ended(key));
        let result = if is_readable {
            catch_unwind(AssertUnwindSafe(|| self.run(&request, caller)))
                .unwrap_or_else(|_| failed("something went wrong inside SideDesk; try again"))
        } else {
            failed("each line must be one JSON object")
        };
        let mut answer = match result {
            Ok(fields) => fields,
            Err(Fault::Failed(words)) => object(json!({ "ok": false, "error": words })),
            Err(fault @ Fault::Shut) => {
                key.into_iter().for_each(|key| self.desks.told(key));
                object(json!({ "ok": false, "error": fault.to_string(), "closed": true }))
            }
            Err(fault @ Fault::Over) => {
                // Clients ask these by themselves, and nobody hears the answer.
                if op != "settle" && !op.starts_with("workplace.") {
                    key.into_iter().for_each(|key| self.desks.told(key));
                }
                object(json!({ "ok": false, "error": fault.to_string() }))
            }
            Err(Fault::Held(notice)) => object(json!({ "held": true, "notice": notice })),
            Err(Fault::NotDone(notice)) => object(json!({ "route": Route::Ignored.name(), "notice": notice })),
        };
        answer.entry("ok").or_insert(true.into());
        if goes_on {
            let name = if answer.contains_key("error") { "error" } else { "notice" };
            add_words(&mut answer, name, ENDED);
        }
        serde_json::to_vec(&answer).unwrap_or_default()
    }

    /// The connection has ended, and takes its desks along.
    pub fn gone(&self, connection: u64) {
        for desk in self.desks.owned_by(connection) {
            self.desks.close(&desk, desk.is_own());
        }
        self.desks.forget(connection);
    }

    pub fn close_all(&self) {
        std::thread::scope(|scope| {
            for desk in self.desks.all() {
                scope.spawn(move || self.desks.close(&desk, desk.is_own()));
            }
        });
    }

    fn key_of(&self, slot: i32) -> Option<String> {
        self.desks.all().iter().find(|desk| desk.slot == slot).map(|desk| desk.key.clone())
    }

    fn special(&self, op: &str, request: &Json, caller: &Caller) -> Option<Result<Json>> {
        let asker = Asker { is_there: caller.is_there, key_of: &|slot| self.key_of(slot), close_all: &|| self.close_all() };
        self.platform.special(op, request, &asker)
    }

    fn run(&self, request: &Json, caller: &Caller) -> Result<Json> {
        let op = needed_text(request, "op")?;
        match op {
            "ping" => {
                let mut answer = self.platform.ping();
                answer.insert("layers".into(), self.desks.all().iter().map(|desk| desk.key.as_str()).collect());
                Ok(answer)
            }
            "config" => self.config(request, caller),
            "workplace.layers" => Ok(object(json!({ "layers": self.desks.all().iter().map(|desk| describe(desk)).collect::<Value>() }))),
            "workplace.frame" => {
                let quality = number(request, "quality", 1..=100)?.unwrap_or(PREVIEW_QUALITY);
                let desk = self.existing(request)?;
                let whole = i64::from(desk.screen.glance().tile.width);
                let width = number(request, "width", 1..=whole)?.unwrap_or(whole);
                Ok(object(json!({ "jpeg": BASE64_STANDARD.encode(desk.screen.frame(width as i32, quality as u32)?) })))
            }
            "workplace.activity" => {
                let count = at_least(request, "count", 1)?.unwrap_or(i64::MAX);
                Ok(object(json!({ "activity": lock(&self.existing(request)?.history).rows(count as usize) })))
            }
            "workplace.windows" => {
                let rows = self.existing(request)?.screen.windows()?;
                Ok(object(json!({ "windows": rows.iter().map(|row| row.json(true)).collect::<Value>() })))
            }
            "release" => {
                let key = self.key(request)?;
                if let Some(desk) = self.desks.find(key) {
                    self.desks.close(&desk, false);
                }
                self.desks.told(key);
                Ok(Json::new())
            }
            "settle" => {
                let most = number(request, "most_ms", 0..=5000)?.unwrap_or(1500);
                self.desk(request, caller)?.screen.settle(Duration::from_millis(most as u64))?;
                Ok(Json::new())
            }
            "workplace.open" => self.open_for_user(request),
            "workplace.close" => {
                self.desks.shut(&self.existing(request)?);
                Ok(Json::new())
            }
            "workplace.control" => self.control(request),
            "workplace.input" => self.user_acts(request, caller),
            "ask_user" => self.ask_user(request, caller),
            "clipboard_read" => {
                self.read(request, caller, Deed::ReadClipboard, |desk| Ok((object(json!({ "text": desk.screen.clipboard()? })), None)))
            }
            "clipboard_formats" => {
                // Asked first, so that where nobody knows it, it is as unknown as any other.
                let formats = self.desk(request, caller)?.screen.clipboard_formats();
                let formats = formats.ok_or_else(|| Fault::Failed(format!("unknown op {op}")))?;
                self.read(request, caller, Deed::ReadClipboard, |_| Ok((object(json!({ "formats": formats? })), None)))
            }
            "clipboard_write" => {
                let text = text(request, "text")?.ok_or(Fault::Failed("text is missing".into()))?;
                self.act(request, caller, Deed::WriteClipboard(text.chars().count()), |desk, order| {
                    (order.check)()?;
                    desk.screen.set_clipboard(text)?;
                    Ok((Json::new(), None))
                })
            }
            "screenshot" => {
                let most = at_least(request, "most_bytes", 1)?.map_or(usize::MAX, |most| most as usize);
                self.read(request, caller, Deed::Look, |desk| {
                    let begun = {
                        let control = lock(&desk.control);
                        control.holder().is_none().then(|| control.times())
                    };
                    let Shot { picture, cursor, route } = desk.screen.shot()?;
                    let (kind, file) = file_of(&picture, most)?;
                    if let Some(times) = begun {
                        lock(&desk.control).looked(times);
                    }
                    let size = picture.size();
                    let answer =
                        json!({ kind: BASE64_STANDARD.encode(file), "width": size.width, "height": size.height, "cursor": [cursor.x, cursor.y] });
                    Ok((object(answer), route))
                })
            }
            "windows" => self.read(request, caller, Deed::Windows, |desk| {
                let rows = desk.screen.windows()?;
                Ok((object(json!({ "windows": rows.iter().map(|row| row.json(self.platform.is_linux())).collect::<Value>() })), None))
            }),
            "launch" => {
                let program = program(request, needed_text(request, "command")?)?;
                self.act(request, caller, Deed::of_launch(&program.command, self.platform.is_linux()), |desk, order| {
                    let Launched { pid, note, shown, console, route } = desk.screen.launch(&program, order)?;
                    let mut answer = object(json!({ "pid": pid, "note": note }));
                    if let Some(shown) = shown {
                        answer.insert("shown".into(), shown.into());
                        answer.insert("console".into(), console.into());
                    }
                    Ok((answer, route))
                })
            }
            "click" | "mouse_move" | "drag" | "scroll" | "key" | "type" => {
                // Before anything else, so that a mistake makes no desk.
                let input = input(op, request)?;
                self.act(request, caller, Deed::of(&input), |desk, order| {
                    let Done { route, changed, notice } = desk.screen.act(&input, order)?;
                    let mut answer = Json::new();
                    if let Some(changed) = changed {
                        answer.insert("changed".into(), changed.into());
                    }
                    if let Some(notice) = notice {
                        answer.insert("notice".into(), notice.into());
                    }
                    Ok((answer, Some(route)))
                })
            }
            _ => self.special(op, request, caller).unwrap_or_else(|| failed(format_args!("unknown op {op}"))),
        }
    }

    /// Changes something on the agent's desk, unless the user has it.
    fn act(&self, request: &Json, caller: &Caller, deed: Deed, action: impl FnOnce(&Desk, &Order) -> Result<Outcome>) -> Result<Json> {
        let most = self.held_wait_ms.load(SeqCst);
        let patience = at_least(request, "wait_ms", 0)?.map_or(most, |ms| ms.min(most));
        let desk = self.desk(request, caller)?;
        noted(&desk, deed, By::Agent, || {
            let times = self.admit(&desk, caller, patience)?;
            let check = || {
                still_wanted(&desk, caller)?;
                let control = lock(&desk.control);
                if control.holder().is_none() && control.times() == times { Ok(()) } else { Err(Fault::Held(control::STOPPED.into())) }
            };
            let (mut answer, route) = action(&desk, &Order { actor: Actor::Agent, real: wants_real(request), check: &check })?;
            if let Some(news) = lock(&desk.control).news() {
                add_words(&mut answer, "notice", &news);
            }
            Ok((answer, route))
        })
    }

    /// Only looks, which is fine whoever has the desk.
    fn read(&self, request: &Json, caller: &Caller, deed: Deed, action: impl FnOnce(&Desk) -> Result<Outcome>) -> Result<Json> {
        let desk = self.desk(request, caller)?;
        noted(&desk, deed, By::Agent, || action(&desk))
    }

    /// Waits for a while when the user has the desk. The answer is how often they had come by then.
    fn admit(&self, desk: &Desk, caller: &Caller, patience_ms: i64) -> Result<u64> {
        let until = ticks().saturating_add(patience_ms);
        let mut control = lock(&desk.control);
        loop {
            still_wanted(desk, caller)?;
            match control.gate() {
                Gate::Open(times) => {
                    control.go_on();
                    desk.told.notify_all();
                    return Ok(times);
                }
                Gate::Changed(words) => return Err(Fault::Held(words)),
                Gate::Taken if ticks() >= until => return Err(Fault::Held(control::TAKEN.into())),
                Gate::Taken => control = desk.wait(control, until - ticks()),
            }
        }
    }

    fn ask_user(&self, request: &Json, caller: &Caller) -> Result<Json> {
        let message: String = needed_text(request, "message")?.trim().chars().take(400).collect();
        if message.is_empty() {
            return failed("message is missing");
        }
        let until = ticks() + number(request, "wait_seconds", 1..=50)?.unwrap_or(50) * 1000;
        let desk = self.desk(request, caller)?;
        let token = lock(&desk.history).begin(Deed::Ask, By::Agent, ticks());
        let (id, is_new) = lock(&desk.control).ask(&message, ticks());
        if is_new {
            lock(&desk.history).note(Event::Asked(message.clone()));
            // One that waits for an earlier answer.
            desk.told.notify_all();
        }
        let result = self.hear(&desk, id, until, caller);
        let mut history = lock(&desk.history);
        match &result {
            // Clients wait in many short parts, which are one action.
            Ok(None) if !is_new => history.give_up(token),
            _ => history.end(token, None, result.is_ok(), ticks()),
        }
        let is_waiting = result.as_ref().is_ok_and(Option::is_none);
        Ok(object(json!({ "note": result?.unwrap_or_else(|| control::NO_ANSWER.into()), "waiting": is_waiting })))
    }

    /// None when there is no answer in time.
    fn hear(&self, desk: &Desk, id: u64, until: i64, caller: &Caller) -> Result<Option<String>> {
        let mut control = lock(&desk.control);
        loop {
            still_wanted(desk, caller)?;
            match control.hear(id) {
                Hearing::Answer(words) | Hearing::Earlier(words) => return Ok(Some(words)),
                Hearing::Closed => return Ok(Some(control::CLOSED.into())),
                Hearing::Wait if ticks() >= until => return Ok(None),
                Hearing::Wait => control = desk.wait(control, until - ticks()),
            }
        }
    }

    // ---- the user ----

    /// The user takes the desk or gives it back.
    fn control(&self, request: &Json) -> Result<Json> {
        let desk = self.existing(request)?;
        let viewer = needed_text(request, "viewer")?;
        let how = match needed_text(request, "action")? {
            "take" => {
                let taken = lock(&desk.control).take(viewer, ticks());
                if taken == Ok(true) {
                    self.free_for_user(&desk);
                    lock(&desk.history).note(Event::Taken);
                }
                let holder = taken.as_ref().err().map_or(viewer, String::as_str);
                return Ok(object(json!({ "taken": taken.is_ok(), "holder": holder })));
            }
            "dismiss" => {
                lock(&desk.control).dismiss();
                desk.told.notify_all();
                return Ok(Json::new());
            }
            "release" => Ended::User,
            "away" => Ended::Away,
            action => return failed(format_args!("unknown action {action}")),
        };
        let note = text(request, "note")?;
        let (is_theirs, is_back) = {
            let mut control = lock(&desk.control);
            (control.holder() == Some(viewer), control.give_back(viewer, how, note, ticks()))
        };
        if is_back {
            self.came_back(&desk, how);
        } else if is_theirs {
            desk.end_drag();
        }
        Ok(object(json!({ "released": is_back })))
    }

    fn free_for_user(&self, desk: &Desk) {
        // One of the user's own can come from another viewer, with a button down.
        desk.end_drag();
        self.look_again();
    }

    /// Opens a desk or starts something for the user, who then has it.
    fn open_for_user(&self, request: &Json) -> Result<Json> {
        let viewer = needed_text(request, "viewer")?;
        let program = match text(request, "command")?.map(str::trim).filter(|command| !command.is_empty()) {
            Some(command) => Some(program(request, command)?),
            None => None,
        };
        let (desk, is_made) = match text(request, "layer")?.filter(|key| !key.is_empty()) {
            Some(_) => (self.existing(request)?, false),
            None => self.desks.own(is_set(request, "new"), is_set(request, "full"), &*self.platform)?,
        };
        let (taken, times) = {
            let mut control = lock(&desk.control);
            (control.take(viewer, ticks()), control.times())
        };
        let Ok(is_new) = taken else { return failed("This desktop is controlled from another window.") };
        if is_new {
            self.free_for_user(&desk);
        }
        let Some(program) = program else {
            if is_new {
                lock(&desk.history).note(Event::Taken);
            }
            return Ok(object(json!({ "layer": desk.key, "note": null })));
        };
        let mut undo = Undo { engine: self, desk: &desk, is_made, times: is_new.then_some(times) };
        let check = || desk.check();
        let mut note = None;
        noted(&desk, Deed::of_launch(&program.command, self.platform.is_linux()), By::User, || {
            let launched = desk.screen.launch(&program, &Order { actor: Actor::User, real: false, check: &check })?;
            note = launched.note;
            Ok((Json::new(), launched.route))
        })?;
        if is_made && note.is_some() {
            return Ok(object(json!({ "layer": null, "note": note })));
        }
        (undo.is_made, undo.times) = (false, None);
        let is_theirs = {
            let mut control = lock(&desk.control);
            control.has_started(viewer, ticks());
            control.holder() == Some(viewer)
        };
        if is_new && is_theirs {
            lock(&desk.history).note(Event::Taken);
        }
        Ok(object(json!({ "layer": desk.key, "note": note })))
    }

    fn user_acts(&self, request: &Json, caller: &Caller) -> Result<Json> {
        let desk = &*self.existing(request)?;
        let viewer = needed_text(request, "viewer")?;
        let tile = desk.screen.glance().tile;
        let input = user_input(request, sidedesk_win::Size { width: tile.width, height: tile.height })?;
        let is_change = !matches!(input, UserInput::Move { .. } | UserInput::Up { .. });
        lock(&desk.control).work(viewer, ticks(), is_change).or_else(failed)?;
        let check = || {
            still_wanted(desk, caller)?;
            if lock(&desk.control).holder() == Some(viewer) { Ok(()) } else { failed("this desktop is no longer yours") }
        };
        let order = Order { actor: Actor::User, real: false, check: &check };
        let ignored = || Ok(object(json!({ "route": Route::Ignored.name() })));
        match input {
            UserInput::Move { at } => {
                let route = match &mut *lock(&desk.drag) {
                    Some((_, drag)) => drag.move_to(at).map(|()| Route::Real),
                    None => desk.screen.hover(at),
                }?;
                return Ok(object(json!({ "route": route.name(), "shape": desk.screen.glance().shape.unwrap_or("Arrow") })));
            }
            UserInput::Up { at } => {
                let mut drag = lock(&desk.drag);
                let Some((button, drag)) = drag.take() else { return ignored() };
                return noted(desk, Deed::LetGo(button), By::User, || {
                    drag.release(at)?;
                    Ok((Json::new(), Some(Route::Real)))
                });
            }
            UserInput::Front(window) => {
                return noted(desk, Deed::Front, By::User, || Ok((Json::new(), Some(desk.screen.bring_forward(window)?))));
            }
            _ => {}
        }
        let _one_at_a_time = lock(&self.users_mouse);
        self.desks.all().iter().filter(|other| !std::ptr::eq(&***other, desk)).for_each(|other| other.end_drag());
        match input {
            UserInput::Down { at, button, modifiers } => {
                desk.end_drag();
                noted(desk, Deed::Hold(button), By::User, || {
                    *lock(&desk.drag) = Some((button, desk.screen.press(at, button, &modifiers, &order)?));
                    // Whoever ended the drags of this desk just before found none.
                    check().inspect_err(|_| desk.end_drag())?;
                    self.look_again();
                    Ok((Json::new(), Some(Route::Real)))
                })
            }
            UserInput::Act(input) => {
                if matches!(input, Input::Click { .. }) {
                    desk.end_drag();
                }
                noted(desk, Deed::of(&input), By::User, || {
                    let mut drag = lock(&desk.drag);
                    let Done { route, notice, .. } = match &mut *drag {
                        Some((_, drag)) => drag.act(&input, &order)?,
                        None => {
                            drop(drag);
                            desk.screen.act(&input, &order)?
                        }
                    };
                    let notice = notice.map(|notice| object(json!({ "notice": notice })));
                    Ok((notice.unwrap_or_default(), Some(route)))
                })
            }
            _ => ignored(),
        }
    }

    fn key<'a>(&self, request: &'a Json) -> Result<&'a str> {
        let key = text(request, "layer")?.filter(|key| !key.is_empty()).unwrap_or("main");
        if is_own(key) { failed("that desktop is the user's own; no agent works there") } else { Ok(key) }
    }

    /// The agent's desk, which is made when it isn't there yet.
    fn desk(&self, request: &Json, caller: &Caller) -> Result<Arc<Desk>> {
        let key = self.key(request)?;
        self.not_shut(request, key)?;
        let desk = self.desks.find_or_open(key, &*self.platform)?;
        if is_from_agent(request) {
            desk.claim(caller.connection);
        }
        lock(&desk.agent).note(request);
        Ok(desk)
    }

    fn not_shut(&self, request: &Json, key: &str) -> Result<()> {
        match is_from_agent(request) {
            true if self.desks.is_shut(key) => Err(Fault::Shut),
            true if self.desks.has_ended(key) => Err(Fault::Over),
            _ => Ok(()),
        }
    }

    fn existing(&self, request: &Json) -> Result<Arc<Desk>> {
        let key = needed_text(request, "layer")?;
        self.not_shut(request, key)?;
        self.desks.find(key).ok_or_else(|| Fault::Failed(format!("there is no desktop {key}")))
    }

    fn config(&self, request: &Json, caller: &Caller) -> Result<Json> {
        let (held, idle) = (at_least(request, "heldWaitMs", 0)?, at_least(request, "controlIdleMs", 0)?);
        if let Some(result) = self.special("config", request, caller) {
            result?;
        }
        _ = held.map(|ms| self.held_wait_ms.store(ms, SeqCst));
        _ = idle.map(|ms| self.control_idle_ms.store(ms, SeqCst));
        self.look_again();
        Ok(object(json!({ "heldWaitMs": self.held_wait_ms.load(SeqCst), "controlIdleMs": self.control_idle_ms.load(SeqCst) })))
    }
}

/// Puts everything back as it was, unless told that there is nothing to put back.
struct Undo<'a> {
    engine: &'a Engine,
    desk: &'a Arc<Desk>,
    is_made: bool,
    /// The time that the user came for this.
    times: Option<u64>,
}

impl Drop for Undo<'_> {
    fn drop(&mut self) {
        if self.is_made {
            self.engine.desks.close(self.desk, false);
        } else if let Some(times) = self.times {
            lock(&self.desk.control).undo_take(times);
            self.desk.told.notify_all();
        }
    }
}

fn add_words(answer: &mut Json, name: &str, more: &str) {
    let words = answer.get(name).and_then(Value::as_str).map_or(more.to_owned(), |words| format!("{words} {more}"));
    answer.insert(name.into(), words.into());
}

/// The picture as a file of at most so many bytes, if there is one, and the name of its kind.
fn file_of(picture: &Picture, most: usize) -> Result<(&'static str, Vec<u8>)> {
    let png = picture.png().map_err(from_windows)?;
    if png.len() <= most {
        return Ok(("png", png));
    }
    Ok(("jpeg", small_enough(most, |quality| picture.jpeg(quality).map_err(from_windows))?))
}

/// The best that isn't larger than that, or else the smallest.
fn small_enough(most: usize, encode: impl Fn(u32) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    let mut smallest: Option<Vec<u8>> = None;
    for quality in QUALITIES {
        let file = encode(quality)?;
        if file.len() <= most {
            return Ok(file);
        }
        if smallest.as_ref().is_none_or(|smallest| file.len() < smallest.len()) {
            smallest = Some(file);
        }
    }
    Ok(smallest.unwrap_or_default())
}

fn program(request: &Json, command: &str) -> Result<Program> {
    Ok(Program {
        command: command.trim().to_owned(),
        arguments: text(request, "args")?.unwrap_or_default().trim().to_owned(),
        folder: text(request, "cwd")?.map(PathBuf::from),
    })
}

/// Nothing goes on for a client that has left, or on a desk that is being closed.
/// The app asks about desks too, but never says that one is its.
fn is_from_agent(request: &Json) -> bool {
    request.get("owner").and_then(Value::as_bool) == Some(true)
}

fn still_wanted(desk: &Desk, caller: &Caller) -> Result<()> {
    if (caller.is_there)() { desk.check() } else { failed("the client has gone") }
}

/// Does something and notes it in the desk's history, whatever becomes of it.
fn noted(desk: &Desk, deed: Deed, by: By, action: impl FnOnce() -> Result<Outcome>) -> Result<Json> {
    let token = lock(&desk.history).begin(deed, by, ticks());
    let result = catch_unwind(AssertUnwindSafe(action));
    let route = match &result {
        Ok(Ok((_, route))) => route.map(Route::name),
        Ok(Err(Fault::NotDone(_))) => Some(Route::Ignored.name()),
        Ok(Err(Fault::Held(_))) => Some(HELD),
        _ => None,
    };
    let ok = !matches!(result, Err(_) | Ok(Err(Fault::Failed(_))));
    lock(&desk.history).end(token, route, ok, ticks());
    let (mut answer, _) = result.unwrap_or_else(|panic| resume_unwind(panic))?;
    if let Some(route) = route {
        answer.insert("route".into(), route.into());
    }
    Ok(answer)
}

/// A desk as the app's list shows it.
fn describe(desk: &Desk) -> Value {
    let now = ticks();
    let glance = desk.screen.glance();
    let agent = lock(&desk.agent).clone();
    let (viewer, help, ended) = {
        let control = lock(&desk.control);
        let help = control.request().map(|(message, since)| (message.to_owned(), now - since));
        (control.holder().map(str::to_owned), help, control.ended())
    };
    let history = lock(&desk.history);
    let state = match () {
        () if viewer.is_some() => "user",
        () if help.is_some() => "needs",
        () if history.is_working(now) => "working",
        () => "idle",
    };
    let (last, last_ago) = history.last(now).unzip();
    let tile = glance.tile;
    json!({
        "key": desk.key,
        "slot": desk.slot,
        "tile": [tile.x, tile.y, tile.width, tile.height],
        "cursor": glance.cursor.map(|at| [at.x, at.y]),
        "shape": glance.shape.filter(|_| viewer.is_some()),
        "copies": desk.screen.copies(),
        "label": agent.label,
        "own": desk.is_own(),
        "window": glance.window,
        "agentPid": agent.pid,
        "agentStarted": agent.started,
        "agentChat": agent.chat,
        "agentFolder": agent.folder,
        "ops": history.count(),
        "state": state,
        "doing": history.doing(),
        "last": last,
        "lastAgoMs": last_ago,
        "hasKeyboard": glance.has_keyboard,
        "controller": if viewer.is_some() { "user" } else { "agent" },
        "controlBy": viewer,
        "help": help.as_ref().map(|(message, _)| message),
        "helpAgoMs": help.as_ref().map(|(_, ago)| ago),
        "endedReason": ended.map(|(how, _)| how.name()),
        "endedAgoMs": ended.map(|(_, at)| now - at),
    })
}

/// The size of the pictures that agents get.
pub const PICTURE: sidedesk_win::Size = sidedesk_win::Size { width: tiling::WIDTH, height: tiling::HEIGHT };

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pretend::Pretend;
    use crate::screen::no_window;

    struct Test {
        engine: Arc<Engine>,
        platform: Arc<Pretend>,
    }

    impl Test {
        fn new() -> Test {
            let platform = Arc::new(Pretend::default());
            Test { engine: Arc::new(Engine::new(platform.clone())), platform }
        }

        fn ask(&self, request: Value) -> Value {
            self.line(&request.to_string())
        }

        /// The user in the app, on this desk.
        fn user(&self, layer: &str, op: &str, more: Value) -> Value {
            let mut request = json!({ "op": format!("workplace.{op}"), "layer": layer, "viewer": "app" });
            more.as_object().unwrap().iter().for_each(|(name, value)| request[name] = value.clone());
            self.ask(request)
        }

        fn take(&self, layer: &str) {
            assert_eq!(self.user(layer, "control", json!({ "action": "take" })), json!({ "ok": true, "taken": true, "holder": "app" }));
        }

        fn give(&self, layer: &str, note: &str) {
            assert_eq!(self.user(layer, "control", json!({ "action": "release", "note": note }))["released"], true);
        }

        fn layer(&self, key: &str) -> Value {
            let layers = self.ask(json!({ "op": "workplace.layers" }))["layers"].take();
            layers.as_array().unwrap().iter().find(|layer| layer["key"] == key).cloned().unwrap_or_default()
        }

        fn rows(&self, layer: &str) -> Vec<Value> {
            self.ask(json!({ "op": "workplace.activity", "layer": layer, "count": 100 }))["activity"].as_array().unwrap().clone()
        }

        fn done(&self) -> Vec<String> {
            std::mem::take(&mut lock(&self.platform.done))
        }

        /// Asks on another thread.
        fn later(&self, request: Value) -> thread::JoinHandle<Value> {
            let engine = self.engine.clone();
            thread::spawn(move || {
                let caller = Caller { connection: 2, is_there: &|| true };
                serde_json::from_slice(&engine.answer(request.to_string().as_bytes(), &caller)).unwrap()
            })
        }

        fn line(&self, line: &str) -> Value {
            let caller = Caller { connection: 1, is_there: &|| true };
            serde_json::from_slice(&self.engine.answer(line.as_bytes(), &caller)).unwrap()
        }
    }

    #[test]
    fn a_click_reaches_the_desk_and_its_history() {
        let test = Test::new();
        let answer = test.ask(json!({ "op": "click", "layer": "a", "x": 5, "y": 6, "agent": "test", "agentPid": 7, "agentStarted": 8 }));
        assert_eq!(answer, json!({ "ok": true, "route": "real" }));
        assert_eq!(*lock(&test.platform.done), ["0 click 5,6"]);
        let layers = test.ask(json!({ "op": "workplace.layers" }));
        let layer = &layers["layers"][0];
        assert_eq!(
            (&layer["key"], &layer["ops"], &layer["last"], &layer["label"]),
            (&json!("a"), &json!(1), &json!({ "do": "click" }), &json!("test"))
        );
        assert_eq!((&layer["agentPid"], &layer["state"], &layer["tile"]), (&json!(7), &json!("working"), &json!([120, 120, 1440, 900])));
        let rows = test.ask(json!({ "op": "workplace.activity", "layer": "a" }));
        assert_eq!((&rows["activity"][0]["did"]["do"], &rows["activity"][0]["ok"]), (&json!("click"), &json!(true)));
    }

    #[test]
    fn the_app_sees_that_something_was_copied() {
        let test = Test::new();
        test.ask(json!({ "op": "clipboard_write", "layer": "a", "text": "x" }));
        assert_eq!(test.layer("a")["copies"], 0);
        test.take("a");
        test.user("a", "input", json!({ "kind": "key", "keys": "ctrl+c" }));
        assert_eq!(test.layer("a")["copies"], 1);
    }

    #[test]
    fn mistakes_are_answered_and_make_no_desk() {
        let test = Test::new();
        for line in ["{oops", "[]", "5", "{}", r#"{"op":5}"#, r#"{"op":"nonsense"}"#, r#"{"op":"click","x":1440,"y":1}"#] {
            let answer = test.line(line);
            assert!(answer["ok"] == false && answer["error"].is_string(), "{line}");
        }
        for op in ["workplace.frame", "workplace.windows", "workplace.activity"] {
            assert_eq!(test.ask(json!({ "op": op, "layer": "none", "width": 480 }))["error"], "there is no desktop none");
        }
        assert_eq!(test.ask(json!({ "op": "ping" }))["layers"], json!([]));
        assert_eq!(test.ask(json!({ "op": "screenshot", "layer": "user-own-2" }))["ok"], false);
    }

    #[test]
    fn a_panic_is_answered_and_leaves_the_desk_usable() {
        let test = Test::new();
        assert_eq!(test.ask(json!({ "op": "type", "text": "panic" }))["ok"], false);
        assert_eq!(test.ask(json!({ "op": "type", "text": "fine" }))["ok"], true);
        let rows = test.ask(json!({ "op": "workplace.activity", "layer": "main" }));
        assert_eq!((&rows["activity"][0]["ok"], &rows["activity"][1]["ok"]), (&json!(false), &json!(true)));
        assert_eq!(test.ask(json!({ "op": "type", "text": "not now" })), json!({ "ok": true, "route": "ignored", "notice": "the menu is gone" }));
    }

    #[test]
    fn pictures_and_windows() {
        let test = Test::new();
        let shot = test.ask(json!({ "op": "screenshot" }));
        assert!(BASE64_STANDARD.decode(shot["png"].as_str().unwrap()).unwrap().starts_with(b"\x89PNG"));
        assert_eq!((&shot["width"], &shot["height"], &shot["cursor"]), (&json!(1440), &json!(900), &json!([0, 0])));
        let windows = |op: &str| test.ask(json!({ "op": op, "layer": "main" }))["windows"][0].clone();
        assert_eq!((&windows("windows")["rect"], windows("windows").get("program")), (&json!([10, 20, 110, 70]), None));
        assert_eq!(windows("workplace.windows")["program"], r"C:\pretend.exe");
        assert_eq!(test.ask(json!({ "op": "workplace.frame", "layer": "main", "width": 0 }))["error"], "width can be 1 to 1440");
        assert_eq!(test.ask(json!({ "op": "workplace.frame", "layer": "main" })), json!({ "ok": true, "jpeg": "" }));
        assert_eq!(test.ask(json!({ "op": "launch", "command": "x" })), json!({ "ok": true, "pid": 9, "note": null }));
    }

    #[test]
    fn a_connection_takes_its_desks_along() {
        let test = Test::new();
        test.ask(json!({ "op": "screenshot", "layer": "mine", "owner": true }));
        test.ask(json!({ "op": "screenshot", "layer": "other" }));
        test.engine.gone(2);
        assert_eq!(test.ask(json!({ "op": "ping" }))["layers"], json!(["mine", "other"]));
        test.engine.gone(1);
        assert_eq!(test.ask(json!({ "op": "ping" }))["layers"], json!(["other"]));
        test.ask(json!({ "op": "release", "layer": "other" }));
        test.ask(json!({ "op": "release", "layer": "other" }));
        assert_eq!(test.ask(json!({ "op": "ping" }))["layers"], json!([]));
        assert_eq!(*lock(&test.platform.done), ["0 close", "1 close"]);
    }

    fn until(mut done: impl FnMut() -> bool) {
        let begin = ticks();
        while !done() {
            assert!(ticks() - begin < 5000);
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn while_the_user_works_the_agent_can_only_look() {
        let test = Test::new();
        test.ask(json!({ "op": "config", "heldWaitMs": 100 }));
        let click = json!({ "op": "click", "layer": "a", "x": 5, "y": 6 });
        test.ask(click.clone());
        let input = json!({ "kind": "click", "x": 7, "y": 8 });
        assert!(test.user("a", "input", input.clone())["error"].as_str().unwrap().contains("Take control"));
        test.take("a");
        let other = test.ask(json!({ "op": "workplace.control", "layer": "a", "viewer": "other", "action": "take" }));
        assert_eq!(other, json!({ "ok": true, "taken": false, "holder": "app" }));
        let open = test.ask(json!({ "op": "workplace.open", "layer": "a", "viewer": "other" }));
        assert!(open["error"].as_str().unwrap().contains("another window"));
        assert_eq!(test.user("a", "input", input), json!({ "ok": true, "route": "real" }));
        let held = test.ask(click.clone());
        assert!(held["ok"] == true && held["held"] == true && held["notice"].is_string() && held.get("route").is_none());
        for op in ["screenshot", "windows", "clipboard_read"] {
            assert!(test.ask(json!({ "op": op, "layer": "a" })).get("held").is_none(), "{op}");
        }
        let layer = test.layer("a");
        assert_eq!((&layer["state"], &layer["controller"], &layer["controlBy"]), (&json!("user"), &json!("user"), &json!("app")));
        assert_eq!((&layer["shape"], &layer["last"]), (&json!("Hand"), &json!({ "do": "read-clipboard" })));

        test.give("a", "");
        let held = test.ask(click.clone());
        assert!(held["held"] == true && held["notice"].as_str().unwrap().contains("Look with screenshot"));
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        assert_eq!(test.ask(click), json!({ "ok": true, "route": "real" }));
        assert_eq!(test.done(), ["0 click 5,6", "0 click 7,8", "0 click 5,6"]);
        let layer = test.layer("a");
        assert_eq!((&layer["state"], &layer["shape"], &layer["endedReason"]), (&json!("working"), &json!(null), &json!("user")));
        assert!(layer["endedAgoMs"].is_i64() && layer["controlBy"].is_null());
        let rows = test.rows("a");
        assert!(rows.iter().any(|row| row["by"] == "user" && row["did"]["do"] == "click"));
        assert_eq!(rows.iter().filter(|row| row["route"] == "held").count(), 2);
        let events: Vec<&Value> = rows.iter().filter_map(|row| row.get("event")).collect();
        assert_eq!(events, ["taken", "returned"]);
    }

    #[test]
    fn a_client_can_wait_for_less_long_while_the_user_works() {
        let test = Test::new();
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        test.take("a");
        let click = |ms: Value| json!({ "op": "click", "layer": "a", "x": 5, "y": 6, "wait_ms": ms });
        let begin = ticks();
        let held = test.ask(click(json!(0)));
        assert!(held["held"] == true && held["notice"] == control::TAKEN);
        assert_eq!(test.ask(click(json!(150))), held);
        assert!((150..5000).contains(&(ticks() - begin)));
        test.ask(json!({ "op": "config", "heldWaitMs": 100 }));
        let begin = ticks();
        assert_eq!(test.ask(click(json!(20_000))), held, "never longer than without it");
        assert!(ticks() - begin < 5000);
        assert_eq!(test.ask(click(json!(-1)))["error"], "wait_ms must be 0 or more");
        test.give("a", "");
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        assert_eq!(test.ask(click(json!(0)))["route"], "real");
    }

    #[test]
    fn a_picture_that_is_too_large_comes_as_jpeg() {
        let test = Test::new();
        let shot = |more: Value| {
            let mut request = json!({ "op": "screenshot" });
            request.as_object_mut().unwrap().extend(object(more));
            test.ask(request)
        };
        let whole = shot(json!({}));
        let size = BASE64_STANDARD.decode(whole["png"].as_str().unwrap()).unwrap().len();
        assert_eq!(shot(json!({ "most_bytes": size })), whole);
        let small = shot(json!({ "most_bytes": size - 1 }));
        assert!(small.get("png").is_none() && small["width"] == 1440 && small["height"] == 900 && small["ok"] == true);
        assert!(BASE64_STANDARD.decode(small["jpeg"].as_str().unwrap()).unwrap().starts_with(b"\xff\xd8\xff"));
        assert_eq!(shot(json!({ "most_bytes": 0 }))["error"], "most_bytes must be 1 or more");
    }

    #[test]
    fn the_best_quality_that_fits_is_taken() {
        let of = |most| small_enough(most, |quality| Ok(vec![quality as u8; quality as usize * 10])).unwrap();
        assert_eq!([of(5000)[0], of(850)[0], of(849)[0], of(150)[0], of(149)[0], of(1)[0]], [92, 85, 75, 15, 15, 15]);
        assert!(small_enough(1, |_| failed("no")).is_err());
    }

    #[test]
    fn a_real_picture_gets_smaller_with_each_quality() {
        // Noise is the worst there is.
        let size = sidedesk_win::Size { width: 300, height: 200 };
        let mut pixels = vec![0; 300 * 200 * 4];
        sidedesk_win::crypto::random(&mut pixels);
        let picture = Picture::of_pixels(&pixels, size).unwrap();
        let sizes = QUALITIES.map(|quality| picture.jpeg(quality).unwrap().len());
        assert!(sizes.is_sorted_by(|a, b| a > b), "{sizes:?}");
        let (kind, file) = file_of(&picture, sizes[2]).unwrap();
        assert_eq!((kind, file.len()), ("jpeg", sizes[2]));
        assert_eq!(file_of(&picture, 1).unwrap().1.len(), sizes[6]);
        assert_eq!(file_of(&picture, usize::MAX).unwrap().0, "png");
    }

    /// Ends the desk that was opened last, as its system does, and waits until it is gone.
    fn end_by_itself(test: &Test) {
        let key = test.ask(json!({ "op": "ping" }))["layers"].as_array().unwrap().last().unwrap().clone();
        let ended = lock(&test.platform.ended).pop().unwrap();
        ended();
        until(|| test.layer(key.as_str().unwrap()).is_null());
    }

    #[test]
    fn an_agent_is_told_once_that_its_desk_ended_by_itself() {
        let test = Test::new();
        let ask = |op: &str| test.ask(json!({ "op": op, "layer": "a", "owner": true, "command": "x", "text": "hello" }));
        let layers = || test.ask(json!({ "op": "ping" }))["layers"].clone();
        ask("screenshot");
        end_by_itself(&test);
        until(|| test.done() == ["0 close"]);
        // What clients ask by themselves makes no desk either, and leaves it to tell.
        assert_eq!((&ask("settle")["ok"], &ask("workplace.windows")["ok"]), (&json!(false), &json!(false)));
        let told = ask("type");
        assert!(told["ok"] == false && told["error"].as_str().unwrap().contains("ended by itself") && told.get("closed").is_none());
        assert!(layers() == json!([]) && test.done().is_empty());
        assert_eq!(ask("type"), json!({ "ok": true, "route": "real" }));

        for op in ["launch", "screenshot", "windows"] {
            end_by_itself(&test);
            let answer = ask(op);
            assert!(answer["ok"] == true && answer["notice"] == ENDED, "{op}");
            assert_eq!(layers(), json!(["a"]));
            assert!(ask(op).get("notice").is_none() && ask("type")["ok"] == true, "{op}");
        }

        // A launch that fails tells it all the same.
        end_by_itself(&test);
        let failed = test.ask(json!({ "op": "launch", "layer": "a", "owner": true, "command": "fails" }));
        assert!(failed["error"].as_str().unwrap().contains("error 740") && failed["error"].as_str().unwrap().ends_with(ENDED));
        assert_eq!(ask("type")["ok"], true);
    }

    #[test]
    fn a_desk_that_was_closed_leaves_nothing_to_tell_of_its_end() {
        let test = Test::new();
        let ask = |op: &str| test.ask(json!({ "op": op, "layer": "a", "owner": true, "text": "hello" }));
        ask("type");
        ask("release");
        lock(&test.platform.ended).pop().unwrap()();
        assert_eq!(ask("type")["ok"], true);
        // Who gives it up has nothing to hear, and neither has the next one after its agent has gone.
        end_by_itself(&test);
        ask("release");
        assert_eq!(ask("type")["ok"], true);
        end_by_itself(&test);
        test.engine.gone(1);
        assert_eq!(ask("type")["ok"], true);
        // The app and others who are no agent aren't told.
        end_by_itself(&test);
        assert_eq!(test.user("a", "windows", json!({}))["error"], "there is no desktop a");
        assert_eq!(test.ask(json!({ "op": "type", "layer": "a", "text": "x" }))["ok"], true);
    }

    #[test]
    fn who_waits_when_the_desk_ends_is_the_one_who_is_told() {
        let test = Arc::new(Test::new());
        let other = test.clone();
        let asked = json!({ "op": "ask_user", "layer": "a", "owner": true, "message": "log in" });
        let waiting = std::thread::spawn(move || other.ask(asked));
        until(|| !test.layer("a")["help"].is_null());
        end_by_itself(&test);
        assert!(waiting.join().unwrap()["error"].as_str().unwrap().contains("ended by itself"));
        assert_eq!(test.ask(json!({ "op": "type", "layer": "a", "owner": true, "text": "x" }))["ok"], true);
    }

    #[test]
    fn a_held_action_goes_on_when_the_desk_comes_back() {
        let test = Test::new();
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        test.take("a");
        let waiting = test.later(json!({ "op": "type", "layer": "a", "text": "hello" }));
        until(|| test.layer("a")["doing"]["length"] == 5);
        // The user has only looked.
        test.give("a", "go on");
        let answer = waiting.join().unwrap();
        assert!(answer["route"] == "real" && answer["notice"].as_str().unwrap().contains("\"go on\""));
    }

    #[test]
    fn taking_over_stops_what_the_agent_is_doing() {
        let test = Test::new();
        let slow = test.later(json!({ "op": "type", "layer": "a", "text": "slow" }));
        until(|| test.layer("a")["doing"]["length"] == 4);
        test.take("a");
        let answer = slow.join().unwrap();
        assert!(answer["held"] == true && answer["notice"].as_str().unwrap().contains("taken this desktop over"));
        // Also when it is all over before the action looks again.
        assert_eq!(test.rows("a").iter().filter(|row| row["route"] == "held").count(), 1);
    }

    #[test]
    fn the_desk_goes_back_by_itself() {
        let test = Test::new();
        let engine = test.engine.clone();
        thread::spawn(move || engine.watch());
        test.ask(json!({ "op": "config", "controlIdleMs": 1000 }));
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        test.user("", "open", json!({}));
        for layer in ["user-own", "a"] {
            test.take(layer);
            test.user(layer, "input", json!({ "kind": "down", "x": 1, "y": 1 }));
        }
        assert_eq!(test.done(), ["1 press at 1,1", "1 button up", "0 press at 1,1"], "one mouse");
        until(|| test.layer("a")["endedReason"] == "idle");
        assert_eq!(test.done(), ["0 button up"]);
        assert_eq!(test.layer("user-own")["controlBy"], "app");
        test.user("user-own", "input", json!({ "kind": "down", "x": 1, "y": 1 }));
        until(|| test.done().contains(&"1 button up".to_owned()));
        assert_eq!(test.layer("user-own")["controlBy"], "app");
        assert_eq!(test.rows("a").last().unwrap()["event"], "returned-idle");
    }

    #[test]
    fn a_drag_is_live_and_always_ends() {
        let test = Test::new();
        for layer in ["a", "b"] {
            test.ask(json!({ "op": "screenshot", "layer": layer }));
            test.take(layer);
        }
        let input = |layer: &str, more: Value| test.user(layer, "input", more);
        let down = |layer: &str| assert_eq!(input(layer, json!({ "kind": "down", "x": 1, "y": 2, "button": "left" }))["route"], "real");
        assert_eq!(input("a", json!({ "kind": "up", "x": 1, "y": 2 }))["route"], "ignored");
        assert_eq!(input("a", json!({ "kind": "move", "x": 1, "y": 2 })), json!({ "ok": true, "route": "real", "shape": "Hand" }));
        down("a");
        input("a", json!({ "kind": "move", "x": 3, "y": 4 }));
        input("a", json!({ "kind": "key", "keys": "esc" }));
        input("a", json!({ "kind": "up", "x": -3, "y": 6 }));
        let whole = ["0 press at 1,2", "0 drag to 3,4", "0 keys esc in the drag", "0 drag to 0,6", "0 button up"];
        assert_eq!(test.done(), whole);
        let deeds: Vec<Value> = test.rows("a").iter().map(|row| row["did"]["do"].clone()).collect();
        assert_eq!(deeds[2..], ["hold", "keys", "let-go"]);

        let ended = |how: &dyn Fn()| {
            down("a");
            how();
            assert_eq!(test.done()[..2], ["0 press at 1,2", "0 button up"]);
        };
        ended(&|| down("a"));
        input("a", json!({ "kind": "up", "x": 1, "y": 1 }));
        test.done();
        ended(&|| _ = input("a", json!({ "kind": "click", "x": 1, "y": 1 })));
        ended(&|| _ = input("b", json!({ "kind": "wheel", "x": 1, "y": 1 })));
        ended(&|| _ = input("b", json!({ "kind": "text", "text": "x" })));
        ended(&|| test.give("a", ""));
        test.take("a");
        ended(&|| _ = test.user("a", "control", json!({ "action": "away" })));
        assert_eq!(test.rows("a").last().unwrap()["event"], "returned-away");
        test.take("a");
        ended(&|| _ = test.ask(json!({ "op": "release", "layer": "a" })));
        // A pointer that only moves on the other desk ends nothing.
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        test.take("a");
        down("a");
        input("b", json!({ "kind": "move", "x": 9, "y": 9 }));
        assert_eq!(test.done(), ["0 press at 1,2"]);
    }

    #[test]
    fn what_was_begun_after_control_ended_is_not_done() {
        let test = Test::new();
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        test.take("a");
        let slow = test.later(json!({ "op": "workplace.input", "layer": "a", "viewer": "app", "kind": "text", "text": "slow" }));
        until(|| test.layer("a")["doing"]["length"] == 4);
        test.give("a", "");
        assert!(slow.join().unwrap()["error"].as_str().unwrap().contains("no longer yours"));
    }

    #[test]
    fn the_agent_asks_for_the_user() {
        let test = Test::new();
        let ask = |message: &str| json!({ "op": "ask_user", "layer": "a", "message": message, "wait_seconds": 5 });
        let waiting = test.later(ask("Sign in"));
        until(|| test.layer("a")["help"] == "Sign in");
        assert_eq!(test.layer("a")["state"], "needs");
        test.take("a");
        test.give("a", "done, \"ok\"?");
        let answer = waiting.join().unwrap();
        assert!(answer["waiting"] == false && answer["note"].as_str().unwrap().contains("done, \"ok\"?"));
        assert_eq!((&test.layer("a")["help"], &test.layer("a")["helpAgoMs"]), (&json!(null), &json!(null)));

        // One that ends without an answer stays open, and is one entry however often it is asked.
        let short = json!({ "op": "ask_user", "layer": "a", "message": "Again", "wait_seconds": 1 });
        assert!(test.ask(short.clone())["waiting"] == true && test.ask(short.clone())["waiting"] == true);
        test.user("a", "control", json!({ "action": "dismiss" }));
        let answer = test.ask(short);
        assert!(answer["waiting"] == false && answer["note"].as_str().unwrap().contains("declined"));
        let rows = test.rows("a");
        assert_eq!(rows.iter().filter(|row| row["event"] == "asked").map(|row| &row["message"]).collect::<Vec<_>>(), ["Sign in", "Again"]);
        assert_eq!(rows.iter().filter(|row| row["did"]["do"] == "ask").count(), 3);

        // Going on closes it.
        let waiting = test.later(ask("Third"));
        until(|| test.layer("a")["help"] == "Third");
        test.ask(json!({ "op": "key", "layer": "a", "keys": "esc" }));
        assert!(waiting.join().unwrap()["note"].as_str().unwrap().contains("withdrew it"));
        let long = "ä".repeat(500);
        let waiting = test.later(ask(&long));
        until(|| test.layer("a")["help"].as_str().is_some_and(|help| help.chars().count() == 400));
        test.ask(json!({ "op": "release", "layer": "a" }));
        assert_eq!(waiting.join().unwrap()["error"], "this desktop was closed");
        assert_eq!(test.ask(ask("  "))["ok"], false);
    }

    #[test]
    fn the_user_opens_desks_of_their_own() {
        let test = Test::new();
        let open = |more: Value| test.user("", "open", more);
        assert_eq!(open(json!({ "command": "x.exe" })), json!({ "ok": true, "layer": "user-own", "note": null }));
        assert_eq!(open(json!({}))["layer"], "user-own");
        assert_eq!(open(json!({ "new": true }))["layer"], "user-own-2");
        let layer = test.layer("user-own");
        assert_eq!((&layer["own"], &layer["state"], &layer["controlBy"]), (&json!(true), &json!("user"), &json!("app")));
        assert_eq!(test.rows("user-own")[0]["did"], json!({ "do": "start", "program": "x" }));
        assert_eq!(test.ask(json!({ "op": "click", "layer": "user-own", "x": 1, "y": 1 }))["ok"], false);
        // Another view of the app just takes it.
        let taken = test.ask(json!({ "op": "workplace.control", "layer": "user-own", "viewer": "other", "action": "take" }));
        assert_eq!(taken["taken"], true);
        assert_eq!(test.ask(json!({ "op": "workplace.control", "layer": "user-own", "viewer": "other", "action": "away" }))["released"], false);

        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        assert_eq!(test.user("none", "open", json!({}))["error"], "there is no desktop none");
        for own in ["user-own", "user-own-2"] {
            assert_eq!(test.user(own, "close", json!({})), json!({ "ok": true }));
        }
        assert_eq!(test.ask(json!({ "op": "ping" }))["layers"], json!(["a"]));
    }

    #[test]
    fn an_agent_is_told_once_that_the_user_closed_its_desk() {
        let test = Test::new();
        let layers = || test.ask(json!({ "op": "ping" }))["layers"].clone();
        let look = || test.ask(json!({ "op": "screenshot", "layer": "a", "owner": true }));
        let close = || assert_eq!(test.user("a", "close", json!({})), json!({ "ok": true }));
        look();
        close();
        assert_eq!(layers(), json!([]));
        // The app still asks for a moment, which isn't the agent.
        assert_eq!(test.user("a", "windows", json!({}))["error"], "there is no desktop a");
        let told = look();
        assert!(told["ok"] == false && told["closed"] == true && told["error"].as_str().unwrap().contains("the user closed"));
        assert_eq!(layers(), json!([]), "it only opens again when the agent still wants it");
        assert_eq!((&look()["ok"], layers()), (&json!(true), json!(["a"])));

        close();
        assert_eq!(test.ask(json!({ "op": "workplace.windows", "layer": "a", "owner": true }))["closed"], true);
        assert_eq!(look()["ok"], true);

        // Who is closing it anyway has nothing to hear.
        close();
        test.ask(json!({ "op": "release", "layer": "a" }));
        assert_eq!(look()["ok"], true);
    }

    #[test]
    fn an_agent_that_waits_is_told_when_the_user_closes_its_desk() {
        let test = Arc::new(Test::new());
        let ask = json!({ "op": "ask_user", "layer": "a", "owner": true, "message": "log in" });
        let (other, asked) = (test.clone(), ask.clone());
        let waiting = std::thread::spawn(move || other.ask(asked));
        while test.layer("a")["help"].is_null() {
            std::thread::yield_now();
        }
        test.user("a", "close", json!({}));
        assert_eq!(waiting.join().unwrap()["closed"], true);
        assert_eq!(test.ask(json!({ "op": "screenshot", "layer": "a", "owner": true }))["ok"], true);
    }

    #[test]
    fn a_start_that_fails_leaves_everything_as_it_was() {
        let test = Test::new();
        let layers = || test.ask(json!({ "op": "ping" }))["layers"].clone();
        let open = |layer: &str, command: &str| test.user(layer, "open", json!({ "command": command }));
        assert!(open("", "fails")["error"].as_str().unwrap().contains("error 740"));
        assert_eq!(layers(), json!([]));
        assert_eq!(open("", "ends"), json!({ "ok": true, "layer": null, "note": no_window("ends") }));
        assert_eq!(layers(), json!([]));
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        assert!(open("a", "fails")["ok"] == false && test.layer("a")["controlBy"].is_null());
        assert!(test.rows("a").iter().all(|row| row.get("event").is_none()));
        // A start that worked has changed the agent's desk, without any click of the user.
        assert_eq!(open("a", "works")["layer"], "a");
        test.give("a", "");
        let click = json!({ "op": "click", "layer": "a", "x": 1, "y": 1 });
        assert_eq!(test.ask(click.clone())["held"], true);
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        assert_eq!(test.ask(click)["route"], "real");
        // On a desk that was there, the user can wait for what the program does.
        assert_eq!(open("a", "ends")["layer"], "a");
        assert_eq!(test.layer("a")["controlBy"], "app");
        assert!(open("a", "fails")["ok"] == false && test.layer("a")["controlBy"] == "app");
    }

    #[test]
    fn waits_can_be_shortened() {
        let test = Test::new();
        assert_eq!(test.ask(json!({ "op": "config" })), json!({ "ok": true, "heldWaitMs": HELD_WAIT_MS, "controlIdleMs": CONTROL_IDLE_MS }));
        assert_eq!(test.ask(json!({ "op": "config", "heldWaitMs": i64::MAX, "controlIdleMs": i64::MAX }))["ok"], true);
        test.ask(json!({ "op": "workplace.control", "layer": "a", "action": "take", "viewer": 1 }));
        assert!(test.ask(json!({ "op": "workplace.layers" })).get("error").is_none());
        assert_eq!(test.ask(json!({ "op": "config", "heldWaitMs": 600 }))["heldWaitMs"], 600);
        assert_eq!(test.ask(json!({ "op": "config", "heldWaitMs": -5 }))["error"], "heldWaitMs must be 0 or more");
    }
}
