//! Where the desks lie on the session's screen.

use sidedesk_win::{Rect, Size};

/// Of a desk, in the agents' pixels.
pub const WIDTH: i32 = 1440;
pub const HEIGHT: i32 = 900;
pub const ROOM: i32 = 12;
/// In percent.
pub const STANDARD: i32 = 100;
pub const SHARP: i32 = 150;

const COLUMNS: i32 = 3;
const GAP: i32 = 120;
const TASKBAR: i32 = 48;

/// The place with this number (from 0) in the screen's pixels.
pub fn tile_of(slot: i32, scale: i32) -> Rect {
    let (x, y) = (GAP + slot % COLUMNS * (WIDTH + GAP), GAP + slot / COLUMNS * (HEIGHT + GAP));
    Rect::new(scaled(x, scale), scaled(y, scale), scaled(WIDTH, scale), scaled(HEIGHT, scale))
}

/// The screen that has room for the first `places` places, and at least for one.
pub fn screen_for(places: i32, scale: i32) -> Size {
    let places = places.clamp(1, ROOM);
    let (columns, rows) = (places.min(COLUMNS), (places + COLUMNS - 1) / COLUMNS);
    let (width, height) = (columns * (WIDTH + GAP) + GAP, rows * (HEIGHT + GAP) + GAP + TASKBAR);
    Size { width: scaled(width, scale), height: scaled(height, scale) }
}

fn scaled(length: i32, scale: i32) -> i32 {
    length * scale / 100
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_grows_by_columns_then_rows() {
        let size = |places, scale| {
            let size = screen_for(places, scale);
            (size.width, size.height)
        };
        assert_eq!([size(0, 100), size(1, 100), size(3, 100), size(4, 100)], [(1680, 1188), (1680, 1188), (4800, 1188), (4800, 2208)]);
        assert_eq!([size(1, 150), size(12, 150), size(13, 150)], [(2520, 1782), (7200, 6372), (7200, 6372)]);
    }

    #[test]
    fn every_place_is_on_the_screen_and_apart_from_the_others() {
        for scale in [STANDARD, SHARP] {
            for places in 1..=ROOM {
                let size = screen_for(places, scale);
                let tiles: Vec<Rect> = (0..places).map(|slot| tile_of(slot, scale)).collect();
                for (at, tile) in tiles.iter().enumerate() {
                    let around = tile.inflate(GAP * scale / 100);
                    assert!(Rect::new(0, 0, size.width, size.height).contains(around));
                    assert!(tiles.iter().enumerate().all(|(other, place)| other == at || !around.intersects(*place)));
                }
            }
        }
        assert_eq!(tile_of(4, 150), Rect::new(2520, 1710, 2160, 1350));
    }
}
