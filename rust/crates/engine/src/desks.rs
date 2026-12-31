//! Which desks there are, in which places, and whose they are.

use crate::control::Control;
use crate::fault::{Fault, Result, failed, lock, wait};
use crate::history::History;
use crate::screen::{Button, Drag, Opening, Platform, Screen};
use serde_json::Value;
use sidedesk_shared::Json;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

pub struct Desk {
    pub key: String,
    pub slot: i32,
    pub screen: Arc<dyn Screen>,
    pub history: Mutex<History>,
    pub agent: Mutex<Agent>,
    pub control: Mutex<Control>,
    /// Told of every change of `control` that somebody can be waiting for.
    pub told: Condvar,
    /// The button that the user holds down here.
    pub drag: Mutex<Option<(Button, Box<dyn Drag>)>>,
    /// The connection that takes the desk along when it ends.
    owner: Mutex<Option<u64>>,
    is_closing: AtomicBool,
    /// By the user, although an agent works there.
    is_shut: AtomicBool,
    /// Set when its system says that it has ended, also when we ended it.
    is_over: Arc<AtomicBool>,
    /// It ended by itself, and an agent worked there.
    has_ended: AtomicBool,
}

/// Who works there, as the client says.
#[derive(Clone, Debug, Default)]
pub struct Agent {
    pub label: String,
    pub pid: Value,
    pub started: Value,
    pub chat: Value,
    pub folder: Value,
}

impl Agent {
    pub fn note(&mut self, request: &Json) {
        let given = |name: &str| request.get(name).filter(|value| !value.is_null()).cloned();
        if let Some(Value::String(label)) = given("agent") {
            self.label = label;
        }
        if let Some(pid) = given("agentPid") {
            (self.pid, self.started) = (pid, given("agentStarted").unwrap_or_default());
        }
        // The two count only together.
        if let Some(folder) = given("agentFolder") {
            (self.folder, self.chat) = (folder, given("agentChat").unwrap_or_default());
        }
    }
}

impl Desk {
    /// Fails once the desk is being closed, so that nothing more happens there.
    pub fn check(&self) -> Result<()> {
        match self.is_closing.load(SeqCst) {
            _ if self.has_ended.load(SeqCst) => Err(Fault::Over),
            false => Ok(()),
            true if self.is_shut.load(SeqCst) => Err(Fault::Shut),
            true => failed("this desktop was closed"),
        }
    }

    /// Waits until something may have changed in `control`, but not long, since a client that leaves tells nobody.
    pub fn wait<'a>(&self, control: MutexGuard<'a, Control>, ms: i64) -> MutexGuard<'a, Control> {
        wait(&self.told, control, ms.clamp(0, 250) as u64)
    }

    /// Lets go of the button that the user left down here.
    pub fn end_drag(&self) {
        drop(lock(&self.drag).take());
    }

    pub fn claim(&self, connection: u64) {
        *lock(&self.owner) = Some(connection);
    }

    /// One of the user's own, where no agent works.
    pub fn is_own(&self) -> bool {
        is_own(&self.key)
    }
}

pub fn is_own(key: &str) -> bool {
    number_of_own(key).is_some()
}

/// `user-own` is the first one, then come `user-own-2` and so on.
fn number_of_own(key: &str) -> Option<u32> {
    match key.strip_prefix("user-own")? {
        "" => Some(1),
        rest => rest.strip_prefix('-').map(|number| number.parse().unwrap_or(u32::MAX)),
    }
}

/// A place is taken from before its desk opens until after it has closed.
struct Place {
    slot: i32,
    desk: Option<Arc<Desk>>,
}

#[derive(Default)]
pub struct Desks {
    places: Mutex<BTreeMap<String, Place>>,
    changed: Condvar,
    /// Those that the user closed, with the connection of their agent, until that has been told.
    shut: Mutex<HashMap<String, u64>>,
    /// The same for those that ended by themselves.
    ended: Mutex<HashMap<String, u64>>,
}

impl Desks {
    /// None also while it opens or closes.
    pub fn find(&self, key: &str) -> Option<Arc<Desk>> {
        lock(&self.places).get(key)?.desk.clone()
    }

    pub fn all(&self) -> Vec<Arc<Desk>> {
        let mut all: Vec<_> = lock(&self.places).values().filter_map(|place| place.desk.clone()).collect();
        all.sort_by_key(|desk| desk.slot);
        all
    }

