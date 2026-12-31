//! A program that starts itself again when it breaks.

use crate::clock::ticks;
use std::sync::OnceLock;
use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};

struct Again {
    arguments: &'static str,
    started: i64,
    not_before_ms: i64,
}

static AGAIN: OnceLock<Again> = OnceLock::new();

/// From now on a crash starts this program again with these arguments, unless it comes within `not_before_ms`.
pub fn restart_after(arguments: &'static str, not_before_ms: i64) {
    if AGAIN.set(Again { arguments, started: ticks(), not_before_ms }).is_ok() {
        // SAFETY: the filter is a function of this program. It ends the program, without Windows' box about it.
        unsafe { SetUnhandledExceptionFilter(Some(broken)) };
    }
}

/// For a failure that Windows doesn't see but after which nothing works any more.
pub fn give_up() -> ! {
    restart();
    std::process::exit(1)
}

fn restart() {
    if let Some(again) = AGAIN.get().filter(|again| ticks() - again.started >= again.not_before_ms)
        && let Ok(program) = std::env::current_exe()
    {
        _ = crate::detached::start(&program, again.arguments);
    }
}

unsafe extern "system" fn broken(_: *const EXCEPTION_POINTERS) -> i32 {
    const EXECUTE_HANDLER: i32 = 1;
    restart();
    EXECUTE_HANDLER
}
