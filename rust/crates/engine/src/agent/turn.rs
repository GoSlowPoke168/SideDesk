//! Taking turns at the session's one mouse and keyboard.

use crate::fault::{Result, lock, wait};
use sidedesk_win::Window;
use sidedesk_win::clock::ticks;
use std::sync::{Arc, Condvar, Mutex};

/// How long an open menu, list or drag of another desk is respected: a model needs 5 to 15 s from one picture to its next click.
const PATIENCE_MS: i64 = 20_000;
/// The user feels a wait from a second on. This is enough for a menu that is just being used, and for one that nobody asked for.
const USERS_PATIENCE_MS: i64 = 1_000;
/// Programs open a menu within some pictures of the screen after the click, and slow ones in about this time.
const AFTERMATH_MS: i64 = 200;
const LOOK_MS: u64 = 50;

/// What of a desk would close if another one went on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Nothing,
    /// It appeared though nobody asked for it, as Edge's menu for text that was selected.
    ByProduct,
    Menu,
}

/// What an action has to do with the menus that appear after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aim {
    /// A click: whatever is open now, it is about that.
    Menu,
    /// A key: it can open one, but doesn't make one that was there a wanted one.
    Key,
    /// Nobody does this to open a menu.
    Other,
}

/// Which of a desk's menus were opened on purpose. Their windows look the same.
#[derive(Debug)]
pub struct Wanted {
    is_rule: bool,
    /// Menus that were there before the rule.
    except: Vec<Window>,
}

impl Default for Wanted {
    fn default() -> Wanted {
        Wanted { is_rule: true, except: Vec::new() }
    }
}

impl Wanted {
    fn has(&self, menu: Window) -> bool {
        self.is_rule != self.except.contains(&menu)
    }

    /// Before an action, with the menus that are open.
    pub fn acts(&mut self, aim: Aim, open: &[Window]) {
        let is_rule = aim != Aim::Other;
        let except = open.iter().copied().filter(|menu| aim != Aim::Menu && self.has(*menu) != is_rule).collect();
        *self = Wanted { is_rule, except };
    }

    pub fn of(&self, open: &[Window]) -> Open {
        match open {
            [] => Open::Nothing,
            menus if menus.iter().any(|menu| self.has(*menu)) => Open::Menu,
            _ => Open::ByProduct,
        }
    }
}

struct Ticket {
    id: u64,
    slot: i32,
    is_user: bool,
    since: i64,
}

/// The desk that acted last.
#[derive(Clone, Copy)]
struct Last {
    slot: i32,
    stopped: i64,
    may_open: bool,
}

/// Who waits, who acts, and whose menu may be open. Times are given in, so that it can be tested.
#[derive(Default)]
struct Queue {
    waiting: Vec<Ticket>,
    is_taken: bool,
    last: Option<Last>,
    /// Since when something of that desk has been open.
    open_since: Option<i64>,
    next: u64,
}

impl Queue {
    fn ask(&mut self, slot: i32, is_user: bool, now: i64) -> u64 {
        self.next += 1;
        let ticket = Ticket { id: self.next, slot, is_user, since: now };
        // The user goes before waiting agents.
        let at = if is_user { self.waiting.iter().position(|other| !other.is_user) } else { None };
        self.waiting.insert(at.unwrap_or(self.waiting.len()), ticket);
        self.next
    }

    fn leave(&mut self, id: u64) {
        self.waiting.retain(|ticket| ticket.id != id);
    }

    /// Whether this ticket's turn begins now. `open` is about the desk that acted last.
    fn may_begin(&mut self, id: u64, now: i64, open: Open) -> bool {
        if self.is_taken {
            return false;
        }
        let Some(last) = self.last else { return self.is_first(id, |_| true) };
        if open == Open::Nothing {
            self.open_since = None;
            let is_early = last.may_open && now - last.stopped < AFTERMATH_MS;
            return self.is_first(id, |_| true) && (!is_early || self.waiting.iter().any(|ticket| ticket.id == id && ticket.slot == last.slot));
        }
        let since = *self.open_since.get_or_insert(now);
        let patience = |ticket: &Ticket| if ticket.is_user || open == Open::ByProduct { USERS_PATIENCE_MS } else { PATIENCE_MS };
        // The desk itself can go on with what it has open.
        self.is_first(id, |ticket| ticket.slot == last.slot || now - since.max(ticket.since) >= patience(ticket))
    }

