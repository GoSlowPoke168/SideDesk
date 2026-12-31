//! A clipboard for every desk, though the session has only one. What a program copies is kept for its desk at once, and what a
//! desk has is put into the session's clipboard when it is that desk's turn.

use super::book::Book;
use crate::fault::{Result, failed, lock, wait};
use sidedesk_win::clipboard::{self, Bell, Board, Content};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::window;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Condvar, Mutex};

const AGAIN_MS: u32 = 50;
/// How often a clipboard that somebody holds is tried before its content is given up.
const TRIES: u32 = 60;
/// For a turn. A clipboard that takes longer stops only what wants to paste.
const TURN_MS: i64 = 500;
const ANSWER_MS: i64 = 1000;
/// Until a program has done what a chord asked it for.
const CHORD_MS: i64 = 300;
const NOT_THERE: &str = "The clipboard is in use by another program at the moment, so nothing was pasted. Try again.";

/// The session's clipboard; in tests a pretended one.
trait Clip {
    /// Another one after every change.
    fn number(&self) -> u32;
    /// What is there was put there by this program.
    fn is_ours(&self) -> bool;
    /// With the process that has put it there. None while it can't be read.
    fn take(&self) -> Option<(Content, Option<u32>)>;
    /// The number after it.
    fn give(&self, content: &Content) -> Option<u32>;
}

impl Clip for Board {
    fn number(&self) -> u32 {
        clipboard::number()
    }

    fn is_ours(&self) -> bool {
        Board::is_ours(self)
    }

    fn take(&self) -> Option<(Content, Option<u32>)> {
        let owner = self.owner();
        // One that hangs would be waited for with the clipboard open.
        if owner.is_some_and(|owner| window::exists(owner) && !window::responds(owner, 300)) {
            return None;
        }
        let content = Board::take(self)?;
        // Another one may have come meanwhile, and this content would be kept for the wrong desk.
        (self.owner() == owner).then(|| (content, owner.and_then(window::process)))
    }

    fn give(&self, content: &Content) -> Option<u32> {
        Board::give(self, content)
    }
}

#[derive(Default)]
struct State {
    kept: HashMap<i32, Content>,
    /// How often programs have copied something.
    copies: HashMap<i32, u64>,
    /// The desk whose turn it is.
    wanted: Option<i32>,
    /// The desk whose content is in the session's clipboard.
    there: Option<i32>,
    /// It is there as it was kept, not as its program has put it there.
    is_given: bool,
    /// The number of the change that has been dealt with last.
    seen: u32,
    /// What agents have written and the thread hasn't put in its place yet.
    written: Vec<(i32, Content)>,
    tries: u32,
    /// Where the last chord pasted, and when. The program may still be reading.
    pasted: Option<(i32, i64)>,
    /// How often the thread was asked for something, and how many of those times it has answered.
    asked: u64,
    done: u64,
}

impl State {
    /// Whether what a program has just been told to paste would be replaced now.
    fn is_being_pasted(&self, now: i64) -> bool {
        self.pasted.is_some_and(|(slot, at)| {
            let is_other = self.wanted.is_some_and(|wanted| wanted != slot && self.there != Some(wanted));
            now - at < CHORD_MS && (is_other || self.written.iter().any(|(of, _)| *of == slot))
        })
    }
}

/// Before a chord that pastes. `reads`: how often programs had read what this program put there, if it did.
pub struct Paste {
    slot: i32,
    reads: Option<u64>,
}

#[derive(Default)]
pub struct Boards {
    state: Mutex<State>,
    changed: Condvar,
    /// None while nobody looks after the clipboard.
    bell: Mutex<Option<Bell>>,
}

impl Boards {
    /// Does all that is done with the session's clipboard, on this thread. Returns when Windows doesn't let it.
    pub fn run(&self, book: &Book) {
        let whose = |process: Option<u32>| process.and_then(|process| book.slot_of_process(process)).or_else(|| book.acted_last());
        let work = |board: &Board| {
            let is_done = catch_unwind(AssertUnwindSafe(|| self.work(board, &whose))).unwrap_or(true);
            (!is_done).then_some(AGAIN_MS)
        };
        clipboard::run(|bell| *lock(&self.bell) = Some(bell), work);
        *lock(&self.bell) = None;
    }

