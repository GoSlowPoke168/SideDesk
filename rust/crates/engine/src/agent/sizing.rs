//! How large the session's screen should be: as small as the places in use allow, since every pixel costs memory.

use sidedesk_shared::tiling::screen_for;
use sidedesk_win::Size;
use std::collections::BTreeSet;

/// Windows sometimes ignores a change early in a session.
const SAY_AGAIN_MS: i64 = 2000;

pub struct Sizing {
    pub scale: i32,
    pub shrink_after_ms: i64,
    places: BTreeSet<i32>,
    too_large_since: Option<i64>,
    said: Option<(Size, i64)>,
}

pub fn covers(shown: Size, needed: Size) -> bool {
    shown.width >= needed.width && shown.height >= needed.height
}

impl Sizing {
    pub fn new(scale: i32) -> Sizing {
        Sizing { scale, shrink_after_ms: 60_000, places: BTreeSet::new(), too_large_since: None, said: None }
    }

    pub fn take(&mut self, slot: i32) {
        self.places.insert(slot);
        self.too_large_since = None;
    }

    pub fn give_back(&mut self, slot: i32) {
        self.places.remove(&slot);
    }

    pub fn needed(&self) -> Size {
        screen_for(self.places.last().map_or(1, |last| last + 1), self.scale)
    }

    /// The size that the screen should get now, if another than it has. `is_free` tells whether nothing is left outside a size.
    pub fn wish(&mut self, now: i64, shown: Size, is_free: impl FnOnce(Size) -> bool) -> Option<Size> {
        let needed = self.needed();
        if covers(shown, needed) {
            if shown == needed {
                (self.too_large_since, self.said) = (None, None);
                return None;
            }
            let since = *self.too_large_since.get_or_insert(now);
            if now - since < self.shrink_after_ms || !is_free(needed) {
                return None;
            }
        }
        if self.said.is_some_and(|(size, at)| size == needed && now - at < SAY_AGAIN_MS) {
            return None;
        }
        self.said = Some((needed, now));
        Some(needed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_grows_at_once_and_shrinks_later() {
        let mut sizing = Sizing::new(100);
        let one = screen_for(1, 100);
        assert_eq!(sizing.wish(0, one, |_| true), None);
        sizing.take(0);
        sizing.take(1);
        let two = screen_for(2, 100);
        assert_eq!(sizing.wish(100, one, |_| true), Some(two));
        assert_eq!(sizing.wish(1000, one, |_| true), None);
        assert_eq!(sizing.wish(2100, one, |_| true), Some(two), "said again when nothing came of it");
        assert_eq!(sizing.wish(2200, two, |_| true), None);
        sizing.give_back(1);
        assert_eq!(sizing.wish(3000, two, |_| true), None);
        assert_eq!(sizing.wish(62_999, two, |_| true), None);
        assert_eq!(sizing.wish(63_000, two, |_| false), None, "a window is still there");
        assert_eq!(sizing.wish(63_500, two, |_| true), Some(one));
    }

    #[test]
    fn a_new_desk_starts_the_wait_anew() {
        let mut sizing = Sizing::new(150);
        sizing.take(4);
        assert_eq!(sizing.needed(), screen_for(5, 150));
        sizing.give_back(4);
        let five = screen_for(5, 150);
        assert_eq!(sizing.wish(0, five, |_| true), None);
        sizing.take(0);
        assert_eq!(sizing.wish(60_000, five, |_| true), None);
        assert_eq!(sizing.wish(120_000, five, |_| true), Some(screen_for(1, 150)));
    }
}
