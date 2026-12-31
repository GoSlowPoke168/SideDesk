//! Which window belongs to which desk. What Windows is asked for it is asked without holding the lock.

use super::kinds::{floats, is_folder, is_menu, is_seen, is_shared, is_shell, is_store_frame, takes_keys};
use super::whose::{ASK_MS, ASK_OWN_MS, Clues, Launch, Opener, Whose, decide, must_wait};
use crate::fault::{lock, wait};
use sidedesk_win::clock::ticks;
use sidedesk_win::job::Job;
use sidedesk_win::window::{self, Facts};
use sidedesk_win::{Point, Rect, Window, process, screen};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};

/// Something that is copied belongs to the desk that acted last, unless that is this long ago.
const COPIED_MS: i64 = 10_000;
/// So long after its first window a program is still opening its others, such as the one behind a splash screen.
const OPENING_MS: i64 = 5000;

struct Known {
    /// Windows gives handles out again, so both have to fit.
    process: u32,
    /// None when nothing but its position says whose it is.
    slot: Option<i32>,
    /// Since when it could be seen. Store apps' windows are there before that.
    shown: i64,
    was_visible: bool,
    /// Whose it is will be asked again.
    is_unsure: bool,
}

#[derive(Default)]
struct Pages {
    tiles: BTreeMap<i32, Rect>,
    jobs: Vec<(i32, Arc<Job>)>,
    known: HashMap<Window, Known>,
    launches: Vec<Launch>,
    last_launch: u64,
    /// Processes that a launch got its window from, the desks, and when.
    opened: Vec<(u32, i32, i64)>,
    /// When a launch got its window last. Another can follow.
    answered: Option<i64>,
    /// The desks that have acted and when, each once, the last one at the end.
    actions: Vec<(i32, i64)>,
    /// The same for what can open a window.
    asks: Vec<(i32, i64)>,
    /// The window of each desk that had the keyboard last, or is to have it next.
    front: HashMap<i32, Window>,
    /// The window that was launched last, until the desk's next key or click.
    next: HashMap<i32, Window>,
}

#[derive(Default)]
pub struct Book {
    pages: Mutex<Pages>,
    changed: Condvar,
}

impl Pages {
    fn acted_last(&self, now: i64) -> Option<i32> {
        let (slot, at) = self.actions.last()?;
        (now - at < COPIED_MS).then_some(*slot)
    }

    /// The desks with windows of a process, each once.
    fn desks_of(&self, process: u32) -> Vec<i32> {
        let mut slots: Vec<i32> = self.known.values().filter(|known| known.process == process).filter_map(|known| known.slot).collect();
        slots.sort_unstable();
        slots.dedup();
        slots
    }

    fn known(&self, window: Window, process: u32) -> Option<i32> {
        self.known.get(&window).filter(|known| known.process == process)?.slot
    }

    fn at(&self, rect: Rect) -> Option<i32> {
        let middle = Point { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
        self.tiles.iter().find(|(_, tile)| tile.has(middle)).map(|(slot, _)| *slot)
    }

    fn slot_of(&self, facts: &Facts) -> Option<i32> {
        // One that isn't decided yet may lie anywhere, mostly on the first desk.
        let is_unsure = self.known.get(&facts.window).is_some_and(|known| known.process == facts.process && known.is_unsure);
        if is_unsure || is_shell(&facts.class) {
            return None;
        }
        self.known(facts.window, facts.process).or_else(|| self.known(facts.owner, facts.process)).or_else(|| self.at(facts.rect))
    }
}

/// The desk of a window that was shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub whose: Whose,
    /// It has just opened, or it has only now become clear whose it is.
    pub is_new: bool,
    pub first_seen: i64,
}

/// A launch that waits for its window.
pub struct Expecting<'a> {
    book: &'a Book,
    id: u64,
}

