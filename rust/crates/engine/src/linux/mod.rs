//! The engine for one Linux in WSL. It runs in the user's own session, where it touches nothing but its own window.

mod desktop;
#[cfg(test)]
mod in_ubuntu;
mod keysyms;
mod live;
mod pointer_shapes;
mod rfb;
mod shell;
mod wallpaper;
mod window_list;
mod x_background;

use crate::engine::Engine;
use crate::fault::{Result, failed, from_windows, lock};
use crate::screen::{Asker, Button, Done, Drag, Glance, Input, Launched, Opening, Order, Platform, Program, Route, Screen, Shot, WindowRow};
use crate::server;
use desktop::LinuxDesktop;
use live::{Live, Loop};
use serde_json::json;
use sidedesk_shared::{Json, client, idle_memory, linux_desktop, tiling};
use sidedesk_win::clock::sleep;
use sidedesk_win::picture::Scaling;
use sidedesk_win::{Point, Rect, Size, Window, mutex, process, screen};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread;
use std::time::Duration;
use wallpaper::Wallpaper;

/// The command line waits for 30 s, and should still hear what was wrong.
const LOOK: Duration = Duration::from_secs(25);
const LISTEN: Duration = Duration::from_secs(3);
/// The answer to `logoff` goes first.
const ANSWER_MS: u32 = 200;
const AGAIN_MS: u32 = 50;

/// What the state file says besides whose it is.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Report {
    state: &'static str,
    detail: Option<String>,
    /// Whether a desktop here can have a taskbar and menu.
    full: bool,
}

/// What reaches WSL and the disk. Tests have their own.
struct Outside {
    look: Box<dyn Fn() -> Result<bool> + Send + Sync>,
    open: Box<dyn Fn(i32, bool) -> Result<Arc<LinuxDesktop>> + Send + Sync>,
    write: Box<dyn Fn(&Report) + Send + Sync>,
}

impl Outside {
    fn real(distro: &str, window: Window) -> Outside {
        let wallpaper = Wallpaper::fetch(distro);
        let [to_look, to_open, to_write] = [(); 3].map(|()| distro.to_owned());
        Outside {
            look: Box::new(move || shell::look(&to_look, LOOK)),
            open: Box::new(move |slot, full| LinuxDesktop::open(&to_open, slot, full, &wallpaper)),
            write: Box::new(move |report| write(&to_write, report, window)),
        }
    }
}

fn write(distro: &str, report: &Report, window: Window) {
    _ = linux_desktop::write(distro, report.full, report.state, report.detail.as_deref(), window);
}

struct Linux {
    distro: String,
    outside: Outside,
    live: Live,
    report: Mutex<Report>,
    /// Set once it is on.
    engine: OnceLock<Weak<Engine>>,
    places: Mutex<Places>,
}

/// Also of the desktops that are just being opened or closed.
#[derive(Default)]
struct Places {
    taken: usize,
    is_ending: bool,
}

struct Place(Arc<Linux>);

impl Drop for Place {
    fn drop(&mut self) {
        lock(&self.0.places).taken -= 1;
    }
}

impl Linux {
    fn new(distro: &str, outside: Outside, live: Live) -> Arc<Linux> {
        let report = Report { state: "starting", detail: None, full: false };
        (outside.write)(&report);
        Arc::new(Linux { distro: distro.into(), outside, live, report: Mutex::new(report), engine: OnceLock::new(), places: Mutex::default() })
    }

    /// Nothing comes after the end.
    fn say(&self, change: impl FnOnce(&mut Report)) {
        let mut report = lock(&self.report);
        if !matches!(report.state, "stopped" | "error") {
            change(&mut report);
            (self.outside.write)(&report);
        }
    }

    /// Returns when it can be used.
    fn turn_on(self: &Arc<Self>, pipe: &str) -> Result<()> {
        let full = (self.outside.look)()?;
        let engine = Arc::new(Engine::new(Arc::new(Distro(self.clone()))));
        _ = self.engine.set(Arc::downgrade(&engine));
        let name = pipe.to_owned();
        thread::Builder::new().name("doors".into()).spawn(move || server::serve(&name, &engine))?;
        if !client::reachable_at(pipe, LISTEN) {
            return failed("SideDesk's own connection could not be opened. Try again in a moment.");
        }
        self.say(|report| (report.state, report.full) = ("logged-in", full));
        Ok(())
    }

