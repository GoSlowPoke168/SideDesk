//! The engine in the agents' own Windows session.

mod boards;
mod book;
mod boxes;
mod desk;
mod eyes;
pub mod hands;
mod keeper;
mod kinds;
mod launch;
mod logon;
mod placing;
mod program;
mod quiet;
mod reading;
mod sizing;
mod stage;
mod turn;
mod whose;

pub use launch::open;

use crate::engine::Engine;
use crate::fault::{Result, failed, lock, wait};
use crate::fields::number;
use crate::screen::{Asker, Opening, Platform, Screen};
use crate::server;
use book::Shown;
use desk::WindowsScreen;
use keeper::{Fix, Look};
use serde_json::json;
use sidedesk_shared::{Json, client, idle_memory, state, tiling};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::events::{self, Event};
use sidedesk_win::window::{self, Facts};
use sidedesk_win::{Rect, Size, Window, backdrop, crash, input, mutex, process, screen, wts};
use sizing::{Sizing, covers};
use stage::{Stage, Tile};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use whose::Whose;

const MUTEX: &str = r"Local\sidedesk-agent";
const GROW_MS: i64 = 10_000;
const DISPLAY_MS: i64 = 30_000;
/// How long after an action of its desk something that happens to a window counts as wanted.
const WANTED_MS: i64 = 3000;
/// A program that crashes at once would do so again and again.
const CRASH_LOOP_MS: i64 = 10_000;

/// What all desks share.
pub struct Session {
    number: u32,
    /// The process that shows this session, when this one started.
    host: Option<u32>,
    started: i64,
    /// It has started with the session, not after a crash.
    is_logon: bool,
    scale: i32,
    stage: Arc<Stage>,
    eyes: eyes::Eyes,
    sizing: Mutex<Sizing>,
    /// Another size may be needed.
    resized: Condvar,
}

struct Windows(Arc<Session>);

impl Session {
    fn new(number: u32, host: Option<u32>, scale: i32, is_logon: bool) -> Session {
        Session {
            number,
            host,
            started: ticks(),
            is_logon,
            scale,
            stage: Arc::default(),
            eyes: eyes::Eyes::default(),
            sizing: Mutex::new(Sizing::new(scale)),
            resized: Condvar::new(),
        }
    }

    /// The desk has closed.
    fn forget(&self, slot: i32) {
        self.stage.book.close(slot);
        self.stage.forget(slot);
        lock(&self.sizing).give_back(slot);
        self.resized.notify_all();
    }

    /// Waits until the screen has room for this place.
    fn make_room(&self, slot: i32) -> Result<()> {
        lock(&self.sizing).take(slot);
        self.resized.notify_all();
        let start = ticks();
        loop {
            // Asked each time: a desk that closes meanwhile can change it.
            if covers(screen::size(), tiling::screen_for(slot + 1, self.scale)) {
                return Ok(());
            }
            if ticks() - start > GROW_MS {
                lock(&self.sizing).give_back(slot);
                return failed("Windows didn't make room for one more desktop. Try again in a moment.");
            }
            sleep(50);
        }
    }

    /// Answers at once when the screen should get another size.
    fn display(&self, is_there: &dyn Fn() -> bool) -> Json {
        let start = ticks();
        let mut sizing = lock(&self.sizing);
        while ticks() - start < DISPLAY_MS && is_there() {
            let is_free = |size: Size| self.stage.book.is_free_outside(Rect::new(0, 0, size.width, size.height));
            if let Some(size) = sizing.wish(ticks(), screen::size(), is_free) {
                return fields(json!({ "width": size.width, "height": size.height, "scale": sizing.scale }));
            }
            sizing = wait(&self.resized, sizing, 500);
        }
        Json::new()
    }

