//! Real input: whose turn it is, which window has the keyboard, and what an open menu means for others.

use super::boards::Boards;
use super::book::Book;
use super::boxes::{TextBox, text_to_put};
use super::eyes::Eyes;
use super::hands::{Hands, Held, Real, Stuck, sent};
use super::keeper::Keeper;
use super::kinds::{is_menu, is_seen, takes_keys};
use super::placing::{is_full_screen, under};
use super::reading::{Unread, has_noticed, have_read};
use super::turn::{Aim, Open, Turn, Turns, Wanted};
use crate::fault::{Fault, Result, failed, lock, wait};
use crate::keys::{self, WIN};
use crate::screen::{Actor, Button, Done, Drag, Input, Order, Route};
use sidedesk_win::clock::{Precise, sleep, ticks};
use sidedesk_win::{Point, Rect, Window, backdrop, clipboard, input, reading, window};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};

const NO_KEYBOARD: &str = "The window could not get the keyboard, because another program holds on to it. Try again.";
const IN_THE_WAY: &str = "Something that belongs to another desktop is in the way there. Try again in a moment.";
const NO_WINDOW: &str = "No window is open here that could take keys. Start a program with launch first.";
const MENU_CLOSED: &str = "The menu or list that was open here was closed meanwhile, because another desktop needed the mouse.";
const SLOW: &str = "The program here was slow to take its input, and another desktop needed the keyboard, so the end of the input may be missing. \
     Take a screenshot to see.";
/// For a window that is brought over another desk's. One whose program works takes a few ms.
const RISES_MS: i64 = 300;
/// Until a program sees a drag in the movement of a button that is down, in agents' pixels.
const DRAG_BEGINS: i32 = 4;
/// Programs count two clicks as a double one up to this distance.
const SAME_PLACE: i32 = 8;

/// A desk's place on the screen.
#[derive(Clone, Copy, Debug)]
pub struct Tile {
    pub slot: i32,
    pub rect: Rect,
    /// In percent.
    pub scale: i32,
}

impl Tile {
    /// The middle of one of the agent's pixels, on the screen.
    pub fn to_screen(self, at: Point) -> Point {
        let scaled = |n: i32| (n * self.scale + self.scale / 2) / 100;
        Point { x: self.rect.x + scaled(at.x), y: self.rect.y + scaled(at.y) }
    }

    /// The user counts in the pixels of the screen already.
    pub(super) fn spot(self, actor: Actor, at: Point) -> Point {
        match actor {
            Actor::Agent => self.to_screen(at),
            Actor::User => Point { x: self.rect.x + at.x, y: self.rect.y + at.y },
        }
    }

    /// Back to the agent's pixels.
    pub fn to_agent(self, at: Point) -> Point {
        let scaled = |n: i32| (n * 100).div_euclid(self.scale);
        Point { x: scaled(at.x - self.rect.x), y: scaled(at.y - self.rect.y) }
    }

    pub fn rect_to_agent(self, rect: Rect) -> Rect {
        let corner = self.to_agent(Point { x: rect.x, y: rect.y });
        let end = self.to_agent(Point { x: rect.right(), y: rect.bottom() });
        Rect::from_edges(corner.x, corner.y, end.x, end.y)
    }
}

struct LastClick {
    at: Point,
    button: Button,
    ticks: i64,
    route: Route,
}

#[derive(Default)]
pub struct Stage {
    pub book: Arc<Book>,
    pub turns: Arc<Turns>,
    pub keeper: Keeper,
    pub boards: Boards,
    pub stuck: Stuck,
    /// Where each desk left its pointer, on the screen, and whose it is now.
    pointers: Mutex<(HashMap<i32, Point>, Option<i32>)>,
    last_clicks: Mutex<HashMap<i32, LastClick>>,
    pub(super) lost_menus: Mutex<HashMap<i32, LostMenus>>,
    wanted: Mutex<HashMap<i32, Wanted>>,
    unread: Mutex<Unread>,
    /// Desks whose program hadn't read all when another one took the keyboard, and whose agent doesn't know yet.
    pub(super) slow: Mutex<HashSet<i32>>,
    pub(super) text_boxes: Mutex<HashMap<i32, TextBox>>,
    is_guarded: AtomicBool,
    /// Desks on which an action is under way. Messages take no turn, and two callers may use one desk.
    acting: Mutex<HashSet<i32>>,
    stopped: Condvar,
}

/// What a desk had open when another desk's turn closed it.
pub(super) struct LostMenus {
    at: Vec<Rect>,
    is_wanted: bool,
}

struct Begun {
    turn: Turn,
    notice: Option<String>,
    /// What this desk sent before has been read, for certain.
    has_read: bool,
}

