//! What a desk's screen can do, whichever system it is on. Everything above it is the same for Windows and Linux.

use crate::fault::Result;
use serde_json::{Value, json};
use sidedesk_shared::Json;
use sidedesk_win::picture::Picture;
use sidedesk_win::{Point, Rect};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use sidedesk_win::input::Button;

/// Points count from the desk's corner: for an agent in its own pixels, for the user in those of the session's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// `second`: the first click of this double click has been done already.
    Click {
        at: Point,
        button: Button,
        count: u32,
        modifiers: String,
        second: bool,
    },
    Hover {
        at: Point,
    },
    Drag {
        path: Vec<Point>,
        button: Button,
        modifiers: String,
    },
    /// `positive` is up or right.
    Wheel {
        at: Point,
        sideways: bool,
        positive: bool,
        notches: u32,
        modifiers: String,
    },
    Keys(String),
    Text(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    Agent,
    /// Works through the app, and goes before waiting agents.
    User,
}

/// How an action is to be done, and until when.
pub struct Order<'a> {
    pub actor: Actor,
    /// Only with real input.
    pub real: bool,
    /// Called before each step: an error means that nothing more may be done. What has been pressed is let go of all the same.
    pub check: &'a dyn Fn() -> Result<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Real,
    InPlace,
    Ignored,
}

impl Route {
    pub fn name(self) -> &'static str {
        match self {
            Route::Real => "real",
            Route::InPlace => "in-place",
            Route::Ignored => "ignored",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub route: Route,
    /// Whether anything visible happened, where that is known.
    pub changed: Option<bool>,
    pub notice: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub command: String,
    pub arguments: String,
    pub folder: Option<PathBuf>,
}

/// Pid and the other fields of the answer to `launch`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launched {
    pub pid: u32,
    /// It ended without a window.
    pub note: Option<String>,
    pub shown: Option<bool>,
    pub console: Option<bool>,
    pub route: Option<Route>,
}

/// An agent waits this long for a program that shows nothing. A large one needs three or four seconds when it starts cold; one that
/// needs more has only cost a second look, since its window still lands on the desk.
pub const SHOWS_NOTHING_MS: i64 = 5000;
/// A copy that is running and gets the work opens a window within a second, on a slow PC within two.
pub const HANDED_OVER_MS: i64 = 2000;

/// The note about a program that ended without a window.
pub fn no_window(program: &str) -> String {
    format!("{program} has ended without showing a window. That is normal for a command; a program with a window may need other arguments.")
}

pub struct Shot {
    pub picture: Picture,
    /// Where the desk's pointer is, or where it left it.
    pub cursor: Point,
    pub route: Option<Route>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRow {
    pub title: String,
    pub process: String,
    /// In the agents' pixels, from the desk's corner.
    pub rect: Rect,
    pub minimized: bool,
    pub handle: i64,
    pub program: Option<String>,
}

impl WindowRow {
    pub fn json(&self, with_program: bool) -> Value {
        let edges = [self.rect.x, self.rect.y, self.rect.right(), self.rect.bottom()];
        let mut row = json!({ "title": self.title, "process": self.process, "rect": edges, "minimized": self.minimized, "hwnd": self.handle });
        if with_program {
            row["program"] = json!(self.program);
        }
        row
    }
}

/// What the app's list shows of a desk. In the pixels of the session's screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Glance {
    pub tile: Rect,
    pub cursor: Option<Point>,
    pub window: Option<String>,
    pub has_keyboard: bool,
    /// What the pointer looks like, by the names that the app knows.
    pub shape: Option<&'static str>,
}

/// A button that the user holds down. Dropping it lets go of the button, and is how a drag ends that nobody finishes.
pub trait Drag: Send {
    fn move_to(&mut self, at: Point) -> Result<()>;
    /// Keys, text or the wheel while the button is down.
    fn act(&mut self, input: &Input, order: &Order) -> Result<Done>;
    /// Lets go there.
    fn release(self: Box<Self>, at: Point) -> Result<()>;
}

/// One desk's own part of the system. Its functions are called by several threads at once; only `act` and `press` wait for a turn.
pub trait Screen: Send + Sync {
    fn act(&self, input: &Input, order: &Order) -> Result<Done>;
    /// The user presses a button and holds it. The desk keeps its turn until the drag is dropped.
    fn press(&self, at: Point, button: Button, modifiers: &str, order: &Order) -> Result<Box<dyn Drag>>;
    /// The user's pointer without a button. Never waits: ignored when it was left out, because somebody else needs the pointer.
    fn hover(&self, at: Point) -> Result<Route>;
    /// Puts one of the desk's windows in front, to get the next keys.
    fn bring_forward(&self, window: i64) -> Result<Route>;
    fn clipboard(&self) -> Result<String>;
    fn set_clipboard(&self, text: &str) -> Result<()>;
    /// What is in the clipboard, for finding faults. None where that can't be asked.
    fn clipboard_formats(&self) -> Option<Result<String>> {
        None
    }
    /// How often a program of the desk has put something into its clipboard, not counting what SideDesk puts there. Cheap, and never waits.
    fn copies(&self) -> u64 {
        0
    }
    /// Once the program has been started, `Fault::Held` from the check no longer stops the waiting for its window.
    fn launch(&self, program: &Program, order: &Order) -> Result<Launched>;
    fn shot(&self) -> Result<Shot>;
    fn frame(&self, width: i32, quality: u32) -> Result<Vec<u8>>;
    /// Until the picture is still, or `most` is over.
    fn settle(&self, most: Duration) -> Result<()>;
    /// Those with a title, the one in front first.
    fn windows(&self) -> Result<Vec<WindowRow>>;
    /// Cheap, and never waits.
    fn glance(&self) -> Glance;
    /// Ends all that runs there, and returns when that is done. `kindly` lets programs save their settings first.
    fn close(&self, kindly: bool);
}

/// What a new desk is to be.
pub struct Opening<'a> {
    pub slot: i32,
    pub key: &'a str,
    /// With a taskbar and a menu, where the system has them for a desk. Windows has none.
    pub full: bool,
    /// To be called when the desk ends by itself; then it is closed. Harmless at any time, and more than once.
    pub ended: Arc<dyn Fn() + Send + Sync>,
}

/// The system that has the desks.
pub trait Platform: Send + Sync + 'static {
    /// How many desks there can be.
    fn room(&self) -> i32;
    /// Whether `launch` takes a line for a shell, and `windows` tells agents the program too.
    fn is_linux(&self) -> bool {
        false
    }
    fn open(&self, opening: Opening) -> Result<Arc<dyn Screen>>;
    /// The fields of the answer to `ping`, but the list of desks.
    fn ping(&self) -> Json;
    /// An operation that only this system has. None when it doesn't know it either. `waits_on` says whether the asker still waits.
    fn special(&self, op: &str, request: &Json, asker: &Asker) -> Option<Result<Json>>;
}

/// What a special operation may know of the engine.
pub struct Asker<'a> {
    pub is_there: &'a dyn Fn() -> bool,
    /// The key of the desk in a place.
    pub key_of: &'a dyn Fn(i32) -> Option<String>,
    /// Closes all desks.
    pub close_all: &'a dyn Fn(),
}