    /// Brings a window onto its desk if it isn't there. `is_new`: it has just opened. `is_dropped`: the mouse has just let go of it.
    fn keep(&self, facts: &Facts, slot: i32, is_new: bool, is_dropped: bool) {
        let book = &self.stage.book;
        let Some(tile) = book.tile(slot) else { return };
        let tiles = if is_new { book.tiles() } else { Vec::new() };
        let look = Look {
            facts,
            usual: if facts.maximized { window::usual_rect(facts.window) } else { None },
            tile,
            new_among: is_new.then_some(tiles.as_slice()),
            is_wanted: book.has_acted(slot, WANTED_MS),
            is_held: self.stage.has_pointer(slot) && input::Button::ALL.into_iter().any(input::is_button_down),
            pointer: input::pointer().unwrap_or_default(),
        };
        _ = match self.stage.keeper.fix(&look, is_dropped) {
            Some(Fix::Place(rect)) => window::place(facts.window, rect),
            Some(Fix::Cover(rect)) => window::cover(facts.window, rect),
            Some(Fix::Show(rect)) => window::show_at(facts.window, rect),
            Some(Fix::Restore) => window::restore(facts.window),
            None => false,
        };
    }

    /// Something has happened to a window, or it was to be looked at again.
    fn keep_known(&self, window: Window, is_dropped: bool) {
        if let Some(slot) = self.stage.book.known_slot(window)
            && let Some(facts) = window::facts(window)
        {
            self.keep(&facts, slot, false, is_dropped);
        }
    }

    /// Asks again whose the windows are for which that wasn't clear.
    fn look_again(&self) {
        self.stage.book.unsure().into_iter().for_each(|window| self.heard(Event::Shown(window)));
    }

    fn heard(&self, event: Event) {
        let book = &self.stage.book;
        match event {
            Event::Shown(window) if window::is_top_level(window) => {
                let Some(facts) = window::facts(window) else { return };
                let Shown { whose, is_new, first_seen } = book.shown(&facts);
                match whose {
                    Whose::Desk(slot) => {
                        self.keep(&facts, slot, is_new, false);
                        let has_keyboard = || book.slot_of(window::foreground()) == Some(slot);
                        if is_new && book.has_acted(slot, WANTED_MS) && !has_keyboard() && book.opened_behind(slot, &facts) {
                            window::raise(window);
                        }
                    }
                    Whose::Nobody => self.clean_up(&facts, first_seen),
                    Whose::Unsure => {}
                }
            }
            Event::Gone(window) => {
                book.gone(window);
                self.stage.keeper.gone(window);
                self.stage.turns.look_again();
            }
            Event::Foreground(window) => book.foreground(window),
            Event::Moved(window) | Event::Minimized(window) => self.keep_known(window, false),
            Event::MoveStarted(window) => self.stage.keeper.moving(window),
            Event::MoveEnded(window) => {
                self.keep_known(window, true);
                self.stage.turns.look_again();
            }
            Event::MenuClosed(_) | Event::Hidden(_) => self.stage.turns.look_again(),
            _ => {}
        }
    }

    /// Asks Windows to end this session, which it can ignore in the session's first minute.
    fn log_off(&self) {
        for _ in 0..5 {
            if !is_agents_session(self.number, state::read().as_ref(), wts::at_console()) {
                return;
            }
            screen::log_off_own_session();
            sleep(3000);
        }
    }
}

fn fields(fields: serde_json::Value) -> Json {
    fields.as_object().cloned().unwrap_or_default()
}

impl Platform for Windows {
    fn room(&self) -> i32 {
        tiling::ROOM
    }

    fn open(&self, opening: Opening) -> Result<Arc<dyn Screen>> {
        let (session, slot) = (&self.0, opening.slot);
        session.make_room(slot)?;
        let tile = Tile { slot, rect: tiling::tile_of(slot, session.scale), scale: session.scale };
        session.stage.book.open(slot, tile.rect);
        let place = opening.key.strip_prefix("user-").map_or_else(|| slot.to_string(), str::to_owned);
        Ok(Arc::new(WindowsScreen { tile, place, session: session.clone() }))
    }

    fn ping(&self) -> Json {
        let size = screen::size();
        fields(json!({ "session": self.0.number, "pid": std::process::id(), "host": self.0.host, "width": size.width, "height": size.height }))
    }

