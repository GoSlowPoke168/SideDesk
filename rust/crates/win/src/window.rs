//! Other programs' windows. Nothing here waits for a program, but `responds` for as long as it is told.

use crate::{Point, Rect, Window, hands_off};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

pub(crate) fn handle(window: Window) -> HWND {
    HWND(window.0 as _)
}

pub(crate) fn of(handle: HWND) -> Window {
    Window(handle.0 as isize)
}

/// What a window looks like from outside.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub window: Window,
    pub process: u32,
    pub class: String,
    pub title: String,
    pub owner: Window,
    /// With the invisible edges by which it is resized.
    pub rect: Rect,
    pub visible: bool,
    /// Windows counts it as visible, but doesn't draw it.
    pub cloaked: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub enabled: bool,
    pub has_caption: bool,
    pub sizable: bool,
    pub is_popup: bool,
    pub is_tool: bool,
    pub never_active: bool,
    pub on_top: bool,
    /// The mouse goes through it.
    pub transparent: bool,
}

/// The windows of the desktop that Windows counts as visible, the one in front first.
pub fn all() -> Vec<Window> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: the list below, which only this call uses meanwhile.
        unsafe {
            if IsWindowVisible(window).as_bool() {
                (*(list.0 as *mut Vec<Window>)).push(of(window));
            }
        }
        true.into()
    }
    let mut list: Vec<Window> = Vec::with_capacity(128);
    // SAFETY: the list outlives the call.
    unsafe { _ = EnumWindows(Some(add), LPARAM(&raw mut list as isize)) };
    list
}

/// Not a part of another window.
pub fn is_top_level(window: Window) -> bool {
    // SAFETY: plain calls.
    unsafe { GetAncestor(handle(window), GA_PARENT) == GetDesktopWindow() }
}

/// None when it is gone.
pub fn facts(window: Window) -> Option<Facts> {
    let hwnd = handle(window);
    let process = process(window)?;
    // SAFETY: a window that goes away meanwhile makes the calls fail or answer nothing; the buffers have the sizes said.
    unsafe {
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
        let more = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        let mut cloaked = 0u32;
        _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32);
        // For another program's window this reads what Windows keeps, without asking the program.
        let mut title = [0u16; 512];
        let length = GetWindowTextW(hwnd, &mut title).max(0) as usize;
        Some(Facts {
            window,
            process,
            class: class(window),
            title: String::from_utf16_lossy(&title[..length]),
            owner: GetWindow(hwnd, GW_OWNER).map(of).unwrap_or_default(),
            rect: Rect::from_edges(rect.left, rect.top, rect.right, rect.bottom),
            visible: style.contains(WS_VISIBLE),
            cloaked: cloaked != 0,
            minimized: style.contains(WS_MINIMIZE),
            maximized: style.contains(WS_MAXIMIZE),
            enabled: IsWindowEnabled(hwnd).as_bool(),
            has_caption: style.contains(WS_CAPTION),
            sizable: style.contains(WS_THICKFRAME),
            is_popup: style.contains(WS_POPUP),
            is_tool: more.contains(WS_EX_TOOLWINDOW),
            never_active: more.contains(WS_EX_NOACTIVATE),
            on_top: more.contains(WS_EX_TOPMOST),
            transparent: more.contains(WS_EX_TRANSPARENT),
        })
    }
}

pub fn class(window: Window) -> String {
    let mut name = [0u16; 257];
    // SAFETY: the buffer has the size said.
    let length = unsafe { GetClassNameW(handle(window), &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..length])
}

/// The process that made it; None when it is gone.
pub fn process(window: Window) -> Option<u32> {
    let mut process = 0;
    // SAFETY: a place for the answer.
    let thread = unsafe { GetWindowThreadProcessId(handle(window), Some(&mut process)) };
    (thread != 0).then_some(process)
}

pub fn exists(window: Window) -> bool {
    // SAFETY: a plain call.
    unsafe { IsWindow(Some(handle(window))) }.as_bool()
}

