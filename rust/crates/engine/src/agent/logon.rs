//! The first minutes of a session: what Windows starts by itself at logon may not stay on the screen.

use super::Session;
use super::kinds::{floats, is_shell};
use sidedesk_win::clock::ticks;
use sidedesk_win::window::{self, Facts};
use sidedesk_win::{process, registry};

/// Tasks "at logon" are often set to come a minute or two later, and a slow PC takes a while for them.
pub const LASTS_MS: i64 = 3 * 60_000;

/// The user has their startup apps in their own session. Explorer looks for these notes before it starts any.
pub fn skip_startup_apps(session: u32) {
    for note in ["RunStuffHasBeenRun", "StartupHasBeenRun"] {
        _ = registry::create_volatile(&format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{session}\{note}"));
    }
}

/// Whether it is on the screen as a program's window, and not as a part of Windows. `program` is the path, empty when it isn't known:
/// the box about a crash comes from a part of Windows that tells nobody.
fn disturbs(facts: &Facts, program: &str) -> bool {
    let program = program.to_lowercase();
    let is_explorers_own = facts.class != "CabinetWClass" && [r"\explorer.exe", r"\shellhost.exe"].iter().any(|end| program.ends_with(end));
    let is_windows_own = is_shell(&facts.class) || is_explorers_own || program.contains(r"\systemapps\");
    facts.visible && !facts.cloaked && !floats(facts) && !is_windows_own
}

impl Session {
    /// A window that no desk brought about.
    pub(super) fn clean_up(&self, facts: &Facts, first_seen: i64) {
        // After a crash the logon is long over, and what is open belonged to desks.
        let is_early = self.is_logon && ticks() - self.started < LASTS_MS;
        if is_early
            && !self.stage.book.may_be_answer(first_seen)
            && facts.process != std::process::id()
            && disturbs(facts, &process::path(facts.process).unwrap_or_default())
        {
            _ = window::close(facts.window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::kinds::tests::{popup, usual};
    use super::*;

    #[test]
    fn programs_disturb_and_parts_of_windows_do_not() {
        let of = |class: &str| Facts { class: class.into(), ..usual(1) };
        for (facts, program) in [
            (of("ConsoleWindowClass"), r"C:\Windows\System32\conhost.exe"),
            (of("Anything"), r"C:\Tools\updater.exe"),
            (of("CabinetWClass"), r"C:\Windows\explorer.exe"),
            (of("#32770"), ""),
            (Facts { minimized: true, ..usual(1) }, r"C:\Tools\updater.exe"),
        ] {
            assert!(disturbs(&facts, program), "{} {program}", facts.class);
        }
        for (facts, program) in [
            (of("Shell_TrayWnd"), ""),
            (of("SomethingNewOfTheTaskbar"), r"C:\Windows\Explorer.EXE"),
            (of("WinUIDesktopWin32WindowClass"), r"C:\Windows\SystemApps\Shell_x\Host.exe"),
            (Facts { cloaked: true, ..usual(1) }, r"C:\Tools\updater.exe"),
            (popup("tooltips_class32"), r"C:\Tools\updater.exe"),
        ] {
            assert!(!disturbs(&facts, program), "{} {program}", facts.class);
        }
    }
}
