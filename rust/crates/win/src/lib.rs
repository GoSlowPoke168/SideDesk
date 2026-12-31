//! Everything SideDesk asks of Windows, and the only crate with unsafe code. The other crates see plain types.

mod geometry;
pub use geometry::{Point, Rect, Size};

/// A window's handle. Windows reuses them, so one that is kept can come to mean another window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Window(pub isize);

impl Window {
    pub const NONE: Window = Window(0);

    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

static HANDS_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For a program that runs in the user's own session: from now on nothing here touches the windows of others, the pointer, the
/// keyboard or the clipboard, or logs off, whoever asks for it. It can't be undone.
pub fn leave_session_alone() {
    HANDS_OFF.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn hands_off() -> bool {
    HANDS_OFF.load(std::sync::atomic::Ordering::SeqCst)
}

pub mod backdrop;
pub mod clipboard;
pub mod clock;
pub mod crash;
pub mod crypto;
pub mod detached;
pub mod events;
pub mod hello;
pub mod host_window;
pub mod input;
pub mod job;
pub mod messages;
pub mod mutex;
pub mod password_box;
pub mod picture;
pub mod pipe;
pub mod process;
pub mod rdp;
pub mod reading;
pub mod registry;
pub mod screen;
pub mod shell;
pub mod text_box;
pub mod window;
pub mod wts;
