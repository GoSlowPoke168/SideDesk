//! What happens to windows, as Windows tells it.

use crate::Window;
use std::cell::RefCell;
use std::collections::VecDeque;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Shown(Window),
    Hidden(Window),
    Gone(Window),
    Foreground(Window),
    MenuOpened(Window),
    MenuClosed(Window),
    /// The mouse started or ended moving or resizing it.
    MoveStarted(Window),
    MoveEnded(Window),
    Minimized(Window),
    /// It has another place or size. Comes often, and also for parts of windows.
    Moved(Window),
}

type Tell = Box<dyn FnMut(Event)>;

thread_local! {
    static TELL: RefCell<Option<Tell>> = const { RefCell::new(None) };
    static HEARD: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
}

const HOOKS: [(u32, u32); 7] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MENUSTART, EVENT_SYSTEM_MENUPOPUPEND),
    (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART),
    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

/// Tells of the windows of all other programs, on this thread, in the order in which things happened. Returns only when Windows
/// refuses; `ready` is called once nothing is missed any more.
pub fn watch(ready: impl FnOnce(), tell: impl FnMut(Event) + 'static) {
    TELL.set(Some(Box::new(tell)));
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    // SAFETY: the callback is a function of this program; without a module Windows calls it from this thread's message loop.
    let hooks = HOOKS.map(|(first, last)| unsafe { SetWinEventHook(first, last, None, Some(heard), 0, 0, flags) });
    if hooks.iter().all(|hook| !hook.is_invalid()) {
        ready();
        let mut message = MSG::default();
        // SAFETY: this thread's message loop.
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                DispatchMessageW(&message);
            }
        }
    }
    for hook in hooks {
        // SAFETY: set above by this thread, and refused when it wasn't.
        unsafe { _ = UnhookWinEvent(hook) };
    }
    TELL.set(None);
}

unsafe extern "system" fn heard(_: HWINEVENTHOOK, event: u32, window: HWND, object: i32, child: i32, _: u32, _: u32) {
    let Some(event) = understand(event, Window(window.0 as isize), object, child) else { return };
    HEARD.with_borrow_mut(|heard| heard.push_back(event));
    // Windows can call this again while `tell` asks it something. The outer call then goes on with that event.
    TELL.with(|tell| {
        if let Ok(mut tell) = tell.try_borrow_mut()
            && let Some(tell) = &mut *tell
        {
            while let Some(event) = HEARD.with_borrow_mut(VecDeque::pop_front) {
                tell(event);
            }
        }
    });
}

/// Of the parts of windows only the windows themselves count.
fn understand(event: u32, window: Window, object: i32, child: i32) -> Option<Event> {
    if window.is_none() {
        return None;
    }
    let system = match event {
        EVENT_SYSTEM_FOREGROUND => Event::Foreground(window),
        EVENT_SYSTEM_MENUSTART | EVENT_SYSTEM_MENUPOPUPSTART => Event::MenuOpened(window),
        EVENT_SYSTEM_MENUEND | EVENT_SYSTEM_MENUPOPUPEND => Event::MenuClosed(window),
        EVENT_SYSTEM_MOVESIZESTART => Event::MoveStarted(window),
        EVENT_SYSTEM_MOVESIZEEND => Event::MoveEnded(window),
        EVENT_SYSTEM_MINIMIZESTART => Event::Minimized(window),
        _ if object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 => return None,
        EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED => Event::Shown(window),
        EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED => Event::Hidden(window),
        EVENT_OBJECT_DESTROY => Event::Gone(window),
        EVENT_OBJECT_LOCATIONCHANGE => Event::Moved(window),
        _ => return None,
    };
    Some(system)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_windows_count() {
        let window = Window(5);
        assert_eq!(understand(EVENT_OBJECT_SHOW, window, 0, 0), Some(Event::Shown(window)));
        assert_eq!(understand(EVENT_OBJECT_SHOW, window, OBJID_CARET.0, 0), None);
        assert_eq!(understand(EVENT_OBJECT_DESTROY, window, 0, 3), None);
        assert_eq!(understand(EVENT_OBJECT_LOCATIONCHANGE, window, 0, 0), Some(Event::Moved(window)));
        assert_eq!(understand(EVENT_OBJECT_LOCATIONCHANGE, window, OBJID_CURSOR.0, 0), None);
        assert_eq!(understand(EVENT_OBJECT_DESTROY, Window::NONE, 0, 0), None);
        assert_eq!(understand(EVENT_SYSTEM_MENUPOPUPSTART, window, -4, 0), Some(Event::MenuOpened(window)));
        assert_eq!(understand(EVENT_OBJECT_CREATE, window, 0, 0), None);
    }
}
