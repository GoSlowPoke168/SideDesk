//! Whether a program has read its input. Windows asks a thread to paint only when it has no other message left, so a pixel that
//! had to be painted anew tells of all input before it, unless the program paints of its own accord.

use crate::window::{handle, of, process};
use crate::{Point, Window, hands_off};
use windows::Win32::Foundation::{HANDLE, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetUpdateRect, RDW_INVALIDATE, RedrawWindow, ScreenToClient};
use windows::Win32::System::Threading::{OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Owned, Result};

/// The window or part of one that gets the keys.
pub fn with_keys() -> Window {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: the structure with its size. Thread 0 means the one in front.
    unsafe {
        match GetGUIThreadInfo(0, &mut info) {
            Ok(()) if !info.hwndFocus.is_invalid() => of(info.hwndFocus),
            _ => of(GetForegroundWindow()),
        }
    }
}

/// The window or part of one that gets the mouse there.
pub fn with_mouse(at: Point) -> Window {
    // SAFETY: a plain call.
    unsafe { of(WindowFromPoint(POINT { x: at.x, y: at.y })) }
}

fn thread(window: Window) -> u32 {
    // SAFETY: a plain call.
    unsafe { GetWindowThreadProcessId(handle(window), None) }
}

/// The window that this is a part of, when another thread has that one: both have to do with the input then.
pub fn whole_of_other_thread(window: Window) -> Option<Window> {
    // SAFETY: a plain call.
    let whole = unsafe { of(GetAncestor(handle(window), GA_ROOT)) };
    (!whole.is_none() && thread(whole) != thread(window)).then_some(whole)
}

/// The threads of some windows, whose work can be measured.
pub struct Threads(Vec<Owned<HANDLE>>);

impl Threads {
    /// None when it is only one, or Windows doesn't let us see them.
    pub fn of(windows: &[Window]) -> Option<Threads> {
        let mut threads: Vec<u32> = windows.iter().map(|window| thread(*window)).filter(|thread| *thread != 0).collect();
        threads.sort_unstable();
        threads.dedup();
        // SAFETY: the handles are ours, and closed with the list.
        let open = |thread: &u32| unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, *thread).map(|handle| Owned::new(handle)) };
        let threads: Vec<_> = (threads.len() > 1).then(|| threads.iter().map(open).collect::<Result<_>>())?.ok()?;
        Some(Threads(threads))
    }

    /// The processor's cycles that they have used so far. A thread that waits for messages uses none.
    pub fn cycles(&self) -> u64 {
        let of_one = |thread: &Owned<HANDLE>| {
            let mut cycles = 0;
            // SAFETY: a handle that is open, and a place for the answer.
            _ = unsafe { QueryThreadCycleTime(**thread, &mut cycles) };
            cycles
        };
        self.0.iter().map(of_one).fold(0, u64::wrapping_add)
    }
}

