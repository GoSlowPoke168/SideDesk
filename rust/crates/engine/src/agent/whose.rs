//! Decides which desk a new window belongs to.

/// A desk that launched goes on by clicking after this, which counts by itself.
const LAUNCH_MS: i64 = 20_000;
/// A Store app that starts cold after a click takes this long at most, as a rule.
pub const ASK_MS: i64 = 10_000;
/// For a desk that has windows of the same program: a slow page or a download can open one late. Nothing answers later than this.
pub const ASK_OWN_MS: i64 = 30_000;
/// So long two launches wait for something that tells them apart: a title, or the other's window.
const UNSURE_MS: i64 = 1500;

/// So long a program that was started here can turn out to be a small one that only has Windows open another.
const STUB_MS: i64 = 1000;
/// So long a launch waits for one before it. Most have their window by then, and the agent hardly notices.
const WAIT_MS: i64 = 2000;

/// Whose window answers a launch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Opener {
    /// The program that is started, as a rule.
    #[default]
    Itself,
    /// The one Explorer of the session, for folders.
    Explorer,
    /// A program that Windows chooses.
    Windows,
}

/// A launch that has no window yet.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub id: u64,
    pub slot: i32,
    pub at: i64,
    /// What it is called: its program, and the file or address that it opens.
    pub names: Vec<String>,
    /// What was started, word for word. With the same one it doesn't matter who gets which window.
    pub line: String,
    pub opener: Opener,
    /// Its window can only come from a program outside: Windows opens it, or what was started has ended.
    pub is_outside: bool,
    /// False while it waits for another launch.
    pub has_started: bool,
}

/// What is known when a window appears.
#[derive(Clone, Debug, Default)]
pub struct Clues {
    pub now: i64,
    pub first_seen: i64,
    /// The desk of the window whose dialog it is.
    pub owner: Option<i32>,
    /// The desk that started its program, itself or through others.
    pub started: Option<i32>,
    pub title: String,
    pub program: String,
    /// A menu, a list, a tooltip.
    pub floats: bool,
    /// Not made to be resized, as message boxes are.
    pub is_dialog: bool,
    /// One process shows the windows of all desks: Explorer, and the frame around Store apps.
    pub is_shared: bool,
    /// Explorer's window for a folder.
    pub is_folder: bool,
    /// Store apps' windows are there before they can be seen, without a title.
    pub is_visible: bool,
    /// The desk where a launch has just got a window of this process.
    pub opening: Option<i32>,
    /// The desk on which it lies. The first one is where Windows puts what has no wish, so that says nothing.
    pub place: Option<i32>,
    /// Desks with windows of the same process.
    pub neighbours: Vec<i32>,
    pub launches: Vec<Launch>,
    /// When each desk last did something that can open a window, the last one at the end.
    pub asks: Vec<(i32, i64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    Desk(i32),
    /// No desk brought it about.
    Nobody,
    /// Soon more will be known.
    Unsure,
}

/// A desk that could have brought it about.
struct Candidate<'a> {
    slot: i32,
    at: i64,
    launch: Option<&'a Launch>,
    sure: Sure,
    /// Signs that count when nothing better is known, the strongest one first.
    weak: [bool; 3],
}

/// The strongest sign first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Sure {
    is_named: bool,
    is_neighbour: bool,
    is_folder: bool,
    /// How much of the name fits: "work 2" has "work" in it too.
    letters: usize,
}

/// Whether a launch has to wait for one of these, which were asked for earlier: later nobody could tell whose window came.
pub fn must_wait(launch: &Launch, earlier: &[Launch], now: i64) -> bool {
    let is_alike = |other: &Launch| match (launch.opener, other.opener) {
        (Opener::Itself, _) => false,
        (Opener::Windows, Opener::Itself) => other.is_outside,
        (mine, others) => mine == others,
    };
    now - launch.at < WAIT_MS && earlier.iter().any(|other| other.slot != launch.slot && now - other.at < WAIT_MS && is_alike(other))
}

