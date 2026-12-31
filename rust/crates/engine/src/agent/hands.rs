//! How an action is made of single events of the mouse and the keyboard. Whatever happens, no key and no button stays down.

use crate::fault::{Fault, Result, lock};
use crate::keys::{Chord, ENTER, TAB};
use sidedesk_win::input::{self, Button};
use sidedesk_win::{Point, clock};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

/// What the events go to; in tests something that writes them down.
pub trait Device {
    fn send(&self, event: Event) -> bool;
    fn pause(&self, ms: u32);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Move(Point),
    Button(Button, bool),
    Notch { sideways: bool, positive: bool },
    Key(u16, bool),
    Character(u16, bool),
}

/// The session's own mouse and keyboard.
pub struct Real;

static SENT: AtomicU32 = AtomicU32::new(0);

/// How many events the session has got so far.
pub fn sent() -> u32 {
    SENT.load(SeqCst)
}

impl Device for Real {
    fn send(&self, event: Event) -> bool {
        SENT.fetch_add(1, SeqCst);
        match event {
            Event::Move(at) => input::move_to(at),
            Event::Button(button, down) => input::button(button, down),
            Event::Notch { sideways, positive } => input::notch(sideways, positive),
            Event::Key(code, down) => input::key(code, down),
            Event::Character(unit, down) => input::character(unit, down),
        }
    }

    fn pause(&self, ms: u32) {
        clock::sleep(ms);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    Key(u16),
    Button(Button),
}

impl Held {
    fn up(self) -> Event {
        match self {
            Held::Key(code) => Event::Key(code, false),
            Held::Button(button) => Event::Button(button, false),
        }
    }
}

/// Keys and buttons that Windows didn't let go of, as while it showed its secure desktop.
#[derive(Default)]
pub struct Stuck(Mutex<Vec<Held>>);

impl Stuck {
    /// Lets go of these, what was pressed last first. What Windows refuses is tried again later.
    pub fn let_go(&self, device: &dyn Device, held: &mut Vec<Held>) {
        while let Some(held) = held.pop() {
            if !device.send(held.up()) {
                lock(&self.0).push(held);
            }
        }
    }

    /// True when nothing is stuck any more.
    pub fn free(&self, device: &dyn Device) -> bool {
        let mut stuck = lock(&self.0);
        stuck.retain(|held| !device.send(held.up()));
        stuck.is_empty()
    }
}

const BEFORE_PRESS_MS: u32 = 10;
const PRESS_MS: u32 = 15;
const BETWEEN_CLICKS_MS: u32 = 40;
const BETWEEN_KEYS_MS: u32 = 5;
/// 1000 characters in about a second.
const CHARACTERS: usize = 4;
const CHARACTERS_PAUSE_MS: u32 = 3;
const NOTCH_MS: u32 = 8;
/// One move for each picture of a usual screen; programs draw no more of them.
const DRAG_MOVE_MS: u32 = 16;
/// A hand starts and stops in this time even when the way is short, and is faster on a long one.
const DRAG_LEAST_MS: u32 = 100;
const DRAG_MOST_MS: u32 = 1000;
/// Lists make room for what is dragged over them in about 200 ms, and take it only then.
const DRAG_REST_MS: u32 = 250;

pub struct Hands<'a> {
    device: &'a dyn Device,
    /// Called before each event. An error ends the action.
    check: &'a dyn Fn() -> Result<()>,
    stuck: &'a Stuck,
    held: Vec<Held>,
}

impl Drop for Hands<'_> {
    fn drop(&mut self) {
        self.stuck.let_go(self.device, &mut self.held);
    }
}

impl<'a> Hands<'a> {
    pub fn new(device: &'a dyn Device, check: &'a dyn Fn() -> Result<()>, stuck: &'a Stuck) -> Self {
        Hands { device, check, stuck, held: Vec::new() }
    }

    fn send(&self, event: Event) -> Result<()> {
        (self.check)()?;
        if self.device.send(event) {
            return Ok(());
        }
        Err(Fault::Failed("Windows takes no mouse or keyboard input at the moment. Try again in a minute.".into()))
    }

    fn press(&mut self, held: Held) -> Result<()> {
        let down = match held {
            Held::Key(code) => Event::Key(code, true),
            Held::Button(button) => Event::Button(button, true),
        };
        self.send(down)?;
        self.held.push(held);
        Ok(())
    }

    /// Lets go of what was pressed last. That needs no check: it has to happen anyway.
    fn release(&mut self) {
        if let Some(held) = self.held.pop()
            && !self.device.send(held.up())
        {
            lock(&self.stuck.0).push(held);
        }
    }

    fn hold(&mut self, codes: &[u16]) -> Result<()> {
        for code in codes {
            self.press(Held::Key(*code))?;
            self.device.pause(BETWEEN_KEYS_MS);
        }
        Ok(())
    }

    fn let_go(&mut self) {
        while !self.held.is_empty() {
            self.release();
            if !self.held.is_empty() {
                self.device.pause(BETWEEN_KEYS_MS);
            }
        }
    }

    pub fn hover(&mut self, at: Point) -> Result<()> {
        self.send(Event::Move(at))
    }

