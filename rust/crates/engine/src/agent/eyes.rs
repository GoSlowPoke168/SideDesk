//! Looking at the session's screen, with one piece of memory for all pictures.

use crate::fault::{Result, failed, from_windows, lock};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::picture::{Grab, Look, Picture};
use sidedesk_win::{Point, Rect, Size, screen, wts};
use std::sync::Mutex;
use std::time::Duration;

const NO_SCREEN_MS: i64 = 15_000;
const STILL_MS: i64 = 200;
const LOOK_MS: u32 = 40;

#[derive(Default)]
pub struct Eyes(Mutex<Option<Grab>>);

/// Without one, Windows has nothing to show: it slept, is locked, or asks for something on its own desktop.
fn has_screen() -> bool {
    !wts::disconnected() && screen::input_desktop() == "Default"
}

impl Eyes {
    /// None when the screen can't be seen now.
    fn look<T>(&self, tile: Rect, pointer: Option<(Point, Look)>, use_it: impl FnOnce(&Grab) -> T) -> Result<Option<T>> {
        let size = Size { width: tile.width, height: tile.height };
        let mut memory = lock(&self.0);
        let grab = match &mut *memory {
            Some(grab) if grab.size() == size => grab,
            other => other.insert(Grab::new(size).map_err(from_windows)?),
        };
        if !has_screen() || !grab.take(Point { x: tile.x, y: tile.y }) {
            return Ok(None);
        }
        if let Some((at, look)) = pointer {
            grab.draw_pointer(Point { x: at.x - tile.x, y: at.y - tile.y }, look);
        }
        Ok(Some(use_it(grab)))
    }

    /// None when the screen can't be seen now.
    pub fn pixels(&self, tile: Rect) -> Option<Vec<u8>> {
        self.look(tile, None, |grab| grab.pixels().to_vec()).ok().flatten()
    }

    /// Whether more than a caret looks different now in this part of the desk. None when the screen can't be seen.
    pub fn differs(&self, tile: Rect, part: Rect, before: &[u8], caret: Size) -> Option<bool> {
        self.look(tile, None, |grab| differs(before, grab.pixels(), tile, part, caret)).ok().flatten()
    }

    /// Waits a while for a screen that is gone.
    pub fn picture(&self, tile: Rect, pointer: impl Fn() -> Option<(Point, Look)>) -> Result<Picture> {
        let start = ticks();
        loop {
            if let Some(picture) = self.look(tile, pointer(), Grab::picture)? {
                return picture.map_err(from_windows);
            }
            if ticks() - start > NO_SCREEN_MS {
                return failed(
                    "The desktop can't be seen right now. The PC is probably asleep or locked, or Windows is showing a security question. \
                     Try again in a minute.",
                );
            }
            sleep(250);
        }
    }

    /// Returns when nothing but a caret has moved for a moment, or when the time is over.
    pub fn settle(&self, tile: Rect, caret: Size, most: Duration) -> Result<()> {
        let mut last: Vec<u8> = Vec::new();
        let start = ticks();
        let mut still_since = start;
        loop {
            let moved = self.look(tile, None, |grab| {
                let moved = differs(&last, grab.pixels(), tile, tile, caret);
                if moved {
                    last.clear();
                    last.extend_from_slice(grab.pixels());
                }
                moved
            })?;
            let now = ticks();
            // Nothing to see isn't stillness.
            if moved != Some(false) {
                still_since = now;
            }
            if now - still_since >= STILL_MS || now - start >= most.as_millis() as i64 {
                return Ok(());
            }
            sleep(LOOK_MS);
        }
    }
}

/// Pictures of the desk, 4 bytes a pixel. Compares only what lies in `part`, which counts from the corner of the screen.
fn differs(before: &[u8], now: &[u8], tile: Rect, part: Rect, caret: Size) -> bool {
    let (left, right) = ((part.x - tile.x).clamp(0, tile.width) as usize, (part.right() - tile.x).clamp(0, tile.width) as usize);
    let (top, bottom) = ((part.y - tile.y).clamp(0, tile.height) as usize, (part.bottom() - tile.y).clamp(0, tile.height) as usize);
    if before.len() != now.len() {
        return true;
    }
    let row = |y: usize| (y * tile.width as usize + left) * 4..(y * tile.width as usize + right) * 4;
    let (mut first, mut last, mut rows) = (usize::MAX, 0, None);
    for y in top..bottom {
        let (old, new) = (&before[row(y)], &now[row(y)]);
        if old == new {
            continue;
        }
        let mut different = old.iter().zip(new).enumerate().filter(|(_, (old, new))| old != new).map(|(n, _)| n / 4);
        let from = different.next().unwrap_or_default();
        (first, last) = (first.min(from), last.max(different.next_back().unwrap_or(from)));
        rows = Some((rows.map_or(y, |(top, _)| top), y));
        if last - first >= caret.width as usize {
            return true;
        }
    }
    rows.is_some_and(|(top, bottom)| bottom - top >= caret.height as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caret_is_no_change_and_a_letter_is() {
        let tile = Rect::new(1000, 0, 100, 80);
        let part = Rect::new(1010, 10, 50, 60);
        let caret = Size { width: 3, height: 40 };
        let before = vec![0; 100 * 80 * 4];
        let with = |x: usize, y: usize, width: usize, height: usize| {
            let mut now = before.clone();
            (y..y + height).for_each(|y| now[(y * 100 + x) * 4..(y * 100 + x + width) * 4].fill(9));
            differs(&before, &now, tile, part, caret)
        };
        assert!(!with(0, 0, 0, 0) && !with(20, 20, 2, 16), "nothing, and a caret");
        assert!(with(20, 20, 8, 1) && with(20, 15, 1, 50), "a line, either way");
        assert!(!with(0, 0, 10, 80) && !with(60, 0, 40, 80), "beside the window");
        // A window that sticks out of the desk, and a desk that has another size now.
        assert!(!differs(&before, &before, tile, Rect::new(900, -50, 500, 500), caret) && differs(&before, &before[4..], tile, part, caret));
    }
}
