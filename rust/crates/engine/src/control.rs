//! Who has a desk, the agent or the user, and what the agent has asked the user. Times are given in, so that it can be tested.

/// How the user's time on a desk came to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    User,
    Idle,
    Away,
}

impl Ended {
    pub fn name(self) -> &'static str {
        match self {
            Ended::User => "user",
            Ended::Idle => "idle",
            Ended::Away => "away",
        }
    }

    /// Its note in the history.
    pub fn event(self) -> &'static str {
        match self {
            Ended::User => "returned",
            Ended::Idle => "returned-idle",
            Ended::Away => "returned-away",
        }
    }
}

struct Holder {
    /// The app's window in which the user works.
    viewer: String,
    last_input: i64,
    has_worked: bool,
    /// The request that was open when the user came.
    came_for: Option<(u64, String)>,
}

struct Request {
    id: u64,
    message: String,
    since: i64,
}

/// What became of a request.
struct Answer {
    id: u64,
    message: String,
    words: String,
    is_told: bool,
}

#[derive(Default)]
pub struct Control {
    /// The user's own desk, which never goes back to an agent and belongs to whichever viewer came last.
    is_own: bool,
    holder: Option<Holder>,
    /// Who had it before, for `undo_take`.
    before: Option<Holder>,
    /// How often the user has come. What began before the last time is over.
    times: u64,
    ended: Option<(Ended, i64)>,
    /// The screen is another than the agent has seen.
    must_look: bool,
    /// What the user said when giving back a desk that nobody had asked them to take.
    said: Option<String>,
    request: Option<Request>,
    answer: Option<Answer>,
    last_id: u64,
}

/// What an agent that wants to act finds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gate {
    /// With the number of times that the user had come by then.
    Open(u64),
    /// The user has the desk.
    Taken,
    /// The user has worked there, and the agent hasn't looked since.
    Changed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hearing {
    Wait,
    /// The answer to this very request.
    Answer(String),
    /// The answer to an earlier one. This one stays open.
    Earlier(String),
    /// It isn't open any more, and nobody has answered it.
    Closed,
}

const LOOK: &str = "Take a screenshot before you go on.";
const UNSURE: &str = "Whether they did what you needed is not known.";
pub const TAKEN: &str = "This was not done: the user has this desktop and is still busy on it. Do something else meanwhile, or finish and tell them \
     what is left to do here.";
pub const STOPPED: &str = "Broken off, because the user has taken this desktop over. Part of the action may have happened. \
     The desktop is theirs for now; once it is yours again, begin with a screenshot.";
pub const NO_ANSWER: &str = "The user has not come so far. You can wait longer by sending the same message once more. If you go on working here instead, \
     your request is taken back.";
pub const CLOSED: &str = "Nobody answered this request: you withdrew it by going on with other work.";

impl Control {
    pub fn new(is_own: bool) -> Control {
        Control { is_own, ..Control::default() }
    }

    pub fn holder(&self) -> Option<&str> {
        self.holder.as_ref().map(|holder| holder.viewer.as_str())
    }

    pub fn times(&self) -> u64 {
        self.times
    }

    pub fn ended(&self) -> Option<(Ended, i64)> {
        self.ended
    }

    /// The open request, and since when it is.
    pub fn request(&self) -> Option<(&str, i64)> {
        self.request.as_ref().map(|request| (request.message.as_str(), request.since))
    }

    // ---- the user ----

    /// True when the desk was not this viewer's before. An error names the viewer that has it.
    pub fn take(&mut self, viewer: &str, now: i64) -> Result<bool, String> {
        match &mut self.holder {
            Some(holder) if holder.viewer == viewer => {
                holder.last_input = now;
                return Ok(false);
            }
            Some(holder) if !self.is_own => return Err(holder.viewer.clone()),
            _ => {}
        }
        let came_for = self.request.as_ref().map(|request| (request.id, request.message.clone()));
        self.before = self.holder.take();
        self.holder = Some(Holder { viewer: viewer.to_owned(), last_input: now, has_worked: false, came_for });
        self.times += 1;
        Ok(true)
    }

    /// As if the viewer had not come that time. Not when the user has done something since.
    pub fn undo_take(&mut self, times: u64) {
        if self.times == times && self.holder.as_ref().is_some_and(|holder| !holder.has_worked) {
            self.holder = self.before.take();
        }
    }

    /// How long the user may still be without input before `expire` does something. None when nobody has the desk.
    pub fn left(&self, now: i64, idle_ms: i64) -> Option<i64> {
        self.holder.as_ref().map(|holder| (idle_ms - (now - holder.last_input)).max(0))
    }

