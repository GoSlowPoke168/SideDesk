//! One desktop in WSL: its picture and its input. Each has a pointer and a keyboard of its own, so nothing takes turns.

use super::keysyms;
use super::pointer_shapes::shape_of;
use super::rfb::{self, Rfb};
use super::shell::{self, Shell, finish};
use super::wallpaper::Wallpaper;
use super::window_list::{self, LinuxWindow};
use crate::agent::hands::{Device, Event, Hands, Held, Stuck};
use crate::deed::program_of;
use crate::fault::{Fault, Result, failed, from_windows, lock};
use crate::screen::{Button, Done, Drag, HANDED_OVER_MS, Input, Launched, Order, Program, Route, SHOWS_NOTHING_MS, no_window};
use sidedesk_shared::tiling;
use sidedesk_win::clock::{Precise, sleep, ticks};
use sidedesk_win::picture::Picture;
use sidedesk_win::{Point, Rect, Size};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering::SeqCst};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

// A Linux that has been idle was stopped by WSL and starts first.
const OPEN: Duration = Duration::from_secs(20);
const LOOK_MS: u32 = 100;
/// Characters that xdotool types without a look at who has the desk: about half a second.
const AT_ONCE: usize = 24;
/// An agent's program gives up after a minute and may then send the same text again. So a longer text isn't begun.
const TYPES_MS: usize = 20_000;
/// When it is slower than expected.
const TYPES_AT_MOST: Duration = Duration::from_secs(25);
/// A program that reads xdotool's last character only after the next key came finds no character on it any more.
const SINKS_IN: Duration = Duration::from_millis(50);
/// For the windows to close by themselves, before the desktop ends.
const KINDLY_MS: i64 = 2000;
/// A program needs a moment to draw what an input has changed.
const FRESH_MS: i64 = 1000;

/// Called before each step of an input, which it stops when control has changed hands.
pub type Check<'a> = &'a dyn Fn() -> Result<()>;

/// What is to be done when the desktop is gone for whatever reason.
#[derive(Default)]
struct Ending {
    is_over: AtomicBool,
    tell: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Ending {
    fn over(&self) {
        self.is_over.store(true, SeqCst);
        let tell = lock(&self.tell).take();
        if let Some(tell) = tell {
            tell();
        }
    }
}

pub struct LinuxDesktop {
    pub slot: i32,
    shell: Arc<Shell>,
    rfb: Arc<Rfb>,
    wire: Mutex<Option<Child>>,
    ending: Arc<Ending>,
    /// One input at a time.
    input: Mutex<()>,
    buttons: AtomicU8,
    /// When xdotool was last done.
    typed_at: Mutex<Option<Instant>>,
    /// The display server took an input no more.
    is_cut: AtomicBool,
    pointer: Mutex<Point>,
    acted_at: AtomicI64,
    title: Mutex<Option<String>>,
    title_at: AtomicI64,
    title_asked: AtomicBool,
}

impl LinuxDesktop {
    pub fn open(distro: &str, slot: i32, full: bool, wallpaper: &Arc<Wallpaper>) -> Result<Arc<LinuxDesktop>> {
        let mut random = [0; 6];
        sidedesk_win::crypto::random(&mut random);
        let id: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        // Both start at once; the picture waits for the display server.
        let (mark, address) = (format!("SIDEDESK={id}"), format!("UNIX-CONNECT:{}/vnc,retry=400,interval=0.05", shell::folder(&id)));
        let mut wire = shell::start(distro, &["env", &mark, "socat", "-b", "65536", "-", &address], Stdio::null())?;
        let streams = wire.stdout.take().zip(wire.stdin.take());
        let ending = Arc::new(Ending::default());
        let opened = (|| {
            let ended = ending.clone();
            let shell = Shell::desktop(distro, &id, [tiling::WIDTH, tiling::HEIGHT, slot], full, OPEN, move || ended.over())?;
            let (tell, told) = channel();
            let Some((output, input)) = streams else { return failed("WSL couldn't start.") };
            thread::spawn(move || _ = tell.send(rfb::open(Box::new(output), Box::new(input))));
            match told.recv_timeout(OPEN) {
                Ok(Ok(rfb)) => Ok((shell, rfb)),
                _ => {
                    shell.close();
                    failed("The desktop's display server gave no answer. Try again in a moment.")
                }
            }
        })();
        let (shell, (rfb, reader)) = match opened {
            Ok(opened) => opened,
            Err(fault) => {
                finish(&mut wire, 0);
                return Err(fault);
            }
        };
        let ended = ending.clone();
        thread::spawn(move || {
            reader.run();
            ended.over();
        });
        let desktop = LinuxDesktop::over(slot, shell, rfb, Some(wire), ending);
        // It can only fail when the desktop has ended already, which is told in another way.
        _ = desktop.move_to(Point { x: desktop.size().width / 2, y: desktop.size().height / 2 });
        wallpaper.draw(&desktop.shell, &id);
        Ok(desktop)
    }

