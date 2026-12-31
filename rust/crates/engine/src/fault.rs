//! What can go wrong with a request, and small helpers for locks.

use sidedesk_shared::Failure;
use std::fmt::Display;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// In the words that reach the agent or the user.
    Failed(String),
    /// Nothing was done, for a reason that the agent should hear of but that is no error.
    NotDone(String),
    /// Not done, or not finished, because the user has the desktop or has just worked there.
    Held(String),
    /// The user has closed the agent's desktop.
    Shut,
    /// The desktop has ended by itself.
    Over,
}

impl Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Fault::Failed(words) | Fault::NotDone(words) | Fault::Held(words) => words,
            Fault::Shut => "the user closed this desktop, and everything on it with it; your next call opens an empty one",
            Fault::Over => "this desktop ended by itself, and everything that was open on it is gone; begin again with launch",
        })
    }
}

pub type Result<T> = std::result::Result<T, Fault>;

pub fn failed<T>(words: impl Display) -> Result<T> {
    Err(Fault::Failed(words.to_string()))
}

pub fn from_windows(error: windows_core::Error) -> Fault {
    Fault::Failed(format!("Windows says: {}", error.message()))
}

impl From<std::io::Error> for Fault {
    fn from(error: std::io::Error) -> Self {
        Fault::Failed(error.to_string())
    }
}

impl From<Failure> for Fault {
    fn from(failure: Failure) -> Self {
        Fault::Failed(failure.0)
    }
}

/// A panic elsewhere doesn't make what it held unusable.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Until it is told or the time is over.
pub fn wait<'a, T>(told: &Condvar, guard: MutexGuard<'a, T>, ms: u64) -> MutexGuard<'a, T> {
    told.wait_timeout(guard, Duration::from_millis(ms)).unwrap_or_else(PoisonError::into_inner).0
}