/// An action of a desk is under way until this is dropped.
struct Acting<'a>(&'a Stage, i32);

impl Drop for Acting<'_> {
    fn drop(&mut self) {
        lock(&self.0.acting).remove(&self.1);
        self.0.stopped.notify_all();
    }
}

impl Stage {
    /// Where the desk's pointer is; true when that is the real one.
    pub fn pointer(&self, tile: Tile) -> Option<(Point, bool)> {
        let (left, holder) = {
            let pointers = lock(&self.pointers);
            (pointers.0.get(&tile.slot).copied(), pointers.1)
        };
        let real = if holder == Some(tile.slot) { input::pointer().filter(|at| tile.rect.has(*at)) } else { None };
        real.map(|at| (at, true)).or(left.map(|at| (at, false)))
    }

    /// Forgets a desk that has closed.
    pub fn forget(&self, slot: i32) {
        let mut pointers = lock(&self.pointers);
        pointers.0.remove(&slot);
        pointers.1 = pointers.1.filter(|holder| *holder != slot);
        drop(pointers);
        lock(&self.lost_menus).remove(&slot);
        lock(&self.last_clicks).remove(&slot);
        lock(&self.wanted).remove(&slot);
        lock(&self.unread).forget(slot);
        lock(&self.slow).remove(&slot);
        lock(&self.text_boxes).remove(&slot);
        self.boards.forget(slot);
        self.turns.forget(slot);
    }

    /// What going on on another desk would close here.
    fn open(&self, slot: i32) -> Open {
        let busy = window::busy();
        if (busy.menu.is_some() || busy.moving) && self.book.slot_of(window::foreground()) == Some(slot) {
            return Open::Menu;
        }
        let menus = self.menus(slot);
        lock(&self.wanted).entry(slot).or_default().of(&menus)
    }

    fn menus(&self, slot: i32) -> Vec<Window> {
        self.book.menus(slot).into_iter().map(|facts| facts.window).collect()
    }

    /// Before an action that can make a menu appear.
    pub(super) fn will_open(&self, slot: i32, aim: Option<Aim>) {
        if let Some(aim) = aim {
            let menus = self.menus(slot);
            lock(&self.wanted).entry(slot).or_default().acts(aim, &menus);
        }
    }