    fn over(slot: i32, shell: Arc<Shell>, rfb: Arc<Rfb>, wire: Option<Child>, ending: Arc<Ending>) -> Arc<LinuxDesktop> {
        Arc::new(LinuxDesktop {
            slot,
            shell,
            rfb,
            wire: Mutex::new(wire),
            ending,
            input: Mutex::new(()),
            buttons: AtomicU8::new(0),
            typed_at: Mutex::default(),
            is_cut: AtomicBool::new(false),
            pointer: Mutex::default(),
            acted_at: AtomicI64::new(0),
            title: Mutex::default(),
            // Long ago, so that it is asked for at the first look.
            title_at: AtomicI64::new(i64::MIN / 2),
            title_asked: AtomicBool::new(false),
        })
    }

    /// `tell` is called once, on any thread, when the desktop is gone; at once when it already is.
    pub fn when_over(&self, tell: Option<Box<dyn FnOnce() + Send>>) {
        *lock(&self.ending.tell) = tell;
        if self.ending.is_over.load(SeqCst) {
            self.ending.over();
        }
    }

    /// Returns when everything of it has ended. Harmless when it is closed already.
    pub fn close(&self) {
        self.shell.close();
        self.rfb.close();
        let wire = lock(&self.wire).take();
        if let Some(mut wire) = wire {
            finish(&mut wire, 2000);
        }
    }

    // ---- looking ----

    pub fn size(&self) -> Size {
        self.rfb.size
    }

    pub fn watch(&self, watched: bool) {
        self.rfb.watch(watched);
    }

    pub fn on_change(&self, changed: Option<Box<dyn Fn(Rect) + Send>>) {
        self.rfb.on_change(changed);
    }

    pub fn with_pixels<T>(&self, use_them: impl FnOnce(&[u8]) -> T) -> T {
        self.rfb.with_pixels(use_them)
    }

    pub fn pointer(&self) -> Point {
        *lock(&self.pointer)
    }

    pub fn shape(&self) -> &'static str {
        shape_of(self.rfb.pointer().as_deref())
    }

    pub fn settle(&self, most_ms: i64) -> Result<()> {
        self.rfb.settle(200, most_ms).map_err(from_wire)
    }

    /// As it is now, without the pointer.
    pub fn plain_picture(&self) -> Result<Picture> {
        self.rfb.sync(3000).map_err(from_wire)?;
        self.with_pixels(|pixels| Picture::of_pixels(pixels, self.size())).map_err(from_windows)
    }

    /// Right after an input, until what that brought about has come to rest.
    fn rest(&self) -> Result<()> {
        if ticks() - self.acted_at.load(SeqCst) < FRESH_MS { self.rfb.settle(100, 700).map_err(from_wire) } else { Ok(()) }
    }

    /// With the pointer drawn in.
    pub fn picture(&self) -> Result<Picture> {
        self.rest()?;
        let mut picture = self.plain_picture()?;
        if let Some(look) = self.rfb.pointer().filter(|look| look.width > 0 && look.height > 0) {
            let at = self.pointer();
            let at = Point { x: at.x - look.hot_x, y: at.y - look.hot_y };
            picture.draw_over(&look.pixels, Size { width: look.width, height: look.height }, at).map_err(from_windows)?;
        }
        Ok(picture)
    }

    pub fn windows(&self) -> Result<Vec<LinuxWindow>> {
        Ok(window_list::parse(&self.shell.ask("windows", &[])?.1, self.size()))
    }

    /// The title of the window in front. Never waits: it is asked for again behind the scenes, often only while something goes on.
    pub fn title(self: &Arc<Self>) -> Option<String> {
        let now = ticks();
        let is_busy = now - self.acted_at.load(SeqCst) < 5000;
        if now - self.title_at.load(SeqCst) > if is_busy { 800 } else { 15_000 } && !self.title_asked.swap(true, SeqCst) {
            let me = self.clone();
            thread::spawn(move || {
                if let Ok((_, title)) = me.shell.ask("title", &[]) {
                    *lock(&me.title) = Some(title).filter(|title| !title.is_empty());
                }
                me.title_at.store(ticks(), SeqCst);
                me.title_asked.store(false, SeqCst);
            });
        }
        lock(&self.title).clone()
    }

    pub fn clipboard(&self) -> Result<String> {
        self.rest()?;
        self.rfb.read_clipboard(2000).map_err(from_wire)
    }

    pub fn copies(&self) -> u64 {
        self.rfb.copies()
    }

    pub fn set_clipboard(&self, text: &str) -> Result<()> {
        self.rfb.write_clipboard(text).map_err(from_wire)
    }

    // ---- programs ----

    fn acts(&self) {
        self.acted_at.store(ticks(), SeqCst);
    }

    pub fn bring_forward(&self, window: i64) -> Result<()> {
        self.acts();
        if self.windows()?.iter().all(|w| w.id != window) {
            return failed("That window is not open any more.");
        }
        self.shell.ask("front", &[&window.to_string()]).map(drop)
    }