    fn is_first(&self, id: u64, counts: impl Fn(&Ticket) -> bool) -> bool {
        self.waiting.iter().find(|ticket| counts(ticket)).is_some_and(|first| first.id == id)
    }

    fn begin(&mut self, id: u64) {
        self.leave(id);
        self.is_taken = true;
    }

    fn end(&mut self, slot: i32, now: i64, may_open: bool) {
        self.is_taken = false;
        if self.last.is_none_or(|last| last.slot != slot) {
            self.open_since = None;
        }
        self.last = Some(Last { slot, stopped: now, may_open });
    }
}

#[derive(Default)]
pub struct Turns {
    queue: Mutex<Queue>,
    changed: Condvar,
}

/// While it exists, the mouse and the keyboard are this desk's.
pub struct Turn {
    turns: Arc<Turns>,
    slot: i32,
    /// The desk that had the turn before.
    pub previous: Option<i32>,
    /// Set for an action after which a menu can open.
    pub may_open: bool,
}

impl Drop for Turn {
    fn drop(&mut self) {
        lock(&self.turns.queue).end(self.slot, ticks(), self.may_open);
        self.turns.changed.notify_all();
    }
}

/// Takes the ticket back also when waiting is given up.
struct Waiting<'a>(&'a Turns, u64);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        lock(&self.0.queue).leave(self.1);
        self.0.changed.notify_all();
    }
}

impl Turns {
    /// Waits for the desk's turn. `open` tells whether a menu, list or drag of a desk is open; it is called without a lock.
    pub fn take(self: &Arc<Self>, slot: i32, is_user: bool, check: &dyn Fn() -> Result<()>, open: &dyn Fn(i32) -> Open) -> Result<Turn> {
        let id = lock(&self.queue).ask(slot, is_user, ticks());
        let _waiting = Waiting(self, id);
        loop {
            check()?;
            let (last, is_alone) = {
                let queue = lock(&self.queue);
                (queue.last.map(|last| last.slot), queue.waiting.len() == 1)
            };
            let open = last.filter(|last| !(is_alone && *last == slot)).map_or(Open::Nothing, open);
            let mut queue = lock(&self.queue);
            // Another desk can have acted since the look.
            let previous = queue.last.map(|last| last.slot);
            if previous == last && queue.may_begin(id, ticks(), open) {
                queue.begin(id);
                return Ok(Turn { turns: self.clone(), slot, previous, may_open: false });
            }
            drop(wait(&self.changed, queue, LOOK_MS));
        }
    }

    /// A turn that costs nobody anything: only while no other desk acts, waits, or has something open or about to open.
    pub fn take_idle(self: &Arc<Self>, slot: i32, open: &dyn Fn(i32) -> Open) -> Option<Turn> {
        let last = lock(&self.queue).last;
        // Even on the same desk: this turn would make others forget that a menu may be coming.
        if last.is_some_and(|last| last.may_open && ticks() - last.stopped < AFTERMATH_MS) {
            return None;
        }
        let last = last.map(|last| last.slot);
        let is_open = last.is_some_and(|last| last != slot && open(last) != Open::Nothing);
        let mut queue = lock(&self.queue);
        if is_open || !queue.waiting.is_empty() || queue.last.map(|last| last.slot) != last {
            return None;
        }
        let id = queue.ask(slot, true, ticks());
        if !queue.may_begin(id, ticks(), Open::Nothing) {
            queue.leave(id);
            return None;
        }
        queue.begin(id);
        Some(Turn { turns: self.clone(), slot, previous: last, may_open: false })
    }

    /// Whether another desk's turn begins as soon as this one's ends.
    pub fn others_wait(&self, slot: i32) -> bool {
        lock(&self.queue).waiting.iter().any(|ticket| ticket.slot != slot)
    }

    /// Something was closed that others may be waiting for.
    pub fn look_again(&self) {
        self.changed.notify_all();
    }