    /// Waits until nothing else is being done on this desk.
    fn alone(&self, slot: i32, check: &dyn Fn() -> Result<()>) -> Result<Acting<'_>> {
        let mut acting = lock(&self.acting);
        while !acting.insert(slot) {
            drop(wait(&self.stopped, acting, 50));
            check()?;
            acting = lock(&self.acting);
        }
        Ok(Acting(self, slot))
    }

    pub fn act(&self, eyes: &Eyes, tile: Tile, input: &Input, order: &Order) -> Result<Done> {
        // First, so that a mistake costs nobody time.
        let chords = match input {
            Input::Keys(keys) => keys::chords(keys, input::key_of)?,
            _ => Vec::new(),
        };
        let _alone = self.alone(tile.slot, order.check)?;
        let text = text_to_put(input, order);
        if let Some(text) = text
            && let Some(done) = self.put_quietly(tile.slot, text, order)?
        {
            return Ok(done);
        }
        if let Some(done) = self.quietly(eyes, tile, input, &chords, order)? {
            return Ok(done);
        }
        let text = text.filter(|_| self.has_text_box(tile.slot));
        let is_meant = |lost: &LostMenus| meant_for_a_menu(input, lost, |at| tile.spot(order.actor, at));
        let Begun { mut turn, mut notice, has_read } = self.begin(tile.slot, order, text.is_some(), is_meant)?;
        let _precise = Precise::start();
        self.book.acted(tile.slot, can_open(input));
        turn.may_open = matches!(input, Input::Click { .. } | Input::Keys(_));
        self.will_open(tile.slot, aim(input, &chords));
        let put = text.filter(|_| has_read).map_or(Ok(None), |text| self.put_in_turn(tile.slot, text, order));
        let result = put.and_then(|put| match put {
            Some(done) => Ok(done),
            None => self.perform(tile, input, &chords, order).map(|()| Done { route: Route::Real, changed: None, notice: None }),
        });
        self.book.acted(tile.slot, can_open(input));
        // When nobody waits, the next desk to come does this, and a desk alone never has to.
        if self.turns.others_wait(tile.slot) && self.wait_for_readers(|_| true).is_some() {
            notice = join(notice, Some(SLOW));
        }
        if result.is_err() && notice.as_ref().is_some_and(|notice| notice.contains(SLOW)) {
            lock(&self.slow).insert(tile.slot);
        }
        let done = result?;
        Ok(Done { notice: join(notice, done.notice.as_deref()), ..done })
    }

    /// Takes the turn. Also says when a menu that was open here has been closed; what `is_meant` for that menu is refused. Real
    /// input queues behind what the desk sent before, and other input has to wait until that has been read.
    fn begin(&self, slot: i32, order: &Order, waits: bool, is_meant: impl Fn(&LostMenus) -> bool) -> Result<Begun> {
        let turn = self.turns.take(slot, order.actor == Actor::User, order.check, &|last| self.open(last))?;
        let late = self.wait_for_readers(|of| of != slot);
        lock(&self.slow).extend(late);
        let has_read = waits && self.wait_for_readers(|of| of == slot).is_none();
        lock(&self.text_boxes).remove(&slot);
        lock(&self.unread).begin(sent(), ticks());
        self.stuck.free(&Real);
        // Before anything can end this turn: from the next one on, nobody knows whose menu it was.
        if let Some(previous) = turn.previous.filter(|previous| *previous != slot) {
            match self.open(previous) {
                Open::Nothing => {}
                open => self.break_off(previous, open == Open::Menu),
            }
        }
        self.boards.switch_to(slot);
        let lost = lock(&self.lost_menus).remove(&slot);
        if lost.as_ref().is_some_and(is_meant) {
            return Err(Fault::NotDone(format!(
                "{MENU_CLOSED} Nothing was done, so that this doesn't hit what lies behind it. Open the menu again."
            )));
        }
        let was_slow = order.actor == Actor::Agent && lock(&self.slow).remove(&slot);
        let notice = join(lost.filter(|lost| lost.is_wanted).map(|_| MENU_CLOSED.to_owned()), was_slow.then_some(SLOW));
        Ok(Begun { turn, notice, has_read: has_read && !was_slow })
    }

    /// Before input goes to this window.
    fn will_read(&self, slot: i32, window: Window) {
        let windows = [Some(window), reading::whole_of_other_thread(window)];
        let mut unread = lock(&self.unread);
        windows.into_iter().flatten().for_each(|window| unread.add(slot, window, ticks()));
    }

    /// Waits until the programs of these desks have read their input, and gives the desk for which that isn't certain.
    fn wait_for_readers(&self, is_meant: impl Fn(i32) -> bool) -> Option<i32> {
        let (readers, messages) = lock(&self.unread).take(sent(), is_meant);
        let (slots, windows): (Vec<i32>, Vec<Window>) = readers.into_iter().unzip();
        // They are of one action, so of one desk.
        let slot = slots.first().copied()?;
        if !have_read(&windows, messages) {
            return Some(slot);
        }
        self.note_text_box(slot);
        None
    }

    pub fn press(self: &Arc<Self>, tile: Tile, at: Point, button: Button, modifiers: &str, order: &Order) -> Result<LiveDrag> {
        let at = tile.spot(order.actor, at);
        let Begun { turn, .. } = self.begin(tile.slot, order, false, |lost| lost.at.iter().any(|menu| menu.has(at)))?;
        let _precise = Precise::start();
        self.book.take_next(tile.slot);
        self.book.acted(tile.slot, true);
        self.reach(tile, at)?;
        let is_repeat = self.last_click(tile.slot, at, button).is_some();
        let mut drag = LiveDrag { held: Vec::new(), button, stage: self.clone(), tile, turn, waiting: None, from: at, has_moved: false, is_repeat };
        let modifiers = keys::modifiers(modifiers);
        self.will_open(tile.slot, Some(aim_of_press(button, true, is_repeat)));
        self.pointer_is(tile, at);
        match self.grip(tile, at, button) {
            Some((window, smaller)) => {
                _ = input::move_to(at);
                drag.waiting = Some(Waiting { window, smaller, at, modifiers });
            }
            None => drag.held = self.grab(tile.slot, at, button, &modifiers, order.check)?,
        }
        Ok(drag)
    }

    fn grab(&self, slot: i32, at: Point, button: Button, modifiers: &[u16], check: &dyn Fn() -> Result<()>) -> Result<Vec<Held>> {
        self.will_read(slot, reading::with_mouse(at));
        let mut hands = Hands::new(&Real, check, &self.stuck);
        hands.grab(at, button, modifiers)?;
        Ok(hands.keep_holding())
    }

    /// Whether this is the title bar of a window that fills the desk, and the smaller size that it gets when it is dragged there.
    fn grip(&self, tile: Tile, at: Point, button: Button) -> Option<(Window, Rect)> {
        let window = window::at(at);
        let facts = window::facts(window).filter(|facts| facts.sizable && !facts.maximized)?;
        let size = self.keeper.smaller(&facts, tile.rect).filter(|_| button == Button::Left && self.book.slot_of(window) == Some(tile.slot))?;
        (window::part_at(window, at, 200) == Some(window::Part::Title)).then(|| (window, under(at, size, facts.rect)))
    }

    /// Before the button goes down: while the mouse moves a window, Windows wouldn't let it have another size.
    fn shrink(&self, window: Window, to: Rect) {
        window::place(window, to);
        let start = ticks();
        while window::facts(window).is_some_and(|facts| facts.rect.size() != to.size()) && ticks() - start < 400 {
            sleep(10);
        }
    }

    /// Moves the pointer when nobody else needs it, or tells the window that it had moved.
    pub fn hover(&self, tile: Tile, at: Point) -> Route {
        let Some(_turn) = self.turns.take_idle(tile.slot, &|last| self.open(last)) else {
            return if self.hover_quietly(tile, at) { Route::InPlace } else { Route::Ignored };
        };
        let at = tile.spot(Actor::User, at);
        if !input::move_to(at) {
            return Route::Ignored;
        }
        self.pointer_is(tile, at);
        Route::Real
    }

    fn perform(&self, tile: Tile, action: &Input, chords: &[keys::Chord], order: &Order) -> Result<()> {
        let spot = |at: &Point| tile.spot(order.actor, *at);
        let mouse = || Hands::new(&Real, order.check, &self.stuck);
        match action {
            Input::Hover { at } => {
                mouse().hover(spot(at))?;
                self.pointer_is(tile, spot(at));
            }
            Input::Click { at, button, count, modifiers, second } => {
                self.book.take_next(tile.slot);
                let at = spot(at);
                self.reach(tile, at)?;
                let count = self.clicks(tile.slot, at, *button, *count, *second, order)?;
                self.will_read(tile.slot, reading::with_mouse(at));
                mouse().click(at, *button, count, &keys::modifiers(modifiers))?;
                self.has_clicked(tile.slot, at, *button, Route::Real);
                self.pointer_is(tile, at);
                // Until the program has taken it, and a menu that it opens is there.
                window::responds(window::at(at), 300);
                sleep(30);
            }
            Input::Wheel { at, sideways, positive, notches, modifiers } => {
                self.reach(tile, spot(at))?;
                self.will_read(tile.slot, reading::with_mouse(spot(at)));
                mouse().wheel(spot(at), *sideways, *positive, *notches, &keys::modifiers(modifiers))?;
                self.pointer_is(tile, spot(at));
            }
            Input::Drag { path, button, modifiers } => {
                self.book.take_next(tile.slot);
                let path: Vec<Point> = path.iter().map(spot).collect();
                self.reach(tile, path[0])?;
                if path.iter().any(|at| is_drag(path[0], *at, tile))
                    && let Some((window, smaller)) = self.grip(tile, path[0], *button)
                {
                    self.shrink(window, smaller);
                }
                self.pointer_is(tile, path[0]);
                // From one window to another.
                [path.first(), path.last()].into_iter().flatten().for_each(|at| self.will_read(tile.slot, reading::with_mouse(*at)));
                let result = mouse().drag(&path, *button, &keys::modifiers(modifiers));
                self.pointer_is(tile, input::pointer().filter(|at| tile.rect.has(*at)).unwrap_or(path[0]));
                result?;
            }
            Input::Keys(_) => {
                self.go_to_new_window(tile.slot);
                // Win+R and Win+E need no window.
                let is_free = chords.iter().all(|chord| chord.codes.contains(&WIN));
                let check = || {
                    (order.check)()?;
                    self.keep_keyboard(tile.slot, is_free)
                };
                let copied = chords.iter().any(keys::Chord::copies).then(clipboard::number);
                let paste = if chords.iter().any(keys::Chord::pastes) { Some(self.boards.before_paste(tile.slot)?) } else { None };
                check()?;
                self.will_read(tile.slot, reading::with_keys());
                Hands::new(&Real, &check, &self.stuck).chords(chords)?;
                window::responds(window::foreground(), 100);
                if let Some(before) = copied {
                    self.boards.wait_until_copied(before);
                }
                if let Some(paste) = paste {
                    self.boards.wait_until_pasted(paste);
                }
            }
            Input::Text(text) => {
                self.go_to_new_window(tile.slot);
                let check = || {
                    (order.check)()?;
                    self.keep_keyboard(tile.slot, false)
                };
                check()?;
                self.will_read(tile.slot, reading::with_keys());
                Hands::new(&Real, &check, &self.stuck).text(text)?;
                window::responds(window::foreground(), 100);
            }
        }
        // Keys can have brought up another window here that got the rest of them.
        if matches!(action, Input::Keys(_) | Input::Text(_)) && self.book.slot_of(window::foreground()) == Some(tile.slot) {
            self.will_read(tile.slot, reading::with_keys());
        }
        Ok(())
    }

    fn pointer_is(&self, tile: Tile, at: Point) {
        let mut pointers = lock(&self.pointers);
        pointers.0.insert(tile.slot, at);
        pointers.1 = Some(tile.slot);
    }

    pub fn has_pointer(&self, slot: i32) -> bool {
        lock(&self.pointers).1 == Some(slot)
    }

    /// The desk's own pointer is there now, though the real one is not.
    pub(super) fn pointer_left(&self, slot: i32, at: Point) {
        let mut pointers = lock(&self.pointers);
        pointers.0.insert(slot, at);
        pointers.1 = pointers.1.filter(|holder| *holder != slot);
    }

    pub(super) fn has_clicked(&self, slot: i32, at: Point, button: Button, route: Route) {
        lock(&self.last_clicks).insert(slot, LastClick { at, button, ticks: ticks(), route });
    }

    /// How long the desk's last click still counts together with one there, and how it was done.
    fn last_click(&self, slot: i32, at: Point, button: Button) -> Option<(i64, Route)> {
        let limit = i64::from(input::double_click_ms());
        let last =
            lock(&self.last_clicks).get(&slot).filter(|last| is_same(last, at, button)).map(|last| (limit - (ticks() - last.ticks), last.route));
        last.filter(|(left, _)| *left > 0)
    }

    /// Whether the first click of a double one went as a message, so that the second one has to as well.
    pub(super) fn has_begun_quietly(&self, slot: i32, at: Point) -> bool {
        self.last_click(slot, at, Button::Left).is_some_and(|(_, route)| route == Route::InPlace)
    }

    /// Two clicks that were asked for one by one may not become a double click, and a double click has to become one.
    pub(super) fn clicks(&self, slot: i32, at: Point, button: Button, count: u32, second: bool, order: &Order) -> Result<u32> {
        let whole = if second { 2 } else { count };
        let Some((left, route)) = self.last_click(slot, at, button) else { return Ok(whole) };
        // Windows counts only real ones, so after a message both are needed.
        if second && route == Route::Real {
            return Ok(1);
        }
        for _ in 0..=left / 50 {
            (order.check)()?;
            sleep(50);
        }
        Ok(whole)
    }

    /// Makes sure that the mouse at this point meets this desk, and that no menu of another one swallows the click.
    fn reach(&self, tile: Tile, at: Point) -> Result<()> {
        let mut there = window::at(at);
        if there == backdrop::window() || matches!(window::class(there).as_str(), "Progman" | "WorkerW") {
            // The background closes an open menu, though it can't take the keyboard by a click.
            self.take_keyboard(backdrop::window());
            return Ok(());
        }
        let mut target = there;
        if self.book.slot_of(there) != Some(tile.slot) {
            // A window of another desk lies over this one.
            let own = self.book.windows(tile.slot).into_iter().find(|facts| is_seen(facts) && facts.rect.has(at));
            let Some(own) = own else { return failed(IN_THE_WAY) };
            window::raise(own.window);
            // Its program does that when it comes to it, and one that is always on top stays there.
            if !comes_true(RISES_MS, || {
                there = window::at(at);
                self.book.slot_of(there) == Some(tile.slot)
            }) {
                return failed(IN_THE_WAY);
            }
            target = there;
        }
        // An open menu takes the mouse as it is, and could close when its window gets the keyboard.
        if window::facts(there).is_some_and(|facts| is_menu(&facts)) {
            return Ok(());
        }
        if self.book.slot_of(window::foreground()) == Some(tile.slot) {
            return Ok(());
        }
        let can = window::facts(target).is_some_and(|facts| takes_keys(&facts));
        let next = if can { Some(target) } else { self.book.front(tile.slot).map(|facts| facts.window) };
        // A click gives the keyboard to the window by itself, so failing here is no failure.
        self.take_keyboard(next.unwrap_or(backdrop::window()));
        Ok(())
    }

    /// The window that was launched last gets the next keys, also when the desk already has the keyboard in another one.
    pub(super) fn go_to_new_window(&self, slot: i32) {
        if let Some(window) = self.book.take_next(slot)
            && window::facts(window).is_some_and(|facts| takes_keys(&facts))
        {
            self.book.set_front(slot, window);
            self.take_keyboard(window);
        }
    }

    /// Before each key: it may only go to this desk, whatever other programs do meanwhile.
    pub(super) fn keep_keyboard(&self, slot: i32, is_free: bool) -> Result<()> {
        let foreground = window::foreground();
        if self.book.slot_of(foreground) == Some(slot) {
            return Ok(());
        }
        let front = match self.book.front(slot) {
            Some(front) => front.window,
            None if is_free => backdrop::window(),
            None => return failed(NO_WINDOW),
        };
        if foreground == front || self.take_keyboard(front) { Ok(()) } else { failed(NO_KEYBOARD) }
    }

    /// Windows lets a program choose the window in front only while no menu is open, and when it has sent the last input.
    fn take_keyboard(&self, to: Window) -> bool {
        let arrived = |ms: i64| {
            let start = ticks();
            while window::foreground() != to {
                if ticks() - start >= ms {
                    return false;
                }
                sleep(5);
            }
            true
        };
        if window::foreground() == to {
            return true;
        }
        if let Some(menu) = window::busy().menu {
            window::cancel_mode(menu);
            let start = ticks();
            while window::busy().menu.is_some() && ticks() - start < 200 {
                sleep(5);
            }
        }
        let taken = window::set_foreground(to) && arrived(100) || {
            _ = input::nothing();
            window::set_foreground(to);
            arrived(300)
        };
        if taken {
            if !self.is_guarded.load(SeqCst) {
                self.is_guarded.store(window::guard_foreground(), SeqCst);
            }
            // It gives the keyboard on to the part of it that had it before, when it reads that it is in front.
            has_noticed(to, 200);
            self.keep_full_screen(to);
        }
        taken
    }

    /// A browser in full screen covers all desks again when it gets the keyboard. What follows has to meet its page as it was.
    fn keep_full_screen(&self, window: Window) {
        let Some(tile) = self.book.slot_of(window).and_then(|slot| self.book.tile(slot)) else { return };
        let is_too_large = || window::facts(window).is_some_and(|facts| is_full_screen(&facts, tile) && facts.rect != tile);
        let start = ticks();
        while is_too_large() && ticks() - start < 200 {
            window::cover(window, tile);
            has_noticed(window, 50);
        }
    }

    /// The turn goes to another desk although something is open here. Its agent has to hear of that.
    fn break_off(&self, slot: i32, is_wanted: bool) {
        let at = self.book.menus(slot).into_iter().map(|facts| facts.rect).collect();
        lock(&self.lost_menus).insert(slot, LostMenus { at, is_wanted });
        if let Some(menu) = window::busy().menu {
            window::cancel_mode(menu);
        }
    }
}

