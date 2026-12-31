//! Which requests still want an answer. The thread that reads marks them, the one that works waits here, and either a cancelled
//! request or the end of the input ends that wait at once.

use std::collections::HashSet;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[derive(Default)]
struct State {
    /// The ids of the requests that were read and neither answered nor cancelled.
    open: HashSet<String>,
    now: Option<String>,
    gone: bool,
    /// Wakes the one that waits.
    wake: Option<Box<dyn Fn() + Send>>,
}

#[derive(Default)]
pub struct Calls {
    state: Mutex<State>,
}

#[derive(Debug, PartialEq)]
pub enum Waited<T> {
    Got(T),
    TimeIsOver,
    Stopped,
}

impl Calls {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn arrived(&self, id: &str) {
        self.state().open.insert(id.into());
    }

    pub fn cancel(&self, id: &str) {
        let mut state = self.state();
        state.open.remove(id);
        if state.now.as_deref() == Some(id)
            && let Some(wake) = &state.wake
        {
            wake();
        }
    }

    /// Nobody reads answers any more.
    pub fn end(&self) {
        let mut state = self.state();
        state.gone = true;
        if let Some(wake) = &state.wake {
            wake();
        }
    }

    /// Work on this request begins. None when it is over, as for work that no request asked for.
    pub fn work_on(&self, id: Option<&str>) {
        self.state().now = id.map(Into::into);
    }

    pub fn gone(&self) -> bool {
        self.state().gone
    }

    /// Whether the work that goes on now is no longer wanted.
    pub fn stopped(&self) -> bool {
        let state = self.state();
        state.gone || state.now.as_ref().is_some_and(|id| !state.open.contains(id))
    }

    /// Whether this request still wants its answer. After this it has had it.
    pub fn answer(&self, id: &str) -> bool {
        self.state().open.remove(id)
    }

    /// `start` gets a sender for what is waited for, and isn't called for what is no longer wanted. `lasting`: goes on although the request was cancelled.
    pub fn wait<T: Send + 'static>(&self, limit: Duration, lasting: bool, start: impl FnOnce(Sender<Option<T>>)) -> Waited<T> {
        let (tell, told) = channel();
        let wake = tell.clone();
        self.state().wake = Some(Box::new(move || _ = wake.send(None)));
        let until = std::time::Instant::now() + limit;
        let stopped = || if lasting { self.gone() } else { self.stopped() };
        if !stopped() {
            start(tell);
        }
        let waited = loop {
            if stopped() {
                break Waited::Stopped;
            }
            match told.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
                Ok(Some(got)) => break Waited::Got(got),
                // Woken: look why.
                Ok(None) => {}
                Err(_) => break Waited::TimeIsOver,
            }
        };
        self.state().wake = None;
        waited
    }

    /// Whether it lasted the whole time.
    pub fn sleep(&self, time: Duration) -> bool {
        self.wait::<()>(time, false, |_| {}) == Waited::TimeIsOver
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

    fn later(calls: &Arc<Calls>, act: impl FnOnce(&Calls) + Send + 'static) {
        let calls = calls.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            act(&calls);
        });
    }

    #[test]
    fn a_wait_ends_with_its_request() {
        let calls = Arc::new(Calls::default());
        calls.arrived("1");
        calls.arrived("2");
        calls.work_on(Some("1"));
        let start = Instant::now();
        later(&calls, |calls| {
            calls.cancel("2");
            calls.cancel("1");
        });
        assert!(!calls.sleep(Duration::from_secs(20)) && start.elapsed() < Duration::from_secs(10));
        assert!(!calls.answer("1"));
        calls.work_on(Some("2"));
        assert!(calls.stopped(), "cancelled before it began");
        calls.work_on(None);
        assert!(!calls.stopped() && calls.sleep(Duration::from_millis(1)));
        later(&calls, Calls::end);
        assert!(!calls.sleep(Duration::from_secs(20)));
    }

    #[test]
    fn what_must_be_finished_outlasts_its_request() {
        let calls = Arc::new(Calls::default());
        calls.arrived("1");
        calls.work_on(Some("1"));
        calls.cancel("1");
        let got = calls.wait(Duration::from_secs(5), true, |tell| _ = tell.send(Some(7)));
        assert_eq!(got, Waited::Got(7));
        assert_eq!(calls.wait::<i32>(Duration::from_secs(5), false, |tell| _ = tell.send(Some(7))), Waited::Stopped);
    }

    #[test]
    fn an_answer_is_given_once() {
        let calls = Calls::default();
        calls.arrived("\"a\"");
        assert!(calls.answer("\"a\"") && !calls.answer("\"a\""));
    }
}