pub fn decide(clues: &Clues) -> Whose {
    if let Some(slot) = clues.owner.or(clues.started) {
        return Whose::Desk(slot);
    }
    let only_neighbour = match clues.neighbours[..] {
        [slot] if !clues.is_shared => Some(slot),
        _ => None,
    };
    let all = candidates(clues);
    let Some(sure) = all.iter().map(|one| one.sure).max() else {
        return clues.opening.or(only_neighbour).map_or(Whose::Nobody, Whose::Desk);
    };
    // A program shows its messages where it is, even while another desk is busy.
    if let Some(slot) = only_neighbour.filter(|_| clues.is_dialog && !sure.is_named) {
        return Whose::Desk(slot);
    }
    let best = || all.iter().filter(|one| one.sure == sure);
    if let Some(slot) = clues.opening.filter(|_| !sure.is_named && best().any(|one| one.launch.is_some())) {
        return Whose::Desk(slot);
    }
    // One that has run for a while opens its window itself.
    let can_be = |launch: &&Launch| launch.is_outside || clues.now - launch.at < STUB_MS;
    let rivals: Vec<&Launch> = best().filter_map(|one| one.launch).filter(can_be).collect();
    let is_same = rivals.iter().all(|launch| launch.line == rivals[0].line);
    let is_early = !clues.is_visible || clues.now - clues.first_seen < UNSURE_MS && !is_same;
    if rivals.len() > 1 && is_early {
        return Whose::Unsure;
    }
    let weak = best().map(|one| one.weak).max();
    let equal = || best().filter(|one| Some(one.weak) == weak);
    // Of two launches the first has loaded for longer; of two clicks the last is the likelier cause.
    let launch = equal().filter(|one| one.launch.is_some()).min_by_key(|one| one.at);
    let ask = equal().filter(|one| one.launch.is_none()).max_by_key(|one| one.at);
    launch.into_iter().chain(ask).max_by_key(|one| one.at).map_or(Whose::Nobody, |one| Whose::Desk(one.slot))
}

fn candidates(clues: &Clues) -> Vec<Candidate<'_>> {
    // Explorer adds its own name to the title, and that it is Explorer says nothing.
    let folder = [" - ", " – "].iter().find_map(|line| clues.title.rsplit_once(line)).map_or(clues.title.as_str(), |(folder, _)| folder);
    let words = if clues.is_folder { [folder, ""] } else { [clues.title.as_str(), &clues.program] };
    let signs = |slot: i32, launch: Option<&Launch>| {
        let is_neighbour = clues.neighbours.contains(&slot);
        let names = launch.into_iter().flat_map(|launch| &launch.names);
        let letters = names.flat_map(|name| words.iter().map(move |word| fits(name, word))).max().unwrap_or(0);
        let sure = Sure {
            is_named: letters > 0,
            is_neighbour: is_neighbour && !clues.is_shared,
            is_folder: clues.is_folder && launch.is_some_and(|launch| launch.opener == Opener::Explorer),
            letters,
        };
        (sure, [launch.is_some_and(|launch| launch.is_outside), is_neighbour, clues.place == Some(slot) && slot != 0])
    };
    // A menu is never what a launch waits for, nor is another program's window what one for a folder does.
    let is_possible = |launch: &&Launch| !clues.floats && clues.now - launch.at < LAUNCH_MS && (clues.is_folder || launch.opener != Opener::Explorer);
    let with = |slot, at, launch| {
        let (sure, weak) = signs(slot, launch);
        Candidate { slot, at, launch, sure, weak }
    };
    let mut all: Vec<Candidate> = clues.launches.iter().filter(is_possible).map(|launch| with(launch.slot, launch.at, Some(launch))).collect();
    for &(slot, at) in &clues.asks {
        let lasts = if clues.neighbours.contains(&slot) { ASK_OWN_MS } else { ASK_MS };
        if clues.now - at < lasts && all.iter().all(|one| one.slot != slot) {
            all.push(with(slot, at, None));
        }
    }
    all
}