impl Expecting<'_> {
    /// Whether it needn't wait for another launch, whose window could be taken for this one's. It counts as started then.
    pub fn may_start(&self) -> bool {
        let (mut pages, now) = (lock(&self.book.pages), ticks());
        let Some(n) = pages.launches.iter().position(|launch| launch.id == self.id) else { return true };
        let (earlier, rest) = pages.launches.split_at_mut(n);
        if must_wait(&rest[0], earlier, now) {
            return false;
        }
        (rest[0].at, rest[0].has_started) = (now, true);
        true
    }

    /// Nothing will come any more.
    pub fn give_up(self) {
        lock(&self.book.pages).launches.retain(|launch| launch.id != self.id);
        self.book.changed.notify_all();
    }

    /// Nothing of what was started runs any more, so only another program can open the window.
    pub fn has_ended(&self) {
        lock(&self.book.pages).launches.iter_mut().filter(|launch| launch.id == self.id).for_each(|launch| launch.is_outside = true);
    }
}

impl Book {
    pub fn open(&self, slot: i32, tile: Rect) {
        lock(&self.pages).tiles.insert(slot, tile);
    }

    /// Forgets everything about the desk.
    pub fn close(&self, slot: i32) {
        let mut pages = lock(&self.pages);
        pages.tiles.remove(&slot);
        pages.known.retain(|_, known| known.slot != Some(slot));
        pages.launches.retain(|launch| launch.slot != slot);
        pages.opened.retain(|(_, of, _)| *of != slot);
        pages.actions.retain(|(of, _)| *of != slot);
        pages.asks.retain(|(of, _)| *of != slot);
        pages.front.remove(&slot);
        pages.next.remove(&slot);
        let jobs = std::mem::take(&mut pages.jobs);
        let (gone, stay) = jobs.into_iter().partition(|(of, _)| *of == slot);
        pages.jobs = stay;
        drop(pages);
        // Dropping a job ends what is still in it, which shouldn't happen under the lock.
        drop::<Vec<_>>(gone);
    }

    pub fn tile(&self, slot: i32) -> Option<Rect> {
        lock(&self.pages).tiles.get(&slot).copied()
    }

    pub fn tiles(&self) -> Vec<Rect> {
        lock(&self.pages).tiles.values().copied().collect()
    }

    /// False when the desk has closed.
    pub fn add_job(&self, slot: i32, job: Arc<Job>) -> bool {
        let mut pages = lock(&self.pages);
        if !pages.tiles.contains_key(&slot) {
            return false;
        }
        // Those whose programs have all ended say nothing any more. One that somebody else has may be about to get its first.
        pages.jobs.retain(|(_, job)| !job.is_empty() || Arc::strong_count(job) > 1);
        pages.jobs.push((slot, job));
        true
    }

    pub fn jobs(&self, slot: i32) -> Vec<Arc<Job>> {
        lock(&self.pages).jobs.iter().filter(|(of, _)| *of == slot).map(|(_, job)| job.clone()).collect()
    }