    /// Waits for the program's window, which gets the focus.
    pub fn launch(&self, program: &Program, check: Check) -> Result<Launched> {
        check()?;
        let name = called(&program.command);
        let before: Vec<i64> = self.windows()?.into_iter().map(|window| window.id).collect();
        let folder = program.folder.as_ref().map(|folder| folder.to_string_lossy()).unwrap_or_default();
        self.acts();
        let start = ticks();
        let (code, said) = self.shell.ask("launch", &[&program.command, &program.arguments, &folder])?;
        if code != 0 {
            return failed(said.trim());
        }
        let (pid, number) = said.trim().split_once(' ').unwrap_or_default();
        let answer = |note| Ok(Launched { pid: pid.parse().unwrap_or(0), note, ..Launched::default() });
        // Asked for only once: bash forgets how a program ended after it has said it.
        let mut ended = None;
        loop {
            match check() {
                // It runs, whoever has the desk now.
                Err(Fault::Held(_)) => {}
                other => other?,
            }
            if ended.is_none() {
                ended = Some(self.shell.ask("check", &[pid, number])?.1).filter(|state| state != "running").map(|state| Ended::read(&state));
            }
            // After that question, so that the window of a program that has just ended is seen.
            let window = self.windows()?.iter().find(|window| !before.contains(&window.id)).map(|window| window.id);
            match next(ticks() - start, ended.as_ref().map(|ended| ended.code), window) {
                Step::Wait => sleep(LOOK_MS),
                Step::Shown(window) => {
                    _ = self.shell.ask("front", &[&window.to_string()])?;
                    self.acts();
                    return answer(None);
                }
                Step::NotStarted => {
                    let reason = ended.unwrap_or_default().reason(name);
                    return failed(format_args!("{} did not start: {reason}", name));
                }
                Step::Ended => return answer(Some(ended.unwrap_or_default().note(name))),
                Step::GiveUp => return Ok(Launched { shown: Some(false), ..answer(None)? }),
            }
        }
    }

    /// As with their own close buttons, so that programs can save their settings.
    pub fn close_windows(&self) {
        let until = ticks() + KINDLY_MS;
        for window in self.windows().unwrap_or_default() {
            // Without the focus the keys would reach another one.
            if ticks() < until && matches!(self.shell.ask("front", &[&window.id.to_string()]), Ok((0, _))) {
                _ = self.act(&Input::Keys("alt+f4".into()), &|| Ok(()));
                // Before the focus moves on.
                _ = self.rfb.sync(500);
            }
        }
        let start = ticks();
        while ticks() - start < KINDLY_MS && self.windows().is_ok_and(|windows| !windows.is_empty()) {
            sleep(LOOK_MS);
        }
    }

    // ---- input ----

    pub fn act(&self, input: &Input, check: Check) -> Result<Done> {
        self.act_within(TYPES_AT_MOST, input, check)
    }

    fn act_within(&self, limit: Duration, input: &Input, check: Check) -> Result<Done> {
        // First, so that a mistake in a later chord leaves nothing half done.
        let chords = match input {
            Input::Keys(keys) => keysyms::chords(keys)?,
            Input::Text(text) if typing_ms(text) > TYPES_MS => {
                return failed(format_args!(
                    "Nothing was typed: this text would take about {} s, too long for one call. Put it on the clipboard with \
                     clipboard_write and paste it with key ctrl+v (ctrl+shift+v in most terminals).",
                    typing_ms(text) / 1000
                ));
            }
            _ => Vec::new(),
        };
        let _one = lock(&self.input);
        let start = Instant::now();
        let in_time = || if start.elapsed() < limit { check() } else { broke_off("it took too long") };
        let check: Check = if matches!(input, Input::Text(_)) { &in_time } else { check };
        let _precise = Precise::start();
        self.acts();
        // What the server doesn't let go of ends with it.
        let stuck = Stuck::default();
        let mut hands = Hands::new(self, check, &stuck);
        let result = match input {
            Input::Hover { at } => hands.hover(*at),
            // Two clicks one after another are a double click here by themselves, so `second` says nothing new.
            Input::Click { at, button, count, modifiers, .. } => hands.click(*at, *button, *count, &keysyms::held(modifiers)),
            Input::Drag { path, button, modifiers } => hands.drag(path, *button, &keysyms::held(modifiers)),
            Input::Wheel { at, sideways, positive, notches, modifiers } => {
                hands.wheel(*at, *sideways, *positive, *notches, &keysyms::held(modifiers))
            }
            Input::Keys(_) => hands.chords(&chords),
            Input::Text(text) => self.text(&mut hands, text, check),
        };
        drop(hands);
        self.acts();
        self.unless_cut(result)?;
        Ok(Done { route: Route::Real, changed: None, notice: None })
    }

    /// Plain ASCII goes over the display server's connection. Any other text goes through xdotool as a whole: a program that is still
    /// behind with quick letters would miss the slow ones between them, and nothing tells when it has caught up.
    fn text(&self, hands: &mut Hands, text: &str, check: Check) -> Result<()> {
        if text.is_ascii() {
            return hands.text(text);
        }
        // So that no key sent before is overtaken. Twice, since a picture that was on its way can end the first.
        self.rfb.sync(3000).and_then(|_| self.rfb.sync(3000)).map_err(from_wire)?;
        for (characters, keys) in pieces(text) {
            check()?;
            let answer = self.shell.ask("type", &[&characters, &keys]);
            *lock(&self.typed_at) = Some(Instant::now());
            let (code, said) = answer?;
            if code != 0 {
                let why = said.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or("xdotool did not finish");
                return broke_off(why);
            }
        }
        Ok(())
    }

