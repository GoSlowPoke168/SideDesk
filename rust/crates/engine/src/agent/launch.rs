//! Starts a program on a desk and waits for its window.

use super::desk::WindowsScreen;
use super::kinds::{floats, is_menu, is_seen, is_splash};
use super::program::{Launcher, Plan, ThisPc, profiles, scheme, windows_folder};
use super::whose::Opener;
use crate::fault::{Fault, Result, failed};
use crate::screen::{HANDED_OVER_MS, Launched, Order, Program, Route, SHOWS_NOTHING_MS, no_window};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::job::{Job, Started};
use sidedesk_win::window::{self, Facts};
use sidedesk_win::{Point, Window};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// When Windows chooses the program: the shell, a Store app's frame and then the app may all start cold, one after the other.
const CHOSEN_BY_WINDOWS_MS: i64 = 12_000;
/// From the splash screen to the real window. The program is alive, and the agent can see that it loads.
const BEHIND_SPLASH_MS: i64 = 4000;
/// Until Windows' news of a window has arrived that a console program had before it ended.
const NEWS_MS: i64 = 300;
const LOOK_MS: u64 = 100;
/// Where the first window opens when the program doesn't mind, from the desk's corner.
const FIRST_AT: Point = Point { x: 60, y: 40 };

const ELEVATION_REQUIRED: i32 = 740;
const NO_ASSOCIATION: i32 = 1155;

/// How a launch stands.
#[derive(Clone, Copy, Debug)]
struct Look {
    elapsed: i64,
    /// Since when nothing of it runs any more.
    ended_for: Option<i64>,
    /// A window that can be used.
    main: Option<Window>,
    /// With how long it has been there.
    splash: Option<(Window, i64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Wait,
    Shown(Window),
    Ended,
    GiveUp,
}

fn next(look: Look, plan: &Plan) -> Step {
    if let Some(window) = look.main {
        return Step::Shown(window);
    }
    if let Some((splash, there_for)) = look.splash {
        return if there_for >= BEHIND_SPLASH_MS { Step::Shown(splash) } else { Step::Wait };
    }
    // A console program has nobody to hand its work to.
    let grace = if plan.console == Some(true) { NEWS_MS } else { HANDED_OVER_MS };
    if !plan.from_outside && look.ended_for.is_some_and(|ms| ms >= grace) {
        return Step::Ended;
    }
    let limit = if plan.is_patient { CHOSEN_BY_WINDOWS_MS } else { SHOWS_NOTHING_MS };
    if look.elapsed >= limit { Step::GiveUp } else { Step::Wait }
}

fn why(name: &str, code: Option<i32>, words: &str) -> String {
    match code {
        Some(ELEVATION_REQUIRED) => {
            format!(
                "{name} needs administrator rights, which nothing on this desktop gets (error 740). Only the user can start it, on their own screen."
            )
        }
        Some(NO_ASSOCIATION) => format!("No program is set up to open {name}. Start one that can, with this file in args."),
        Some(2 | 3) => format!("{name} was not found when Windows wanted to start it. Check the path."),
        _ => format!("{name} did not start. Windows says: {words}"),
    }
}

impl WindowsScreen {
    pub(super) fn start(&self, program: &Program, order: &Order) -> Result<Launched> {
        (order.check)()?;
        let engine = std::env::current_exe()?;
        let plan = Launcher { pc: &ThisPc, engine, profiles: profiles(), windows: windows_folder(), place: self.place.clone() }.plan(program)?;
        let folder = program.folder.clone().filter(|folder| folder.is_dir()).or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from));
        let book = &self.session.stage.book;
        let slot = self.tile.slot;
        let job = Arc::new(Job::new()?);
        let expecting = book.expect(slot, names(program, &plan), &plan.line, plan.opener());
        while !expecting.may_start() {
            if let Err(fault) = (order.check)() {
                expecting.give_up();
                return Err(fault);
            }
            book.wait(LOOK_MS);
        }
        if !book.add_job(slot, job.clone()) {
            expecting.give_up();
            return failed("this desktop was closed");
        }
        let begin = ticks();
        let started = match job.start(&plan.line, folder.as_deref(), self.tile.to_screen(FIRST_AT)) {
            Ok(started) => started,
            Err(error) => {
                expecting.give_up();
                return failed(why(&plan.name, error.raw_os_error(), &error.to_string()));
            }
        };
        let answer = |shown: bool, note: Option<String>| {
            Ok(Launched { pid: started.id, note, shown: Some(shown), console: plan.console, route: Some(Route::InPlace) })
        };
        let (mut ended_at, mut splash_at) = (None, None);
        loop {
            match (order.check)() {
                // It runs, whoever has the desk now.
                Err(Fault::Held(_)) => {}
                other => other?,
            }
            if let Some(code) = failure_of_windows(&plan, &started) {
                expecting.give_up();
                return failed(why(&plan.name, Some(code), &std::io::Error::from_raw_os_error(code).to_string()));
            }
            let windows = book.windows_since(slot, begin);
            let (elapsed, is_over) = (ticks() - begin, started.ended(Duration::ZERO).is_some() && job.is_empty());
            if is_over && ended_at.is_none() {
                expecting.has_ended();
            }
            self.session.look_again();
            ended_at = if is_over { ended_at.or(Some(ticks())) } else { None };
            let (main, splash) = pick(&windows);
            splash_at = splash.and(splash_at.or(Some(ticks())));
            let splash = splash.zip(splash_at.map(|at| ticks() - at));
            let main = main.filter(|window| window::responds(*window, 200));
            match next(Look { elapsed, ended_for: ended_at.map(|at| ticks() - at), main, splash }, &plan) {
                Step::Wait => book.wait(LOOK_MS),
                Step::Shown(window) => {
                    if plan.console == Some(true) {
                        // One that has said all it had to say closes its window at once.
                        sleep(NEWS_MS as u32);
                        if job.is_empty() {
                            expecting.give_up();
                            return answer(false, Some(no_window(&plan.name)));
                        }
                    }
                    self.bring_to_front(window, true);
                    return answer(true, None);
                }
                Step::Ended => {
                    // A copy that was already running can still open one.
                    if plan.console == Some(true) {
                        expecting.give_up();
                    }
                    return answer(false, Some(no_window(&plan.name)));
                }
                // Its window can still come, and then belongs here.
                Step::GiveUp => return answer(false, None),
            }
        }
    }

    /// On top on its desk and next to get the desk's keys, without touching the keyboard that another desk may be using.
    pub(super) fn bring_to_front(&self, window: Window, is_new: bool) {
        if let Some(facts) = window::facts(window) {
            if facts.minimized {
                window::restore(window);
            }
            self.session.keep(&facts, self.tile.slot, is_new, false);
        }
        window::raise(window);
        self.session.stage.book.set_next(self.tile.slot, window);
    }
}