/// The title bar of a window that fills the desk was pressed. The button only goes down once it is dragged.
struct Waiting {
    window: Window,
    smaller: Rect,
    at: Point,
    modifiers: Vec<u16>,
}

/// The user's drag. The button is up again when it is dropped, before the turn ends.
pub struct LiveDrag {
    held: Vec<Held>,
    button: Button,
    stage: Arc<Stage>,
    tile: Tile,
    turn: Turn,
    waiting: Option<Waiting>,
    from: Point,
    has_moved: bool,
    /// The third click of three comes as a press.
    is_repeat: bool,
}

/// Whether a window can be the answer to it.
pub(super) fn can_open(action: &Input) -> bool {
    match action {
        Input::Click { .. } | Input::Keys(_) => true,
        Input::Text(text) => text.contains(['\n', '\r']),
        Input::Hover { .. } | Input::Wheel { .. } | Input::Drag { .. } => false,
    }
}

/// None: it leaves the menus as they are.
pub(super) fn aim(action: &Input, chords: &[keys::Chord]) -> Option<Aim> {
    let selects_all = |chord: &keys::Chord| chord.codes == [keys::CTRL, u16::from(b'A')];
    match action {
        Input::Click { button: Button::Left, count, second, .. } if *second || *count > 1 => Some(Aim::Other),
        Input::Drag { button: Button::Left, .. } | Input::Text(_) => Some(Aim::Other),
        Input::Click { .. } | Input::Drag { .. } => Some(Aim::Menu),
        Input::Keys(_) if chords.iter().all(|chord| selects_all(chord) || chord.copies() || chord.pastes()) => Some(Aim::Other),
        Input::Keys(_) => Some(Aim::Key),
        Input::Hover { .. } | Input::Wheel { .. } => None,
    }
}