/// The top-level window at a point of the screen.
pub fn at(point: Point) -> Window {
    // SAFETY: plain calls.
    unsafe { of(GetAncestor(WindowFromPoint(POINT { x: point.x, y: point.y }), GA_ROOT)) }
}

/// The process of the Store app that this frame is around, once it has come.
pub fn app_in_frame(frame: Window) -> Option<u32> {
    // SAFETY: a plain call with a constant string.
    unsafe { FindWindowExW(Some(handle(frame)), None, w!("Windows.UI.Core.CoreWindow"), None) }.ok().and_then(|app| process(of(app)))
}

/// The one that gets the keys. None for a moment while that changes.
pub fn foreground() -> Window {
    // SAFETY: a plain call.
    unsafe { of(GetForegroundWindow()) }
}

/// What the thread of the window in front is busy with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    /// A classic menu is open, and this window has it.
    pub menu: Option<Window>,
    /// The user's mouse is dragging or resizing a window.
    pub moving: bool,
}

pub fn busy() -> Busy {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: the structure with its size. Thread 0 means the one in front.
    if unsafe { GetGUIThreadInfo(0, &mut info) }.is_err() {
        return Busy::default();
    }
    let has = |flag: GUITHREADINFO_FLAGS| info.flags.0 & flag.0 != 0;
    let menu = has(GUI_INMENUMODE) || has(GUI_POPUPMENUMODE) || has(GUI_SYSTEMMENUMODE);
    // A menu that belongs to no window goes with the one in front.
    let owner = if info.hwndMenuOwner.is_invalid() { foreground() } else { of(info.hwndMenuOwner) };
    Busy { menu: menu.then_some(owner), moving: has(GUI_INMOVESIZE) }
}

pub fn is_enabled(window: Window) -> bool {
    // SAFETY: a plain call.
    unsafe { IsWindowEnabled(handle(window)) }.as_bool()
}

/// Whether its program takes messages at the moment.
pub fn responds(window: Window, wait_ms: u32) -> bool {
    // SAFETY: a message without content.
    !hands_off() && unsafe { SendMessageTimeoutW(handle(window), WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, wait_ms, None) }.0 != 0
}

/// Windows says no when the caller has no right to it, or while a menu is open.
pub fn set_foreground(window: Window) -> bool {
    // SAFETY: a plain call.
    !hands_off() && unsafe { SetForegroundWindow(handle(window)) }.as_bool()
}

/// Moves and resizes it, without activating it and without waiting for its program.
pub fn place(window: Window, to: Rect) -> bool {
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
    // SAFETY: a plain call.
    !hands_off() && unsafe { SetWindowPos(handle(window), None, to.x, to.y, to.width, to.height, flags) }.is_ok()
}

/// The same for one that fills the screen, whose program isn't asked: browsers insist on the whole screen then.
pub fn cover(window: Window, with: Rect) -> bool {
    if hands_off() && process(window) != Some(std::process::id()) {
        return false;
    }
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS | SWP_NOSENDCHANGING;
    // SAFETY: a plain call.
    unsafe { SetWindowPos(handle(window), None, with.x, with.y, with.width, with.height, flags) }.is_ok()
}

