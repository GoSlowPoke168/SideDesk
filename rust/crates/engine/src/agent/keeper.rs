//! Keeps windows on their desk after they have opened. "Maximized" is a window that fills its desk, since for Windows it would be
//! one that fills the screen with all desks. Times are given in, so that it can be tested.

use super::kinds::{floats, is_menu, is_shell};
use super::placing::{inside, is_full_screen, place, smaller, under};
use crate::fault::{lock, wait};
use sidedesk_win::clock::ticks;
use sidedesk_win::window::Facts;
use sidedesk_win::{Point, Rect, Size, Window};
use std::collections::HashMap;
use std::sync::{Condvar, Mutex};

/// A program that undoes a correction does so at once, or in its next timer. Who presses Maximize again is slower.
const UNDONE_MS: i64 = 500;
/// While nobody has done anything on the desk, so that only the program can be the reason. Programs' timers are faster.
const UNDONE_ALONE_MS: i64 = 5000;
/// More than any program needs that only arranges itself while it starts.
const IN_A_ROW: u32 = 12;
/// Long enough for a window that moves by itself to arrive. Doubled each time while the program goes on, up to half a minute.
const REST_MS: i64 = 1000;
const LONGEST_REST_MS: i64 = 30_000;
/// In full screen it covers all desks meanwhile, and browsers insist each time that something touches their window.
const COVERED_REST_MS: i64 = 100;
/// A program may hide a window right after minimizing it, and then means it.
const MINIMIZED_MS: i64 = 300;
/// How long a program may take to carry out a fix before it is ordered again.
const ORDERED_MS: i64 = 1000;
/// Until a window that the mouse moves is looked at again.
const HELD_MS: i64 = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    Place(Rect),
    /// The same for a window in full screen.
    Cover(Rect),
    /// Neither maximized nor minimized any more, and there.
    Show(Rect),
    /// From minimized to where it was.
    Restore,
}

/// What there is to know about a window at the moment.
pub struct Look<'a> {
    pub facts: &'a Facts,
    /// Where it was before it was maximized.
    pub usual: Option<Rect>,
    pub tile: Rect,
    /// It has just opened, and these are the places of all desks.
    pub new_among: Option<&'a [Rect]>,
    /// Its desk has just done something, so it may be the agent that wants it so.
    pub is_wanted: bool,
    /// This desk holds a button of the mouse down, and where the pointer is.
    pub is_held: bool,
    pub pointer: Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Full {
    /// It was told to fill its desk and hasn't been seen since.
    Ordered,
    /// How it does so: a console, for example, only takes whole lines.
    At(Rect),
}

#[derive(Default)]
struct One {
    /// Windows gives handles out again, so this has to fit too.
    process: u32,
    /// The size to go back to from filling the desk.
    smaller: Option<Rect>,
    full: Option<Full>,
    /// It was maximized with this usual place, and has been told what to do about it.
    ordered: Option<(Option<Rect>, i64)>,
    /// Since when it has been minimized.
    minimized: Option<i64>,
    fight: Fight,
}

/// Against a program that moves its window back again and again.
#[derive(Default)]
struct Fight {
    last: i64,
    in_a_row: u32,
    /// How many rests there have been, and when the last one ends.
    rests: u32,
    until: i64,
}

impl Fight {
    /// The end of the rest that the window has now.
    fn rests_until(&self, now: i64) -> Option<i64> {
        (now < self.until).then_some(self.until)
    }

    fn corrected(&mut self, now: i64, is_wanted: bool, fix: Fix) {
        if now - self.last.max(self.until) > if is_wanted { UNDONE_MS } else { UNDONE_ALONE_MS } {
            (self.in_a_row, self.rests) = (0, 0);
        }
        (self.last, self.in_a_row) = (now, self.in_a_row + 1);
        if self.in_a_row == IN_A_ROW {
            let rest = (REST_MS << self.rests.min(10)).min(LONGEST_REST_MS);
            self.until = now + if matches!(fix, Fix::Cover(_)) { COVERED_REST_MS } else { rest };
            (self.in_a_row, self.rests) = (0, self.rests + 1);
        }
    }
}