    /// The first desk of the user's own, or one more. Also says whether it was made for this.
    pub fn own(self: &Arc<Self>, is_new: bool, full: bool, platform: &dyn Platform) -> Result<(Arc<Desk>, bool)> {
        let first = self.all().into_iter().filter(|desk| desk.is_own()).min_by_key(|desk| number_of_own(&desk.key));
        if let Some(desk) = first.filter(|_| !is_new) {
            return Ok((desk, false));
        }
        for number in 1.. {
            let key = if number == 1 { "user-own".to_owned() } else { format!("user-own-{number}") };
            if is_new && lock(&self.places).contains_key(&key) {
                continue;
            }
            let (desk, is_made) = self.reach(&key, full, platform)?;
            // Somebody else can have made this one in the meantime.
            if is_made || !is_new {
                return Ok((desk, is_made));
            }
        }
        failed("no desktop is free")
    }

    pub fn find_or_open(self: &Arc<Self>, key: &str, platform: &dyn Platform) -> Result<Arc<Desk>> {
        self.reach(key, false, platform).map(|(desk, _)| desk)
    }

    /// Also says whether it was made for this.
    fn reach(self: &Arc<Self>, key: &str, full: bool, platform: &dyn Platform) -> Result<(Arc<Desk>, bool)> {
        let mut places = lock(&self.places);
        loop {
            match places.get(key) {
                Some(Place { desk: Some(desk), .. }) => return Ok((desk.clone(), false)),
                Some(_) => places = wait(&self.changed, places, 1000),
                None => break,
            }
        }
        let room = platform.room();
        let Some(slot) = (0..room).find(|slot| places.values().all(|place| place.slot != *slot)) else {
            return failed(format_args!("there is no room for another desktop: {room} are in use, and one of them has to be closed first"));
        };
        places.insert(key.to_owned(), Place { slot, desk: None });
        drop(places);
        // Gives the place back also when opening panics.
        let mut taken = Taken { desks: self, key, desk: None };
        let is_over = Arc::new(AtomicBool::new(false));
        let screen = platform.open(Opening { slot, key, full, ended: self.when_over(is_over.clone()) })?;
        let desk = Arc::new(Desk {
            key: key.to_owned(),
            slot,
            screen,
            history: Mutex::default(),
            agent: Mutex::default(),
            control: Mutex::new(Control::new(is_own(key))),
            told: Condvar::new(),
            drag: Mutex::default(),
            owner: Mutex::default(),
            is_closing: AtomicBool::new(false),
            is_shut: AtomicBool::new(false),
            is_over,
            has_ended: AtomicBool::new(false),
        });
        taken.desk = Some(desk.clone());
        drop(taken);
        if desk.is_over.load(SeqCst) {
            self.close(&desk, false);
            return failed("the desktop ended as soon as it was there");
        }
        Ok((desk, true))
    }

    /// Notes that the desk with this mark has ended, and closes it. That on a thread of its own, since it may wait for the caller.
    fn when_over(self: &Arc<Self>, mark: Arc<AtomicBool>) -> Arc<dyn Fn() + Send + Sync> {
        let desks = Arc::downgrade(self);
        Arc::new(move || {
            let Some(desks) = desks.upgrade().filter(|_| !mark.swap(true, SeqCst)) else { return };
            // Not there while it opens, when `reach` sees the mark, or when somebody closes it already.
            let Some(desk) = desks.all().into_iter().find(|desk| Arc::ptr_eq(&desk.is_over, &mark)) else { return };
            let mut ended = lock(&desks.ended);
            // Under the lock, so that who hears of it from the desk itself isn't told once more.
            desk.has_ended.store(!desk.is_own(), SeqCst);
            ended.extend(lock(&desk.owner).filter(|_| !desk.is_own()).map(|agent| (desk.key.clone(), agent)));
            drop(ended);
            std::thread::spawn(move || {
                // Its agent has closed it, or has gone.
                if !desks.close(&desk, false) {
                    desks.take_ended(&desk.key);
                }
            });
        })
    }

    /// Returns when it is closed. False when somebody else does that already.
    pub fn close(&self, desk: &Arc<Desk>, kindly: bool) -> bool {
        match lock(&self.places).get_mut(&desk.key) {
            Some(place) if place.desk.as_ref().is_some_and(|there| Arc::ptr_eq(there, desk)) => {
                // Under the lock, so that nobody finds it gone and still open.
                desk.is_closing.store(true, SeqCst);
                place.desk = None;
            }
            _ => return false,
        }
        desk.told.notify_all();
        // Nothing to put back: the place just becomes free, also after a panic.
        let _closing = Taken { desks: self, key: &desk.key, desk: None };
        desk.end_drag();
        desk.screen.close(kindly);
        true
    }