    /// Closes everything, also what is just being opened, and ends the program.
    fn turn_off(&self) {
        lock(&self.places).is_ending = true;
        sleep(ANSWER_MS);
        while lock(&self.places).taken > 0 {
            if let Some(engine) = self.engine.get().and_then(Weak::upgrade) {
                engine.close_all();
            }
            sleep(AGAIN_MS);
        }
        self.say(|report| report.state = "stopped");
        self.live.quit();
    }

    fn take_place(self: &Arc<Self>) -> Result<Place> {
        let mut places = lock(&self.places);
        if places.is_ending {
            return failed("This Linux is being turned off.");
        }
        places.taken += 1;
        Ok(Place(self.clone()))
    }

    fn open(self: &Arc<Self>, opening: Opening) -> Result<Arc<LinuxScreen>> {
        let Opening { slot, full, ended, .. } = opening;
        let place = self.take_place()?;
        // The programs for it can have been added since the start.
        if full && !lock(&self.report).full && (self.outside.look)().unwrap_or(false) {
            self.say(|report| report.full = true);
        }
        let desktop = (self.outside.open)(slot, full)?;
        self.live.add(&desktop);
        desktop.when_over(Some(Box::new(move || ended())));
        Ok(Arc::new(LinuxScreen { desktop, linux: self.clone(), place: Mutex::new(Some(place)) }))
    }
}

struct Distro(Arc<Linux>);

impl Platform for Distro {
    fn room(&self) -> i32 {
        live::ROOM
    }

    fn is_linux(&self) -> bool {
        true
    }

    fn open(&self, opening: Opening) -> Result<Arc<dyn Screen>> {
        Ok(self.0.open(opening)?)
    }

    fn ping(&self) -> Json {
        let fields = json!({ "session": process::current_session(), "width": tiling::WIDTH, "height": tiling::HEIGHT, "distro": self.0.distro });
        fields.as_object().cloned().unwrap_or_default()
    }

    fn special(&self, op: &str, _: &Json, _: &Asker) -> Option<Result<Json>> {
        (op == "logoff").then(|| {
            let linux = self.0.clone();
            thread::Builder::new().name("logoff".into()).spawn(move || linux.turn_off())?;
            Ok(Json::new())
        })
    }
}

struct LinuxScreen {
    desktop: Arc<LinuxDesktop>,
    linux: Arc<Linux>,
    /// None once somebody closes it.
    place: Mutex<Option<Place>>,
}

impl Screen for LinuxScreen {
    fn act(&self, input: &Input, order: &Order) -> Result<Done> {
        self.desktop.act(input, order.check)
    }

    fn press(&self, at: Point, button: Button, modifiers: &str, order: &Order) -> Result<Box<dyn Drag>> {
        Ok(Box::new(self.desktop.press(at, button, modifiers, order.check)?))
    }

    fn hover(&self, at: Point) -> Result<Route> {
        self.desktop.hover(at)
    }

    fn bring_forward(&self, window: i64) -> Result<Route> {
        self.desktop.bring_forward(window).map(|()| Route::Real)
    }

    fn clipboard(&self) -> Result<String> {
        self.desktop.clipboard()
    }

    fn copies(&self) -> u64 {
        self.desktop.copies()
    }

    fn set_clipboard(&self, text: &str) -> Result<()> {
        self.desktop.set_clipboard(text)
    }

    fn launch(&self, program: &Program, order: &Order) -> Result<Launched> {
        self.desktop.launch(program, order.check)
    }

    fn shot(&self) -> Result<Shot> {
        Ok(Shot { picture: self.desktop.picture()?, cursor: self.desktop.pointer(), route: None })
    }

    fn frame(&self, width: i32, quality: u32) -> Result<Vec<u8>> {
        let picture = self.desktop.plain_picture()?;
        let whole = picture.size();
        let size = Size { width, height: (width * whole.height / whole.width).max(1) };
        let picture = if size == whole { picture } else { picture.scaled(size, Scaling::Bilinear).map_err(from_windows)? };
        picture.jpeg(quality).map_err(from_windows)
    }

    fn settle(&self, most: Duration) -> Result<()> {
        self.desktop.settle(most.as_millis() as i64)
    }

