//! Whether a program has read the input it was sent. When the keyboard goes to another desk before that, what is left is lost.

use sidedesk_win::clock::{Precise, sleep};
use sidedesk_win::reading::{self, Threads};
use sidedesk_win::{Window, window};
use std::cell::Cell;
use std::time::Instant;

/// Most programs read within a few ms. One that takes no message for this long hangs, and others shouldn't have to wait for it.
const HANGS_MS: i64 = 300;
/// Notepad takes a letter with each picture of the screen, so 16 ms for three messages. This leaves half as much again.
const MESSAGE_MS: i64 = 8;
const LONGEST_MS: i64 = 4000;
/// Where two threads have to do with the input, they pass it on in ways of their own, and are done when both have rested for this
/// long. Between two letters Notepad rests for up to 29 ms.
const REST_MS: i64 = 70;
/// A thread that only waits for something else in the middle of a message doesn't answer so quickly.
const QUICK_MS: i64 = 10;
/// A program can paint of its own accord between two messages, which looks the same once.
const PAINTED: u32 = 2;
/// One that paints at once can be faster than the look whether Windows has noted it.
const TRIES: u32 = 3;
/// From then on a program that answers doesn't have to paint.
const SLOW_MS: i64 = 100;
/// Without painting, this many answers more, and twice those for its input, since some programs answer twice for a message.
const ANSWERS: u32 = 20;

/// The windows that the latest action's input went to.
#[derive(Default)]
pub struct Unread {
    readers: Vec<(i32, Window)>,
    /// Of the actions whose input may still wait: when they last sent some, and how many events had been sent before them.
    recent: Vec<(i64, u32)>,
}

impl Unread {
    /// What a desk did before is of no interest: a wait for each of its windows would take all the time there is.
    pub fn begin(&mut self, sent: u32, now: i64) {
        // Without readers all has been waited for.
        let is_open = !self.readers.is_empty();
        self.recent.retain(|(last, _)| is_open && now - last < HANGS_MS);
        self.recent.push((now, sent));
        self.readers.clear();
    }

    pub fn add(&mut self, slot: i32, window: Window, now: i64) {
        if let Some((last, _)) = self.recent.last_mut() {
            *last = now;
        }
        if !self.readers.contains(&(slot, window)) {
            self.readers.push((slot, window));
        }
    }

    pub fn forget(&mut self, slot: i32) {
        self.readers.retain(|(of, _)| *of != slot);
    }

    /// The windows of these desks, and how many messages were made for them at most: three for a key that goes down and up.
    pub fn take(&mut self, sent: u32, is_meant: impl Fn(i32) -> bool) -> (Vec<(i32, Window)>, u32) {
        let events = sent.wrapping_sub(self.recent.first().map_or(sent, |(_, before)| *before));
        (self.readers.extract_if(.., |(of, _)| is_meant(*of)).collect(), events.saturating_mul(3).div_ceil(2))
    }
}

/// The program, or in tests one that is made up.
trait Reader {
    fn is_gone(&self) -> bool;
    /// Asks for something that the program does only when it has no input left. False when it can't be asked.
    fn ask(&self) -> bool;
    fn is_done(&self) -> bool;
    /// It does so between two messages, so with each answer it has taken one more.
    fn answers(&self, ms: i64) -> bool;
    fn pause(&self);
    fn now(&self) -> i64;
}

fn wait(reader: &dyn Reader, messages: u32, most: i64) -> bool {
    let start = reader.now();
    let mut alive = start;
    let (mut answers, mut needed) = (0, messages);
    let (mut paints_since, mut is_asked, mut refused, mut painted) = (None, false, 0, 0);
    let mut can_paint = true;
    loop {
        // Nobody is left who could miss anything.
        if reader.is_gone() {
            return true;
        }
        let now = reader.now();
        let (passed, left) = (now - start, (start + most).min(alive + HANGS_MS) - now);
        if left <= 0 {
            return false;
        }
        if answers < needed {
            if reader.answers(left) {
                (answers, alive) = (answers + 1, reader.now());
            } else {
                reader.pause();
            }
            continue;
        }
        if !can_paint {
            return true;
        }
        // Painting alone isn't enough: some programs do it after each message.
        if is_asked && reader.is_done() {
            (is_asked, painted, alive) = (false, painted + 1, now);
            if painted == PAINTED {
                return true;
            }
        }
        while !is_asked && refused < TRIES {
            is_asked = reader.ask();
            refused += u32::from(!is_asked);
        }
        if !is_asked || passed - *paints_since.get_or_insert(passed) >= SLOW_MS {
            (can_paint, needed) = (false, messages.saturating_mul(2).saturating_add(ANSWERS));
            continue;
        }
        reader.pause();
    }
}