    /// Closes it for the user. An agent that worked there is told with its next call.
    pub fn shut(&self, desk: &Arc<Desk>) {
        let agent = lock(&desk.owner).filter(|_| !desk.is_own());
        // Before it closes, or the agent could be given a new one in between.
        if let Some(connection) = agent {
            desk.is_shut.store(true, SeqCst);
            lock(&self.shut).insert(desk.key.clone(), connection);
        }
        if !self.close(desk, true) && agent.is_some() {
            self.told(&desk.key);
        }
    }

    pub fn is_shut(&self, key: &str) -> bool {
        lock(&self.shut).contains_key(key)
    }

    pub fn told(&self, key: &str) {
        lock(&self.shut).remove(key);
        self.take_ended(key);
    }

    /// Whether the agent of this desk still has to hear that the last one ended by itself.
    pub fn has_ended(&self, key: &str) -> bool {
        lock(&self.ended).contains_key(key)
    }

    pub fn take_ended(&self, key: &str) -> bool {
        lock(&self.ended).remove(key).is_some()
    }

    /// The agents of this connection need not be told any more.
    pub fn forget(&self, connection: u64) {
        for told_later in [&self.shut, &self.ended] {
            lock(told_later).retain(|_, agent| *agent != connection);
        }
    }

    /// Those that this connection claimed last.
    pub fn owned_by(&self, connection: u64) -> Vec<Arc<Desk>> {
        self.all().into_iter().filter(|desk| *lock(&desk.owner) == Some(connection)).collect()
    }
}