    /// `line`: what is started, word for word.
    pub fn expect(&self, slot: i32, names: Vec<String>, line: &str, opener: Opener) -> Expecting<'_> {
        let (mut pages, at) = (lock(&self.pages), ticks());
        pages.launches.retain(|launch| at - launch.at < ASK_OWN_MS);
        pages.last_launch += 1;
        let id = pages.last_launch;
        let is_outside = opener != Opener::Itself;
        pages.launches.push(Launch { id, slot, at, names, line: line.into(), opener, is_outside, has_started: false });
        Expecting { book: self, id }
    }

    /// `can_open`: such an action can open a window.
    pub fn acted(&self, slot: i32, can_open: bool) {
        let mut pages = lock(&self.pages);
        let now = ticks();
        let note = |list: &mut Vec<(i32, i64)>| {
            list.retain(|(of, _)| *of != slot);
            list.push((slot, now));
        };
        note(&mut pages.actions);
        if can_open {
            note(&mut pages.asks);
        }
    }

    pub fn has_acted(&self, slot: i32, within_ms: i64) -> bool {
        lock(&self.pages).actions.iter().any(|(of, at)| *of == slot && ticks() - at < within_ms)
    }

    /// Whether a window that was first seen then can be the answer to anything that was done on a desk, though nobody can say to what.
    pub fn may_be_answer(&self, first_seen: i64) -> bool {
        let pages = lock(&self.pages);
        let mut causes = pages.asks.iter().map(|(_, at)| *at).chain(pages.launches.iter().map(|launch| launch.at));
        causes.any(|at| first_seen - at < ASK_OWN_MS) || pages.answered.is_some_and(|at| first_seen - at < ASK_MS)
    }

    /// Notes a window that has just been shown, and says whose it is when that is known by more than its position.
    pub fn shown(&self, facts: &Facts) -> Shown {
        let (now, window) = (ticks(), facts.window);
        let (jobs, has_launches) = {
            let pages = lock(&self.pages);
            (pages.jobs.clone(), !pages.launches.is_empty())
        };
        let started = jobs.iter().find(|(_, job)| job.has(facts.process)).map(|(slot, _)| *slot);
        let app = if has_launches && is_store_frame(&facts.class) { window::app_in_frame(window) } else { None };
        let path = if has_launches { process::path(app.unwrap_or(facts.process)).unwrap_or_default() } else { String::new() };
        let mut pages = lock(&self.pages);
        let before = pages.known.get(&window).filter(|known| known.process == facts.process);
        let is_visible = facts.visible && !facts.cloaked;
        let was_visible = before.is_some_and(|before| before.was_visible);
        let first_seen = before.filter(|_| was_visible || !is_visible).map_or(now, |before| before.shown);
        let whose = match before {
            Some(Known { slot: Some(slot), .. }) => Whose::Desk(*slot),
            _ if is_shell(&facts.class) => Whose::Nobody,
            _ => decide(&Clues {
                now,
                first_seen,
                owner: pages.known.get(&facts.owner).and_then(|owner| owner.slot),
                started,
                title: facts.title.clone(),
                program: Path::new(&path).file_stem().unwrap_or_default().to_string_lossy().into_owned(),
                floats: floats(facts),
                is_dialog: !facts.sizable,
                is_shared: is_shared(&facts.class),
                is_folder: is_folder(&facts.class),
                is_visible,
                opening: pages.opened.iter().find(|(of, _, at)| *of == facts.process && now - at < OPENING_MS).map(|(_, slot, _)| *slot),
                place: pages.at(facts.rect),
                neighbours: pages.desks_of(facts.process),
                launches: pages.launches.iter().filter(|launch| launch.has_started).cloned().collect(),
                asks: pages.asks.clone(),
            }),
        };
        let is_new = before.is_none_or(|before| before.is_unsure);
        let slot = if let Whose::Desk(slot) = whose { Some(slot) } else { None };
        let known =
            Known { process: facts.process, slot, shown: first_seen, was_visible: was_visible || is_visible, is_unsure: whose == Whose::Unsure };
        pages.known.insert(window, known);
        if is_seen(facts) && !floats(facts) {
            // It has its window now.
            let waiting = pages.launches.len();
            pages.launches.retain(|launch| Some(launch.slot) != slot || !launch.has_started);
            if pages.launches.len() < waiting {
                pages.answered = Some(now);
                pages.opened.retain(|(_, _, at)| now - at < OPENING_MS);
                if let Some(slot) = slot.filter(|_| !is_shared(&facts.class)) {
                    pages.opened.push((facts.process, slot, now));
                }
            }
        }
        drop(pages);
        self.changed.notify_all();
        Shown { whose, is_new, first_seen }
    }

    /// Windows about which more may be known now.
    pub fn unsure(&self) -> Vec<Window> {
        let mut windows: Vec<(i64, Window)> =
            lock(&self.pages).known.iter().filter(|(_, known)| known.is_unsure).map(|(window, known)| (known.shown, *window)).collect();
        windows.sort_unstable_by_key(|(shown, _)| *shown);
        windows.into_iter().map(|(_, window)| window).collect()
    }

    pub fn gone(&self, window: Window) {
        let mut pages = lock(&self.pages);
        if pages.known.remove(&window).is_some() {
            pages.front.retain(|_, front| *front != window);
            pages.next.retain(|_, next| *next != window);
            drop(pages);
            self.changed.notify_all();
        }
    }

    /// Until some window was shown or has gone, or the time is over.
    pub fn wait(&self, ms: u64) {
        drop(wait(&self.changed, lock(&self.pages), ms));
    }

    /// The desk that did something last, unless that is long ago.
    pub fn acted_last(&self) -> Option<i32> {
        lock(&self.pages).acted_last(ticks())
    }

    /// The desk that has started a process, or that has all of its windows.
    pub fn slot_of_process(&self, process: u32) -> Option<i32> {
        let jobs = lock(&self.pages).jobs.clone();
        let started = jobs.iter().find(|(_, job)| job.has(process)).map(|(slot, _)| *slot);
        started.or_else(|| match lock(&self.pages).desks_of(process)[..] {
            [slot] => Some(slot),
            _ => None,
        })
    }

    /// The desk of a window for a better reason than its position. Cheap, also for parts of windows, which nobody knows.
    pub fn known_slot(&self, window: Window) -> Option<i32> {
        let process = {
            let pages = lock(&self.pages);
            pages.known.get(&window).filter(|known| known.slot.is_some())?.process
        };
        (window::process(window) == Some(process)).then(|| lock(&self.pages).known(window, process)).flatten()
    }

    pub fn slot_of(&self, window: Window) -> Option<i32> {
        let process = window::process(window)?;
        if let Some(slot) = lock(&self.pages).known(window, process) {
            return Some(slot);
        }
        let facts = window::facts(window)?;
        lock(&self.pages).slot_of(&facts)
    }

    /// The desk's windows that Windows counts as visible, the one on top first.
    pub fn windows(&self, slot: i32) -> Vec<Facts> {
        let others: HashMap<Window, u32> = {
            let pages = lock(&self.pages);
            pages.known.iter().filter(|(_, known)| known.slot.is_some_and(|of| of != slot)).map(|(window, known)| (*window, known.process)).collect()
        };
        let is_others = |window: &Window| others.get(window).is_some_and(|process| window::process(*window) == Some(*process));
        let facts: Vec<Facts> = window::all().into_iter().filter(|window| !is_others(window)).filter_map(window::facts).collect();
        let pages = lock(&self.pages);
        facts.into_iter().filter(|facts| pages.slot_of(facts) == Some(slot)).collect()
    }

    /// Those of them that were first shown after this moment.
    pub fn windows_since(&self, slot: i32, since: i64) -> Vec<Facts> {
        let windows = self.windows(slot);
        let pages = lock(&self.pages);
        windows.into_iter().filter(|facts| pages.known.get(&facts.window).is_some_and(|known| known.shown >= since)).collect()
    }

    pub fn menus(&self, slot: i32) -> Vec<Facts> {
        self.windows(slot).into_iter().filter(is_menu).collect()
    }

    /// The window that gets the desk's keys.
    pub fn front(&self, slot: i32) -> Option<Facts> {
        let mut windows = self.windows(slot);
        self.sort(slot, &mut windows);
        windows.into_iter().find(takes_keys)
    }

    /// Puts the desk's front window first.
    pub fn sort(&self, slot: i32, windows: &mut [Facts]) {
        let last = {
            let pages = lock(&self.pages);
            pages.next.get(&slot).or(pages.front.get(&slot)).copied()
        };
        windows.sort_by_key(|facts| (facts.minimized, Some(facts.window) != last || !takes_keys(facts)));
    }

    pub fn set_front(&self, slot: i32, window: Window) {
        lock(&self.pages).front.insert(slot, window);
    }

    /// A new window of a desk that acts without the real keyboard. Windows doesn't say that it is in front, though the agent sees it
    /// there. True when it now gets the desk's keys.
    pub fn opened_behind(&self, slot: i32, facts: &Facts) -> bool {
        let is_front = takes_keys(facts);
        if is_front {
            self.set_front(slot, facts.window);
        }
        is_front
    }

    pub fn set_next(&self, slot: i32, window: Window) {
        lock(&self.pages).next.insert(slot, window);
    }

    pub fn has_next(&self, slot: i32) -> bool {
        lock(&self.pages).next.contains_key(&slot)
    }

    pub fn take_next(&self, slot: i32) -> Option<Window> {
        lock(&self.pages).next.remove(&slot)
    }

    /// A window got the keyboard.
    pub fn foreground(&self, window: Window) {
        if let Some(slot) = self.slot_of(window) {
            self.set_front(slot, window);
        }
    }

    /// No window but the shell's lies in what this part leaves of the screen.
    pub fn is_free_outside(&self, part: Rect) -> bool {
        let whole = screen::whole();
        let is_beyond = |facts: &Facts| {
            let middle = Point { x: facts.rect.x + facts.rect.width / 2, y: facts.rect.y + facts.rect.height / 2 };
            is_seen(facts) && !is_shell(&facts.class) && whole.has(middle) && !part.has(middle)
        };
        !window::all().into_iter().filter_map(window::facts).any(|facts| is_beyond(&facts))
    }
}