    /// Holds the button until the drag is dropped.
    pub fn press(self: &Arc<Self>, at: Point, button: Button, modifiers: &str, check: Check) -> Result<LiveDrag> {
        let codes = keysyms::held(modifiers);
        let _one = lock(&self.input);
        self.acts();
        let stuck = Stuck::default();
        let mut hands = Hands::new(self.as_ref(), check, &stuck);
        let result = hands.grab(at, button, &codes);
        self.unless_cut(result)?;
        Ok(LiveDrag { held: hands.keep_holding(), desktop: self.clone() })
    }

    /// Ignored when an action is going on, which needs the pointer.
    pub fn hover(&self, at: Point) -> Result<Route> {
        let _one = match self.input.try_lock() {
            Err(TryLockError::WouldBlock) => return Ok(Route::Ignored),
            // A panic elsewhere takes nothing from the pointer.
            Err(TryLockError::Poisoned(one)) => one.into_inner(),
            Ok(one) => one,
        };
        self.unless_cut(self.move_to(at).map_err(from_wire)).map(|()| Route::Real)
    }

    /// `Hands` would blame Windows.
    fn unless_cut<T>(&self, result: Result<T>) -> Result<T> {
        if result.is_err() && self.is_cut.load(SeqCst) { failed("This desktop was closed.") } else { result }
    }

    fn key(&self, key: u32, down: bool) -> std::io::Result<()> {
        if let Some(at) = lock(&self.typed_at).take() {
            thread::sleep(SINKS_IN.saturating_sub(at.elapsed()));
        }
        self.rfb.key(key, down)
    }

    fn move_to(&self, at: Point) -> std::io::Result<()> {
        *lock(&self.pointer) = at;
        self.rfb.move_to(at, self.buttons.load(SeqCst))
    }

    /// The wheel is made of buttons too.
    fn button(&self, mask: u8, down: bool) -> std::io::Result<()> {
        let buttons = if down { self.buttons.fetch_or(mask, SeqCst) | mask } else { self.buttons.fetch_and(!mask, SeqCst) & !mask };
        self.rfb.move_to(self.pointer(), buttons)
    }
}

/// The user's drag. The button is up again when it is dropped.
pub struct LiveDrag {
    held: Vec<Held>,
    desktop: Arc<LinuxDesktop>,
}

impl Drop for LiveDrag {
    fn drop(&mut self) {
        // What the server doesn't let go of ends with it.
        Stuck::default().let_go(self.desktop.as_ref(), &mut self.held);
        self.desktop.acts();
    }
}

impl Drag for LiveDrag {
    fn move_to(&mut self, at: Point) -> Result<()> {
        self.desktop.move_to(at).map_err(from_wire)
    }

    fn act(&mut self, input: &Input, order: &Order) -> Result<Done> {
        self.desktop.act(input, order.check)
    }

    fn release(mut self: Box<Self>, at: Point) -> Result<()> {
        self.move_to(at)
    }
}

/// The display server's mouse and keyboard, which this desktop has for itself.
impl Device for LinuxDesktop {
    fn send(&self, event: Event) -> bool {
        let sent = match event {
            Event::Move(at) => self.move_to(at),
            Event::Button(button, down) => self.button(mask(button), down),
            Event::Notch { sideways, positive } => {
                let wheel = match (sideways, positive) {
                    (false, true) => 8,
                    (false, false) => 16,
                    (true, false) => 32,
                    (true, true) => 64,
                };
                self.button(wheel, true).and_then(|()| self.button(wheel, false))
            }
            Event::Key(code, down) => self.key(keysyms::of_code(code), down),
            // Only ASCII comes here, and not all of that has a key.
            Event::Character(unit, down) => {
                let key = char::from_u32(unit.into()).and_then(keysyms::of_character);
                key.map_or(Ok(()), |key| self.key(key, down))
            }
        };
        if sent.is_err() {
            self.is_cut.store(true, SeqCst);
        }
        sent.is_ok()
    }

    fn pause(&self, ms: u32) {
        sleep(ms);
    }
}

fn mask(button: Button) -> u8 {
    match button {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 4,
    }
}

/// How a launched program came to its end.
#[derive(Debug, Default)]
struct Ended {
    code: i32,
    output: String,
}

impl Ended {
    fn read(said: &str) -> Ended {
        let (code, output) = said.split_once('\n').unwrap_or((said, ""));
        Ended { code: code.trim().parse().unwrap_or(0), output: output.trim().to_owned() }
    }

    fn note(&self, name: &str) -> String {
        let printed = if self.output.is_empty() { String::new() } else { format!(" It printed: {}", self.output) };
        no_window(name) + &printed
    }