/// Puts it over the others, without activating it.
pub fn raise(window: Window) -> bool {
    if hands_off() {
        return false;
    }
    // A browser in full screen would take the question for a chance to cover the whole screen again.
    let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS | SWP_NOSENDCHANGING;
    // A program in the background may not put its window over that of the active one by asking for HWND_TOP.
    // SAFETY: plain calls.
    unsafe {
        let stays = GetWindowLongPtrW(handle(window), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        SetWindowPos(handle(window), Some(HWND_TOPMOST), 0, 0, 0, 0, flags).is_ok()
            && (stays || SetWindowPos(handle(window), Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags).is_ok())
    }
}

/// From minimized or maximized back to its usual size, without activating it.
pub fn restore(window: Window) -> bool {
    // SAFETY: a plain call that doesn't wait.
    !hands_off() && unsafe { ShowWindowAsync(handle(window), SW_SHOWNOACTIVATE) }.as_bool()
}

/// Where the workspace begins, from which Windows counts the usual places of windows. A tool window's count from the screen's corner.
fn workspace(window: Window) -> Point {
    let mut area = RECT::default();
    // SAFETY: a place for the answer.
    unsafe {
        let is_tool = GetWindowLongPtrW(handle(window), GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
        if is_tool || SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_err() {
            return Point::default();
        }
    }
    Point { x: area.left, y: area.top }
}

/// Where it is when it is neither minimized nor maximized.
pub fn usual_rect(window: Window) -> Option<Rect> {
    let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    // SAFETY: the structure with its size.
    unsafe { GetWindowPlacement(handle(window), &mut placement) }.ok()?;
    let (rect, from) = (placement.rcNormalPosition, workspace(window));
    Some(Rect::from_edges(rect.left + from.x, rect.top + from.y, rect.right + from.x, rect.bottom + from.y))
}

/// Neither minimized nor maximized any more, and there, in one step. Doesn't activate it and doesn't wait for its program.
pub fn show_at(window: Window, to: Rect) -> bool {
    let from = workspace(window);
    let placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        flags: WPF_ASYNCWINDOWPLACEMENT,
        showCmd: SW_SHOWNOACTIVATE.0 as u32,
        rcNormalPosition: RECT { left: to.x - from.x, top: to.y - from.y, right: to.right() - from.x, bottom: to.bottom() - from.y },
        ..Default::default()
    };
    // SAFETY: the structure with its size.
    !hands_off() && unsafe { SetWindowPlacement(handle(window), &placement) }.is_ok()
}

/// Its program doesn't know how the screen is scaled, so Windows enlarges its picture, and its pixels are not those of the screen.
pub fn is_stretched(window: Window) -> bool {
    // SAFETY: a plain call.
    unsafe { GetDpiForWindow(handle(window)) != crate::screen::dpi() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Where the program draws and takes the mouse itself.
    Inside,
    Title,
    /// Edges, buttons of the title bar, scroll bars, or a window that lets the mouse through.
    Other,
}

/// Asks the window what the mouse would meet there. None when there is no answer in time.
pub fn part_at(window: Window, at: Point, wait_ms: u32) -> Option<Part> {
    if hands_off() || is_stretched(window) {
        return None;
    }
    let mut answer = 0usize;
    // SAFETY: a message that only asks, with a place for the answer.
    let answered = unsafe {
        let place = LPARAM(pack(at));
        SendMessageTimeoutW(handle(window), WM_NCHITTEST, WPARAM(0), place, SMTO_ABORTIFHUNG, wait_ms, Some(&mut answer))
    };
    (answered.0 != 0).then_some(match answer as u32 {
        HTCLIENT => Part::Inside,
        HTCAPTION => Part::Title,
        _ => Part::Other,
    })
}

/// A point as messages carry it: two signed halves.
pub(crate) fn pack(at: Point) -> isize {
    ((at.y as u16 as u32) << 16 | at.x as u16 as u32) as i32 as isize
}

/// As its close button does. The program may ask the user something first.
pub fn close(window: Window) -> bool {
    // SAFETY: a message without content.
    !hands_off() && unsafe { PostMessageW(Some(handle(window)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) }.is_ok()
}

/// Ends its menu or drag.
pub fn cancel_mode(window: Window) -> bool {
    // SAFETY: a message without content.
    !hands_off() && unsafe { PostMessageW(Some(handle(window)), WM_CANCELMODE, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// For this session only and until it ends: programs may not take the foreground for as long as input goes to another one.
pub fn guard_foreground() -> bool {
    const FOR_EVER: usize = 0x7fff_ffff;
    // SAFETY: for this question the number itself is the pointer. Nothing is written to the user's settings.
    !hands_off()
        && unsafe {
            SystemParametersInfoW(
                SPI_SETFOREGROUNDLOCKTIMEOUT,
                0,
                Some(std::ptr::without_provenance_mut(FOR_EVER)),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::LRESULT;

    #[test]
    fn windows_can_be_looked_at() {
        let windows = all();
        assert!(!windows.is_empty());
        let facts: Vec<Facts> = windows.into_iter().filter_map(facts).collect();
        assert!(facts.iter().any(|f| f.visible && f.process != 0 && !f.class.is_empty()));
    }

    #[test]
    fn points_are_packed_as_two_signed_halves() {
        assert_eq!(pack(Point { x: 5, y: 6 }), 0x0006_0005);
        assert_eq!(pack(Point { x: -2, y: 40_000 }) as u32, 0x9c40_fffe);
        assert_eq!(pack(Point { x: 1, y: -1 }) as u32, 0xffff_0001);
    }

    #[test]
    fn nothing_is_known_of_no_window() {
        assert!(!exists(Window::NONE) && facts(Window::NONE).is_none() && process(Window::NONE).is_none());
    }

    /// Insists on its size, and tells which one it has got.
    unsafe extern "system" fn insist(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: Windows' own arguments; with this message comes a WINDOWPOS.
        unsafe {
            match message {
                WM_WINDOWPOSCHANGING => {
                    let to = &mut *(l.0 as *mut WINDOWPOS);
                    (to.x, to.y, to.cx, to.cy) = (0, 0, 60, 50);
                    to.flags &= !(SWP_NOMOVE | SWP_NOSIZE);
                }
                WM_SIZE => _ = SetWindowLongPtrW(window, GWLP_USERDATA, l.0),
                _ => return DefWindowProcW(window, message, w, l),
            }
        }
        LRESULT(0)
    }

    #[test]
    fn a_program_that_insists_on_the_screen_is_not_asked() {
        // SAFETY: a window of this thread that nobody sees and that takes neither focus nor mouse; the strings are constants.
        unsafe {
            let class = WNDCLASSW { lpfnWndProc: Some(insist), lpszClassName: w!("SideDesk.InsistTest"), ..Default::default() };
            RegisterClassW(&class);
            let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let made = CreateWindowExW(style, class.lpszClassName, None, WS_POPUP, 0, 0, 60, 50, None, None, None, None).unwrap();
            let size = || facts(of(made)).unwrap().rect;
            _ = SetWindowPos(made, None, 10, 10, 30, 20, SWP_NOACTIVATE | SWP_NOZORDER);
            assert_eq!(size(), Rect::new(0, 0, 60, 50));
            assert!(cover(of(made), Rect::new(10, 10, 30, 20)));
            assert_eq!(size(), Rect::new(10, 10, 30, 20));
            assert_eq!(GetWindowLongPtrW(made, GWLP_USERDATA), 20 << 16 | 30, "its page is laid out for that");
            let stay = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            _ = SetWindowPos(made, Some(HWND_BOTTOM), 0, 0, 0, 0, stay | SWP_NOSENDCHANGING);
            assert_eq!(size(), Rect::new(10, 10, 30, 20), "as raise does it");
            _ = SetWindowPos(made, Some(HWND_BOTTOM), 0, 0, 0, 0, stay);
            assert_eq!(size(), Rect::new(0, 0, 60, 50), "or it insists again");
            _ = DestroyWindow(made);
        }
    }

    #[test]
    fn hands_off_refuses() {
        crate::leave_session_alone();
        let none = Window::NONE;
        assert!(!set_foreground(none) && !raise(none) && !close(none) && !cancel_mode(none) && !restore(none));
        assert!(!show_at(none, Rect::default()) && part_at(none, Point::default(), 1).is_none());
        assert!(!cover(none, Rect::default()) && !place(none, Rect::default()) && !responds(none, 1) && !guard_foreground());
    }
}
