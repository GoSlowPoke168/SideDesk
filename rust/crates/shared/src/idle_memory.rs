//! Lets processes that sit unused give their memory back to Windows. They keep running and take back what they need when used.

use crate::quiet_process::QuietProcess;
use sidedesk_win::process;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Looks at these processes every minute, on a thread of its own. Only the first call counts.
pub fn watch(processes: impl Fn() -> Vec<u32> + Send + 'static) {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let mut known = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_secs(60));
            // Saving memory is never worth ending the program for.
            let _ = catch_unwind(AssertUnwindSafe(|| look(&mut known, processes())));
        }
    });
}

pub fn watch_self() {
    watch(|| vec![std::process::id()]);
}

/// Everything on this desktop, Windows' own programs included. Those of other accounts can't be opened and are skipped.
pub fn of_this_session() -> Vec<u32> {
    process::in_session(process::current_session()).into_iter().map(|(id, _)| id).collect()
}

/// The start time tells a process from an earlier one with the same id.
fn look(known: &mut HashMap<(u32, i64), QuietProcess>, processes: Vec<u32>) {
    let mut seen = HashSet::new();
    for id in processes {
        let Some(used) = process::usage(id) else { continue };
        let key = (id, used.started);
        seen.insert(key);
        let quiet = known.entry(key).or_default();
        if quiet.look(used.cpu, used.working_set)
            && process::trim(id)
            && let Some(after) = process::usage(id)
        {
            quiet.gave_back(after.working_set);
        }
    }
    known.retain(|key, _| seen.contains(key));
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_processes_of_this_session_are_listed() {
        assert!(super::of_this_session().contains(&std::process::id()));
    }
}