    /// Deals with all that has happened. False when it has to be tried again. `whose` tells the desk of a process. The clipboard is
    /// used without the lock: a program can be slow to hand over what it has copied.
    fn work(&self, clip: &dyn Clip, whose: &dyn Fn(Option<u32>) -> Option<i32>) -> bool {
        let asked = lock(&self.state).asked;
        if !self.save(clip, whose) {
            return false;
        }
        let next = {
            let mut state = lock(&self.state);
            if state.is_being_pasted(ticks()) {
                return false;
            }
            // After what was copied before.
            for (slot, content) in std::mem::take(&mut state.written) {
                state.kept.insert(slot, content);
                state.there = state.there.filter(|there| *there != slot);
            }
            let next = state.wanted.filter(|wanted| state.there != Some(*wanted));
            next.map(|slot| (slot, state.kept.get(&slot).cloned().unwrap_or_default()))
        };
        if let Some((slot, content)) = next {
            let Some(number) = clip.give(&content) else { return false };
            let mut state = lock(&self.state);
            (state.seen, state.there, state.is_given) = (number, Some(slot), true);
        }
        lock(&self.state).done = asked;
        self.changed.notify_all();
        true
    }

    /// Keeps what a program has copied, for its desk. False when it can't be read yet.
    fn save(&self, clip: &dyn Clip, whose: &dyn Fn(Option<u32>) -> Option<i32>) -> bool {
        let number = clip.number();
        if number == lock(&self.state).seen {
            return true;
        }
        if clip.is_ours() {
            lock(&self.state).seen = number;
            return true;
        }
        let taken = clip.take();
        let mut state = lock(&self.state);
        let Some((content, process)) = taken else {
            state.tries += 1;
            let is_hopeless = state.tries >= TRIES;
            if is_hopeless {
                (state.seen, state.there, state.tries) = (number, None, 0);
            }
            return is_hopeless;
        };
        drop(state);
        let slot = whose(process);
        state = lock(&self.state);
        if let Some(slot) = slot {
            state.kept.insert(slot, content);
            *state.copies.entry(slot).or_default() += 1;
        }
        (state.seen, state.there, state.is_given, state.tries) = (number, slot, false, 0);
        true
    }

    /// Asks the thread for something and waits until it has done it. False when it takes longer.
    fn ask(&self, ms: i64, what: impl FnOnce(&mut State)) -> bool {
        let Some(bell) = *lock(&self.bell) else { return false };
        let mine = {
            let mut state = lock(&self.state);
            what(&mut state);
            state.asked += 1;
            state.asked
        };
        bell.ring();
        let until = ticks() + ms;
        let mut state = lock(&self.state);
        while state.done < mine {
            let left = until - ticks();
            if left <= 0 {
                return false;
            }
            state = wait(&self.changed, state, left as u64);
        }
        true
    }

    /// It is this desk's turn now.
    pub fn switch_to(&self, slot: i32) {
        if lock(&self.bell).is_none() {
            return;
        }
        let is_there = {
            let state = lock(&self.state);
            state.wanted == Some(slot) && state.there == Some(slot) && state.seen == clipboard::number()
        };
        if !is_there {
            self.ask(TURN_MS, |state| state.wanted = Some(slot));
        }
    }

    /// Before a chord that pastes: nothing of another desk may be there.
    pub fn before_paste(&self, slot: i32) -> Result<Paste> {
        // Given anew, so that Windows says when the program reads it. What a program of this desk has put there says more than
        // what is kept, and stays.
        let is_done = self.ask(ANSWER_MS, |state| {
            state.wanted = Some(slot);
            state.there = state.there.filter(|_| !state.is_given);
        });
        let state = lock(&self.state);
        if !is_done || state.there != Some(slot) {
            return failed(NOT_THERE);
        }
        Ok(Paste { slot, reads: state.is_given.then(clipboard::reads) })
    }

    /// The next action may count on it that the text is there.
    pub fn wait_until_pasted(&self, paste: Paste) {
        let start = ticks();
        lock(&self.state).pasted = Some((paste.slot, start));
        while paste.reads.is_some_and(|before| clipboard::reads() == before) && ticks() - start < CHORD_MS {
            sleep(5);
        }
    }

    /// After a chord that copies. `before` is the clipboard's number before it.
    pub fn wait_until_copied(&self, before: u32) {
        let start = ticks();
        while clipboard::number() == before && ticks() - start < CHORD_MS {
            sleep(5);
        }
    }