/// The part on top that covers this point of the screen and belongs to the same thread.
fn part_over(window: HWND, at: POINT) -> Option<HWND> {
    // SAFETY: plain calls with a place for the answer; a window that goes away meanwhile ends the search.
    unsafe {
        let mut next = GetWindow(window, GW_CHILD).ok();
        // Windows can bring the list into another order meanwhile, so it has to have an end.
        for _ in 0..500 {
            let part = next?;
            let mut rect = RECT::default();
            let is_seen = IsWindowVisible(part).as_bool() && GetWindowLongPtrW(part, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 == 0;
            if is_seen && GetWindowRect(part, &mut rect).is_ok() && (rect.left..rect.right).contains(&at.x) && (rect.top..rect.bottom).contains(&at.y)
            {
                return (thread(of(part)) == thread(of(window))).then_some(part);
            }
            next = GetWindow(part, GW_HWNDNEXT).ok();
        }
    }
    None
}

/// Has one pixel of the window's thread painted anew. Where that is, for `is_painted`; None when Windows doesn't note it, as for a
/// window that is hidden or painted in another way. Waits for nobody.
pub fn ask_to_paint(window: Window) -> Option<Window> {
    let owner = process(window)?;
    if hands_off() && owner != std::process::id() {
        return None;
    }
    // SAFETY: plain calls with places for the answers; a window that goes away meanwhile makes them fail.
    unsafe {
        let top = GetAncestor(handle(window), GA_ROOT);
        let mut part = if thread(of(top)) == thread(window) { top } else { handle(window) };
        let mut inside = RECT::default();
        GetClientRect(part, &mut inside).ok()?;
        let mut at = POINT { x: inside.right / 2, y: inside.bottom / 2 };
        _ = ClientToScreen(part, &mut at);
        // Windows notes nothing for what lies behind a part.
        while let Some(next) = part_over(part, at) {
            part = next;
        }
        _ = ScreenToClient(part, &mut at);
        let pixel = RECT { left: at.x, top: at.y, right: at.x + 1, bottom: at.y + 1 };
        let is_noted = RedrawWindow(Some(part), Some(&pixel), None, RDW_INVALIDATE).as_bool() && !is_painted(of(part));
        is_noted.then(|| of(part))
    }
}

/// Also when the window is gone.
pub fn is_painted(part: Window) -> bool {
    // SAFETY: a plain call that asks nothing of the program.
    !unsafe { GetUpdateRect(handle(part), None, false) }.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{sleep, ticks};
    use std::sync::mpsc::{Receiver, channel};
    use windows::Win32::Foundation::{COLORREF, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::core::w;

    const BUSY: u32 = WM_APP;
    const END: u32 = WM_APP + 1;

    /// Works for as many ms as the message says.
    unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match message {
            BUSY => sleep(w.0 as u32),
            // SAFETY: plain calls for our own window.
            END => unsafe { _ = DestroyWindow(window) },
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            // SAFETY: Windows' own arguments, passed on.
            _ => return unsafe { DefWindowProcW(window, message, w, l) },
        }
        LRESULT(0)
    }

    /// A window that nobody sees and that takes neither focus nor mouse, with a child that fills it. Runs until it is ended.
    fn show(tell: impl FnOnce(Window)) {
        // SAFETY: the class and the windows are this thread's; the strings are constants.
        unsafe {
            let module = GetModuleHandleW(None).unwrap().into();
            let class =
                WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module, lpszClassName: w!("SideDesk.ReadingTest"), ..Default::default() };
            RegisterClassW(&class);
            let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let make = |style, kind, parent| CreateWindowExW(style, class.lpszClassName, None, kind, 0, 0, 20, 20, parent, None, Some(module), None);
            let window = make(style, WS_POPUP | WS_CLIPCHILDREN, None).unwrap();
            SetLayeredWindowAttributes(window, COLORREF(0), 0, LWA_ALPHA).unwrap();
            make(WINDOW_EX_STYLE(0), WS_CHILD | WS_VISIBLE, Some(window)).unwrap();
            _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            tell(of(window));
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        }
    }

    fn post(window: Window, message: u32, ms: usize) {
        // SAFETY: our own window.
        unsafe { PostMessageW(Some(handle(window)), message, WPARAM(ms), LPARAM(0)) }.unwrap();
    }

    fn started() -> (Window, Receiver<()>) {
        let ((tell, told), (end, ended)) = (channel(), channel());
        std::thread::spawn(move || {
            show(|window| tell.send(window).unwrap());
            _ = end.send(());
        });
        let window = told.recv().unwrap();
        while !is_painted(window) || ask_to_paint(window).is_none_or(|part| !settles(part, 100)) {
            sleep(1);
        }
        (window, ended)
    }

    fn settles(part: Window, ms: i64) -> bool {
        let start = ticks();
        while !is_painted(part) && ticks() - start < ms {
            sleep(1);
        }
        is_painted(part)
    }

    #[test]
    fn a_thread_that_waits_for_messages_does_nothing() {
        let ((first, _one), (second, _two)) = (started(), started());
        assert!(Threads::of(&[first]).is_none() && Threads::of(&[first, first]).is_none());
        let threads = Threads::of(&[first, second]).unwrap();
        let start = ticks();
        let mut before = threads.cycles();
        // Whatever it still had to do at its start.
        while ticks() - start < 5000 {
            sleep(50);
            let now = threads.cycles();
            if now == before {
                break;
            }
            before = now;
        }
        assert!(ticks() - start < 5000);
        post(second, BUSY, 1);
        sleep(50);
        assert!(threads.cycles() > before);
        [first, second].into_iter().for_each(|window| post(window, END, 0));
    }

    #[test]
    fn windows_of_others_are_left_alone() {
        crate::leave_session_alone();
        let others = crate::window::all().into_iter().filter(|window| process(*window).is_some_and(|owner| owner != std::process::id()));
        assert!(others.take(20).all(|window| ask_to_paint(window).is_none()));
    }

    #[test]
    fn a_pixel_is_painted_after_all_that_waits() {
        let (window, ended) = started();
        for _ in 0..10 {
            post(window, BUSY, 20);
        }
        let start = ticks();
        let part = ask_to_paint(window).unwrap();
        assert_ne!(part, window, "the child covers it");
        assert!(settles(part, 5000));
        assert!(ticks() - start >= 180, "{}", ticks() - start);
        post(window, END, 0);
        ended.recv().unwrap();
        assert!(ask_to_paint(window).is_none() && is_painted(part));
    }
}