fn aim_of_press(button: Button, has_moved: bool, is_repeat: bool) -> Aim {
    if button == Button::Left && (has_moved || is_repeat) { Aim::Other } else { Aim::Menu }
}

impl LiveDrag {
    fn press(&mut self, waiting: &Waiting) -> Result<()> {
        // The user may still move the pointer, so nothing but Windows can say no.
        self.held = self.stage.grab(self.tile.slot, waiting.at, self.button, &waiting.modifiers, &|| Ok(()))?;
        Ok(())
    }
}

impl Drop for LiveDrag {
    fn drop(&mut self) {
        if let Some(at) = input::pointer().filter(|_| !self.held.is_empty()) {
            self.stage.will_read(self.tile.slot, reading::with_mouse(at));
        }
        self.stage.stuck.let_go(&Real, &mut self.held);
        self.stage.book.acted(self.tile.slot, true);
        if aim_of_press(self.button, self.has_moved, self.is_repeat) == Aim::Menu {
            self.stage.will_open(self.tile.slot, Some(Aim::Menu));
        }
        // Letting go of the right button opens a menu.
        self.turn.may_open = true;
    }
}

impl Drag for LiveDrag {
    fn move_to(&mut self, at: Point) -> Result<()> {
        let at = self.tile.spot(Actor::User, at);
        let tile = self.tile;
        self.has_moved |= is_drag(self.from, at, tile);
        if let Some(waiting) = self.waiting.take_if(|waiting| is_drag(waiting.at, at, tile)) {
            self.stage.shrink(waiting.window, waiting.smaller);
            self.press(&waiting)?;
        }
        if !input::move_to(at) {
            return failed("Windows takes no mouse input at the moment.");
        }
        self.stage.pointer_is(self.tile, at);
        Ok(())
    }