impl One {
    fn is_full(&self, rect: Rect, tile: Rect) -> bool {
        rect == tile || self.full == Some(Full::At(rect))
    }

    /// Pressing Maximize fills the desk, and pressing it again goes back.
    fn maximized(&mut self, look: &Look, now: i64) -> Option<Fix> {
        if self.ordered.is_some_and(|(usual, at)| usual == look.usual && now - at < ORDERED_MS) {
            return None;
        }
        self.ordered = Some((look.usual, now));
        let tile = look.tile;
        let was_full = look.usual.is_some_and(|usual| self.is_full(usual, tile));
        if was_full && look.is_wanted {
            self.full = None;
            return Some(Fix::Show(self.smaller.map_or(smaller(tile), |rect| inside(rect, tile, look.facts.sizable))));
        }
        if let Some(usual) = look.usual.filter(|_| !was_full) {
            self.smaller = Some(place(&Facts { rect: usual, ..look.facts.clone() }, tile, look.new_among).unwrap_or(usual));
        }
        self.full = Some(Full::Ordered);
        Some(Fix::Show(tile))
    }

    fn usual(&mut self, look: &Look, is_dropped: bool) -> Option<Fix> {
        self.ordered = None;
        let (rect, tile) = (look.facts.rect, look.tile);
        match self.full {
            Some(Full::Ordered) => self.full = Some(Full::At(rect)),
            // Dragged by its title bar at its full size.
            Some(Full::At(full)) if is_dropped && rect != full && rect.size() == full.size() => {
                self.full = None;
                let size = self.smaller.unwrap_or(smaller(tile)).size();
                let small = Rect { y: rect.y, ..under(look.pointer, size, rect) };
                return Some(Fix::Place(inside(small, tile, look.facts.sizable)));
            }
            Some(Full::At(full)) if rect != full => self.full = None,
            _ => {}
        }
        let right = place(look.facts, tile, look.new_among)?;
        if self.full.is_some() {
            self.full = Some(Full::Ordered);
        }
        Some(if is_full_screen(look.facts, tile) { Fix::Cover(right) } else { Fix::Place(right) })
    }
}

#[derive(Default)]
struct State {
    windows: HashMap<Window, One>,
    /// The mouse is moving or resizing this one.
    moving: Option<Window>,
    /// Those to look at again, and when.
    owed: HashMap<Window, i64>,
}

impl State {
    fn fix(&mut self, look: &Look, is_dropped: bool, now: i64) -> Option<Fix> {
        let facts = look.facts;
        if !facts.visible || facts.cloaked || is_shell(&facts.class) {
            return None;
        }
        let one = self.windows.entry(facts.window).or_default();
        if one.process != facts.process {
            *one = One { process: facts.process, ..One::default() };
        }
        let is_moving = self.moving == Some(facts.window);
        // Programs can also move a window themselves while the mouse drags it.
        if look.is_held && !is_dropped && look.new_among.is_none() && !floats(facts) {
            self.owed.entry(facts.window).or_insert(now + HELD_MS);
            return None;
        }
        if is_moving {
            self.moving = None;
        }
        if let Some(until) = one.fight.rests_until(now) {
            self.owed.insert(facts.window, until);
            return None;
        }
        let since = if facts.minimized { *one.minimized.get_or_insert(now) } else { now };
        if !facts.minimized {
            one.minimized = None;
        } else if now - since < MINIMIZED_MS {
            self.owed.insert(facts.window, since + MINIMIZED_MS);
            return None;
        }
        let fix = if facts.minimized {
            Some(Fix::Restore)
        } else if floats(facts) {
            // The rest of a menu couldn't be reached; anything else that floats may stand where it wants.
            let right = inside(facts.rect, look.tile, false);
            (is_menu(facts) && right != facts.rect).then_some(Fix::Place(right))
        } else if facts.maximized {
            one.maximized(look, now)
        } else {
            one.usual(look, is_moving || is_dropped)
        };
        if let Some(fix) = fix {
            one.fight.corrected(now, look.is_wanted, fix);
        }
        fix
    }

    /// In how many ms the first one is due.
    fn next(&self, now: i64) -> Option<i64> {
        self.owed.values().min().map(|at| (at - now).max(0))
    }