    pub fn click(&mut self, at: Point, button: Button, count: u32, modifiers: &[u16]) -> Result<()> {
        self.hover(at)?;
        // A program can want to see the pointer come before it takes a click.
        self.device.pause(BEFORE_PRESS_MS);
        self.hold(modifiers)?;
        for n in 0..count {
            if n > 0 {
                self.device.pause(BETWEEN_CLICKS_MS);
            }
            self.press(Held::Button(button))?;
            self.device.pause(PRESS_MS);
            self.release();
        }
        self.let_go();
        Ok(())
    }

    pub fn wheel(&mut self, at: Point, sideways: bool, positive: bool, notches: u32, modifiers: &[u16]) -> Result<()> {
        self.hover(at)?;
        self.device.pause(BEFORE_PRESS_MS);
        self.hold(modifiers)?;
        for n in 0..notches {
            if n > 0 {
                self.device.pause(NOTCH_MS);
            }
            self.send(Event::Notch { sideways, positive })?;
        }
        if !modifiers.is_empty() {
            // The last notch still has to be seen with them.
            self.device.pause(BEFORE_PRESS_MS);
        }
        self.let_go();
        Ok(())
    }

    /// Presses the button there and holds it.
    pub fn grab(&mut self, at: Point, button: Button, modifiers: &[u16]) -> Result<()> {
        self.hover(at)?;
        self.device.pause(BEFORE_PRESS_MS);
        self.hold(modifiers)?;
        self.press(Held::Button(button))?;
        self.device.pause(PRESS_MS);
        Ok(())
    }

    /// Hands over what is held, to be let go of by somebody else.
    pub fn keep_holding(mut self) -> Vec<Held> {
        std::mem::take(&mut self.held)
    }

    pub fn drag(&mut self, path: &[Point], button: Button, modifiers: &[u16]) -> Result<()> {
        let Some((from, _)) = path.split_first() else { return Ok(()) };
        self.grab(*from, button, modifiers)?;
        for at in way(path) {
            self.send(Event::Move(at))?;
            self.device.pause(DRAG_MOVE_MS);
        }
        let mut rested = 0;
        while rested < DRAG_REST_MS {
            self.device.pause(DRAG_MOVE_MS);
            rested += DRAG_MOVE_MS;
            (self.check)()?;
        }
        self.let_go();
        Ok(())
    }

    pub fn chords(&mut self, chords: &[Chord]) -> Result<()> {
        for (n, chord) in chords.iter().enumerate() {
            if n > 0 {
                self.device.pause(PRESS_MS);
            }
            self.hold(&chord.codes)?;
            self.let_go();
        }
        Ok(())
    }

    /// As Unicode, whatever keys the keyboard has. A line break is Enter and a tab is Tab.
    pub fn text(&mut self, text: &str) -> Result<()> {
        for (n, c) in text.replace("\r\n", "\n").chars().enumerate() {
            if n > 0 && n % CHARACTERS == 0 {
                self.device.pause(CHARACTERS_PAUSE_MS);
            }
            match c {
                '\n' | '\r' => self.tap(ENTER)?,
                '\t' => self.tap(TAB)?,
                c => {
                    for unit in c.encode_utf16(&mut [0; 2]) {
                        self.send(Event::Character(*unit, true))?;
                        // Nothing is held by it, so there is nothing to make up for when this fails.
                        self.device.send(Event::Character(*unit, false));
                    }
                }
            }
        }
        Ok(())
    }

    fn tap(&mut self, code: u16) -> Result<()> {
        self.press(Held::Key(code))?;
        self.release();
        Ok(())
    }
}