    /// The desk is gone, with all it had open.
    pub fn forget(&self, slot: i32) {
        let mut queue = lock(&self.queue);
        if queue.last.is_some_and(|last| last.slot == slot) {
            (queue.last, queue.open_since) = (None, None);
        }
        drop(queue);
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::failed;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
    use std::thread;
    use std::time::Duration;

    /// A queue in which this desk has just acted at time 0.
    fn after(slot: i32) -> Queue {
        let mut queue = Queue::default();
        queue.end(slot, 0, true);
        queue
    }

    #[test]
    fn in_the_order_of_arrival_but_the_user_first() {
        let mut queue = Queue::default();
        let (a, b, user) = (queue.ask(0, false, 0), queue.ask(1, false, 0), queue.ask(2, true, 5));
        let next = |queue: &mut Queue| [a, b, user].into_iter().find(|id| queue.may_begin(*id, 1000, Open::Nothing));
        assert_eq!(next(&mut queue), Some(user));
        queue.begin(user);
        assert_eq!(next(&mut queue), None);
        queue.end(2, 10, false);
        assert_eq!(next(&mut queue), Some(a));
        queue.leave(a);
        assert_eq!(next(&mut queue), Some(b));
    }

    #[test]
    fn an_open_menu_keeps_others_away_but_not_its_own_desk() {
        let mut queue = after(0);
        let other = queue.ask(1, false, 100);
        assert!(!queue.may_begin(other, 200, Open::Menu));
        let own = queue.ask(0, false, 300);
        assert!(queue.may_begin(own, 300, Open::Menu) && !queue.may_begin(other, 300, Open::Menu));
        queue.begin(own);
        queue.end(0, 400, true);
        assert!(!queue.may_begin(other, 400 + AFTERMATH_MS - 1, Open::Nothing), "a menu may still open");
        assert!(queue.may_begin(other, 400 + AFTERMATH_MS, Open::Nothing));
    }

    #[test]
    fn a_busy_desk_does_not_push_in() {
        let mut queue = after(0);
        let (other, own) = (queue.ask(1, false, 10), queue.ask(0, false, 20));
        assert!(
            !queue.may_begin(own, 30, Open::Nothing)
                && !queue.may_begin(other, 30, Open::Nothing)
                && queue.may_begin(other, AFTERMATH_MS, Open::Nothing)
        );
        // Nor when it has a menu open for ever.
        assert!(queue.may_begin(own, 200, Open::Menu) && !queue.may_begin(own, 20_200, Open::Menu) && queue.may_begin(other, 20_200, Open::Menu));
        // Typing opens nothing, so nobody waits after it.
        let mut queue = Queue::default();
        queue.end(0, 0, false);
        let other = queue.ask(1, false, 1);
        assert!(queue.may_begin(other, 1, Open::Nothing));
    }

    #[test]
    fn only_other_desks_count_as_waiting() {
        let turns = Turns::default();
        assert!(!turns.others_wait(0));
        lock(&turns.queue).ask(0, false, 0);
        assert!(!turns.others_wait(0) && turns.others_wait(1));
    }

    #[test]
    fn patience_ends() {
        let mut queue = after(0);
        let agent = queue.ask(1, false, 1000);
        assert!(
            !queue.may_begin(agent, 1000, Open::Menu) && !queue.may_begin(agent, 20_999, Open::Menu) && queue.may_begin(agent, 21_000, Open::Menu)
        );
        let user = queue.ask(2, true, 5000);
        assert!(!queue.may_begin(user, 4999 + USERS_PATIENCE_MS, Open::Menu) && queue.may_begin(user, 5000 + USERS_PATIENCE_MS, Open::Menu));
        // Someone who waited long for other reasons gives a menu that opens now its full time.
        let mut queue = after(0);
        let agent = queue.ask(1, false, 0);
        assert!(
            !queue.may_begin(agent, 30_000, Open::Menu) && !queue.may_begin(agent, 49_999, Open::Menu) && queue.may_begin(agent, 50_000, Open::Menu)
        );
    }

    #[test]
    fn nobody_waits_long_for_what_was_not_asked_for() {
        let mut queue = after(0);
        let agent = queue.ask(1, false, 1000);
        assert!(!queue.may_begin(agent, 1000, Open::ByProduct));
        assert!(
            !queue.may_begin(agent, 999 + USERS_PATIENCE_MS, Open::ByProduct) && queue.may_begin(agent, 1000 + USERS_PATIENCE_MS, Open::ByProduct)
        );
        assert!(!queue.may_begin(agent, 1000 + USERS_PATIENCE_MS, Open::Menu), "a click has opened a menu meanwhile");
    }

    #[test]
    fn the_action_tells_whether_a_menu_was_wanted() {
        let (menu, mini) = (Window(1), Window(2));
        let mut wanted = Wanted::default();
        assert_eq!((wanted.of(&[]), wanted.of(&[menu])), (Open::Nothing, Open::Menu));
        // A double click while a menu is open that stays.
        wanted.acts(Aim::Other, &[menu]);
        assert_eq!((wanted.of(&[]), wanted.of(&[mini]), wanted.of(&[menu, mini])), (Open::Nothing, Open::ByProduct, Open::Menu));
        wanted.acts(Aim::Other, &[menu, mini]);
        assert_eq!((wanted.of(&[mini]), wanted.of(&[menu])), (Open::ByProduct, Open::Menu));
        wanted.acts(Aim::Key, &[mini]);
        assert_eq!((wanted.of(&[mini]), wanted.of(&[mini, menu])), (Open::ByProduct, Open::Menu));
        wanted.acts(Aim::Other, &[mini, menu]);
        assert_eq!((wanted.of(&[mini]), wanted.of(&[menu])), (Open::ByProduct, Open::Menu));
        wanted.acts(Aim::Menu, &[mini]);
        assert_eq!(wanted.of(&[mini]), Open::Menu);
    }

    #[test]
    fn one_at_a_time_and_nobody_is_forgotten() {
        let (turns, inside, done) = (Arc::new(Turns::default()), Arc::new(AtomicI32::new(0)), Arc::new(AtomicI32::new(0)));
        thread::scope(|scope| {
            for slot in 0..4 {
                let (turns, inside, done) = (turns.clone(), inside.clone(), done.clone());
                scope.spawn(move || {
                    for _ in 0..3 {
                        let _turn = turns.take(slot, false, &|| Ok(()), &|_| Open::Nothing).unwrap();
                        assert_eq!(inside.fetch_add(1, SeqCst), 0);
                        thread::sleep(Duration::from_millis(2));
                        inside.fetch_sub(1, SeqCst);
                        done.fetch_add(1, SeqCst);
                    }
                });
            }
        });
        assert_eq!(done.load(SeqCst), 12);
    }

    #[test]
    fn who_gives_up_leaves_the_queue() {
        let turns = Arc::new(Turns::default());
        let turn = turns.take(0, false, &|| Ok(()), &|_| Open::Nothing).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (all, over) = (turns.clone(), stop.clone());
        let waiting = thread::spawn(move || {
            let check = || if over.load(SeqCst) { failed("closed") } else { Ok(()) };
            all.take(1, false, &check, &|_| Open::Nothing).is_err()
        });
        thread::sleep(Duration::from_millis(30));
        stop.store(true, SeqCst);
        assert!(waiting.join().unwrap());
        assert!(lock(&turns.queue).waiting.is_empty() && turns.take_idle(0, &|_| Open::Nothing).is_none());
        drop(turn);
        assert!(turns.take_idle(0, &|_| Open::Nothing).is_some() && turns.take_idle(1, &|_| Open::Menu).is_none());
        let after_a_click = |ago: i64| lock(&turns.queue).last = Some(Last { slot: 0, stopped: ticks() - ago, may_open: true });
        after_a_click(0);
        assert!(turns.take_idle(0, &|_| Open::Nothing).is_none(), "a menu can still come");
        after_a_click(AFTERMATH_MS);
        assert!(turns.take_idle(0, &|_| Open::Nothing).is_some());
        assert!(lock(&turns.queue).waiting.is_empty());
        assert_eq!(turns.take(2, false, &|| Ok(()), &|_| Open::Nothing).unwrap().previous, Some(0));
    }
}