    pub fn give_back(&mut self, viewer: &str, how: Ended, note: Option<&str>, now: i64) -> bool {
        if self.holder() != Some(viewer) || self.is_own && how != Ended::User {
            return false;
        }
        let Some(holder) = self.holder.take() else { return false };
        self.ended = Some((how, now));
        self.must_look |= holder.has_worked;
        let note = note.map(str::trim).filter(|note| !note.is_empty()).map(|note| format!(" Their message: \"{note}\".")).unwrap_or_default();
        let words = match how {
            Ended::User => format!("The user worked here and has given the desktop back.{note} {LOOK}"),
            Ended::Idle => format!("The user took this desktop but then left it alone for some minutes, so you have it again. {UNSURE} {LOOK}"),
            Ended::Away => format!("The user took this desktop and closed it in SideDesk, so you have it again. {UNSURE} {LOOK}"),
        };
        match (holder.came_for, &self.request) {
            // What they came for has made way for a newer request, which this doesn't answer.
            (Some((id, message)), Some(request)) if request.id != id => self.answer = Some(Answer { id, message, words, is_told: false }),
            (_, Some(_)) => self.settle(words),
            (_, None) if note.is_empty() => {}
            // What was said before has not been heard yet.
            (_, None) => self.said = Some(self.said.take().map_or(words.clone(), |before| format!("{before} {words}"))),
        }
        true
    }

    /// Answers the open request.
    fn settle(&mut self, words: String) {
        if let Some(Request { id, message, .. }) = self.request.take() {
            self.answer = Some(Answer { id, message, words, is_told: false });
        }
    }

    pub fn dismiss(&mut self) -> bool {
        let is_open = self.request.is_some();
        if let Some(holder) = &mut self.holder {
            holder.came_for = None;
        }
        self.settle("The user has seen your request and declined it. Find a way without it, or say in the chat what is missing.".into());
        is_open
    }

    /// True when the user has been still for too long and the desk went back.
    pub fn expire(&mut self, now: i64, idle_ms: i64) -> bool {
        let Some(holder) = self.holder.as_ref().filter(|holder| now - holder.last_input >= idle_ms) else { return false };
        let viewer = holder.viewer.clone();
        self.give_back(&viewer, Ended::Idle, None, now)
    }