    fn kept<T>(&self, slot: i32, what: impl FnOnce(&Content) -> T) -> Result<T> {
        if lock(&self.bell).is_none() {
            return failed("Windows doesn't let SideDesk use the clipboard at the moment.");
        }
        // Something that was copied a moment ago may not be kept yet. When that can't be read, what was there before counts.
        self.ask(ANSWER_MS, |_| ());
        Ok(what(lock(&self.state).kept.get(&slot).unwrap_or(&Content::default())))
    }

    pub fn copies(&self, slot: i32) -> u64 {
        lock(&self.state).copies.get(&slot).copied().unwrap_or_default()
    }

    pub fn text(&self, slot: i32) -> Result<String> {
        self.kept(slot, Content::text)
    }

    pub fn formats(&self, slot: i32) -> Result<String> {
        self.kept(slot, Content::list)
    }

    pub fn set_text(&self, slot: i32, text: &str) -> Result<()> {
        let content = Content::of_text(text);
        if lock(&self.bell).is_none() {
            return failed("Windows doesn't let SideDesk use the clipboard at the moment.");
        }
        // Even when the thread is still waiting for a program, nothing is lost: it does this next.
        self.ask(ANSWER_MS, |state| state.written.push((slot, content)));
        Ok(())
    }

    /// The desk has closed.
    pub fn forget(&self, slot: i32) {
        let mut state = lock(&self.state);
        state.kept.remove(&slot);
        state.copies.remove(&slot);
        state.written.retain(|(of, _)| *of != slot);
        state.wanted = state.wanted.filter(|wanted| *wanted != slot);
        state.pasted = state.pasted.filter(|(of, _)| *of != slot);
        state.there = state.there.filter(|there| *there != slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Processes belong to the desk of the same number.
    #[derive(Default)]
    struct Paper {
        number: Cell<u32>,
        content: RefCell<Content>,
        /// None: it is ours.
        owner: Cell<Option<u32>>,
        is_busy: Cell<bool>,
    }

    impl Paper {
        fn copy(&self, process: u32, text: &str) {
            self.number.set(self.number.get() + 1);
            self.owner.set(Some(process));
            *self.content.borrow_mut() = Content::of_text(text);
        }
    }

    impl Clip for Paper {
        fn number(&self) -> u32 {
            self.number.get()
        }

        fn is_ours(&self) -> bool {
            self.owner.get().is_none()
        }

        fn take(&self) -> Option<(Content, Option<u32>)> {
            (!self.is_busy.get()).then(|| (self.content.borrow().clone(), self.owner.get()))
        }

        fn give(&self, content: &Content) -> Option<u32> {
            if self.is_busy.get() {
                return None;
            }
            // As Windows does it: closing it can count as one more change.
            self.number.set(self.number.get() + 2);
            self.owner.set(None);
            content.clone_into(&mut self.content.borrow_mut());
            Some(self.number.get() - 1)
        }
    }

    struct Test {
        boards: Boards,
        paper: Paper,
    }

    impl Test {
        fn new() -> Test {
            Test { boards: Boards::default(), paper: Paper::default() }
        }

        fn work(&self) -> bool {
            self.boards.work(&self.paper, &|process| process.map(|process| process as i32).filter(|slot| *slot < 90))
        }

        fn turn(&self, slot: i32) -> String {
            lock(&self.boards.state).wanted = Some(slot);
            assert!(self.work());
            self.paper.content.borrow().text()
        }

        fn kept(&self, slot: i32) -> Option<String> {
            lock(&self.boards.state).kept.get(&slot).map(Content::text)
        }
    }

    #[test]
    fn each_desk_pastes_its_own() {
        let test = Test::new();
        test.turn(0);
        test.paper.copy(0, "from 0");
        assert_eq!(test.turn(1), "", "nothing of the other desk");
        test.paper.copy(1, "from 1");
        assert_eq!([test.turn(0), test.turn(1), test.turn(0)], ["from 0", "from 1", "from 0"]);
        // Its own news about that is no copy.
        assert!(test.work() && test.kept(0).as_deref() == Some("from 0"));
    }

    #[test]
    fn a_copy_belongs_to_the_desk_of_its_program() {
        let test = Test::new();
        test.turn(1);
        lock(&test.boards.state).written.push((1, Content::of_text("mine")));
        assert!(test.work() && test.paper.content.borrow().text() == "mine");
        // A page of desk 2 copies by itself, or late, while desk 1 has the turn.
        test.paper.copy(2, "late");
        assert!(test.work());
        assert_eq!((test.kept(2).as_deref(), test.paper.content.borrow().text().as_str()), (Some("late"), "mine"));
        assert_eq!(test.turn(2), "late");
        // Of a program that belongs nowhere: the next turn puts its own there again.
        test.paper.copy(99, "strange");
        assert_eq!(test.turn(2), "late");
    }

    #[test]
    fn only_what_programs_copy_is_counted() {
        let test = Test::new();
        let copies = || [0, 1].map(|slot| test.boards.copies(slot));
        test.turn(0);
        lock(&test.boards.state).written.push((0, Content::of_text("written")));
        assert!(test.work() && test.work());
        assert_eq!([test.turn(1), test.turn(0)], ["", "written"]);
        assert_eq!(copies(), [0, 0], "all of that was SideDesk");
        test.paper.copy(0, "one");
        assert!(test.work() && test.work());
        assert_eq!(copies(), [1, 0]);
        // The same once more, and one by a page of the other desk, which hasn't the turn.
        test.paper.copy(0, "one");
        test.work();
        test.paper.copy(1, "two");
        test.work();
        (0..4).for_each(|turn| _ = test.turn(turn % 2));
        assert_eq!(copies(), [2, 1]);
        // Of a program that belongs nowhere.
        test.paper.copy(99, "strange");
        test.work();
        assert_eq!(copies(), [2, 1]);
        test.boards.forget(0);
        assert_eq!(copies(), [0, 1]);
    }

    #[test]
    fn what_a_program_has_put_there_stays_while_its_desk_goes_on() {
        let test = Test::new();
        test.turn(0);
        test.paper.copy(0, "rich");
        let number = test.paper.number();
        test.turn(0);
        assert_eq!((test.paper.number(), test.paper.is_ours()), (number, false));
        assert!(!lock(&test.boards.state).is_given);
    }

    #[test]
    fn a_program_may_finish_reading_what_it_pastes() {
        let test = Test::new();
        test.turn(0);
        test.paper.copy(0, "mine");
        test.turn(0);
        lock(&test.boards.state).pasted = Some((0, ticks()));
        // The next desk has to wait, and so has a new text for this one.
        lock(&test.boards.state).wanted = Some(1);
        assert!(!test.work() && test.paper.content.borrow().text() == "mine");
        lock(&test.boards.state).wanted = Some(0);
        assert!(test.work(), "nothing changes for the desk itself");
        lock(&test.boards.state).written.push((0, Content::of_text("next")));
        assert!(!test.work() && test.paper.content.borrow().text() == "mine");
        lock(&test.boards.state).pasted = Some((0, ticks() - CHORD_MS));
        assert_eq!((test.turn(0), test.turn(1)), ("next".into(), String::new()));
    }

    #[test]
    fn a_clipboard_that_is_held_costs_nothing() {
        let test = Test::new();
        test.turn(0);
        test.paper.copy(0, "kept");
        test.paper.is_busy.set(true);
        lock(&test.boards.state).wanted = Some(1);
        assert!(!test.work() && !test.work());
        test.paper.is_busy.set(false);
        assert_eq!((test.turn(1), test.turn(0)), (String::new(), "kept".into()));
        // One that never lets go loses only its own content.
        test.paper.copy(0, "lost");
        test.paper.is_busy.set(true);
        (0..TRIES).for_each(|_| assert!(!test.work() || lock(&test.boards.state).there.is_none()));
        test.paper.is_busy.set(false);
        assert_eq!(test.turn(0), "kept");
    }

    #[test]
    fn what_was_written_comes_after_what_was_copied() {
        let test = Test::new();
        test.turn(0);
        test.paper.copy(0, "copied");
        lock(&test.boards.state).written.push((0, Content::of_text("written")));
        assert!(test.work());
        assert_eq!((test.kept(0).as_deref(), test.paper.content.borrow().text().as_str()), (Some("written"), "written"));
        test.boards.forget(0);
        assert_eq!((test.kept(0), test.turn(0)), (None, String::new()));
    }

    #[test]
    fn without_its_thread_nothing_waits() {
        let boards = Boards::default();
        boards.switch_to(1);
        assert!(boards.before_paste(1).is_err() && boards.text(1).is_err() && boards.set_text(1, "x").is_err());
    }
}