    fn act(&mut self, input: &Input, order: &Order) -> Result<Done> {
        let chords = match input {
            Input::Keys(keys) => keys::chords(keys, input::key_of)?,
            _ => Vec::new(),
        };
        self.stage.perform(self.tile, input, &chords, order)?;
        Ok(Done { route: Route::Real, changed: None, notice: None })
    }

    fn release(mut self: Box<Self>, at: Point) -> Result<()> {
        let moved = self.move_to(at);
        // It was only a click.
        if let Some(waiting) = self.waiting.take() {
            self.press(&waiting)?;
        }
        let at = self.tile.spot(Actor::User, at);
        self.stage.will_read(self.tile.slot, reading::with_mouse(at));
        self.stage.stuck.let_go(&Real, &mut self.held);
        // So that a click that follows doesn't become a double click with it.
        self.stage.has_clicked(self.tile.slot, at, self.button, Route::Real);
        window::responds(window::at(at), 100);
        moved
    }
}

fn join(notice: Option<String>, more: Option<&str>) -> Option<String> {
    match (notice, more) {
        (Some(notice), Some(more)) => Some(format!("{notice} {more}")),
        (notice, more) => notice.or(more.map(str::to_owned)),
    }
}

/// Looks at once, and then again until the time is over.
fn comes_true(most_ms: i64, mut look: impl FnMut() -> bool) -> bool {
    let start = ticks();
    loop {
        if look() {
            return true;
        }
        if ticks() - start >= most_ms {
            return false;
        }
        sleep(5);
    }
}