#[cfg(test)]
mod tests {
    use super::super::kinds::tests::{popup, usual};
    use super::*;
    use sidedesk_shared::tiling::tile_of;

    fn book() -> Book {
        let book = Book::default();
        (0..3).for_each(|slot| book.open(slot, tile_of(slot, 100)));
        book
    }

    /// From a process that nobody has, so that no job can have it.
    fn outside(handle: isize) -> Facts {
        Facts { process: u32::MAX, ..usual(handle) }
    }

    fn show(book: &Book, facts: &Facts) -> Option<i32> {
        if let Whose::Desk(slot) = book.shown(facts).whose { Some(slot) } else { None }
    }

    fn start<'a>(book: &'a Book, slot: i32, name: &str, opener: Opener) -> Expecting<'a> {
        let launch = book.expect(slot, vec![name.into()], name, opener);
        assert!(launch.may_start());
        launch
    }

    fn expect(book: &Book, slot: i32) -> Expecting<'_> {
        start(book, slot, "x.exe", Opener::Windows)
    }

    fn frame(handle: isize, title: &str, cloaked: bool) -> Facts {
        Facts { class: "ApplicationFrameWindow".into(), title: title.into(), cloaked, ..outside(handle) }
    }

    fn slot_of(book: &Book, facts: &Facts) -> Option<i32> {
        lock(&book.pages).slot_of(facts)
    }

    #[test]
    fn a_window_from_outside_belongs_to_the_launch_that_waits_for_one() {
        let book = book();
        book.acted(0, true);
        let expecting = expect(&book, 1);
        assert_eq!(show(&book, &outside(1)), Some(1));
        // That launch has its window now, so the next is due to the last action.
        assert_eq!(show(&book, &Facts { process: u32::MAX - 1, ..usual(2) }), Some(0));
        expecting.give_up();
        assert_eq!(show(&book, &Facts { class: "Shell_TrayWnd".into(), ..outside(3) }), None);
    }

    #[test]
    fn a_menu_does_not_count_as_the_window_of_a_launch() {
        let book = book();
        let _expecting = expect(&book, 1);
        assert_eq!(show(&book, &Facts { process: u32::MAX, ..popup("#32768") }), None);
        assert_eq!(show(&book, &outside(6)), Some(1));
    }

    #[test]
    fn a_window_between_two_launches_waits_until_one_of_them_has_its_own() {
        let book = book();
        let _both = (expect(&book, 0), start(&book, 2, "work", Opener::Itself));
        // Windows puts it on the first desk, which mustn't take it for its own.
        let between = Facts { title: String::new(), rect: Rect::new(300, 300, 400, 300), ..outside(1) };
        let told = |facts: &Facts| {
            let shown = book.shown(facts);
            (shown.whose, shown.is_new)
        };
        assert_eq!((told(&between), book.unsure(), slot_of(&book, &between)), ((Whose::Unsure, true), vec![Window(1)], None));
        assert_eq!(show(&book, &Facts { title: "work".into(), process: u32::MAX - 1, ..usual(2) }), Some(2));
        assert_eq!((told(&between), book.unsure()), ((Whose::Desk(0), true), vec![]));
        assert_eq!((told(&between), slot_of(&book, &between)), ((Whose::Desk(0), false), Some(0)));
    }

    #[test]
    fn frames_of_store_apps_get_a_desk_when_they_can_be_seen() {
        let book = book();
        let _both = (start(&book, 1, "calc.exe", Opener::Itself), start(&book, 2, "ms-settings:", Opener::Windows));
        for handle in [1, 2] {
            assert_eq!(book.shown(&frame(handle, "", true)).whose, Whose::Unsure);
        }
        assert_eq!(show(&book, &frame(1, "Settings", false)), Some(2));
        assert_eq!(show(&book, &frame(2, "Calculator", false)), Some(1));
        // The same app twice: each gets one, and at once.
        let _twice = (start(&book, 1, "calc.exe", Opener::Itself), start(&book, 2, "calc.exe", Opener::Itself));
        for handle in [3, 4] {
            assert_eq!(book.shown(&frame(handle, "Calculator", true)).whose, Whose::Unsure);
        }
        assert_eq!((show(&book, &frame(3, "Calculator", false)), show(&book, &frame(4, "Calculator", false))), (Some(1), Some(2)));
    }

    #[test]
    fn a_folder_waits_until_the_one_before_has_its_window() {
        let book = book();
        let folder = |handle| Facts { class: "CabinetWClass".into(), title: String::new(), ..outside(handle) };
        let _first = start(&book, 1, "a", Opener::Explorer);
        let second = book.expect(2, vec!["b".into()], "b", Opener::Explorer);
        let _console = start(&book, 0, "cmd.exe", Opener::Itself);
        assert!(!second.may_start());
        assert_eq!(show(&book, &folder(1)), Some(1));
        assert!(second.may_start());
        assert_eq!(show(&book, &folder(2)), Some(2));
        // One that gives up lets the next go on.
        let first = start(&book, 1, "a", Opener::Explorer);
        let second = book.expect(2, vec!["b".into()], "b", Opener::Explorer);
        assert!(!second.may_start());
        first.give_up();
        assert!(second.may_start());
    }

    #[test]
    fn a_launch_that_waits_keeps_its_place_when_its_desk_gets_a_window() {
        let book = book();
        let _first = start(&book, 1, "a", Opener::Explorer);
        let second = book.expect(2, vec!["b".into()], "b", Opener::Explorer);
        let _own = start(&book, 2, "editor.exe", Opener::Itself);
        assert_eq!(show(&book, &Facts { title: "Editor".into(), ..outside(1) }), Some(2));
        assert!(!second.may_start() && lock(&book.pages).launches.len() == 2);
    }

    #[test]
    fn a_program_that_has_just_opened_gets_its_next_window_there() {
        let book = book();
        let _both = (start(&book, 1, "other.exe", Opener::Itself), start(&book, 2, "paint.exe", Opener::Itself));
        assert_eq!(show(&book, &Facts { title: "Paint".into(), ..outside(1) }), Some(2));
        book.gone(Window(1));
        assert_eq!(show(&book, &Facts { title: "Untitled".into(), ..outside(2) }), Some(2));
        // Also when no launch waits any more.
        book.gone(Window(2));
        assert_eq!(show(&book, &Facts { title: "Other".into(), process: u32::MAX - 1, ..usual(3) }), Some(1));
        assert_eq!(show(&book, &Facts { title: "Untitled".into(), ..outside(4) }), Some(2));
    }

    #[test]
    fn a_job_that_has_no_program_yet_is_kept() {
        let book = book();
        let new = || Arc::new(Job::new().unwrap());
        let (first, second) = (new(), new());
        assert!(book.add_job(0, first.clone()) && book.add_job(1, second.clone()) && !book.add_job(9, new()));
        assert_eq!((book.jobs(0).len(), book.jobs(1).len()), (1, 1));
        drop(first);
        assert!(book.add_job(2, new()));
        assert_eq!((book.jobs(0).len(), book.jobs(1).len()), (0, 1));
    }

    #[test]
    fn what_may_be_an_answer() {
        let book = book();
        let now = ticks();
        assert!(!book.may_be_answer(now), "nothing was done");
        book.acted(1, false);
        assert!(!book.may_be_answer(now), "scrolling opens nothing");
        let launch = expect(&book, 0);
        assert!(book.may_be_answer(ticks() + ASK_OWN_MS - 1000) && !book.may_be_answer(ticks() + ASK_OWN_MS));
        // It has its window, and another can follow.
        show(&book, &outside(1));
        assert!(book.may_be_answer(ticks() + ASK_MS - 1000) && !book.may_be_answer(ticks() + ASK_MS));
        launch.give_up();
        book.acted(2, true);
        assert!(book.may_be_answer(ticks() + ASK_OWN_MS - 1000) && book.may_be_answer(now - 60_000), "since then something was done");
    }

    #[test]
    fn scrolling_opens_no_windows() {
        let book = book();
        book.acted(1, true);
        book.acted(2, false);
        assert_eq!((show(&book, &outside(1)), book.acted_last()), (Some(1), Some(2)));
    }

    #[test]
    fn a_window_that_opens_without_the_keyboard_gets_the_next_keys() {
        let book = book();
        let first = |windows: &[Facts]| {
            let mut windows = windows.to_vec();
            book.sort(1, &mut windows);
            windows[0].window
        };
        let (main, find) = (usual(1), usual(2));
        book.set_front(1, main.window);
        assert_eq!(first(&[find.clone(), main.clone()]), main.window);
        // A tooltip or a menu doesn't take them.
        assert!(!book.opened_behind(1, &popup("#32768")) && first(&[find.clone(), main.clone()]) == main.window);
        assert!(book.opened_behind(1, &find) && first(&[main.clone(), find.clone()]) == find.window);
        // What was launched goes before.
        book.set_next(1, main.window);
        assert_eq!(first(&[find, main]), Window(1));
    }

    #[test]
    fn dialogs_and_later_windows_of_a_program_stay_with_it() {
        let book = book();
        _ = expect(&book, 2);
        assert_eq!(show(&book, &outside(1)), Some(2));
        book.acted(0, true);
        assert_eq!(show(&book, &Facts { owner: Window(1), process: u32::MAX - 1, ..usual(2) }), Some(2));
        assert_eq!(show(&book, &Facts { sizable: false, ..outside(3) }), Some(2));
        assert_eq!(show(&book, &outside(6)), Some(0), "a click there opened it");
        // Explorer has the windows of all desks.
        assert_eq!(show(&book, &Facts { class: "CabinetWClass".into(), ..outside(4) }), Some(0));
    }

    #[test]
    fn position_counts_only_when_nothing_else_is_known() {
        let book = book();
        let there = Facts { rect: Rect::new(1800, 300, 400, 300), ..outside(1) };
        assert_eq!((show(&book, &there), slot_of(&book, &there)), (None, Some(1)));
        assert_eq!(slot_of(&book, &Facts { rect: Rect::new(20_000, 0, 400, 300), ..outside(9) }), None);
        _ = expect(&book, 0);
        assert_eq!((show(&book, &there), slot_of(&book, &there)), (Some(0), Some(0)), "shown again, now for a reason");
    }

    #[test]
    fn nothing_known_of_a_closed_window_is_kept() {
        let book = book();
        _ = expect(&book, 0);
        book.shown(&outside(1));
        book.set_front(0, Window(1));
        book.gone(Window(1));
        assert!(lock(&book.pages).known.is_empty() && lock(&book.pages).front.is_empty());
        // The end can be missed: a handle of another process is another window.
        _ = expect(&book, 0);
        book.shown(&outside(1));
        let other = Facts { process: 5, rect: Rect::new(1800, 300, 400, 300), ..usual(1) };
        assert_eq!(slot_of(&book, &other), Some(1));
        book.close(0);
        assert!(lock(&book.pages).known.is_empty() && book.tile(0).is_none());
    }

    #[test]
    fn the_front_window_comes_first_while_it_can_have_the_keys() {
        let book = book();
        let mut windows = vec![usual(1), usual(2), Facts { minimized: true, ..usual(3) }];
        let order = |windows: &[Facts]| windows.iter().map(|facts| facts.window.0).collect::<Vec<_>>();
        book.set_front(0, Window(2));
        book.sort(0, &mut windows);
        assert_eq!(order(&windows), [2, 1, 3]);
        // One that was launched goes before it until the next key.
        book.set_next(0, Window(1));
        book.sort(0, &mut windows);
        assert_eq!((order(&windows), book.take_next(0), book.take_next(0)), (vec![1, 2, 3], Some(Window(1)), None));
        book.sort(0, &mut windows);
        assert_eq!(order(&windows), [2, 1, 3]);
        let mut windows = vec![usual(1), Facts { enabled: false, ..usual(2) }];
        book.sort(0, &mut windows);
        assert_eq!(order(&windows), [1, 2]);
    }
}
