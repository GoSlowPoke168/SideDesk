//! One desk on the session's screen.

use super::Session;
use super::kinds::is_listed;
use super::stage::Tile;
use crate::engine::PICTURE;
use crate::fault::{Result, failed, from_windows};
use crate::screen::{Button, Done, Drag, Glance, Input, Launched, Order, Program, Route, Screen, Shot, WindowRow};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::picture::{Look, Scaling};
use sidedesk_win::window::Facts;
use sidedesk_win::{Point, Size, Window, input, process, window};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const KINDLY_MS: i64 = 3000;
const CLOSE_MS: i64 = 2000;

pub struct WindowsScreen {
    pub tile: Tile,
    /// In the names of its browser profiles.
    pub place: String,
    pub session: Arc<Session>,
}

impl Screen for WindowsScreen {
    fn act(&self, input: &Input, order: &Order) -> Result<Done> {
        self.session.stage.act(&self.session.eyes, self.tile, input, order)
    }

    fn press(&self, at: Point, button: Button, modifiers: &str, order: &Order) -> Result<Box<dyn Drag>> {
        Ok(Box::new(self.session.stage.press(self.tile, at, button, modifiers, order)?))
    }

    fn hover(&self, at: Point) -> Result<Route> {
        Ok(self.session.stage.hover(self.tile, at))
    }

    fn bring_forward(&self, window: i64) -> Result<Route> {
        let window = Window(window as isize);
        if self.session.stage.book.slot_of(window) != Some(self.tile.slot) {
            return failed("That window is not open any more.");
        }
        self.bring_to_front(window, false);
        Ok(Route::InPlace)
    }

    fn clipboard(&self) -> Result<String> {
        self.session.stage.boards.text(self.tile.slot)
    }

    fn set_clipboard(&self, text: &str) -> Result<()> {
        self.session.stage.boards.set_text(self.tile.slot, text)
    }

    fn clipboard_formats(&self) -> Option<Result<String>> {
        Some(self.session.stage.boards.formats(self.tile.slot))
    }

    fn copies(&self) -> u64 {
        self.session.stage.boards.copies(self.tile.slot)
    }

    fn launch(&self, program: &Program, order: &Order) -> Result<Launched> {
        self.start(program, order)
    }

    fn shot(&self) -> Result<Shot> {
        let pointer = || self.session.stage.pointer(self.tile).map(|(at, is_real)| (at, if is_real { Look::Now } else { Look::Arrow }));
        let picture = self.session.eyes.picture(self.tile.rect, pointer)?;
        let picture = if picture.size() == PICTURE { picture } else { picture.scaled(PICTURE, Scaling::Bicubic).map_err(from_windows)? };
        let cursor = pointer().map(|(at, _)| self.tile.to_agent(at)).unwrap_or_default();
        Ok(Shot { picture, cursor, route: Some(Route::InPlace) })
    }

    fn frame(&self, width: i32, quality: u32) -> Result<Vec<u8>> {
        let tile = self.tile.rect;
        let picture = self.session.eyes.picture(tile, || None)?;
        let size = Size { width, height: (width * tile.height / tile.width).max(1) };
        let picture = if size == picture.size() { picture } else { picture.scaled(size, Scaling::Bilinear).map_err(from_windows)? };
        picture.jpeg(quality).map_err(from_windows)
    }

    fn settle(&self, most: Duration) -> Result<()> {
        // A console's is larger, but as large as a letter too.
        let caret = Size { width: 3 * self.tile.scale / 100, height: 40 * self.tile.scale / 100 };
        self.session.eyes.settle(self.tile.rect, caret, most)
    }

    fn windows(&self) -> Result<Vec<WindowRow>> {
        let book = &self.session.stage.book;
        let mut windows: Vec<Facts> = book.windows(self.tile.slot).into_iter().filter(is_listed).collect();
        book.sort(self.tile.slot, &mut windows);
        Ok(windows.into_iter().map(|facts| self.row(facts)).collect())
    }

    fn glance(&self) -> Glance {
        let (slot, tile) = (self.tile.slot, self.tile.rect);
        let stage = &self.session.stage;
        let pointer = stage.pointer(self.tile);
        let cursor = pointer.map(|(at, _)| Point { x: at.x - tile.x, y: at.y - tile.y });
        let window = stage.book.front(slot).map(|front| front.title).filter(|title| !title.is_empty());
        let shape = pointer.map(|(_, is_real)| if is_real { input::shape() } else { "Arrow" });
        Glance { tile, cursor, window, has_keyboard: stage.book.slot_of(window::foreground()) == Some(slot), shape }
    }

    fn close(&self, kindly: bool) {
        let (slot, book) = (self.tile.slot, &self.session.stage.book);
        let ask_all = || {
            let windows = book.windows(slot);
            windows.iter().filter(|facts| is_listed(facts)).for_each(|facts| _ = window::close(facts.window));
        };
        let wait_until_empty = |ms: i64| {
            let start = ticks();
            while book.windows(slot).iter().any(is_listed) && ticks() - start < ms {
                sleep(50);
            }
        };
        if kindly {
            ask_all();
            wait_until_empty(KINDLY_MS);
        }
        book.jobs(slot).iter().for_each(|job| job.end());
        // Those of programs from outside. The programs themselves may have windows on other desks.
        sleep(50);
        ask_all();
        wait_until_empty(CLOSE_MS);
        self.session.forget(slot);
    }
}

impl WindowsScreen {
    fn row(&self, facts: Facts) -> WindowRow {
        let program = process::path(facts.process);
        let from_path = program.as_deref().and_then(|path| Path::new(path).file_stem()).map(|stem| stem.to_string_lossy().into_owned());
        WindowRow {
            process: from_path.or_else(|| process::name(facts.process)).unwrap_or_default(),
            title: facts.title,
            rect: self.tile.rect_to_agent(facts.rect),
            minimized: facts.minimized,
            handle: facts.window.0 as i64,
            program,
        }
    }
}
