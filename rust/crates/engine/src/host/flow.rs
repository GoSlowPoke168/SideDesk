//! What the host does next. It only decides; `mod.rs` does it.

use sidedesk_shared::Json;
use sidedesk_shared::state::Problem;

/// After sleep the session can be reached again within a second or two. Each further wait is twice as long, up to the most that a
/// user who has just come back should have to wait.
const TRY_MS: i64 = 1000;
const LONGEST_TRY_MS: i64 = 30_000;
/// A connection that held longer than those which break off at once, so the next trouble is a new one.
const HELD_MS: i64 = 10_000;
/// Windows gives programs 5 s to end at sign-out. An agent that still answers after this isn't about to end.
const PROOF_MS: i64 = 7000;
/// The shell starts the entries within a minute, also when the PC is slow and starts it for the first time.
const ENTRIES_MS: i64 = 60_000;

const WRONG_PASSWORD: i32 = 2055;
const UNKNOWN_USER: i32 = 2567;

const TAKEN_OVER: i32 = 5;
const SIGNED_OUT: [i32; 2] = [2, 12];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sign {
    /// A box for the password, or Windows Hello, is about to open.
    Asks,
    /// The control has the account now.
    HasAccount,
    Cancelled,
    /// Windows refused the password, and the user is not asked again.
    GivesUp,
    /// The control can't even begin.
    NotStarted(String),
    Connected,
    LoggedIn,
    /// The agent in the session has answered.
    Proof,
    Ended {
        reason: i32,
        extended: i32,
        words: String,
    },
    Second,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Say(&'static str, Option<Problem>),
    /// The first connection, for which the start entries are needed when there is no session yet.
    Connect,
    ConnectAgain,
    /// The password was refused.
    Refused,
    /// The password was right.
    Accepted,
    RemoveEntries,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Asking,
    Connecting,
    Connected,
    /// Until the next try.
    Waiting(i64),
    Over,
}

fn problem(code: &'static str, detail: impl Into<String>) -> Option<Problem> {
    Some(Problem { code, detail: detail.into() })
}

pub struct Flow {
    phase: Phase,
    /// Once logged in, the state stays that until the session is gone.
    logged_in: Option<i64>,
    has_entries: bool,
    refusal: Option<Problem>,
    connected: i64,
    tries: u32,
}

impl Flow {
    pub fn new() -> Flow {
        Flow { phase: Phase::Asking, logged_in: None, has_entries: true, refusal: None, connected: 0, tries: 0 }
    }

    pub fn is_connected(&self) -> bool {
        self.phase == Phase::Connected
    }

    /// Nothing of the session is there yet that would have to be signed out.
    pub fn is_asking(&self) -> bool {
        self.phase == Phase::Asking && self.logged_in.is_none()
    }

    pub fn hear(&mut self, sign: Sign, now: i64, has_session: bool) -> Vec<Step> {
        if self.phase == Phase::Over {
            return Vec::new();
        }
        match sign {
            Sign::Asks => {
                self.phase = Phase::Asking;
                vec![Step::Say("credentials", None)]
            }
            Sign::HasAccount => {
                self.phase = Phase::Connecting;
                vec![Step::Say("connecting", None), Step::Connect]
            }
            Sign::Cancelled => self.over("error", problem("cancelled", "You closed the sign-in, so the agent desktop stays off.")),
            Sign::GivesUp => {
                let refusal = self.refusal.take();
                self.over("error", refusal)
            }
            Sign::NotStarted(_) if self.logged_in.is_some() => self.try_later(now, has_session),
            Sign::NotStarted(words) => self.over("error", problem("not-started", not_started(&words))),
            Sign::Connected => {
                (self.phase, self.connected) = (Phase::Connected, now);
                let state = if self.logged_in.is_some() { "logged-in" } else { "connected" };
                vec![Step::Say(state, None)]
            }
            Sign::LoggedIn => self.log_in(now),
            Sign::Proof => {
                let mut steps = self.log_in(now);
                steps.extend(self.remove_entries());
                steps
            }
            Sign::Ended { reason, extended, words } => self.ended(reason, extended, words, now, has_session),
            Sign::Second => self.second(now, has_session),
        }
    }

    fn log_in(&mut self, now: i64) -> Vec<Step> {
        if self.phase != Phase::Connected || self.logged_in.is_some() {
            return Vec::new();
        }
        self.logged_in = Some(now);
        vec![Step::Say("logged-in", None), Step::Accepted]
    }

    fn remove_entries(&mut self) -> Option<Step> {
        std::mem::take(&mut self.has_entries).then_some(Step::RemoveEntries)
    }

    fn ended(&mut self, reason: i32, extended: i32, words: String, now: i64, has_session: bool) -> Vec<Step> {
        // An error can be followed by the end of the same connection.
        if matches!(self.phase, Phase::Asking | Phase::Waiting(_)) {
            return Vec::new();
        }
        let numbers = format!("({reason}, {extended})");
        if SIGNED_OUT.contains(&extended) {
            return self.over("stopped", None);
        }
        if extended == TAKEN_OVER {
            let detail = format!("Something else has connected to the agent desktop, so SideDesk had to let go of it {numbers}. Turn it on again.");
            return self.over("disconnected", problem("lost", detail));
        }
        // Trying again and again with a wrong password could lock the account.
        let refusal = match reason {
            WRONG_PASSWORD => problem("wrong-password", "Windows didn't accept the password."),
            UNKNOWN_USER => problem("unknown-user", "Windows doesn't know this user name."),
            _ => None,
        };
        if refusal.is_some() {
            (self.phase, self.refusal) = (Phase::Asking, refusal);
            return vec![Step::Refused];
        }
        if self.logged_in.is_some() {
            return self.try_later(now, has_session);
        }
        let words = words.trim();
        let said = if words.is_empty() { String::new() } else { format!(" Windows says: {words}") };
        self.over("error", problem("lost", format!("The connection broke off before the agent desktop was on.{said} {numbers}")))
    }

    fn try_later(&mut self, now: i64, has_session: bool) -> Vec<Step> {
        if !has_session {
            return self.over("stopped", None);
        }
        if self.phase == Phase::Connected && now - self.connected > HELD_MS {
            self.tries = 0;
        }
        self.phase = Phase::Waiting(now + (TRY_MS << self.tries.min(10)).min(LONGEST_TRY_MS));
        self.tries += 1;
        Vec::new()
    }

    fn second(&mut self, now: i64, has_session: bool) -> Vec<Step> {
        let mut steps = Vec::new();
        if self.logged_in.is_some_and(|since| now - since > ENTRIES_MS) {
            steps.extend(self.remove_entries());
        }
        if matches!(self.phase, Phase::Waiting(_)) && !has_session {
            // Connecting would make a new one.
            return self.over("stopped", None);
        }
        if matches!(self.phase, Phase::Waiting(next) if now >= next) {
            self.phase = Phase::Connecting;
            steps.push(Step::ConnectAgain);
        }
        steps
    }

    /// Nothing more is done after this.
    pub fn over(&mut self, state: &'static str, problem: Option<Problem>) -> Vec<Step> {
        self.phase = Phase::Over;
        // First, so that whoever waits for the state finds no entry left behind.
        self.has_entries = false;
        vec![Step::RemoveEntries, Step::Say(state, problem), Step::End]
    }
}

pub fn not_started(words: &str) -> String {
    format!("Windows couldn't begin the connection to the agent desktop: {words}")
}

/// How sure it is that the agent that answers is the one of this host's session.
#[derive(Default)]
pub struct Proof(Option<(u64, i64)>);

impl Proof {
    /// `answer` to `ping`, or None when there was none or nothing is connected. `child`: the agents' session.
    pub fn hear(&mut self, answer: Option<&Json>, own: u32, child: Option<u32>, now: i64) -> bool {
        let number = |name: &str| answer?.get(name)?.as_u64();
        let (Some(pid), Some(child)) = (number("pid"), child) else {
            self.0 = None;
            return false;
        };
        if number("session") != Some(child.into()) {
            self.0 = None;
            return false;
        }
        if number("host") == Some(own.into()) {
            return true;
        }
        // One from before a crash of the host. It could be about to end with its session, so it has to last.
        let since = self.0.filter(|(before, _)| *before == pid).map_or(now, |(_, since)| since);
        self.0 = Some((pid, since));
        now - since >= PROOF_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn end(reason: i32, extended: i32) -> Sign {
        Sign::Ended { reason, extended, words: "It broke.".into() }
    }

    fn states(steps: &[Step]) -> Vec<&'static str> {
        steps.iter().filter_map(|step| if let Step::Say(state, _) = step { Some(*state) } else { None }).collect()
    }

    fn code(steps: &[Step]) -> Option<&'static str> {
        steps.iter().find_map(|step| if let Step::Say(_, problem) = step { problem.as_ref().map(|problem| problem.code) } else { None })
    }

    /// Connected and logged in at time 0, with the entries gone.
    fn on() -> Flow {
        let mut flow = Flow::new();
        flow.hear(Sign::Asks, 0, false);
        flow.hear(Sign::HasAccount, 0, false);
        flow.hear(Sign::Connected, 0, true);
        flow.hear(Sign::LoggedIn, 0, true);
        flow.hear(Sign::Proof, 0, true);
        flow
    }

    #[test]
    fn a_usual_start() {
        let mut flow = Flow::new();
        assert_eq!(flow.hear(Sign::Asks, 0, false), [Step::Say("credentials", None)]);
        assert_eq!(flow.hear(Sign::HasAccount, 1, false), [Step::Say("connecting", None), Step::Connect]);
        assert_eq!(flow.hear(Sign::LoggedIn, 2, false), [], "not before it is connected");
        assert_eq!(flow.hear(Sign::Connected, 3, true), [Step::Say("connected", None)]);
        assert_eq!(flow.hear(Sign::LoggedIn, 4, true), [Step::Say("logged-in", None), Step::Accepted]);
        assert_eq!(flow.hear(Sign::Proof, 5, true), [Step::RemoveEntries]);
        assert_eq!(flow.hear(Sign::Second, 70_000, true), []);
    }

    #[test]
    fn entries_go_after_a_minute_without_an_agent() {
        let mut flow = Flow::new();
        flow.hear(Sign::HasAccount, 0, false);
        flow.hear(Sign::Connected, 0, true);
        flow.hear(Sign::LoggedIn, 1000, true);
        assert_eq!(flow.hear(Sign::Second, 61_000, true), []);
        assert_eq!(flow.hear(Sign::Second, 61_001, true), [Step::RemoveEntries]);
        assert_eq!(flow.hear(Sign::Second, 62_000, true), []);
    }

    #[test]
    fn a_wrong_password_is_named_when_it_is_given_up() {
        let mut flow = Flow::new();
        flow.hear(Sign::HasAccount, 0, false);
        assert_eq!(flow.hear(end(2055, 0), 1, false), [Step::Refused]);
        let steps = flow.hear(Sign::GivesUp, 2, false);
        assert!(matches!(&steps[1], Step::Say("error", Some(why)) if why.code == "wrong-password"));
        assert_eq!((steps[0].clone(), steps[2].clone()), (Step::RemoveEntries, Step::End));
        // The stored one was wrong, so the user is asked.
        let mut flow = Flow::new();
        flow.hear(Sign::HasAccount, 0, false);
        flow.hear(end(2567, 0), 1, false);
        assert_eq!(flow.hear(Sign::Asks, 2, false), [Step::Say("credentials", None)]);
        assert_eq!(flow.hear(Sign::HasAccount, 3, false), [Step::Say("connecting", None), Step::Connect]);
    }

    #[test]
    fn a_start_that_fails_says_why() {
        let mut flow = Flow::new();
        let steps = flow.hear(Sign::Cancelled, 0, false);
        assert_eq!(code(&steps), Some("cancelled"));
        assert_eq!(flow.hear(Sign::HasAccount, 1, false), [], "nothing after the end");
        let mut flow = Flow::new();
        flow.hear(Sign::HasAccount, 0, false);
        assert_eq!(code(&flow.hear(Sign::NotStarted("no".into()), 0, false)), Some("not-started"));
        let mut flow = Flow::new();
        flow.hear(Sign::HasAccount, 0, false);
        let steps = flow.hear(end(516, 7), 1, false);
        assert_eq!((states(&steps), code(&steps)), (vec!["error"], Some("lost")));
        assert!(matches!(&steps[1], Step::Say(_, Some(why)) if why.detail.ends_with("It broke. (516, 7)")));
    }

    #[test]
    fn a_sign_out_ends_it_whenever_it_comes() {
        for extended in SIGNED_OUT {
            assert_eq!(states(&on().hear(end(3, extended), 9, true)), ["stopped"]);
        }
        assert_eq!(states(&on().hear(end(3, 0), 9, false)), ["stopped"], "the session is gone");
        assert_eq!(states(&on().hear(end(3, TAKEN_OVER), 9, true)), ["disconnected"]);
    }

    #[test]
    fn after_sleep_it_connects_again_for_as_long_as_there_is_a_session() {
        let mut flow = on();
        let mut now = 50_000;
        let mut waits = Vec::new();
        for _ in 0..7 {
            assert_eq!(flow.hear(end(516, 0), now, true), []);
            let from = now;
            while flow.hear(Sign::Second, now, true).is_empty() {
                now += 1000;
            }
            waits.push(now - from);
        }
        assert_eq!(waits, [1000, 2000, 4000, 8000, 16_000, 30_000, 30_000]);
        assert_eq!(states(&flow.hear(Sign::Connected, now, true)), ["logged-in"]);
        // It held for a while, so the next time begins anew.
        assert_eq!(flow.hear(end(516, 0), now + 20_000, true), []);
        assert_eq!(flow.hear(Sign::Second, now + 21_000, true), [Step::ConnectAgain]);
        assert_eq!(flow.hear(Sign::NotStarted("no".into()), now + 23_000, true), []);
        assert_eq!(states(&flow.hear(Sign::Second, now + 24_000, false)), ["stopped"]);
    }

    #[test]
    fn only_the_agent_of_this_session_proves_anything() {
        let answer = |session: u32, pid: u32, host: Option<u32>| json!({ "session": session, "pid": pid, "host": host }).as_object().unwrap().clone();
        let mut proof = Proof::default();
        assert!(proof.hear(Some(&answer(3, 50, Some(7))), 7, Some(3), 0));
        assert!(!proof.hear(Some(&answer(2, 50, Some(7))), 7, Some(3), 0) && !proof.hear(Some(&answer(3, 50, Some(7))), 7, None, 0));
        // Another host's agent has to last.
        let old = answer(3, 50, Some(6));
        assert!(
            !proof.hear(Some(&old), 7, Some(3), 1000)
                && !proof.hear(Some(&old), 7, Some(3), 999 + PROOF_MS)
                && proof.hear(Some(&old), 7, Some(3), 1000 + PROOF_MS)
        );
        assert!(
            !proof.hear(None, 7, Some(3), 12_000)
                && !proof.hear(Some(&old), 7, Some(3), 12_500)
                && !proof.hear(Some(&old), 7, Some(3), 12_499 + PROOF_MS)
        );
        assert!(!proof.hear(Some(&answer(3, 51, None)), 7, Some(3), 22_500), "another process");
        assert!(proof.hear(Some(&answer(3, 51, None)), 7, Some(3), 22_500 + PROOF_MS));
    }
}