    /// Bash's own words in front of it, such as "bash: line 1: x: ", say nothing to the reader.
    fn reason(&self, name: &str) -> String {
        let last = self.output.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or("it is not installed, or is no program");
        let words = last.strip_prefix("bash: ").unwrap_or(last);
        // Older ones leave this out.
        let words = words.strip_prefix("line ").and_then(|rest| rest.split_once(": ")).map_or(words, |(_, words)| words);
        words.strip_prefix(name).and_then(|words| words.strip_prefix(": ")).unwrap_or(words).to_owned()
    }
}

/// What to call the program that a line for the shell starts.
fn called(line: &str) -> &str {
    let first = line.split_whitespace().next().unwrap_or_default();
    if first.contains("://") { "The web browser" } else { program_of(first).unwrap_or("The command") }
}

fn broke_off<T>(why: &str) -> Result<T> {
    failed(format_args!("Typing broke off before the end of the text: {why}. Take a screenshot to see how far it came."))
}

/// As measured, with a little on top for a slower PC.
fn typing_ms(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    // A capital and the end of a line take a start of xdotool each.
    let one = |c: char| match c {
        'À'..='Ö' | 'Ø'..='Þ' => 55,
        '\n' | '\t' => 35,
        _ => 15,
    };
    text.chars().map(one).sum()
}

/// What xdotool types at once: characters, and the names of the keys that follow them. Other control characters are left out.
fn pieces(text: &str) -> Vec<(String, String)> {
    let mut pieces = Vec::<(String, String)>::new();
    let mut count = 0;
    for c in text.replace("\r\n", "\n").chars() {
        let key = match c {
            '\n' | '\r' => Some("Return "),
            '\t' => Some("Tab "),
            c if c.is_control() => continue,
            _ => None,
        };
        if count == AT_ONCE || pieces.last().is_none_or(|(_, keys)| key.is_none() && !keys.is_empty()) {
            pieces.push(Default::default());
            count = 0;
        }
        count += 1;
        let (characters, keys) = pieces.last_mut().expect("there is one now");
        match key {
            Some(key) => keys.push_str(key),
            None => characters.push(c),
        }
    }
    pieces
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Wait,
    Shown(i64),
    NotStarted,
    Ended,
    GiveUp,
}

fn next(elapsed: i64, code: Option<i32>, window: Option<i64>) -> Step {
    match (code, window) {
        // The shell's own codes for what can't be run or isn't there.
        (Some(126 | 127), _) => Step::NotStarted,
        (_, Some(window)) => Step::Shown(window),
        // One that went well can have handed its work to another process, whose window is still to come.
        (Some(code), None) if code != 0 || elapsed >= HANDED_OVER_MS => Step::Ended,
        _ if elapsed >= SHOWS_NOTHING_MS => Step::GiveUp,
        _ => Step::Wait,
    }
}

fn from_wire(error: std::io::Error) -> Fault {
    Fault::Failed(error.to_string())
}

#[cfg(test)]
pub mod tests {
    use super::super::rfb::tests::Server;
    use super::super::shell;
    use super::*;
    use std::sync::atomic::AtomicI32;

    /// One without WSL, and the server that hears what it does.
    pub fn pretend(slot: i32, answer: impl Fn(&str, &[String]) -> (i32, String) + Send + 'static) -> (Arc<LinuxDesktop>, Server) {
        let (rfb, server) = Server::start(Size { width: tiling::WIDTH, height: tiling::HEIGHT });
        let ending = Arc::new(Ending::default());
        let ended = ending.clone();
        (LinuxDesktop::over(slot, shell::tests::pretend(answer, move || ended.over()), rfb, None, ending), server)
    }