/// Until none of the threads has worked for a while and all programs answer at once. `work` tells how much they have done so far.
fn rest(work: impl Fn() -> u64, readers: &[&dyn Reader], most: i64) -> bool {
    let Some(clock) = readers.first() else { return true };
    let start = clock.now();
    let (mut done, mut since) = (work(), start);
    loop {
        clock.pause();
        let now = clock.now();
        if now - start >= most {
            return false;
        }
        let more = work();
        if more != done {
            (done, since) = (more, now);
        } else if now - since >= REST_MS {
            let all_answer = readers.iter().all(|reader| reader.is_gone() || reader.answers((start + most - now).min(HANGS_MS)));
            if all_answer && clock.now() - now <= QUICK_MS {
                return true;
            }
            (done, since) = (work(), clock.now());
        }
    }
}

struct Program {
    window: Window,
    /// `ticks` goes in steps of 16 ms, which is too coarse for a rest.
    start: Instant,
    part: Cell<Window>,
}

impl Reader for Program {
    fn is_gone(&self) -> bool {
        !window::exists(self.window)
    }

    fn ask(&self) -> bool {
        reading::ask_to_paint(self.window).map(|part| self.part.set(part)).is_some()
    }

    fn is_done(&self) -> bool {
        reading::is_painted(self.part.get())
    }

    fn answers(&self, ms: i64) -> bool {
        let answers = window::responds(self.window, ms as u32);
        // Or the next question comes before it has taken a message.
        std::thread::yield_now();
        answers
    }

    fn pause(&self) {
        sleep(1);
    }

    fn now(&self) -> i64 {
        self.start.elapsed().as_millis() as i64
    }
}

/// How long a program may take for so many messages.
fn longest(messages: u32) -> i64 {
    (HANGS_MS + MESSAGE_MS * i64::from(messages)).min(LONGEST_MS)
}

/// Waits until the windows' programs have read these messages, sent before. False when that isn't certain in the time they may take.
pub fn have_read(windows: &[Window], messages: u32) -> bool {
    let _precise = Precise::start();
    let (start, most) = (Instant::now(), longest(messages));
    let programs: Vec<Program> = windows.iter().map(|&window| Program { window, start, part: Cell::new(window) }).collect();
    let left = || most - start.elapsed().as_millis() as i64;
    programs.iter().all(|program| wait(program, messages, left()))
        && Threads::of(windows).is_none_or(|threads| {
            let readers: Vec<&dyn Reader> = programs.iter().map(|program| program as &dyn Reader).collect();
            rest(|| threads.cycles(), &readers, left())
        })
}