    fn windows(&self) -> Result<Vec<WindowRow>> {
        let row = |window: window_list::LinuxWindow| {
            let [left, top, right, bottom] = window.edges;
            WindowRow {
                title: window.title,
                process: window.process,
                rect: Rect::from_edges(left, top, right, bottom),
                minimized: window.minimized,
                handle: window.id,
                program: window.program,
            }
        };
        Ok(self.desktop.windows()?.into_iter().map(row).collect())
    }

    fn glance(&self) -> Glance {
        let desktop = &self.desktop;
        Glance {
            tile: live::tile_of(desktop.slot),
            cursor: Some(desktop.pointer()),
            window: desktop.title(),
            has_keyboard: false,
            shape: Some(desktop.shape()),
        }
    }

    fn close(&self, kindly: bool) {
        // Given back at the end.
        let _place = lock(&self.place).take();
        self.desktop.when_over(None);
        if kindly {
            self.desktop.close_windows();
        }
        self.linux.live.remove(&self.desktop);
        self.desktop.close();
    }
}

pub fn run(distro: &str) -> i32 {
    sidedesk_win::leave_session_alone();
    screen::use_physical_pixels();
    let Some(_only) = mutex::first(&format!(r"Local\sidedesk-linux-{}", distro.to_lowercase())) else { return 0 };
    let (window, live) = match Loop::new() {
        Ok(made) => made,
        Err(error) => {
            let detail = Some(format!("Windows says: {}", error.message()));
            write(distro, &Report { state: "error", detail, full: false }, Window::NONE);
            return 1;
        }
    };
    let linux = Linux::new(distro, Outside::real(distro, live.window), live);
    let leaving = linux.clone();
    window.at_sign_out(Box::new(move || leaving.say(|report| report.state = "stopped")));
    idle_memory::watch_self();
    let starting = linux.clone();
    thread::spawn(move || {
        if let Err(fault) = starting.turn_on(&linux_desktop::pipe_of(&starting.distro)) {
            starting.say(|report| (report.state, report.detail) = ("error", Some(fault.to_string())));
            starting.live.quit();
        }
    });
    window.run();
    linux.say(|report| report.state = "stopped");
    i32::from(lock(&linux.report).state == "error")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Caller;
    use serde_json::Value;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
    use std::time::Instant;

    const WAIT: Duration = Duration::from_secs(5);
    const WINDOW: &str = "ID=7\nX=10\nY=20\nWIDTH=100\nHEIGHT=50\nNAME=Notes\nCOMM=mousepad\nEXE=/usr/bin/mousepad\nACTIVE=7\n";

    type Heard = Arc<Mutex<Vec<(u32, i32, i32)>>>;

    /// A Linux without WSL, and what it wrote into its state file.
    struct Test {
        linux: Arc<Linux>,
        engine: Arc<Engine>,
        written: Arc<Mutex<Vec<Report>>>,
        opened: Arc<Mutex<Vec<Arc<LinuxDesktop>>>>,
        /// What each display server was told.
        heard: Arc<Mutex<Vec<Heard>>>,
        /// How often it was looked at, and what is found.
        looks: Arc<(AtomicU32, AtomicBool)>,
        /// While it is locked, no desktop opens.
        door: Arc<Mutex<()>>,
        /// The next ones end as soon as they are open.
        dies: Arc<AtomicBool>,
    }

    fn start() -> Test {
        let (written, opened, looks, door) = (Arc::<Mutex<Vec<Report>>>::default(), Arc::<Mutex<Vec<_>>>::default(), Arc::default(), Arc::default());
        let (paper, all, found, way) =
            (written.clone(), opened.clone(), Arc::<(AtomicU32, AtomicBool)>::clone(&looks), Arc::<Mutex<()>>::clone(&door));
        let dies = Arc::<AtomicBool>::default();
        let ends = dies.clone();
        let heard = Arc::<Mutex<Vec<_>>>::default();
        let hearing = heard.clone();
        let outside = Outside {
            look: Box::new(move || {
                found.0.fetch_add(1, SeqCst);
                Ok(found.1.load(SeqCst))
            }),
            open: Box::new(move |slot, _| {
                drop(lock(&way));
                let (desktop, server) = desktop::tests::pretend(slot, |verb, _| match verb {
                    "windows" => (0, WINDOW.into()),
                    "launch" => (1, "there is no folder /nowhere".into()),
                    _ => (0, String::new()),
                });
                lock(&hearing).push(server.serve());
                lock(&all).push(desktop.clone());
                if ends.load(SeqCst) {
                    desktop.close();
                }
                Ok(desktop)
            }),
            write: Box::new(move |report| lock(&paper).push(report.clone())),
        };
        let linux = Linux::new("Debian", outside, live::tests::pretend());
        let engine = Arc::new(Engine::new(Arc::new(Distro(linux.clone()))));
        linux.engine.set(Arc::downgrade(&engine)).unwrap();
        Test { linux, engine, written, opened, heard, looks, door, dies }
    }

    impl Test {
        fn ask(&self, request: Value) -> Value {
            serde_json::from_slice(&self.engine.answer(request.to_string().as_bytes(), &Caller { connection: 1, is_there: &|| true })).unwrap()
        }

        fn layers(&self) -> Value {
            self.ask(json!({ "op": "ping" }))["layers"].clone()
        }

        fn states(&self) -> Vec<&'static str> {
            lock(&self.written).iter().map(|report| report.state).collect()
        }
    }

    fn until(mut done: impl FnMut() -> bool) {
        let begin = Instant::now();
        while !done() {
            assert!(begin.elapsed() < WAIT);
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn it_answers_as_its_description_says() {
        let test = start();
        let session = process::current_session();
        let ping = json!({ "ok": true, "session": session, "width": 1440, "height": 900, "distro": "Debian", "layers": [] });
        assert_eq!(test.ask(json!({ "op": "ping" })), ping);
        assert_eq!(test.ask(json!({ "op": "click", "x": 5, "y": 6, "input": "real", "double": true })), json!({ "ok": true, "route": "real" }));
        assert_eq!(test.ask(json!({ "op": "key", "keys": "alt+tab" })), json!({ "ok": true, "route": "real" }));
        let shot = test.ask(json!({ "op": "screenshot" }));
        assert_eq!((&shot["width"], &shot["cursor"], shot.get("route")), (&json!(1440), &json!([5, 6]), None));
        let window = test.ask(json!({ "op": "windows" }))["windows"][0].clone();
        assert_eq!((&window["process"], &window["rect"], &window["hwnd"]), (&json!("mousepad"), &json!([10, 20, 110, 70]), &json!(7)));
        assert_eq!(window["program"], "/usr/bin/mousepad");
        let launch = json!({ "op": "launch", "command": "x https://example.com/private", "cwd": "/nowhere" });
        assert_eq!(test.ask(launch)["error"], "there is no folder /nowhere");
        assert_eq!(test.ask(json!({ "op": "workplace.layers" }))["layers"][0]["last"], json!({ "do": "start", "program": "x" }));
        assert!(test.ask(json!({ "op": "workplace.frame", "layer": "main", "width": 480 }))["jpeg"].is_string());
        for op in ["display", "front", "clipboard_formats"] {
            assert_eq!(test.ask(json!({ "op": op, "layer": "main" }))["error"], format!("unknown op {op}"));
        }
        test.ask(json!({ "op": "screenshot", "layer": "b" }));
        let layers = test.ask(json!({ "op": "workplace.layers" }));
        assert_eq!((&layers["layers"][1]["tile"], &layers["layers"][1]["hasKeyboard"]), (&json!([1448, 0, 1440, 900]), &json!(false)));
        for n in 2..6 {
            assert_eq!(test.ask(json!({ "op": "screenshot", "layer": n.to_string() }))["ok"], true);
        }
        assert!(test.ask(json!({ "op": "screenshot", "layer": "one more" }))["error"].as_str().unwrap().contains("are in use"));
    }

    #[test]
    fn a_desktop_that_ends_by_itself_goes_away_and_spares_the_next_one() {
        let test = start();
        test.ask(json!({ "op": "screenshot", "layer": "a" }));
        test.ask(json!({ "op": "screenshot", "layer": "b" }));
        let first = lock(&test.opened)[0].clone();
        first.close();
        until(|| test.layers() == json!(["b"]));
        test.ask(json!({ "op": "screenshot", "layer": "c" }));
        first.close();
        thread::sleep(Duration::from_millis(200));
        assert_eq!(test.layers(), json!(["c", "b"]));
        assert_eq!(lock(&test.linux.places).taken, 2);
    }

    #[test]
    fn one_that_ends_before_it_is_a_desk_goes_away_too() {
        let test = start();
        test.dies.store(true, SeqCst);
        assert_eq!(test.ask(json!({ "op": "screenshot", "layer": "a" }))["ok"], false);
        until(|| test.layers() == json!([]) && lock(&test.linux.places).taken == 0);
    }

    #[test]
    fn turning_off_waits_for_a_desktop_that_is_being_opened() {
        let test = Arc::new(start());
        test.ask(json!({ "op": "screenshot", "layer": "open" }));
        let door = lock(&test.door);
        let asking = test.clone();
        let late = thread::spawn(move || asking.ask(json!({ "op": "screenshot", "layer": "late" })));
        until(|| lock(&test.linux.places).taken == 2);
        assert_eq!(test.ask(json!({ "op": "logoff" })), json!({ "ok": true }));
        until(|| lock(&test.linux.places).is_ending);
        assert_eq!(test.ask(json!({ "op": "screenshot", "layer": "new" }))["error"], "This Linux is being turned off.");
        until(|| lock(&test.linux.places).taken == 1);
        assert_eq!(test.states(), ["starting"]);
        drop(door);
        late.join().unwrap();
        until(|| test.states() == ["starting", "stopped"]);
        assert!(lock(&test.opened).iter().all(|desktop| desktop.windows().is_err()));
    }

    #[test]
    fn the_user_works_on_a_desktop_of_their_own() {
        let test = start();
        let user = |op: &str, more: Value| {
            let mut request = json!({ "op": format!("workplace.{op}"), "layer": "user-own", "viewer": "app" });
            more.as_object().unwrap().iter().for_each(|(name, value)| request[name] = value.clone());
            test.ask(request)
        };
        let nowhere = user("open", json!({ "layer": null, "command": "x", "cwd": "/nowhere" }));
        assert_eq!((&nowhere["error"], test.layers()), (&json!("there is no folder /nowhere"), json!([])));
        assert_eq!(user("open", json!({ "layer": null, "full": true })), json!({ "ok": true, "layer": "user-own", "note": null }));
        assert_eq!(test.looks.0.load(SeqCst), 1);
        let input = |more: Value| user("input", more)["route"].clone();
        assert_eq!(input(json!({ "kind": "down", "x": 5, "y": 6 })), "real");
        assert_eq!(user("input", json!({ "kind": "move", "x": 7, "y": 8 })), json!({ "ok": true, "route": "real", "shape": "Arrow" }));
        assert_eq!((input(json!({ "kind": "up", "x": 7, "y": 8 })), input(json!({ "kind": "window", "hwnd": 7 }))), (json!("real"), json!("real")));
        assert_eq!(user("input", json!({ "kind": "window", "hwnd": 8 }))["error"], "That window is not open any more.");
        assert_eq!(user("close", json!({})), json!({ "ok": true }));
        assert_eq!(test.layers(), json!([]));
        let expected = [(0, 5, 6), (1, 5, 6), (1, 7, 8), (1, 7, 8), (0, 7, 8), (0xFFE9, 1, -1), (0xFFC1, 1, -1), (0xFFC1, 0, -1), (0xFFE9, 0, -1)];
        assert_eq!(*lock(&lock(&test.heard)[1]), expected);
    }

    #[test]
    fn nothing_is_said_after_the_end() {
        let test = start();
        test.linux.turn_off();
        test.linux.say(|report| report.state = "logged-in");
        assert_eq!(test.states(), ["starting", "stopped"]);
    }

    #[test]
    fn it_is_on_once_its_pipe_listens() {
        let test = start();
        let mut random = [0; 8];
        sidedesk_win::crypto::random(&mut random);
        let pipe = format!("sidedesk-test-linux-{}", u64::from_le_bytes(random));
        assert!(!client::reachable_at(&pipe, Duration::ZERO));
        test.linux.turn_on(&pipe).unwrap();
        assert!(client::reachable_at(&pipe, WAIT));
        assert_eq!(test.states(), ["starting", "logged-in"]);
    }

    #[test]
    fn what_a_taskbar_needs_is_looked_for_again_only_while_it_is_missing() {
        let test = start();
        let open = |slot, full| test.linux.open(Opening { slot, key: "x", full, ended: Arc::new(|| {}) }).unwrap();
        open(0, false);
        open(1, true);
        assert_eq!((test.looks.0.load(SeqCst), lock(&test.linux.report).full), (1, false));
        test.looks.1.store(true, SeqCst);
        open(2, true);
        open(3, true);
        assert_eq!((test.looks.0.load(SeqCst), lock(&test.written).last().map(|report| report.full)), (2, Some(true)));
    }
}