    fn special(&self, op: &str, request: &Json, asker: &Asker) -> Option<Result<Json>> {
        let session = &self.0;
        Some(match op {
            "display" => Ok(session.display(asker.is_there)),
            "front" => {
                let key = session.stage.book.slot_of(window::foreground()).and_then(asker.key_of);
                Ok(fields(json!({ "front": key })))
            }
            "config" => number(request, "shrinkAfterMs", 0..=3_600_000).map(|ms| {
                _ = ms.map(|ms| lock(&session.sizing).shrink_after_ms = ms);
                session.resized.notify_all();
                Json::new()
            }),
            "logoff" => {
                (asker.close_all)();
                let session = session.clone();
                thread::spawn(move || session.log_off());
                Ok(Json::new())
            }
            _ => return None,
        })
    }
}

/// `report` is what the host says about itself. Without it nobody knows whose session this is, and then it counts as the user's.
fn is_agents_session(session: u32, report: Option<&Json>, at_console: bool) -> bool {
    let users = report.and_then(|report| report.get("parentSession")?.as_u64());
    !at_console && users.is_some_and(|users| users != u64::from(session))
}

/// A thread without which the engine is of no use. When it ends, the engine starts itself again.
fn vital(name: &str, work: impl FnOnce() + Send + 'static) {
    let started = thread::Builder::new().name(name.into()).spawn(move || {
        _ = catch_unwind(AssertUnwindSafe(work));
        crash::give_up()
    });
    if started.is_err() {
        crash::give_up();
    }
}

/// `is_again`: started by an engine that has crashed and may still be ending.
pub fn run(is_again: bool) -> i32 {
    screen::use_physical_pixels();
    let (number, report) = (process::current_session(), state::read());
    if !is_agents_session(number, report.as_ref(), wts::at_console()) || !state::host_alive(report.as_ref()) {
        return 1;
    }
    // Before all else: Explorer may be about to start them.
    logon::skip_startup_apps(number);
    let deadline = ticks() + if is_again { 5000 } else { 0 };
    let _only = loop {
        match mutex::first(MUTEX) {
            Some(mutex) => break mutex,
            None if ticks() >= deadline => return 0,
            None => sleep(50),
        }
    };
    crash::restart_after("agent again", CRASH_LOOP_MS);
    // The host chose it when it made the session.
    let scale = if screen::dpi() >= 120 { tiling::SHARP } else { tiling::STANDARD };
    let session = Arc::new(Session::new(number, state::host_id(report.as_ref()), scale, !is_again));

    let (tell, told) = mpsc::channel();
    let listening = session.clone();
    vital("windows", move || {
        events::watch(
            move || _ = tell.send(()),
            move |event| {
                // Windows calls this, and a panic that reached Windows would end the program without a new start.
                _ = catch_unwind(AssertUnwindSafe(|| listening.heard(event)));
            },
        )
    });
    _ = told.recv_timeout(Duration::from_secs(5));
    // What Windows has started before anybody listened.
    window::all().into_iter().for_each(|window| session.heard(Event::Shown(window)));
    backdrop::start((0..tiling::ROOM).map(|slot| tiling::tile_of(slot, scale)).collect());
    window::guard_foreground();
    idle_memory::watch(idle_memory::of_this_session);
    let copying = session.clone();
    _ = thread::Builder::new().name("clipboard".into()).spawn(move || copying.stage.boards.run(&copying.stage.book));
    let tidying = session.clone();
    vital("tidy", move || {
        loop {
            for window in tidying.stage.keeper.due(1000) {
                tidying.keep_known(window, false);
            }
            tidying.look_again();
            tidying.stage.stuck.free(&hands::Real);
        }
    });
    server::serve(client::PIPE, &Arc::new(Engine::new(Arc::new(Windows(session)))));
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(session: u32) -> Json {
        fields(json!({ "pid": 1, "parentSession": session }))
    }

    #[test]
    fn it_never_runs_in_the_users_session() {
        assert!(is_agents_session(3, Some(&report(1)), false));
        assert!(!is_agents_session(1, Some(&report(1)), false));
        assert!(!is_agents_session(3, Some(&report(1)), true), "the report is an old one");
        assert!(!is_agents_session(3, None, false) && !is_agents_session(3, Some(&Json::new()), false));
    }
}