/// The program, and what it is to open. An address says nothing about the title of its page.
fn names(program: &Program, plan: &Plan) -> Vec<String> {
    let opened = program.command.trim_matches(['"', '\\']).rsplit(['\\', '/']).next().filter(|_| !program.command.contains("://"));
    // The app behind "ms-settings:bluetooth" is SystemSettings.exe.
    let app = scheme(&program.command).filter(|_| plan.opener() == Opener::Windows).map(|scheme| scheme.trim_start_matches("ms-"));
    opened.into_iter().chain(app).map(str::to_owned).chain([plan.name.clone()]).collect()
}

/// The main window, and one that is only there while the program loads.
fn pick(windows: &[Facts]) -> (Option<Window>, Option<Window>) {
    let is_usable = |facts: &Facts| is_seen(facts) && !is_menu(facts) && !facts.transparent && !facts.never_active && !facts.is_tool;
    // One without a title and a frame floats for all that can be told, but is something to see.
    let main = windows.iter().find(|facts| is_usable(facts) && !floats(facts) && !is_splash(facts));
    let splash = windows.iter().find(|facts| is_usable(facts) && is_splash(facts));
    (main.map(|facts| facts.window), splash.map(|facts| facts.window))
}

/// What Windows said when it was asked to open something.
fn failure_of_windows(plan: &Plan, started: &Started) -> Option<i32> {
    // Explorer's own exit code means nothing.
    if !plan.from_outside || plan.console.is_some() {
        return None;
    }
    started.ended(Duration::ZERO).filter(|code| *code != 0).map(|code| code as i32)
}