    fn due(&mut self, now: i64) -> Vec<Window> {
        self.owed.extract_if(|_, at| *at <= now).map(|(window, _)| window).collect()
    }
}

#[derive(Default)]
pub struct Keeper {
    state: Mutex<State>,
    changed: Condvar,
}

impl Keeper {
    /// `is_dropped`: the mouse has just let go of it.
    pub fn fix(&self, look: &Look, is_dropped: bool) -> Option<Fix> {
        let mut state = lock(&self.state);
        let owed = state.owed.len();
        let fix = state.fix(look, is_dropped, ticks());
        if state.owed.len() > owed {
            self.changed.notify_all();
        }
        fix
    }

    pub fn moving(&self, window: Window) {
        lock(&self.state).moving = Some(window);
    }

    pub fn gone(&self, window: Window) {
        let mut state = lock(&self.state);
        state.windows.remove(&window);
        state.owed.remove(&window);
        state.moving = state.moving.filter(|moving| *moving != window);
    }

    /// The size that a window which fills its desk gets when it is dragged. None when it doesn't fill it.
    pub fn smaller(&self, facts: &Facts, tile: Rect) -> Option<Size> {
        let state = lock(&self.state);
        let one = state.windows.get(&facts.window).filter(|one| one.process == facts.process);
        let is_full = facts.rect == tile || one.is_some_and(|one| one.is_full(facts.rect, tile));
        is_full.then(|| one.and_then(|one| one.smaller).unwrap_or(smaller(tile)).size())
    }

    /// Those that should be looked at again, after waiting for one, but not longer than this.
    pub fn due(&self, most_ms: i64) -> Vec<Window> {
        let mut state = lock(&self.state);
        let next = state.next(ticks()).map_or(most_ms, |next| next.min(most_ms));
        if next > 0 {
            state = wait(&self.changed, state, next as u64);
        }
        state.due(ticks())
    }
}

#[cfg(test)]
mod tests {
    use super::super::kinds::tests::{popup, usual};
    use super::*;
    use sidedesk_shared::tiling::tile_of;

    const PLACE: Rect = Rect::new(300, 200, 600, 400);

    /// A window as Windows would treat it, which carries out what the keeper says.
    struct Desk {
        state: State,
        facts: Facts,
        /// Where Windows would put it when it is not maximized any more.
        normal: Rect,
        now: i64,
        is_held: bool,
        is_wanted: bool,
    }

    impl Desk {
        fn new() -> Desk {
            let facts = Facts { rect: PLACE, ..usual(1) };
            Desk { state: State::default(), facts, normal: PLACE, now: 0, is_held: false, is_wanted: true }
        }

        fn look(&mut self, is_dropped: bool) -> Option<Fix> {
            let look = Look {
                facts: &self.facts,
                usual: self.facts.maximized.then_some(self.normal),
                tile: tile_of(0, 100),
                new_among: None,
                is_wanted: self.is_wanted,
                is_held: self.is_held,
                pointer: Point { x: 840, y: 500 },
            };
            self.now += 10;
            self.state.fix(&look, is_dropped, self.now)
        }

        fn obey(&mut self, fix: Option<Fix>) {
            match fix {
                Some(Fix::Place(rect) | Fix::Cover(rect) | Fix::Show(rect)) => {
                    (self.facts.rect, self.facts.maximized, self.facts.minimized, self.normal) = (rect, false, false, rect);
                }
                Some(Fix::Restore) => self.facts.minimized = false,
                None => {}
            }
        }

        fn maximize(&mut self) {
            (self.normal, self.facts.maximized, self.facts.rect) = (self.facts.rect, true, Rect::new(-8, -8, 4816, 3196));
            let fix = self.look(false);
            // Windows tells of it more than once, before the program has done anything about it.
            assert_eq!(self.look(false), None);
            self.obey(fix);
            assert_eq!(self.look(false), None);
        }
    }

