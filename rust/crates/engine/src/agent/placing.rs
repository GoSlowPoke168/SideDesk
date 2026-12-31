//! Where a window should be, so that all of it is on its desk.

use sidedesk_win::window::Facts;
use sidedesk_win::{Point, Rect, Size};

/// Without any frame and as large as the screen, as browsers are with F11 and for a video.
pub fn is_full_screen(window: &Facts, tile: Rect) -> bool {
    !window.sizable && !window.has_caption && window.rect.width >= tile.width && window.rect.height >= tile.height
}

/// Where a window belongs. None when it is right as it is. `new_among`: it has just opened, and these are the places of all desks.
pub fn place(window: &Facts, tile: Rect, new_among: Option<&[Rect]>) -> Option<Rect> {
    if is_full_screen(window, tile) {
        return (window.rect != tile).then_some(tile);
    }
    let rect = match new_among {
        Some(tiles) if window.owner.is_none() => from_corner(window.rect, tile, tiles),
        _ => window.rect,
    };
    let right = inside(rect, tile, window.sizable);
    (right != window.rect).then_some(right)
}

/// Moved, and made smaller when it has to be and can be. A size that fits stays.
pub fn inside(rect: Rect, tile: Rect, sizable: bool) -> Rect {
    let (width, height) = if sizable { (rect.width.min(tile.width), rect.height.min(tile.height)) } else { (rect.width, rect.height) };
    // One that is too large keeps its top left corner, with the title bar, on the desk.
    let x = rect.x.min(tile.right() - width).max(tile.x);
    let y = rect.y.min(tile.bottom() - height).max(tile.y);
    Rect::new(x, y, width, height)
}

/// Three quarters of the desk, in its middle.
pub fn smaller(tile: Rect) -> Rect {
    Rect::new(tile.x + tile.width / 8, tile.y + tile.height / 8, tile.width * 3 / 4, tile.height * 3 / 4)
}

/// A window that filled `full` and is dragged at this point of its title bar gets its smaller size there, as Windows does it.
pub fn under(at: Point, size: Size, full: Rect) -> Rect {
    // The buttons on the right stay beside the pointer.
    let buttons = full.width / 9;
    let offset = (at.x - full.x) * size.width / full.width.max(1);
    Rect::new(at.x - offset.min(size.width - buttons).max(0), full.y, size.width, size.height)
}

/// A program that chose a place itself knows nothing of desks: its place counts from the corner of the desk where it is, or of
/// the whole screen, and becomes the same place on its own desk.
fn from_corner(rect: Rect, tile: Rect, tiles: &[Rect]) -> Rect {
    let corner = Point { x: rect.x, y: rect.y };
    if tile.has(corner) {
        return rect;
    }
    // Counted from the corner of a screen of its own. On the first desk this can't be told from a place that was meant.
    if Rect::new(0, 0, tile.width, tile.height).has(corner) {
        return Rect { x: rect.x + tile.x, y: rect.y + tile.y, ..rect };
    }
    let other = tiles.iter().find(|other| other.has(corner)).copied().unwrap_or_default();
    Rect { x: rect.x - other.x + tile.x, y: rect.y - other.y + tile.y, ..rect }
}

#[cfg(test)]
mod tests {
    use super::super::kinds::tests::usual;
    use super::*;
    use sidedesk_shared::tiling::tile_of;
    use sidedesk_win::Window;

    fn placed(rect: Rect, slot: i32) -> Option<Rect> {
        let tiles = [0, 1, 2, 3].map(|slot| tile_of(slot, 100));
        place(&Facts { rect, ..usual(1) }, tiles[slot as usize], Some(&tiles))
    }

    #[test]
    fn a_place_counts_from_the_desks_corner() {
        assert_eq!(placed(Rect::new(30, 40, 600, 400), 1), Some(Rect::new(1710, 160, 600, 400)));
        assert_eq!(placed(Rect::new(200, 200, 600, 400), 1), Some(Rect::new(1880, 320, 600, 400)));
        assert_eq!(placed(Rect::new(200, 200, 600, 400), 3), Some(Rect::new(320, 1340, 600, 400)));
        assert_eq!(placed(Rect::new(200, 200, 600, 400), 0), None);
        // On another desk's place: the same spot on its own.
        assert_eq!(placed(Rect::new(1780, 220, 600, 400), 0), Some(Rect::new(220, 220, 600, 400)));
        assert_eq!(placed(Rect::new(1780, 220, 600, 400), 1), None);
        // Another monitor of the user's, where the program was last.
        assert_eq!(placed(Rect::new(-1900, 50, 600, 400), 0), Some(Rect::new(120, 170, 600, 400)));
        // Later its place is its own, and only has to be on the desk.
        let moved = Facts { rect: Rect::new(100, 300, 600, 400), ..usual(1) };
        assert_eq!(place(&moved, tile_of(0, 100), None), Some(Rect::new(120, 300, 600, 400)));
    }

    #[test]
    fn all_of_it_is_on_the_desk() {
        assert_eq!(placed(Rect::new(1300, 800, 500, 350), 0), Some(Rect::new(1060, 670, 500, 350)));
        assert_eq!(placed(Rect::new(0, 0, 3000, 2000), 0), Some(tile_of(0, 100)));
        let tile = tile_of(0, 100);
        assert_eq!(inside(Rect::new(500, 500, 2000, 400), tile, false), Rect::new(120, 500, 2000, 400));
        let window = Facts { has_caption: false, sizable: false, rect: Rect::new(0, 0, 4800, 3228), ..usual(1) };
        assert_eq!(place(&window, tile, None), Some(tile));
    }

    #[test]
    fn a_full_window_gets_smaller_under_the_pointer() {
        let (tile, size) = (tile_of(0, 100), Size { width: 720, height: 500 });
        assert_eq!(under(Point { x: 120 + 720, y: 130 }, size, tile), Rect::new(480, 120, 720, 500));
        assert_eq!(under(Point { x: 120, y: 130 }, size, tile), Rect::new(120, 120, 720, 500));
        // Near the buttons of the title bar.
        let right = under(Point { x: 120 + 1300, y: 130 }, size, tile);
        assert_eq!(right.right() - (120 + 1300), 160);
        assert_eq!(smaller(tile), Rect::new(300, 232, 1080, 675));
    }

    #[test]
    fn a_dialog_stays_beside_its_window() {
        let tile = tile_of(1, 100);
        let dialog = Facts { owner: Window(3), rect: Rect::new(tile.x - 50, tile.y + 30, 300, 200), ..usual(2) };
        assert_eq!(place(&dialog, tile, Some(&[tile])), Some(Rect::new(tile.x, tile.y + 30, 300, 200)));
    }
}