/// Where the pointer is at each move along the path, without its start.
fn way(path: &[Point]) -> Vec<Point> {
    let length = |pair: &[Point]| f64::from(pair[1].x - pair[0].x).hypot(f64::from(pair[1].y - pair[0].y));
    let whole: f64 = path.windows(2).map(length).sum();
    // A pixel more is a millisecond more.
    let moves = f64::from((whole as u32).clamp(DRAG_LEAST_MS, DRAG_MOST_MS) / DRAG_MOVE_MS);
    let part = |pair: &[Point]| {
        let (a, b) = (pair[0], pair[1]);
        // Each corner is passed. Without a way there are two moves all the same, or a program sees none.
        let moves = if whole > 0.0 { (length(pair) / whole * moves).ceil().max(1.0) as i32 } else { 2 };
        (1..=moves).map(move |n| Point { x: a.x + (b.x - a.x) * n / moves, y: a.y + (b.y - a.y) * n / moves })
    };
    path.windows(2).flat_map(part).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::failed;
    use crate::keys::{CTRL, SHIFT};
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Paper {
        events: RefCell<Vec<Event>>,
        paused: Cell<u32>,
        refuses: Cell<bool>,
    }

    impl Device for Paper {
        fn send(&self, event: Event) -> bool {
            if self.refuses.get() {
                return false;
            }
            self.events.borrow_mut().push(event);
            true
        }

        fn pause(&self, ms: u32) {
            self.paused.set(self.paused.get() + ms);
        }
    }

    const A: Point = Point { x: 10, y: 20 };

    /// What is done when the check fails after so many events, and whether the action said so.
    fn after(limit: usize, act: impl FnOnce(&mut Hands) -> Result<()>) -> (Vec<Event>, bool) {
        let (paper, stuck) = (Paper::default(), Stuck::default());
        let check = || if paper.events.borrow().len() < limit { Ok(()) } else { failed("no longer yours") };
        let failed = act(&mut Hands::new(&paper, &check, &stuck)).is_err();
        (paper.events.take(), failed)
    }

    fn left(down: bool) -> Event {
        Event::Button(Button::Left, down)
    }

    #[test]
    fn a_click_holds_its_modifiers() {
        let (events, _) = after(99, |hands| hands.click(A, Button::Left, 2, &[CTRL]));
        let expected = [Event::Move(A), Event::Key(CTRL, true), left(true), left(false), left(true), left(false), Event::Key(CTRL, false)];
        assert_eq!(events, expected);
    }

    #[test]
    fn nothing_stays_down_wherever_it_ends() {
        type Action<'a> = &'a dyn Fn(&mut Hands) -> Result<()>;
        let actions: [Action; 4] = [
            &|hands| hands.click(A, Button::Right, 3, &[CTRL, SHIFT]),
            &|hands| hands.drag(&[A, Point { x: 300, y: 20 }], Button::Left, &[SHIFT]),
            &|hands| hands.chords(&[Chord { codes: vec![CTRL, SHIFT, 65] }, Chord { codes: vec![66] }]),
            &|hands| hands.text("a\nb\t😀"),
        ];
        for action in actions {
            let (all, failed) = after(usize::MAX, action);
            assert!(!failed);
            for limit in 0..all.len() {
                let (events, _) = after(limit, action);
                let count = |wanted: bool| {
                    let is =
                        |event: &&Event| matches!(event, Event::Key(_, down) | Event::Button(_, down) | Event::Character(_, down) if *down == wanted);
                    events.iter().filter(is).count()
                };
                assert_eq!(count(true), count(false), "{limit} {events:?}");
            }
        }
    }

    #[test]
    fn what_windows_refuses_to_let_go_of_is_tried_again() {
        let (paper, stuck) = (Paper::default(), Stuck::default());
        let check = || {
            // The secure desktop comes up in the middle.
            paper.refuses.set(paper.events.borrow().len() == 3);
            Ok(())
        };
        assert!(Hands::new(&paper, &check, &stuck).drag(&[A, A], Button::Left, &[]).is_err());
        assert!(!stuck.free(&paper));
        paper.refuses.set(false);
        assert!(stuck.free(&paper) && stuck.free(&paper));
        assert_eq!(paper.events.borrow().last(), Some(&left(false)));
        assert_eq!(paper.events.borrow().iter().filter(|event| **event == left(false)).count(), 1);
    }

    #[test]
    fn a_grip_can_be_handed_over() {
        let (paper, stuck) = (Paper::default(), Stuck::default());
        let mut hands = Hands::new(&paper, &|| Ok(()), &stuck);
        hands.grab(A, Button::Left, &[SHIFT]).unwrap();
        let mut held = hands.keep_holding();
        assert_eq!(*paper.events.borrow(), [Event::Move(A), Event::Key(SHIFT, true), left(true)]);
        stuck.let_go(&paper, &mut held);
        assert_eq!(paper.events.borrow()[3..], [left(false), Event::Key(SHIFT, false)]);
        assert!(held.is_empty() && stuck.free(&paper));
    }

    #[test]
    fn text_is_typed_in_about_a_second() {
        let (paper, stuck) = (Paper::default(), Stuck::default());
        Hands::new(&paper, &|| Ok(()), &stuck).text(&"é".repeat(1000)).unwrap();
        assert!((500..1500).contains(&paper.paused.get()), "{}", paper.paused.get());
        let (events, _) = after(99, |hands| hands.text("x\r\n"));
        let x = u16::from(b'x');
        assert_eq!(events, [Event::Character(x, true), Event::Character(x, false), Event::Key(ENTER, true), Event::Key(ENTER, false)]);
    }

    #[test]
    fn a_drag_takes_as_long_as_that_of_a_hand() {
        let takes = |path: &[Point]| {
            let (paper, stuck) = (Paper::default(), Stuck::default());
            Hands::new(&paper, &|| Ok(()), &stuck).drag(path, Button::Left, &[]).unwrap();
            paper.paused.get() - DRAG_REST_MS
        };
        let to = |x: i32| [A, Point { x, y: 20 }];
        assert!((100..180).contains(&takes(&to(20))), "{}", takes(&to(20)));
        assert!((500..600).contains(&takes(&to(500))), "{}", takes(&to(500)));
        let around = [A, Point { x: 2000, y: 20 }, Point { x: 2000, y: 1300 }, Point { x: 2000, y: 1301 }];
        assert!((1000..1100).contains(&takes(&around)), "{}", takes(&around));
        let points = way(&around);
        assert!(around[1..].iter().all(|corner| points.contains(corner)) && points.last() == around.last());
        assert_eq!(way(&[A, A]), [A, A]);
    }
}