/// How many letters of one are in the other: "ms-settings:" and "Settings", "calc.exe" and "Calculator". Short words are in too many.
fn fits(name: &str, other: &str) -> usize {
    let plain = |text: &str| text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let is_program = name.get(name.len().saturating_sub(4)..).is_some_and(|end| end.eq_ignore_ascii_case(".exe"));
    let (name, other) = (plain(if is_program { &name[..name.len() - 4] } else { name }), plain(other));
    let is_long = |word: &str| word.chars().count() >= 4;
    let is_in = name == other || is_long(&name) && other.contains(&name) || is_long(&other) && name.contains(&other);
    if is_in { name.chars().count().min(other.chars().count()) } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Whose::{Desk, Nobody, Unsure};

    const NOW: i64 = 100_000;

    fn launch(slot: i32, ago: i64, name: &str, is_outside: bool) -> Launch {
        let opener = if is_outside { Opener::Windows } else { Opener::Itself };
        Launch { slot, at: NOW - ago, names: vec![name.into()], line: name.into(), opener, is_outside, ..Launch::default() }
    }

    fn folder(slot: i32, ago: i64, name: &str) -> Launch {
        Launch { opener: Opener::Explorer, ..launch(slot, ago, name, true) }
    }

    /// `asks`: which desk, and how long ago.
    fn window(title: &str, program: &str, asks: &[(i32, i64)]) -> Clues {
        let asks = asks.iter().map(|(slot, ago)| (*slot, NOW - ago)).collect();
        Clues { now: NOW, first_seen: NOW, title: title.into(), program: program.into(), asks, is_visible: true, ..Clues::default() }
    }

    fn store(title: &str, asks: &[(i32, i64)]) -> Clues {
        Clues { is_shared: true, ..window(title, "ApplicationFrameHost", asks) }
    }

    #[test]
    #[rustfmt::skip]
    fn realistic_cases() {
        let browser = |asks: &[(i32, i64)]| Clues { neighbours: vec![1], ..window("Example - Browser", "browser", asks) };
        let settings = |ago| launch(1, ago, "ms-settings:", true);
        let work = folder(2, 400, "work");
        let explorer = |title: &str, launches: Vec<Launch>| Clues { launches, is_shared: true, is_folder: true, ..window(title, "explorer", &[]) };
        let unknown = launch(2, 400, "ms-photos:", true);
        let cases = [
            ("started here, while others are busy", Clues { started: Some(1), ..window("x", "x", &[(2, 100)]) }, Desk(1)),
            ("a dialog of a window here", Clues { owner: Some(1), ..window("Open", "PickerHost", &[(2, 100)]) }, Desk(1)),
            ("a dialog of a window here, by a helper that another desk started",
                Clues { owner: Some(1), started: Some(2), ..window("Open", "helper", &[]) }, Desk(1)),
            ("nobody did anything", window("Updater", "updater", &[]), Nobody),
            ("the last click was long ago", window("Updater", "updater", &[(1, 12_000)]), Nobody),
            ("a Store app some seconds after a click", store("Calculator", &[(1, 6000)]), Desk(1)),
            ("a Store app that was launched, while another desk clicks", Clues { launches: vec![settings(5000)], ..store("Settings", &[(2, 100)]) }, Desk(1)),
            ("the same in another language", Clues { launches: vec![settings(5000)], ..store("Einstellungen", &[(2, 100)]) }, Desk(1)),
            ("the same, and the other desk has a Store app",
                Clues { launches: vec![settings(5000)], neighbours: vec![2], ..store("Einstellungen", &[(2, 100)]) }, Desk(1)),
            ("a folder, while the first launch still starts",
                explorer("work - File Explorer", vec![settings(3000), work.clone()]), Desk(2)),
            ("the same before it has a title", explorer("", vec![settings(3000), work.clone()]), Desk(2)),
            ("a folder without a title, and a program that has just been started", explorer("", vec![launch(1, 400, "calc.exe", false), work.clone()]), Desk(2)),
            ("a Store app without a title, whose starter still runs, and a folder",
                Clues { launches: vec![launch(1, 400, "calc.exe", false), work.clone()], ..store("", &[]) }, Desk(1)),
            ("two folders, of which one has the name of the other in it",
                explorer("work 2 - File Explorer", vec![folder(1, 500, "work"), folder(2, 400, "work 2")]), Desk(2)),
            ("two folders, and no title yet", explorer("", vec![folder(1, 500, "a"), work.clone()]), Unsure),
            ("two folders of one name", explorer("work", vec![Launch { line: "other".into(), ..folder(1, 500, "work") }, work.clone()]), Unsure),
            ("Explorer itself and a folder", explorer("work - File Explorer", vec![folder(1, 500, "explorer.exe"), work.clone()]), Desk(2)),
            ("the same folder twice", explorer("work", vec![folder(1, 500, "work"), work.clone()]), Desk(1)),
            ("the first launch, which comes after the second", Clues { launches: vec![settings(3000), work.clone()], ..store("Settings", &[]) }, Desk(1)),
            ("two launches, and no title yet", Clues { launches: vec![settings(3000), unknown.clone()], ..store("", &[]) }, Unsure),
            ("the same, and one of them is of a program that has just been started",
                Clues { launches: vec![launch(1, 400, "calc.exe", false), unknown.clone()], ..store("", &[]) }, Unsure),
            ("the same Store app twice", Clues { launches: vec![settings(500), Launch { slot: 2, ..settings(400) }], ..store("Settings", &[]) }, Desk(1)),
            ("the same before it can be seen",
                Clues { launches: vec![settings(500), Launch { slot: 2, ..settings(400) }], is_visible: false, first_seen: NOW - 5000, ..store("Settings", &[]) }, Unsure),
            ("the second window of a program that has just opened, while another launch waits",
                Clues { launches: vec![unknown.clone()], opening: Some(1), ..window("Untitled", "x", &[]) }, Desk(1)),
            ("the same when no launch waits any more", Clues { opening: Some(1), ..window("Untitled", "x", &[]) }, Desk(1)),
            ("a link into a program that has just opened", Clues { opening: Some(1), neighbours: vec![1], ..window("Page", "x", &[(2, 100)]) }, Desk(2)),
            ("two launches, and nothing tells after a while",
                Clues { launches: vec![settings(3000), unknown.clone()], first_seen: NOW - UNSURE_MS, ..store("Einstellungen", &[]) }, Desk(1)),
            ("a program that is still starting by itself, and a click that opens a Store app",
                Clues { launches: vec![launch(1, 3000, "big.exe", false)], ..store("Calculator", &[(2, 800)]) }, Desk(2)),
            ("a second copy that handed over to the first, outside",
                Clues { launches: vec![launch(1, 900, "editor.exe", true)], ..window("notes.txt", "editor", &[(2, 100)]) }, Desk(1)),
            ("a launch that never got a window", Clues { launches: vec![launch(1, LAUNCH_MS, "server.exe", true)], ..window("x", "x", &[(2, 100)]) }, Desk(2)),
            ("a browser window that another desk's click opened", browser(&[(2, 800)]), Desk(2)),
            ("the same, long after the browser's desk did something", browser(&[(1, 40_000), (2, 800)]), Desk(2)),
            ("a browser window by a slow page, while another desk clicks", browser(&[(1, 14_000), (2, 800)]), Desk(1)),
            ("a browser window by itself", browser(&[]), Desk(1)),
            ("a message of a program outside, while another desk clicks", Clues { is_dialog: true, ..browser(&[(2, 800)]) }, Desk(1)),
            ("a message of a program that has windows on two desks",
                Clues { is_dialog: true, neighbours: vec![1, 2], ..browser(&[(1, 5000), (2, 800)]) }, Desk(2)),
            ("a new window of Explorer, while a desk without one clicks",
                Clues { is_shared: true, neighbours: vec![1], ..window("Home", "explorer", &[(1, 2000), (2, 100)]) }, Desk(1)),
            ("Explorer by itself", Clues { is_shared: true, neighbours: vec![1], ..window("Startup", "explorer", &[]) }, Nobody),
            ("two clicks, and it opened on one of the desks", Clues { place: Some(1), ..window("x", "x", &[(1, 2000), (2, 100)]) }, Desk(1)),
            ("two clicks, and it opened where Windows puts it", Clues { place: Some(0), ..window("x", "x", &[(0, 2000), (2, 100)]) }, Desk(2)),
            ("a menu of Explorer, while another desk launches a folder",
                Clues { floats: true, is_shared: true, place: Some(1), launches: vec![work], ..window("", "explorer", &[(1, 100)]) }, Desk(1)),
        ];
        for (what, clues, whose) in cases {
            assert_eq!(decide(&clues), whose, "{what}");
        }
    }

    #[test]
    fn names_fit_titles_and_programs() {
        for (name, other) in [
            ("calc.exe", "Calculator"),
            ("ms-settings:", "Settings"),
            ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Calculator"),
            ("report.docx", "report.docx - Word"),
            ("a b", "A B"),
            ("cmd.exe", "cmd"),
            ("settings", "SystemSettings"),
            ("calc.exe", "CalculatorApp"),
        ] {
            assert!(fits(name, other) > 0, "{name} {other}");
        }
        for (name, other) in [("app.exe", "ApplicationFrameHost"), ("x", ""), ("", ""), ("notes.txt", "Settings")] {
            assert!(fits(name, other) == 0, "{name} {other}");
        }
    }

    #[test]
    fn who_waits_for_another_launch() {
        let (calc, cmd) = (launch(1, 500, "calc.exe", false), launch(2, 0, "cmd.exe", false));
        let ended = Launch { is_outside: true, ..calc.clone() };
        let (first, second, photos) = (folder(1, 500, "a"), folder(2, 0, "b"), launch(2, 0, "ms-photos:", true));
        let settings = |ago| launch(1, ago, "ms-settings:", true);
        for (what, launch, earlier, waits) in [
            ("a folder after a folder", &second, vec![first.clone()], true),
            ("a folder after a Store app", &second, vec![settings(500), ended.clone()], false),
            ("two that Windows opens", &photos, vec![settings(500)], true),
            ("after one whose program has ended", &photos, vec![ended], true),
            ("after one whose program runs", &photos, vec![calc], false),
            ("a program after anything", &cmd, vec![first.clone(), settings(500)], false),
            ("long after the other", &photos, vec![settings(WAIT_MS)], false),
            ("on the same desk", &second, vec![Launch { slot: 2, ..first.clone() }], false),
            ("alone", &second, vec![], false),
        ] {
            assert_eq!(must_wait(launch, &earlier, NOW), waits, "{what}");
        }
        let patient = folder(3, WAIT_MS, "c");
        assert!(!must_wait(&patient, &[first], NOW), "it has waited long enough");
    }
}