    #[test]
    fn maximizing_fills_the_desk_and_goes_back() {
        let mut desk = Desk::new();
        for _ in 0..5 {
            desk.maximize();
            assert_eq!(desk.facts.rect, tile_of(0, 100));
            desk.maximize();
            assert_eq!(desk.facts.rect, PLACE);
            desk.now += 5000;
        }
        // One that was always full gets three quarters.
        let mut desk = Desk::new();
        desk.facts.rect = tile_of(0, 100);
        desk.maximize();
        assert_eq!(desk.facts.rect, smaller(tile_of(0, 100)));
        // A program that does it by itself doesn't mean the smaller size.
        let mut desk = Desk::new();
        desk.is_wanted = false;
        desk.maximize();
        desk.maximize();
        assert_eq!(desk.facts.rect, tile_of(0, 100));
    }

    #[test]
    fn full_screen_covers_the_desk_and_leaves_what_was() {
        let mut desk = Desk::new();
        desk.maximize();
        let (tile, before) = (tile_of(0, 100), desk.facts.clone());
        for _ in 0..3 {
            desk.facts = Facts { has_caption: false, sizable: false, rect: Rect::new(0, 0, 3240, 1188), ..before.clone() };
            let fix = desk.look(false);
            assert_eq!(fix, Some(Fix::Cover(tile)));
            desk.obey(fix);
            assert_eq!(desk.look(false), None);
            // The browser brings back its frame and its place.
            desk.facts = before.clone();
            assert_eq!(desk.look(false), None);
        }
        // One that insists again and again is never left alone for long.
        let mut last = desk.now;
        for _ in 0..200 {
            desk.facts = Facts { has_caption: false, sizable: false, rect: Rect::new(0, 0, 3240, 1188), ..before.clone() };
            if let Some(fix) = desk.look(false) {
                assert!(desk.now - last <= COVERED_REST_MS + 20, "{}", desk.now - last);
                last = desk.now;
                desk.obey(Some(fix));
            }
        }
        assert!(desk.now - last <= COVERED_REST_MS);
        desk.facts = before;
        desk.now += LONGEST_REST_MS;
        desk.maximize();
        assert_eq!(desk.facts.rect, PLACE);
    }

    #[test]
    fn a_console_that_only_takes_whole_lines_goes_back_too() {
        let mut desk = Desk::new();
        desk.maximize();
        let mut desk = Desk { state: State::default(), facts: Facts { rect: PLACE, ..usual(1) }, ..desk };
        (desk.normal, desk.facts.maximized) = (PLACE, true);
        assert_eq!(desk.look(false), Some(Fix::Show(tile_of(0, 100))));
        let snapped = Rect::new(120, 120, 1434, 892);
        desk.obey(Some(Fix::Show(snapped)));
        assert_eq!(desk.look(false), None);
        desk.maximize();
        assert_eq!(desk.facts.rect, PLACE);
    }

    #[test]
    fn what_leaves_the_desk_is_brought_back_but_not_for_ever() {
        let mut desk = Desk::new();
        let outside = Rect::new(1200, 700, 600, 400);
        let mut fixes = 0;
        let mut fight = |desk: &mut Desk| {
            for _ in 0..50 {
                desk.facts.rect = outside;
                let fix = desk.look(false);
                fixes += u32::from(fix == Some(Fix::Place(Rect::new(960, 620, 600, 400))));
                desk.obey(fix);
            }
            fixes
        };
        assert_eq!(fight(&mut desk), IN_A_ROW);
        assert!(desk.state.due(desk.now).is_empty());
        // Later it is looked at again, though nothing happens to it, and rests for longer.
        desk.now = desk.state.owed[&Window(1)];
        assert_eq!(desk.state.due(desk.now), [Window(1)]);
        assert_eq!(fight(&mut desk), 2 * IN_A_ROW);
        assert!(desk.state.owed[&Window(1)] > desk.now + REST_MS);
        // Peace ends that.
        desk.now += LONGEST_REST_MS;
        assert_eq!(fight(&mut desk), 3 * IN_A_ROW);
        assert!(desk.state.owed[&Window(1)] < desk.now + REST_MS);
        desk.now += LONGEST_REST_MS;
        for _ in 0..40 {
            // As someone who moves it, or presses Maximize again and again.
            desk.now += UNDONE_MS;
            desk.facts.rect = outside;
            let fix = desk.look(false);
            assert!(fix.is_some());
            desk.obey(fix);
        }
        // A program that does so once a second, while nobody else touches it.
        desk.now += LONGEST_REST_MS;
        desk.is_wanted = false;
        let mut seconds = 0;
        for _ in 0..300 {
            desk.now += 1000;
            desk.facts.rect = outside;
            let fix = desk.look(false);
            seconds += u32::from(fix.is_some());
            desk.obey(fix);
        }
        assert!((30..150).contains(&seconds), "{seconds}");
        // Another window with the same handle has nothing to do with that.
        let mut desk = Desk { facts: Facts { process: 11, ..desk.facts.clone() }, ..desk };
        desk.facts.rect = PLACE;
        assert_eq!(desk.look(false), None);
        assert_eq!(desk.state.windows[&Window(1)].fight.in_a_row, 0);
    }

