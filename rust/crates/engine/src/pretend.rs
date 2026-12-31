//! A stand-in for the desktop, for tests.

use crate::engine::PICTURE;
use crate::fault::{Fault, Result, failed, lock};
use crate::screen::*;
use serde_json::json;
use sidedesk_shared::{Json, tiling};
use sidedesk_win::picture::Picture;
use sidedesk_win::{Point, Rect};
use std::fmt::Display;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct Pretend {
    pub done: Arc<Mutex<Vec<String>>>,
    pub refuses: AtomicBool,
    pub closing_takes: Mutex<Duration>,
    /// How each desk says that it ended by itself.
    pub ended: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
}

struct PretendScreen {
    slot: i32,
    done: Arc<Mutex<Vec<String>>>,
    closing_takes: Duration,
    clipboard: Mutex<String>,
    copies: AtomicU64,
}

impl Platform for Pretend {
    fn room(&self) -> i32 {
        tiling::ROOM
    }

    fn open(&self, opening: Opening) -> Result<Arc<dyn Screen>> {
        if self.refuses.load(SeqCst) {
            return failed("no");
        }
        lock(&self.ended).push(opening.ended);
        Ok(Arc::new(PretendScreen {
            slot: opening.slot,
            done: self.done.clone(),
            closing_takes: *lock(&self.closing_takes),
            clipboard: Mutex::default(),
            copies: AtomicU64::new(0),
        }))
    }

    fn ping(&self) -> Json {
        json!({ "session": 0 }).as_object().unwrap().clone()
    }

    fn special(&self, op: &str, _: &Json, asker: &Asker) -> Option<Result<Json>> {
        // Waits for as long as the asker does.
        (op == "wait").then(|| {
            while (asker.is_there)() {
                std::thread::sleep(Duration::from_millis(5));
            }
            lock(&self.done).push("asker left".into());
            Ok(Json::new())
        })
    }
}

impl PretendScreen {
    fn note(&self, what: impl Display) {
        lock(&self.done).push(format!("{} {what}", self.slot));
    }
}

fn words(input: &Input) -> String {
    match input {
        Input::Click { at, .. } => format!("click {},{}", at.x, at.y),
        Input::Wheel { notches, .. } => format!("wheel {notches}"),
        Input::Keys(keys) => format!("keys {keys}"),
        Input::Text(text) => format!("text {text}"),
        Input::Hover { .. } | Input::Drag { .. } => "mouse".into(),
    }
}

struct PretendDrag {
    slot: i32,
    done: Arc<Mutex<Vec<String>>>,
}

impl Drop for PretendDrag {
    fn drop(&mut self) {
        lock(&self.done).push(format!("{} button up", self.slot));
    }
}

impl Drag for PretendDrag {
    fn move_to(&mut self, at: Point) -> Result<()> {
        lock(&self.done).push(format!("{} drag to {},{}", self.slot, at.x, at.y));
        Ok(())
    }

    fn act(&mut self, input: &Input, _: &Order) -> Result<Done> {
        lock(&self.done).push(format!("{} {} in the drag", self.slot, words(input)));
        Ok(Done { route: Route::Real, changed: None, notice: None })
    }

    fn release(mut self: Box<Self>, at: Point) -> Result<()> {
        self.move_to(at)
    }
}

impl Screen for PretendScreen {
    fn act(&self, input: &Input, order: &Order) -> Result<Done> {
        (order.check)()?;
        match input {
            Input::Text(text) if text == "panic" => panic!("as asked"),
            Input::Text(text) if text == "slow" => loop {
                (order.check)()?;
                std::thread::sleep(Duration::from_millis(5));
            },
            Input::Text(text) if text == "not now" => return Err(Fault::NotDone("the menu is gone".into())),
            _ => lock(&self.done).push(format!("{} {}", self.slot, words(input))),
        }
        if matches!(input, Input::Keys(keys) if keys == "ctrl+c") {
            self.copies.fetch_add(1, SeqCst);
        }
        Ok(Done { route: Route::Real, changed: None, notice: None })
    }

    fn press(&self, at: Point, _: Button, _: &str, order: &Order) -> Result<Box<dyn Drag>> {
        (order.check)()?;
        self.note(format_args!("press at {},{}", at.x, at.y));
        Ok(Box::new(PretendDrag { slot: self.slot, done: self.done.clone() }))
    }

    fn hover(&self, _: Point) -> Result<Route> {
        Ok(Route::Real)
    }

    fn bring_forward(&self, window: i64) -> Result<Route> {
        self.note(format_args!("front {window}"));
        Ok(Route::InPlace)
    }

    fn clipboard(&self) -> Result<String> {
        Ok(lock(&self.clipboard).clone())
    }

    fn set_clipboard(&self, text: &str) -> Result<()> {
        text.clone_into(&mut lock(&self.clipboard));
        Ok(())
    }

    fn copies(&self) -> u64 {
        self.copies.load(SeqCst)
    }

    fn launch(&self, program: &Program, _: &Order) -> Result<Launched> {
        let note = match program.command.as_str() {
            "fails" => return failed("fails needs administrator rights (error 740)"),
            "ends" => Some(no_window("ends")),
            _ => None,
        };
        Ok(Launched { pid: 9, note, ..Launched::default() })
    }

    fn shot(&self) -> Result<Shot> {
        let pixels = vec![0; (PICTURE.width * PICTURE.height * 4) as usize];
        Ok(Shot { picture: Picture::of_pixels(&pixels, PICTURE).unwrap(), cursor: Default::default(), route: None })
    }

    fn frame(&self, _: i32, _: u32) -> Result<Vec<u8>> {
        Ok(Vec::new())
    }

    fn settle(&self, _: Duration) -> Result<()> {
        Ok(())
    }

    fn windows(&self) -> Result<Vec<WindowRow>> {
        let program = Some(r"C:\pretend.exe".to_owned());
        Ok(vec![WindowRow {
            title: "Pretend".into(),
            process: "pretend".into(),
            rect: Rect::new(10, 20, 100, 50),
            minimized: false,
            handle: 77,
            program,
        }])
    }

    fn glance(&self) -> Glance {
        Glance { tile: tiling::tile_of(self.slot, 100), shape: Some("Hand"), ..Glance::default() }
    }

    fn close(&self, _: bool) {
        std::thread::sleep(self.closing_takes);
        lock(&self.done).push(format!("{} close", self.slot));
    }
}