/// Waits until a window's program has read that it is in front.
pub fn has_noticed(window: Window, most: i64) -> bool {
    let _precise = Precise::start();
    wait(&Program { window, start: Instant::now(), part: Cell::new(window) }, 0, most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq)]
    enum Paints {
        AtRest,
        AfterEach,
        Never,
    }

    /// A program that takes a message every so many ms, by its own clock.
    struct Paper {
        now: Cell<i64>,
        messages: i64,
        each: i64,
        paints: Paints,
        hangs: bool,
        ends: i64,
        asked: Cell<i64>,
        /// Before that it is in the middle of a message.
        answers_from: i64,
    }

    impl Paper {
        fn new(messages: i64, each: i64, paints: Paints) -> Paper {
            Paper { now: Cell::new(0), messages, each, paints, hangs: false, ends: i64::MAX, asked: Cell::new(0), answers_from: 0 }
        }

        fn left(&self) -> i64 {
            if self.hangs { self.messages } else { (self.messages - self.now.get() / self.each).max(0) }
        }

        /// Whether it is said to have read all, and when.
        fn found(&self) -> (bool, i64) {
            let read = wait(self, self.messages as u32, longest(self.messages as u32));
            assert!(!read || self.left() == 0 || self.is_gone(), "{} left", self.left());
            (read, self.now.get())
        }
    }

    impl Reader for Paper {
        fn is_gone(&self) -> bool {
            self.now.get() >= self.ends
        }

        fn ask(&self) -> bool {
            self.asked.set(self.left());
            self.paints != Paints::Never
        }

        fn is_done(&self) -> bool {
            !self.hangs && (self.left() == 0 || self.paints == Paints::AfterEach && self.left() < self.asked.get())
        }

        fn answers(&self, ms: i64) -> bool {
            let now = self.now.get();
            let next = if now < self.answers_from {
                self.answers_from - now
            } else if self.left() == 0 {
                0
            } else {
                self.each - now % self.each
            };
            self.now.set(now + if self.hangs { ms } else { next.min(ms) });
            !self.hangs && next <= ms
        }

        fn pause(&self) {
            self.now.set(self.now.get() + 1);
        }

        fn now(&self) -> i64 {
            self.now.get()
        }
    }

    #[test]
    fn it_takes_as_long_as_the_program() {
        for paints in [Paints::AtRest, Paints::AfterEach] {
            assert_eq!(Paper::new(0, 1, paints).found(), (true, 2));
            assert_eq!(Paper::new(15, 2, paints).found(), (true, 32));
            assert_eq!(Paper::new(100, 2, paints).found(), (true, 202));
        }
        assert_eq!(Paper::new(100, 2, Paints::Never).found(), (true, 200));
        assert_eq!(Paper::new(300, 4, Paints::AtRest).found(), (true, 1202), "slow, but it goes on");
    }

    #[test]
    fn one_that_hangs_is_given_up() {
        for paints in [Paints::AtRest, Paints::Never] {
            // One look more, after the question that got no answer.
            assert_eq!(Paper { hangs: true, ..Paper::new(1500, 1, paints) }.found(), (false, HANGS_MS + 1));
        }
        assert_eq!(Paper::new(1000, 20, Paints::AfterEach).found(), (false, LONGEST_MS), "too slow for so much");
        assert!(Paper { ends: 30, ..Paper::new(1000, 1, Paints::AtRest) }.found().0);
        assert!(!wait(&Paper::new(0, 1, Paints::AtRest), 0, 0), "no time to look");
    }

    #[test]
    fn two_threads_have_to_rest() {
        // Works until then, with a rest of 29 ms after each ms of work.
        let rests = |until: i64, blocks: i64, most: i64| {
            let clock = Paper { answers_from: blocks, ..Paper::new(0, 1, Paints::Never) };
            let work = || (clock.now.get().min(until) / 30) as u64;
            (rest(work, &[&clock], most), clock.now.get())
        };
        assert_eq!(rests(0, 0, 1000), (true, REST_MS));
        let (read, at) = rests(300, 0, 1000);
        assert!(read && (300 + REST_MS - 30..=300 + REST_MS).contains(&at), "{at}");
        assert_eq!(rests(i64::MAX, 0, 500), (false, 500), "one that never rests");
        let (read, at) = rests(0, 200, 1000);
        assert!(read && at >= 200 + REST_MS, "it was in the middle of a message, {at}");
        assert!(rest(|| 0, &[], 100));
    }

    #[test]
    fn a_text_has_the_time_that_notepad_needs() {
        // Letters, and how long they took it.
        for (letters, ms) in [(5, 100), (30, 490), (100, 1600), (200, 3300)] {
            assert!(longest(letters * 3) >= (ms + REST_MS) * 11 / 10, "{letters}");
        }
    }

    #[test]
    fn only_the_latest_action_counts() {
        let mut unread = Unread::default();
        for n in 0..50 {
            unread.begin(n * 10, i64::from(n) * HANGS_MS);
            unread.add(0, Window(n as isize), i64::from(n) * HANGS_MS);
            unread.add(0, Window(n as isize), i64::from(n) * HANGS_MS);
        }
        assert!(unread.take(500, |of| of != 0).0.is_empty());
        assert_eq!(unread.take(500, |_| true), (vec![(0, Window(49))], 15));
        unread.add(1, Window(1), 0);
        unread.forget(1);
        assert!(unread.take(500, |_| true).0.is_empty());
    }

    #[test]
    fn what_quick_actions_sent_adds_up() {
        let mut unread = Unread::default();
        // One every 100 ms, for ten seconds.
        for n in 0..100 {
            unread.begin(n * 10, i64::from(n) * 100);
            unread.add(0, Window(1), i64::from(n) * 100);
        }
        assert_eq!(unread.take(1000, |_| true), (vec![(0, Window(1))], 45), "those of the last 300 ms");
        unread.begin(1000, 9950);
        unread.add(1, Window(2), 9950);
        assert_eq!(unread.take(1010, |_| true).1, 15, "what was waited for is over");
        // A long one counts from its end.
        unread.begin(2000, 20_000);
        unread.add(0, Window(1), 20_000);
        unread.add(0, Window(1), 21_000);
        unread.begin(2100, 21_100);
        unread.add(0, Window(1), 21_100);
        assert_eq!(unread.take(2110, |_| true).1, 165);
    }
}