    #[test]
    fn nothing_interferes_with_the_mouse() {
        let mut desk = Desk::new();
        desk.state.moving = Some(Window(1));
        desk.is_held = true;
        desk.facts.rect = Rect::new(1300, 800, 600, 400);
        assert_eq!((desk.look(false), desk.state.next(desk.now)), (None, Some(HELD_MS)));
        // Also when Windows never says that the move has ended.
        desk.is_held = false;
        assert_eq!(desk.look(false), Some(Fix::Place(Rect::new(960, 620, 600, 400))));
        assert_eq!(desk.state.moving, None);
    }

    #[test]
    fn a_full_window_that_was_dragged_gets_smaller() {
        let mut desk = Desk::new();
        desk.maximize();
        let tile = tile_of(0, 100);
        // By its title bar, half across it.
        desk.facts.rect = Rect { x: tile.x + 100, y: tile.y + 50, ..tile };
        let fix = desk.look(true);
        let Some(Fix::Place(rect)) = fix else { panic!("{fix:?}") };
        assert_eq!((rect.size(), rect.y), (PLACE.size(), tile.y + 50));
        assert!(rect.has(Point { x: 840, y: tile.y + 50 }));
        // By its edge: it is just resized, and Maximize fills the desk again.
        let mut desk = Desk::new();
        desk.maximize();
        desk.facts.rect = Rect { width: 1000, ..tile };
        assert_eq!(desk.look(true), None);
        desk.maximize();
        assert_eq!(desk.facts.rect, tile);
        desk.maximize();
        assert_eq!(desk.facts.rect, Rect { width: 1000, ..tile });
    }

    #[test]
    fn nothing_stays_minimized() {
        let mut desk = Desk::new();
        // Windows tells of the change of place at once.
        (desk.facts.minimized, desk.facts.rect) = (true, Rect::new(-32000, -32000, 160, 28));
        assert_eq!((desk.look(false), desk.look(false)), (None, None));
        assert_eq!(desk.state.next(desk.now), Some(MINIMIZED_MS - 10));
        desk.now += MINIMIZED_MS;
        assert_eq!(desk.state.due(desk.now), [Window(1)]);
        let fix = desk.look(false);
        assert_eq!(fix, Some(Fix::Restore));
        desk.obey(fix);
        desk.facts.rect = PLACE;
        assert_eq!(desk.look(false), None);
        // The next time counts anew, and one that hides meanwhile means it.
        desk.facts.minimized = true;
        assert_eq!(desk.look(false), None);
        desk.now += MINIMIZED_MS;
        desk.facts.visible = false;
        assert_eq!(desk.look(false), None);
    }

    #[test]
    fn menus_are_moved_and_other_things_that_float_are_not() {
        let mut desk = Desk::new();
        desk.facts = Facts { rect: Rect::new(1500, 900, 200, 300), ..popup("#32768") };
        assert_eq!(desk.look(false), Some(Fix::Place(Rect::new(1360, 720, 200, 300))));
        desk.facts = Facts { rect: Rect::new(1500, 900, 200, 300), transparent: true, ..popup("tooltips_class32") };
        assert_eq!(desk.look(false), None);
        desk.facts = Facts { rect: Rect::new(0, 0, 4800, 48), class: "Shell_TrayWnd".into(), ..usual(9) };
        assert_eq!(desk.look(false), None);
    }
}
