//! The last things that happened on a desk, for the app to show.

use crate::control::Ended;
use crate::deed::Deed;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

/// About as many as the app shows.
const ACTIONS: usize = 100;
/// Rare beside the actions, so these reach back further than those do.
const EVENTS: usize = 40;
const BUSY_MS: i64 = 15_000;

/// For something that was held back because of the user.
pub const HELD: &str = "held";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Agent,
    User,
}

#[derive(Clone, Debug)]
pub enum Event {
    Taken,
    Returned(Ended),
    Asked(String),
}

struct Action {
    id: u64,
    at: i64,
    by: By,
    deed: Deed,
    ms: i64,
    ok: bool,
    route: Option<&'static str>,
}

struct GoingOn {
    token: u64,
    deed: Deed,
    by: By,
    started: i64,
}

/// Times called `ticks` are those of `clock::ticks`.
#[derive(Default)]
pub struct History {
    actions: VecDeque<Action>,
    events: VecDeque<(u64, i64, Event)>,
    last_id: u64,
    going_on: Vec<GoingOn>,
    last_token: u64,
    count: u64,
    /// The agent's last action, and when it ended.
    last: Option<(Deed, i64)>,
}

fn unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64)
}

fn keep<T>(list: &mut VecDeque<T>, row: T, most: usize) {
    if list.len() == most {
        list.pop_front();
    }
    list.push_back(row);
}

impl History {
    /// The answer is for `end`.
    pub fn begin(&mut self, deed: Deed, by: By, ticks: i64) -> u64 {
        self.last_token += 1;
        self.going_on.push(GoingOn { token: self.last_token, deed, by, started: ticks });
        self.last_token
    }

    pub fn end(&mut self, token: u64, route: Option<&'static str>, ok: bool, ticks: i64) {
        let Some(GoingOn { deed, by, started, .. }) = self.stop(token) else { return };
        let (ms, now) = (ticks - started, unix_ms());
        if route != Some(HELD) {
            self.count += 1;
            if by == By::Agent {
                self.last = Some((deed.clone(), ticks));
            }
        }
        // The app sends what the user types one by one.
        let last_id = self.last_id;
        if deed == Deed::Type(1)
            && let Some(Action { at, deed: Deed::Type(length), ms, .. }) =
                self.actions.back_mut().filter(|last| last.id == last_id && (last.by, last.ok, by, ok) == (By::User, true, By::User, true))
        {
            *length += 1;
            *ms = now - *at;
            return;
        }
        self.last_id += 1;
        keep(&mut self.actions, Action { id: self.last_id, at: now - ms, by, deed, ms, ok, route }, ACTIONS);
    }

    /// Ends it without a trace.
    pub fn give_up(&mut self, token: u64) {
        self.stop(token);
    }

    fn stop(&mut self, token: u64) -> Option<GoingOn> {
        let at = self.going_on.iter().position(|other| other.token == token)?;
        Some(self.going_on.remove(at))
    }

    pub fn note(&mut self, event: Event) {
        self.last_id += 1;
        keep(&mut self.events, (self.last_id, unix_ms(), event), EVENTS);
    }