    /// The user does something. Only what can change the screen makes the agent look again.
    pub fn work(&mut self, viewer: &str, now: i64, is_change: bool) -> Result<(), &'static str> {
        match &mut self.holder {
            None => Err("Take control of this desktop first."),
            Some(holder) if holder.viewer != viewer => Err("This desktop is controlled from another window."),
            Some(holder) => {
                holder.last_input = now;
                holder.has_worked |= is_change;
                Ok(())
            }
        }
    }

    /// What this viewer has started is there, whether they still have the desk or not.
    pub fn has_started(&mut self, viewer: &str, now: i64) {
        if self.work(viewer, now, true).is_err() {
            self.must_look = true;
        }
    }

    // ---- the agent ----

    pub fn gate(&mut self) -> Gate {
        if self.holder.is_some() {
            return Gate::Taken;
        }
        if !self.must_look {
            return Gate::Open(self.times);
        }
        let news = self.news().map(|news| format!(" {news}")).unwrap_or_default();
        Gate::Changed(format!(
            "This desktop looks different by now: the user was here.{news} Your action was left out, because it was meant for the old picture. Look with screenshot, and decide again."
        ))
    }

    /// The agent has a picture that was begun when the user had come `times` times and had gone again.
    pub fn looked(&mut self, times: u64) {
        if self.holder.is_none() && self.times == times {
            self.must_look = false;
        }
    }

    /// The agent goes on with its work, which closes its request.
    pub fn go_on(&mut self) {
        self.request = None;
    }

    /// What the agent hasn't heard of yet.
    pub fn news(&mut self) -> Option<String> {
        let answer = self.answer.as_mut().filter(|answer| !answer.is_told).map(|answer| {
            answer.is_told = true;
            format!("Your request \"{}\" has an answer: {}", answer.message, answer.words)
        });
        match (answer, self.said.take()) {
            (Some(answer), Some(said)) => Some(format!("{answer} {said}")),
            (answer, said) => answer.or(said),
        }
    }

    /// The number of the request, and whether it is a new one that the user has to be shown.
    pub fn ask(&mut self, message: &str, now: i64) -> (u64, bool) {
        if let Some(request) = self.request.as_ref().filter(|request| request.message == message) {
            return (request.id, false);
        }
        // The user answered while nobody was waiting.
        if let Some(answer) = self.answer.as_ref().filter(|answer| !answer.is_told && answer.message == message) {
            return (answer.id, false);
        }
        self.last_id += 1;
        self.request = Some(Request { id: self.last_id, message: message.to_owned(), since: now });
        (self.last_id, true)
    }

    pub fn hear(&mut self, id: u64) -> Hearing {
        if let Some(answer) = self.answer.as_mut().filter(|answer| answer.id == id) {
            answer.is_told = true;
            return Hearing::Answer(answer.words.clone());
        }
        if self.request.as_ref().is_none_or(|request| request.id != id) {
            return Hearing::Closed;
        }
        match self.answer.as_mut().filter(|answer| !answer.is_told) {
            None => Hearing::Wait,
            Some(answer) => {
                answer.is_told = true;
                Hearing::Earlier(format!(
                    "This answers your earlier request \"{}\", not the new one: {} The user sees the new one now; \
                     call ask_user with it again to wait for its answer.",
                    answer.message, answer.words
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;

    fn words(hearing: Hearing) -> String {
        match hearing {
            Hearing::Answer(words) => words,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn one_viewer_at_a_time() {
        let mut control = Control::new(false);
        assert_eq!((control.take("a", 0), control.take("a", 1), control.take("b", 2)), (Ok(true), Ok(false), Err("a".into())));
        assert!(!control.give_back("b", Ended::User, None, 3) && control.work("b", 3, true).is_err() && control.work("a", 3, true).is_ok());
        assert!(control.give_back("a", Ended::User, None, 4) && !control.give_back("a", Ended::Away, None, 5));
        assert_eq!((control.ended(), control.take("b", 6)), (Some((Ended::User, 4)), Ok(true)));
        assert!(control.work("a", 7, false).unwrap_err().contains("another window"));
    }

    #[test]
    fn the_users_own_desk_stays_theirs() {
        let mut control = Control::new(true);
        assert_eq!((control.take("a", 0), control.take("b", 1)), (Ok(true), Ok(true)));
        assert!(!control.expire(99 * MINUTE, MINUTE) && !control.give_back("b", Ended::Away, None, 2));
        assert_eq!(control.holder(), Some("b"));
        assert!(control.give_back("b", Ended::User, None, 3));
    }

    #[test]
    fn it_goes_back_after_a_while_without_input() {
        let mut control = Control::new(false);
        control.take("a", 0).unwrap();
        control.work("a", MINUTE, false).unwrap();
        assert!(!control.expire(3 * MINUTE - 1, 2 * MINUTE) && control.expire(3 * MINUTE, 2 * MINUTE));
        assert_eq!(control.ended(), Some((Ended::Idle, 3 * MINUTE)));
        assert_eq!(control.gate(), Gate::Open(1), "the user has only moved the pointer");
    }

    #[test]
    fn the_agent_has_to_look_after_the_user_worked() {
        let mut control = Control::new(false);
        assert_eq!(control.gate(), Gate::Open(0));
        control.take("a", 0).unwrap();
        assert_eq!(control.gate(), Gate::Taken);
        control.work("a", 1, true).unwrap();
        control.looked(1);
        control.give_back("a", Ended::User, Some(" all yours "), 2);
        assert!(matches!(control.gate(), Gate::Changed(words) if words.contains("\"all yours\"") && words.contains("Look with screenshot")));
        assert!(matches!(control.gate(), Gate::Changed(words) if !words.contains("all yours")), "said once");
        // A picture from before the user came shows the old screen.
        control.looked(0);
        assert!(matches!(control.gate(), Gate::Changed(_)));
        control.looked(1);
        assert_eq!(control.gate(), Gate::Open(1));
    }

    #[test]
    fn a_take_can_be_undone() {
        let mut control = Control::new(false);
        control.take("a", 0).unwrap();
        control.undo_take(1);
        assert!(control.holder().is_none() && control.ended().is_none() && control.gate() == Gate::Open(1));
        control.take("a", 1).unwrap();
        control.undo_take(1);
        control.work("a", 2, true).unwrap();
        control.undo_take(2);
        assert_eq!((control.holder(), control.left(5, 10)), (Some("a"), Some(7)));
        let mut own = Control::new(true);
        own.take("a", 0).unwrap();
        own.take("b", 0).unwrap();
        own.undo_take(2);
        assert_eq!(own.holder(), Some("a"));
    }

    #[test]
    fn a_request_is_answered_when_the_user_gives_the_desk_back() {
        let mut control = Control::new(false);
        let (id, is_new) = control.ask("Sign in", 5);
        assert!(is_new && control.request() == Some(("Sign in", 5)));
        assert_eq!((control.ask("Sign in", 9), control.hear(id)), ((id, false), Hearing::Wait));
        control.take("a", 10).unwrap();
        assert_eq!(control.hear(id), Hearing::Wait);
        control.give_back("a", Ended::User, Some("done"), 20);
        assert!(control.request().is_none());
        assert!(words(control.hear(id)).contains("\"done\""));
        assert!(words(control.hear(id)).contains("\"done\""), "also for a second one who waits");
        assert!(control.ask("Sign in", 30).1, "asked anew after it was answered");
    }

    #[test]
    fn the_ways_to_end_are_told_apart() {
        for (how, part) in [(Ended::User, "given the desktop back"), (Ended::Idle, "left it alone"), (Ended::Away, "closed it")] {
            let mut control = Control::new(false);
            let (id, _) = control.ask("x", 0);
            control.take("a", 0).unwrap();
            control.give_back("a", how, None, 1);
            assert!(words(control.hear(id)).contains(part));
        }
        let mut control = Control::new(false);
        let (id, _) = control.ask("x", 0);
        assert!(control.dismiss() && !control.dismiss());
        assert!(words(control.hear(id)).contains("declined"));
    }

    #[test]
    fn a_late_answer_waits_for_its_question() {
        let mut control = Control::new(false);
        let (id, _) = control.ask("Sign in", 0);
        control.dismiss();
        assert_eq!(control.ask("Sign in", 50), (id, false));
        assert!(words(control.hear(id)).contains("declined"));
    }

    #[test]
    fn an_earlier_answer_never_passes_for_the_new_one() {
        let mut control = Control::new(false);
        control.ask("Sign in", 0);
        control.dismiss();
        let (new, is_new) = control.ask("Choose a colour", 1);
        assert!(is_new);
        assert!(matches!(control.hear(new), Hearing::Earlier(words) if words.contains("\"Sign in\", not the new one") && words.contains("declined")));
        assert_eq!(control.hear(new), Hearing::Wait);
        assert!(control.request().is_some());
    }

    #[test]
    fn the_user_can_have_come_for_an_earlier_request() {
        let mut control = Control::new(false);
        let (old, _) = control.ask("Sign in", 0);
        control.take("a", 1).unwrap();
        let (new, _) = control.ask("Choose a colour", 2);
        assert_eq!(control.hear(old), Hearing::Closed);
        control.give_back("a", Ended::User, Some("signed in"), 3);
        assert!(matches!(control.hear(new), Hearing::Earlier(words) if words.contains("signed in")));
        assert_eq!(control.hear(new), Hearing::Wait);
        // Whoever comes now, comes for the new one.
        control.take("a", 4).unwrap();
        control.give_back("a", Ended::User, Some("blue"), 5);
        assert!(words(control.hear(new)).contains("blue"));
    }

    #[test]
    fn no_words_of_the_user_get_lost() {
        let mut control = Control::new(false);
        control.ask("Sign in", 0);
        for note in ["one", "two", "", "three", ""] {
            control.take("a", 1).unwrap();
            control.give_back("a", Ended::User, Some(note), 2);
        }
        let news = control.news().unwrap();
        assert!(["\"Sign in\"", "\"one\"", "\"two\"", "\"three\""].iter().all(|part| news.contains(part)), "{news}");
        assert!(control.news().is_none());
    }

    #[test]
    fn a_program_that_the_user_started_changes_the_desk() {
        for gives_back_first in [false, true] {
            let mut control = Control::new(false);
            control.take("a", 0).unwrap();
            if gives_back_first {
                control.give_back("a", Ended::User, None, 1);
            }
            control.has_started("a", 2);
            control.give_back("a", Ended::User, None, 3);
            assert!(matches!(control.gate(), Gate::Changed(_)));
        }
    }

    #[test]
    fn going_on_closes_the_request_and_tells_the_news() {
        let mut control = Control::new(false);
        let (id, _) = control.ask("Sign in", 0);
        control.go_on();
        assert_eq!((control.news(), control.hear(id)), (None, Hearing::Closed));
        control.ask("Sign in", 1);
        control.dismiss();
        assert!(control.news().is_some_and(|news| news.contains("\"Sign in\"") && news.contains("declined")));
        assert!(control.news().is_none() && control.ask("Sign in", 2).1);
        // Without a question too.
        control.go_on();
        control.take("a", 3).unwrap();
        control.give_back("a", Ended::User, Some("look at the mail"), 4);
        assert!(control.news().is_some_and(|news| news.contains("look at the mail")));
    }
}