/// In a process of its own, which is in the desk's job. The exit code is Windows' error number.
pub fn open(file: &str) -> i32 {
    match sidedesk_win::shell::open(file) {
        Ok(()) => 0,
        Err(error) => error.raw_os_error().filter(|code| *code != 0).unwrap_or(1),
    }
}

#[cfg(test)]
mod tests {
    use super::super::kinds::tests::{popup, usual};
    use super::*;

    fn plan(console: Option<bool>, from_outside: bool, is_patient: bool) -> Plan {
        Plan { name: "x.exe".into(), line: String::new(), console, from_outside, is_patient }
    }

    fn at(elapsed: i64) -> Look {
        Look { elapsed, ended_for: None, main: None, splash: None }
    }

    #[test]
    fn it_ends_with_the_window_or_after_a_while() {
        let (usual, chosen) = (plan(Some(false), false, false), plan(None, true, true));
        for (plan, limit) in [(&usual, SHOWS_NOTHING_MS), (&chosen, CHOSEN_BY_WINDOWS_MS)] {
            assert_eq!((next(at(limit - 1), plan), next(at(limit), plan)), (Step::Wait, Step::GiveUp));
        }
        assert_eq!(next(Look { main: Some(Window(3)), splash: Some((Window(4), 0)), ..at(10) }, &usual), Step::Shown(Window(3)));
    }

    #[test]
    fn a_splash_screen_is_waited_out_from_when_it_came() {
        let (late, usual) = (SHOWS_NOTHING_MS + 1000, plan(Some(false), false, false));
        let with = |there_for| next(Look { splash: Some((Window(4), there_for)), ..at(late) }, &usual);
        assert_eq!((with(1200), with(BEHIND_SPLASH_MS)), (Step::Wait, Step::Shown(Window(4))));
    }

    #[test]
    fn a_program_that_ended_can_still_get_a_window() {
        let ended = |ms, plan: &Plan| next(Look { ended_for: Some(ms), ..at(ms + 100) }, plan);
        let usual = plan(Some(false), false, false);
        assert_eq!((ended(HANDED_OVER_MS - 1, &usual), ended(HANDED_OVER_MS, &usual)), (Step::Wait, Step::Ended));
        assert_eq!(ended(NEWS_MS, &plan(Some(true), false, false)), Step::Ended);
        assert_eq!(ended(HANDED_OVER_MS, &plan(Some(false), true, true)), Step::Wait);
    }

    #[test]
    fn the_real_window_is_told_from_others() {
        let splash = Facts { has_caption: false, sizable: false, is_popup: true, title: "Loading".into(), ..usual(1) };
        let menu = Facts { window: Window(2), ..popup("#32768") };
        assert_eq!(pick(&[menu.clone(), splash.clone(), usual(3)]), (Some(Window(3)), Some(Window(1))));
        assert_eq!(pick(&[menu]), (None, None));
        // It is brought back as soon as it opens, and only then has a place.
        assert_eq!(pick(&[Facts { minimized: true, ..usual(4) }]), (None, None));
        let bare = Facts { title: String::new(), ..splash };
        assert_eq!(pick(&[bare]), (None, Some(Window(1))));
    }

    #[test]
    fn an_address_names_its_app() {
        let named = |command: &str, line: &str, from_outside| {
            let program = Program { command: command.into(), arguments: String::new(), folder: None };
            names(&program, &Plan { line: line.into(), ..plan(None, from_outside, true) })
        };
        assert_eq!(named("ms-settings:bluetooth", r#""e.exe" open "x""#, true), ["ms-settings:bluetooth", "settings", "x.exe"]);
        assert_eq!(named("https://example.com/a", r#""browser.exe" "x""#, false), ["x.exe"]);
        assert_eq!(named(r"C:\work\", r#""explorer.exe" /n,"C:\work""#, true), ["work", "x.exe"]);
    }

    #[test]
    fn errors_name_the_program() {
        assert!(why("a.exe", Some(740), "").contains("error 740"));
        for code in [Some(740), Some(1155), Some(2), Some(5), None] {
            assert!(why("a.xyz", code, "Access is denied.").contains("a.xyz"));
        }
        assert!(why("a.exe", Some(5), "Access is denied.").contains("Access is denied."));
    }
}