    /// The last `count` rows, oldest first.
    pub fn rows(&self, count: usize) -> Vec<Value> {
        let by = |by: By| if by == By::User { "user" } else { "agent" };
        let actions = self.actions.iter().map(|action| {
            let mut row =
                json!({ "id": action.id, "at": action.at, "by": by(action.by), "did": action.deed.json(), "ms": action.ms, "ok": action.ok });
            if let Some(route) = action.route {
                row["route"] = route.into();
            }
            (action.id, row)
        });
        let events = self.events.iter().map(|(id, at, event)| {
            let row = match event {
                Event::Asked(message) => json!({ "id": id, "at": at, "by": by(By::Agent), "event": "asked", "message": message }),
                Event::Taken => json!({ "id": id, "at": at, "by": by(By::User), "event": "taken" }),
                Event::Returned(how) => json!({ "id": id, "at": at, "by": by(By::User), "event": how.event() }),
            };
            (*id, row)
        });
        let mut rows: Vec<(u64, Value)> = actions.chain(events).collect();
        rows.sort_unstable_by_key(|(id, _)| *id);
        let left_out = rows.len().saturating_sub(count);
        rows.into_iter().skip(left_out).map(|(_, row)| row).collect()
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn doing(&self) -> Option<Value> {
        self.going_on.last().map(|now| now.deed.json())
    }

    /// The agent's last action that has ended, and how long ago.
    pub fn last(&self, ticks: i64) -> Option<(Value, i64)> {
        self.last.as_ref().map(|(deed, ended)| (deed.json(), ticks - ended))
    }

    pub fn is_working(&self, ticks: i64) -> bool {
        self.going_on.iter().any(|now| now.by == By::Agent) || self.last.as_ref().is_some_and(|(_, ended)| ticks - ended < BUSY_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Button;

    const CLICK: Deed = Deed::Click(Button::Left, 1);

    #[test]
    fn a_row_says_what_when_who_and_how() {
        let mut history = History::default();
        assert!(history.last(0).is_none() && !history.is_working(0));
        let token = history.begin(CLICK, By::Agent, 0);
        assert_eq!(history.doing(), Some(json!({ "do": "click" })));
        history.end(token, Some("real"), false, 5);
        history.note(Event::Asked("Sign in".into()));
        history.note(Event::Returned(Ended::Idle));
        let mut rows = history.rows(10);
        rows.iter_mut().for_each(|row| assert!(row["at"].take().is_i64()));
        let expected = json!([
            { "id": 1, "at": null, "by": "agent", "did": { "do": "click" }, "ms": 5, "ok": false, "route": "real" },
            { "id": 2, "at": null, "by": "agent", "event": "asked", "message": "Sign in" },
            { "id": 3, "at": null, "by": "user", "event": "returned-idle" },
        ]);
        assert_eq!(Value::from(rows), expected);
        assert_eq!((history.doing(), history.last(305)), (None, Some((json!({ "do": "click" }), 300))));
        assert!(history.is_working(15_000) && !history.is_working(16_000));
        history.begin(Deed::Look, By::Agent, 16_000);
        assert!(history.is_working(90_000));
    }

    #[test]
    fn a_flood_of_actions_leaves_the_events_there() {
        let mut history = History::default();
        history.note(Event::Taken);
        for n in 0..1000 {
            let token = history.begin(CLICK, By::Agent, n);
            history.end(token, None, true, n);
        }
        let rows = history.rows(usize::MAX);
        assert_eq!((rows.len(), &rows[0]["event"], &rows[1]["id"], history.count()), (ACTIONS + 1, &json!("taken"), &json!(902), 1000));
        (0..1000).for_each(|_| history.note(Event::Taken));
        assert_eq!(history.rows(usize::MAX).len(), ACTIONS + EVENTS);
        assert!(history.rows(3).is_sorted_by_key(|row| row["id"].as_u64()) && history.rows(3).len() == 3);
    }

    #[test]
    fn single_characters_of_the_user_are_one_row() {
        let mut history = History::default();
        let mut act = |deed: Deed, by: By, route: &'static str| {
            let token = history.begin(deed, by, 0);
            history.end(token, Some(route), true, 1);
            (history.rows(100).last().unwrap()["did"]["length"].clone(), history.rows(100).len(), history.count())
        };
        assert_eq!(act(CLICK, By::Agent, "real"), (Value::Null, 1, 1));
        assert_eq!(act(Deed::Type(1), By::User, "real"), (json!(1), 2, 2));
        assert_eq!(act(Deed::Type(1), By::User, "real"), (json!(2), 2, 3));
        assert_eq!(act(Deed::Type(7), By::User, "real"), (json!(7), 3, 4));
        assert_eq!(act(Deed::Type(1), By::Agent, "real").1, 4);
        assert_eq!(act(Deed::Type(1), By::User, "real").1, 5);
        assert_eq!(act(Deed::Look, By::Agent, HELD), (Value::Null, 6, 6));
        assert_eq!(act(Deed::Type(1), By::User, "real").1, 7);
        history.note(Event::Taken);
        let token = history.begin(Deed::Type(1), By::User, 0);
        history.end(token, None, true, 1);
        assert_eq!(history.rows(100).len(), 9, "something came between");
        assert_eq!(history.last(1).unwrap().0, json!({ "do": "type", "length": 1 }), "neither the user's nor what was held");
        history.begin(CLICK, By::User, 90_000);
        assert!(!history.is_working(90_000));
    }
}