struct Taken<'a> {
    desks: &'a Desks,
    key: &'a str,
    desk: Option<Arc<Desk>>,
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        let mut places = lock(&self.desks.places);
        match self.desk.take() {
            None => _ = places.remove(self.key),
            Some(desk) => _ = places.get_mut(self.key).map(|place| place.desk = Some(desk)),
        }
        self.desks.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pretend::Pretend;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn a_new_desk_takes_the_lowest_free_place() {
        let (desks, platform) = (Arc::new(Desks::default()), Pretend::default());
        let slot = |key: &str| desks.find_or_open(key, &platform).map(|desk| desk.slot);
        assert_eq!([slot("a"), slot("b"), slot("c"), slot("b")], [Ok(0), Ok(1), Ok(2), Ok(1)]);
        let b = desks.find("b").unwrap();
        assert!(b.check().is_ok() && desks.close(&b, false) && b.check().is_err());
        assert!(!desks.close(&b, false) && desks.find("b").is_none());
        assert_eq!((slot("d"), slot("e")), (Ok(1), Ok(3)));
        for n in 4..12 {
            assert_eq!(slot(&format!("more {n}")), Ok(n));
        }
        assert!(matches!(slot("one more"), Err(Fault::Failed(words)) if words.contains("are in use")));
        assert_eq!(slot("a"), Ok(0));
    }

    #[test]
    fn a_place_stays_taken_until_its_desk_has_closed() {
        let (desks, platform) = (Arc::new(Desks::default()), Arc::new(Pretend::default()));
        *lock(&platform.closing_takes) = Duration::from_millis(300);
        let old = desks.find_or_open("a", &*platform).unwrap();
        let (all, desk) = (desks.clone(), old.clone());
        let closing = std::thread::spawn(move || all.close(&desk, false));
        while desks.find("a").is_some() {
            std::thread::yield_now();
        }
        assert_eq!(desks.find_or_open("b", &*platform).unwrap().slot, 1);
        // The same key waits, and gets a new desk.
        let new = desks.find_or_open("a", &*platform).unwrap();
        assert!(closing.join().unwrap() && new.slot == 0 && !Arc::ptr_eq(&old, &new));
    }

    #[test]
    fn a_desk_that_does_not_open_leaves_no_trace() {
        let (desks, platform) = (Arc::new(Desks::default()), Pretend::default());
        platform.refuses.store(true, SeqCst);
        assert!(desks.find_or_open("a", &platform).is_err());
        platform.refuses.store(false, SeqCst);
        assert_eq!(desks.find_or_open("b", &platform).unwrap().slot, 0);
    }

    #[test]
    fn the_users_own_desks_are_counted() {
        let (desks, platform) = (Arc::new(Desks::default()), Pretend::default());
        let own = |is_new| desks.own(is_new, false, &platform).map(|(desk, is_made)| (desk.key.clone(), is_made)).unwrap();
        assert_eq!([own(false), own(false)], [("user-own".into(), true), ("user-own".into(), false)]);
        assert_eq!([own(true), own(true)], [("user-own-2".into(), true), ("user-own-3".into(), true)]);
        desks.close(&desks.find("user-own").unwrap(), true);
        assert_eq!([own(false), own(true)], [("user-own-2".into(), false), ("user-own".into(), true)]);
        assert!(is_own("user-own-12") && !is_own("user-owner") && !is_own("main"));
    }

    #[test]
    fn a_desk_that_ends_by_itself_goes_away() {
        let (desks, platform) = (Arc::new(Desks::default()), Pretend::default());
        let old = desks.find_or_open("a", &platform).unwrap();
        let ended = lock(&platform.ended).remove(0);
        ended();
        while desks.find("a").is_some() {
            std::thread::yield_now();
        }
        assert!(old.check().is_err());
        let new = desks.find_or_open("a", &platform).unwrap();
        ended();
        std::thread::sleep(Duration::from_millis(50));
        assert!(new.check().is_ok(), "an old message doesn't close the new desk");
    }

    /// Its desks end while they open, or right after.
    struct Fragile(Pretend);

    impl Platform for Fragile {
        fn room(&self) -> i32 {
            self.0.room()
        }

        fn open(&self, opening: Opening) -> Result<Arc<dyn Screen>> {
            let ended = opening.ended.clone();
            std::thread::spawn(move || ended());
            self.0.open(opening)
        }

        fn ping(&self) -> Json {
            self.0.ping()
        }

        fn special(&self, op: &str, request: &Json, asker: &crate::screen::Asker) -> Option<Result<Json>> {
            self.0.special(op, request, asker)
        }
    }

    #[test]
    fn a_desk_that_ends_while_it_opens_does_not_stay() {
        let (desks, platform) = (Arc::new(Desks::default()), Fragile(Pretend::default()));
        for _ in 0..500 {
            _ = desks.find_or_open("a", &platform);
            let start = std::time::Instant::now();
            while desks.find("a").is_some() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn only_a_desk_that_ends_by_itself_leaves_a_note() {
        let (desks, platform) = (Arc::new(Desks::default()), Pretend::default());
        let open = |key: &str, connection| {
            let desk = desks.find_or_open(key, &platform).unwrap();
            desk.claim(connection);
            (desk, lock(&platform.ended).pop().unwrap())
        };
        // The system says so too when we have closed it.
        let (closed, ended) = open("a", 1);
        desks.close(&closed, false);
        ended();
        assert!(!desks.has_ended("a") && closed.check() == failed("this desktop was closed"));

        let (gone, ended) = open("a", 1);
        ended();
        ended();
        assert!(desks.has_ended("a") && gone.check() == Err(Fault::Over));
        while desks.find("a").is_some() {
            std::thread::yield_now();
        }
        desks.forget(2);
        assert!(desks.has_ended("a"));
        desks.forget(1);
        assert!(!desks.has_ended("a"), "nobody is left to hear it");

        // No agent has claimed it.
        desks.find_or_open("b", &platform).unwrap();
        lock(&platform.ended).pop().unwrap()();
        assert!(!desks.has_ended("b"));
    }

    #[test]
    fn the_last_claim_counts() {
        let (desks, platform) = (Arc::new(Desks::default()), Pretend::default());
        let desk = desks.find_or_open("a", &platform).unwrap();
        desk.claim(1);
        desk.claim(2);
        assert_eq!((desks.owned_by(1).len(), desks.owned_by(2).len()), (0, 1));
    }

    #[test]
    fn chat_and_folder_count_only_together() {
        let mut agent = Agent::default();
        let mut note = |request: Value| {
            agent.note(request.as_object().unwrap());
            (agent.chat.clone(), agent.folder.clone())
        };
        assert_eq!(note(json!({ "agentChat": "one" })), (json!(null), json!(null)));
        assert_eq!(note(json!({ "agentChat": "one", "agentFolder": "C:\\" })), (json!("one"), json!("C:\\")));
        assert_eq!(note(json!({ "agent": "x" })), (json!("one"), json!("C:\\")));
        assert_eq!(note(json!({ "agentFolder": "D:\\", "agentChat": null })), (json!(null), json!("D:\\")));
    }
}