    #[test]
    fn its_end_is_told_once_even_when_it_came_first() {
        let (desktop, _server) = pretend(0, |_, _| (0, String::new()));
        let (tell, told) = channel();
        let first = tell.clone();
        desktop.when_over(Some(Box::new(move || _ = first.send(1))));
        desktop.close();
        assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok(1));
        desktop.when_over(Some(Box::new(move || _ = tell.send(2))));
        assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok(2));
        assert!(told.recv().is_err());
        assert!(desktop.settle(100).is_err() && desktop.windows().is_err());
    }

    type Heard = Vec<(u32, i32, i32)>;

    /// What the server has heard when an input is stopped after so many checks, and what became of the input. What xdotool typed
    /// is in between, each character with a 2.
    fn after(checks: u32, input: &Input) -> (Heard, Result<()>) {
        let paper = Arc::new(Mutex::new(Arc::<Mutex<Heard>>::default()));
        let typed = paper.clone();
        let (desktop, server) = pretend(0, move |verb, arguments| {
            assert_eq!(verb, "type");
            let keys = arguments[1].split_whitespace().map(|key| if key == "Tab" { '\t' } else { '\n' });
            lock(&lock(&typed)).extend(arguments[0].chars().chain(keys).map(|c| (c.into(), 2, -1)));
            (0, String::new())
        });
        let heard = server.serve();
        *lock(&paper) = heard.clone();
        let left = std::cell::Cell::new(checks);
        let check = || match left.get() {
            0 => failed("no longer yours"),
            n => {
                left.set(n - 1);
                Ok(())
            }
        };
        let result = desktop.act(input, &check).map(drop);
        // It answers only after it has heard all that came before.
        desktop.rfb.sync(3000).unwrap();
        assert_eq!(desktop.buttons.load(SeqCst), 0);
        let all = lock(&heard).clone();
        (all, result)
    }

    const A: Point = Point { x: 10, y: 20 };
    const CTRL: u32 = 0xFFE3;
    const ALWAYS: u32 = u32::MAX;

    #[test]
    fn the_pointer_and_the_buttons_go_together() {
        let click = Input::Click { at: A, button: Button::Right, count: 2, modifiers: "ctrl".into(), second: true };
        let expected = vec![(0, 10, 20), (CTRL, 1, -1), (4, 10, 20), (0, 10, 20), (4, 10, 20), (0, 10, 20), (CTRL, 0, -1)];
        assert_eq!(after(ALWAYS, &click), (expected, Ok(())));
        for (sideways, positive, button) in [(false, true, 8), (false, false, 16), (true, false, 32), (true, true, 64)] {
            let wheel = Input::Wheel { at: A, sideways, positive, notches: 2, modifiers: String::new() };
            assert_eq!(after(ALWAYS, &wheel).0, [(0, 10, 20), (button, 10, 20), (0, 10, 20), (button, 10, 20), (0, 10, 20)]);
        }
        let (heard, _) = after(ALWAYS, &Input::Drag { path: vec![A, Point { x: 100, y: 20 }], button: Button::Left, modifiers: String::new() });
        assert_eq!((heard[1], heard[heard.len() - 2], heard.last()), ((1, 10, 20), (1, 100, 20), Some(&(0, 100, 20))));
    }

    #[test]
    fn text_and_chords_are_keys_of_the_display_server() {
        let keys = |input: Input| after(ALWAYS, &input).0.into_iter().map(|(key, down, _)| (key, down)).collect::<Vec<_>>();
        let taps = |all: &[u32]| all.iter().flat_map(|key| [(*key, 1), (*key, 0)]).collect::<Vec<_>>();
        assert_eq!(keys(Input::Text("A~\u{7}\r\n\t".into())), taps(&[0x41, 0x7E, 0xFF0D, 0xFF09]));
        assert_eq!(keys(Input::Keys("ctrl+a enter".into())), [(CTRL, 1), (0x61, 1), (0x61, 0), (CTRL, 0), (0xFF0D, 1), (0xFF0D, 0)]);
        assert!(matches!(after(ALWAYS, &Input::Keys("a nonsense".into())), (heard, Err(_)) if heard.is_empty()));
    }

    #[test]
    fn text_with_other_characters_goes_through_xdotool_as_a_whole() {
        let (heard, result) = after(ALWAYS, &Input::Text("Größe:\u{7} é€\u{85}漢😀\r\n\tend ü\n".repeat(20)));
        assert_eq!(result, Ok(()));
        assert!(heard.iter().all(|(_, how, _)| *how == 2));
        let typed: String = heard.iter().filter_map(|(c, ..)| char::from_u32(*c)).collect();
        assert_eq!(typed, "Größe: é€漢😀\n\tend ü\n".repeat(20));
        let piece = |characters: &str, keys: &str| (characters.to_owned(), keys.to_owned());
        assert_eq!(pieces("\né b\n\tc"), [piece("", "Return "), piece("é b", "Return Tab "), piece("c", "")]);
        assert!(pieces("\u{85}").is_empty());
    }

    #[test]
    fn long_text_of_other_scripts_is_stopped_in_its_middle() {
        let text = Input::Text("漢".repeat(60));
        assert_eq!([1, 2, 3].map(|checks| after(checks, &text).0.len()), [24, 48, 60]);
        assert_eq!((after(2, &text).1, after(3, &text).1), (failed("no longer yours"), Ok(())));
    }

    #[test]
    fn text_that_would_take_too_long_is_not_begun() {
        let words = |s: usize| {
            failed(format!(
                "Nothing was typed: this text would take about {s} s, too long for one call. Put it on the clipboard with clipboard_write and \
                 paste it with key ctrl+v (ctrl+shift+v in most terminals)."
            ))
        };
        for (text, s) in [("x".repeat(2999) + "é", 45), ("x".repeat(21_000), 21), ("É\n".repeat(300), 27)] {
            assert_eq!(after(ALWAYS, &Input::Text(text)), (Vec::new(), words(s)));
        }
        assert_eq!([typing_ms(&"é".repeat(1000)), typing_ms(&"x".repeat(1000))], [15_000, 1000]);
    }

    #[test]
    fn typing_that_is_slower_than_expected_ends_in_time() {
        let (desktop, server) = pretend(0, |_, _| {
            thread::sleep(Duration::from_millis(60));
            (0, String::new())
        });
        let heard = server.serve();
        for text in ["漢".repeat(240), "x".repeat(10_000)] {
            let start = Instant::now();
            let result = desktop.act_within(Duration::from_millis(150), &Input::Text(text), &|| Ok(()));
            assert_eq!(result, broke_off("it took too long"));
            assert!(start.elapsed() < Duration::from_secs(2));
        }
        desktop.rfb.sync(3000).unwrap();
        let downs = lock(&heard).iter().filter(|(_, down, _)| *down == 1).count();
        assert!(downs > 0 && lock(&heard).len() == 2 * downs, "none stays down");
    }

    #[test]
    fn a_key_waits_until_the_text_of_xdotool_has_sunk_in() {
        let (desktop, server) = pretend(0, |_, _| (0, String::new()));
        let _heard = server.serve();
        for next in [Input::Text("a".into()), Input::Keys("enter".into())] {
            desktop.act(&Input::Text("é".into()), &|| Ok(())).unwrap();
            let typed_at = lock(&desktop.typed_at).unwrap();
            desktop.act(&next, &|| Ok(())).unwrap();
            assert!(typed_at.elapsed() >= SINKS_IN);
        }
    }

    #[test]
    fn text_that_could_not_be_typed_is_an_error() {
        let typed = |said: &'static str| {
            let (desktop, server) = pretend(0, move |_, _| (124, said.into()));
            let heard = server.serve();
            let result = desktop.act(&Input::Text("aéb".into()), &|| Ok(()));
            desktop.rfb.sync(3000).unwrap();
            assert!(lock(&heard).is_empty());
            result.map(drop)
        };
        let words = |why| failed(format_args!("Typing broke off before the end of the text: {why}. Take a screenshot to see how far it came."));
        assert_eq!([typed("\nno display\n"), typed("")], [words("no display"), words("xdotool did not finish")]);
    }

    #[test]
    fn nothing_stays_down_wherever_it_ends() {
        let inputs = [
            Input::Click { at: A, button: Button::Left, count: 2, modifiers: "ctrl+shift".into(), second: false },
            Input::Drag { path: vec![A, Point { x: 30, y: 20 }], button: Button::Middle, modifiers: "alt".into() },
            Input::Keys("ctrl+shift+a b".into()),
            Input::Text("a\n~".into()),
        ];
        for input in inputs {
            for checks in 0.. {
                let (heard, result) = after(checks, &input);
                let of = |down: i32| heard.iter().filter(|(_, is_down, y)| *y == -1 && *is_down == down).count();
                assert_eq!(of(1), of(0), "{input:?} after {checks}: {heard:?}");
                assert!(heard.iter().rfind(|(.., y)| *y != -1).is_none_or(|(buttons, ..)| *buttons == 0));
                if result.is_ok() {
                    break;
                }
                assert_eq!(result, failed("no longer yours"));
            }
        }
    }

    #[test]
    fn input_on_a_closed_desktop_says_so() {
        let (desktop, _server) = pretend(0, |_, _| (0, String::new()));
        desktop.close();
        assert_eq!(desktop.act(&Input::Hover { at: A }, &|| Ok(())), failed("This desktop was closed."));
        assert_eq!(desktop.press(A, Button::Left, "", &|| Ok(())).map(drop), failed("This desktop was closed."));
        assert!(desktop.hover(A).is_err());
    }

    #[test]
    fn a_drag_of_the_user_holds_the_button_until_it_ends() {
        let (desktop, server) = pretend(0, |_, _| (0, String::new()));
        let heard = server.serve();
        let (shift, to) = (0xFFE1, Point { x: 50, y: 60 });
        let mut drag = desktop.press(A, Button::Left, "shift", &|| Ok(())).unwrap();
        drag.move_to(to).unwrap();
        drag.act(&Input::Keys("a".into()), &Order { actor: crate::screen::Actor::User, real: false, check: &|| Ok(()) }).unwrap();
        Box::new(drag).release(A).unwrap();
        // One that nobody finishes, and one that isn't allowed to begin.
        drop(desktop.press(to, Button::Right, "", &|| Ok(())).unwrap());
        assert!(desktop.press(A, Button::Left, "", &|| failed("no")).is_err());
        desktop.rfb.sync(3000).unwrap();
        let first = [(0, 10, 20), (shift, 1, -1), (1, 10, 20), (1, 50, 60), (0x61, 1, -1), (0x61, 0, -1), (1, 10, 20), (0, 10, 20), (shift, 0, -1)];
        assert_eq!(*lock(&heard), [&first[..], &[(0, 50, 60), (4, 50, 60), (0, 50, 60)]].concat());
    }

    #[test]
    fn hovering_waits_for_nobody() {
        let (desktop, server) = pretend(0, |_, _| (0, String::new()));
        server.serve();
        assert_eq!((desktop.hover(A), desktop.pointer()), (Ok(Route::Real), A));
        let busy = lock(&desktop.input);
        assert_eq!(desktop.hover(Point { x: 1, y: 1 }), Ok(Route::Ignored));
        drop(busy);
        assert_eq!(desktop.pointer(), A);
        let broken = desktop.clone();
        let panicked = thread::spawn(move || {
            let _busy = lock(&broken.input);
            panic!("as asked");
        });
        assert!(panicked.join().is_err());
        assert_eq!(desktop.hover(Point { x: 1, y: 1 }), Ok(Route::Real));
    }

    fn windows(ids: &[i64]) -> String {
        ids.iter().map(|id| format!("ID={id}\nWIDTH=100\nHEIGHT=50\nNAME=window {id}\n")).collect::<String>() + "ACTIVE=\n"
    }

    /// Launches `x`, whose script says this about it and has these windows at each look, the first one from before. And which windows
    /// were brought to the front.
    fn launched(states: &'static [&'static str], looks: &'static [&'static [i64]]) -> (Result<Launched>, Vec<String>) {
        let (asked, seen, front) = (AtomicI32::new(0), AtomicI32::new(0), Arc::new(Mutex::new(Vec::new())));
        let brought = front.clone();
        let step = |count: &AtomicI32, most: usize| (count.fetch_add(1, SeqCst) as usize).min(most - 1);
        let (desktop, _server) = pretend(0, move |verb, arguments| match verb {
            "launch" => {
                assert_eq!(arguments, ["/opt/x --now", "-a", "/tmp"]);
                (0, "77 1".into())
            }
            "check" => {
                assert_eq!(arguments, ["77", "1"]);
                let state = step(&asked, usize::MAX);
                assert!(state < states.len() || states.last() == Some(&"running"), "asked again after it had ended");
                (0, states[state.min(states.len() - 1)].into())
            }
            "windows" => (0, windows(looks[step(&seen, looks.len())])),
            "front" => {
                lock(&brought).push(arguments[0].clone());
                (0, String::new())
            }
            _ => panic!("{verb}"),
        });
        let program = Program { command: "/opt/x --now".into(), arguments: "-a".into(), folder: Some("/tmp".into()) };
        let result = desktop.launch(&program, &|| Ok(()));
        let front = lock(&front).clone();
        (result, front)
    }

    #[test]
    fn a_program_that_shows_nothing_for_long_is_not_said_to_be_open() {
        let quiet = Launched { pid: 77, shown: Some(false), ..Launched::default() };
        assert_eq!(launched(&["running"], &[&[3]]), (Ok(quiet), Vec::new()));
    }

    fn launch_answer(note: Option<&str>) -> Result<Launched> {
        Ok(Launched { pid: 77, note: note.map(Into::into), ..Launched::default() })
    }

    #[test]
    fn a_launch_ends_with_the_new_window_in_front() {
        assert_eq!(launched(&["running"], &[&[3], &[3], &[3, 5]]), (launch_answer(None), vec!["5".to_owned()]));
        // It handed over to another process, whose window comes a little later.
        assert_eq!(launched(&["running", "0\n"], &[&[3], &[3], &[3], &[3], &[5, 3]]), (launch_answer(None), vec!["5".to_owned()]));
    }

    #[test]
    fn a_program_without_a_window_says_why() {
        let missing = launched(&["127\nwelcome\nbash: line 1: x: command not found\n"], &[&[3]]);
        assert_eq!(missing, (failed("x did not start: command not found"), Vec::new()));
        let old_bash = Ended::read("127\nbash: x: command not found\n");
        assert_eq!(old_bash.reason("x"), "command not found");
        assert_eq!(launched(&["126\n"], &[&[]]).0, failed("x did not start: it is not installed, or is no program"));
        assert_eq!(launched(&["running", "2\nno such option\n"], &[&[]]).0, launch_answer(Some(&(no_window("x") + " It printed: no such option"))));
        assert_eq!(launched(&["1\n"], &[&[]]).0, launch_answer(Some(&no_window("x"))));
    }

    #[test]
    fn how_long_a_launch_waits() {
        assert_eq!([next(HANDED_OVER_MS - 1, Some(0), None), next(HANDED_OVER_MS, Some(0), None)], [Step::Wait, Step::Ended]);
        assert_eq!([next(SHOWS_NOTHING_MS - 1, None, None), next(SHOWS_NOTHING_MS, None, None)], [Step::Wait, Step::GiveUp]);
        assert_eq!([next(9000, Some(1), Some(4)), next(0, Some(127), Some(4))], [Step::Shown(4), Step::NotStarted]);
    }

    #[test]
    fn windows_are_closed_by_their_own_shortcut_once_each() {
        let open = Arc::new(Mutex::new(vec![5, 3]));
        let there = open.clone();
        let (desktop, server) = pretend(0, move |verb, arguments| match verb {
            // This one doesn't get the focus, and so no keys either.
            "front" if arguments[0] == "3" => (1, String::new()),
            "front" => {
                lock(&there).retain(|id| id.to_string() != arguments[0]);
                (0, String::new())
            }
            _ => (0, windows(&lock(&there))),
        });
        let heard = server.serve();
        let start = ticks();
        desktop.close_windows();
        assert!(ticks() - start >= KINDLY_MS, "it waits for the one that stays");
        assert_eq!(*lock(&heard), [(0xFFE9, 1, -1), (0xFFC1, 1, -1), (0xFFC1, 0, -1), (0xFFE9, 0, -1)]);
        assert_eq!(*lock(&open), [3]);
    }
}