fn is_drag(from: Point, to: Point, tile: Tile) -> bool {
    (from.x - to.x).abs().max((from.y - to.y).abs()) * 100 >= DRAG_BEGINS * tile.scale
}

fn is_same(last: &LastClick, at: Point, button: Button) -> bool {
    last.button == button && (last.at.x - at.x).abs() <= SAME_PLACE && (last.at.y - at.y).abs() <= SAME_PLACE
}

/// Keys go to a menu that was opened for them, and so does the mouse where the menu was.
fn meant_for_a_menu(input: &Input, lost: &LostMenus, spot: impl Fn(Point) -> Point) -> bool {
    let hits = |at: &Point| lost.at.iter().any(|menu| menu.has(spot(*at)));
    match input {
        Input::Keys(_) | Input::Text(_) => lost.is_wanted,
        Input::Click { at, .. } | Input::Hover { at } | Input::Wheel { at, .. } => hits(at),
        Input::Drag { path, .. } => hits(&path[0]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sidedesk_shared::tiling::tile_of;

    fn tile(scale: i32) -> Tile {
        Tile { slot: 1, rect: tile_of(1, scale), scale }
    }

    #[test]
    fn every_pixel_of_the_agent_comes_back() {
        for scale in [100, 150] {
            let tile = tile(scale);
            for n in 0..900 {
                let at = Point { x: n + 540, y: n };
                assert_eq!(tile.to_agent(tile.to_screen(at)), at);
                assert!(tile.rect.has(tile.to_screen(at)));
            }
        }
        assert_eq!(tile(100).to_screen(Point { x: 5, y: 6 }), Point { x: 1685, y: 126 });
        assert_eq!(tile(150).to_screen(Point { x: 1, y: 0 }), Point { x: 2522, y: 180 });
        assert_eq!(tile(150).rect_to_agent(tile(150).rect), Rect::new(0, 0, 1440, 900));
        assert_eq!(tile(150).spot(Actor::User, Point { x: 2159, y: 7 }), Point { x: 4679, y: 187 });
        assert_eq!(tile(150).to_agent(Point { x: 2519, y: 179 }), Point { x: -1, y: -1 });
    }

    #[test]
    fn only_what_was_meant_for_a_lost_menu_is_refused() {
        let lost = |is_wanted| LostMenus { at: vec![Rect::new(1700, 150, 100, 200)], is_wanted };
        let menus = lost(true);
        let meant = |input: Input| meant_for_a_menu(&input, &menus, |at| tile(100).spot(Actor::Agent, at));
        let hover = |x, y| Input::Hover { at: Point { x, y } };
        assert!(meant(hover(30, 40)) && !meant(hover(300, 40)));
        assert!(meant(Input::Keys("down enter".into())) && meant(Input::Text("x".into())));
        assert!(!meant(Input::Drag { path: vec![Point { x: 500, y: 5 }, Point { x: 30, y: 40 }], button: Button::Left, modifiers: String::new() }));
        let by_product = |input: Input| meant_for_a_menu(&input, &lost(false), |at| tile(100).spot(Actor::Agent, at));
        assert!(by_product(hover(30, 40)) && !by_product(Input::Keys("ctrl+c".into())) && !by_product(Input::Text("x".into())));
    }

    #[test]
    fn what_is_done_to_open_a_menu() {
        let click = |button, count, second| aim(&Input::Click { at: Point::default(), button, count, modifiers: String::new(), second }, &[]);
        assert_eq!([click(Button::Left, 1, false), click(Button::Right, 1, false), click(Button::Right, 2, false)], [Some(Aim::Menu); 3]);
        assert_eq!([click(Button::Left, 2, false), click(Button::Left, 3, false), click(Button::Left, 1, true)], [Some(Aim::Other); 3]);
        let drag = |button| aim(&Input::Drag { path: vec![Point::default(); 2], button, modifiers: String::new() }, &[]);
        assert_eq!((drag(Button::Left), drag(Button::Right)), (Some(Aim::Other), Some(Aim::Menu)));
        let press = |codes: &[u16]| aim(&Input::Keys(String::new()), &[keys::Chord { codes: codes.to_vec() }]);
        let (a, c, f) = (b'A'.into(), b'C'.into(), b'F'.into());
        assert_eq!([press(&[keys::CTRL, a]), press(&[keys::CTRL, c]), aim(&Input::Text("x".into()), &[])], [Some(Aim::Other); 3]);
        assert_eq!([press(&[keys::ALT, f]), press(&[keys::ENTER]), press(&[keys::CTRL, keys::SHIFT, a])], [Some(Aim::Key); 3]);
        assert_eq!(aim(&Input::Hover { at: Point::default() }, &[]), None);
        assert_eq!([aim_of_press(Button::Left, false, false), aim_of_press(Button::Right, true, true)], [Aim::Menu; 2]);
        assert_eq!([aim_of_press(Button::Left, true, false), aim_of_press(Button::Left, false, true)], [Aim::Other; 2]);
    }

    #[test]
    fn a_window_that_rises_is_waited_for_and_one_that_stays_below_is_not_clicked() {
        let looks = std::cell::Cell::new(0);
        let looks = &looks;
        let rises_at = |n| {
            looks.set(0);
            move || {
                looks.set(looks.get() + 1);
                looks.get() >= n
            }
        };
        assert!(comes_true(RISES_MS, rises_at(1)) && looks.get() == 1);
        assert!(comes_true(RISES_MS, rises_at(3)) && looks.get() == 3);
        let start = ticks();
        assert!(!comes_true(60, || false) && ticks() - start >= 60);
    }

    #[test]
    fn a_drag_begins_with_a_real_movement() {
        let from = Point { x: 500, y: 200 };
        let to = |x| Point { x, y: 200 };
        assert!(!is_drag(from, to(503), tile(100)) && is_drag(from, to(496), tile(100)));
        assert!(!is_drag(from, to(505), tile(150)) && is_drag(from, to(506), tile(150)));
    }

    #[test]
    fn clicks_count_together_only_at_one_place() {
        let last = LastClick { at: Point { x: 50, y: 50 }, button: Button::Left, ticks: 0, route: Route::Real };
        assert!(is_same(&last, Point { x: 53, y: 48 }, Button::Left));
        assert!(!is_same(&last, Point { x: 60, y: 50 }, Button::Left) && !is_same(&last, Point { x: 50, y: 50 }, Button::Right));
    }
}
