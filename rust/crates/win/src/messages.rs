//! The mouse and keyboard as messages to one window, for acting while the real ones are in use elsewhere.

use crate::input::is_extended;
use crate::window::{class, handle, of, pack};
use crate::{Point, Window, hands_off};
use windows::Win32::Foundation::{ERROR_NOT_ENOUGH_QUOTA, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW};
use windows::Win32::UI::WindowsAndMessaging::*;

const LEFT_DOWN: usize = 0x0001;
pub const WITH_SHIFT: usize = 0x0004;
pub const WITH_CTRL: usize = 0x0008;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
    pub window: Window,
    pub code: u32,
    pub wparam: usize,
    pub lparam: isize,
}

/// Points count from the corner of the window's client area. `with`: Ctrl or Shift.
pub fn moved(window: Window, at: Point, with: usize) -> Message {
    Message { window, code: WM_MOUSEMOVE, wparam: with, lparam: pack(at) }
}

/// The left button down and up again. `is_second`: of a double click.
pub fn click(window: Window, at: Point, with: usize, is_second: bool) -> [Message; 2] {
    let down = if is_second { WM_LBUTTONDBLCLK } else { WM_LBUTTONDOWN };
    [
        Message { window, code: down, wparam: with | LEFT_DOWN, lparam: pack(at) },
        Message { window, code: WM_LBUTTONUP, wparam: with, lparam: pack(at) },
    ]
}

/// One notch. This one counts from the corner of the screen.
pub fn notch(window: Window, on_screen: Point, sideways: bool, positive: bool) -> Message {
    let delta = if positive { WHEEL_DELTA as i16 } else { -(WHEEL_DELTA as i16) };
    let code = if sideways { WM_MOUSEHWHEEL } else { WM_MOUSEWHEEL };
    Message { window, code, wparam: (delta as u16 as usize) << 16, lparam: pack(on_screen) }
}

/// A key down and up again. The program makes the character from it by itself.
pub fn tap(window: Window, code: u16) -> [Message; 2] {
    // SAFETY: a plain call.
    let scan = unsafe { MapVirtualKeyW(code.into(), MAPVK_VK_TO_VSC) } & 0xff;
    let once = 1 | scan << 16 | u32::from(is_extended(code)) << 24;
    // Was down before, and goes up.
    let up = once | 1 << 30 | 1 << 31;
    [(WM_KEYDOWN, once), (WM_KEYUP, up)].map(|(message, bits)| Message { window, code: message, wparam: code.into(), lparam: bits as i32 as isize })
}

/// Half of a character, or a whole one, as UTF-16 counts.
pub fn character(window: Window, unit: u16) -> Message {
    Message { window, code: WM_CHAR, wparam: unit.into(), lparam: 1 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Posted {
    Yes,
    /// Too many are waiting for the program already.
    Full,
    /// Windows doesn't allow it, or the window is gone.
    No,
}

pub fn post(message: Message) -> Posted {
    if hands_off() {
        return Posted::No;
    }
    let Message { window, code, wparam, lparam } = message;
    // SAFETY: only numbers go with these messages.
    unsafe {
        match PostMessageW(Some(handle(window)), code, WPARAM(wparam), LPARAM(lparam)) {
            Ok(()) => Posted::Yes,
            Err(error) if error.code() == ERROR_NOT_ENOUGH_QUOTA.to_hresult() => Posted::Full,
            Err(_) => Posted::No,
        }
    }
}

/// The part of a window that the mouse would meet at this point of the screen.
pub fn part_under(at: Point) -> Window {
    // SAFETY: a plain call.
    unsafe { of(WindowFromPoint(POINT { x: at.x, y: at.y })) }
}

/// From the corner of its client area.
pub fn to_client(window: Window, on_screen: Point) -> Option<Point> {
    let mut at = POINT { x: on_screen.x, y: on_screen.y };
    // SAFETY: a point to change.
    unsafe { ScreenToClient(handle(window), &mut at) }.as_bool().then_some(Point { x: at.x, y: at.y })
}

/// What the thread of a window is doing, though it isn't in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attention {
    /// The part of this window that would get the keys, and its class.
    pub focus: Option<(Window, String)>,
    /// A menu, a drag or the like is going on.
    pub is_busy: bool,
}

pub fn attention(window: Window) -> Option<Attention> {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: a window that is gone gives thread 0, which would mean the one in front; the structure has its size.
    let focus = unsafe {
        let thread = GetWindowThreadProcessId(handle(window), None);
        if thread == 0 || GetGUIThreadInfo(thread, &mut info).is_err() {
            return None;
        }
        (of(GetAncestor(info.hwndFocus, GA_ROOT)) == window).then(|| of(info.hwndFocus))
    };
    let modes = GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0 | GUI_SYSTEMMENUMODE.0 | GUI_INMOVESIZE.0;
    let is_busy = info.flags.0 & modes != 0 || !info.hwndCapture.is_invalid();
    Some(Attention { focus: focus.map(|focus| (focus, class(focus))), is_busy })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Window = Window(7);

    #[test]
    fn a_click_is_down_and_up_at_one_place() {
        let at = Point { x: 3, y: -1 };
        let [down, up] = click(WINDOW, at, WITH_CTRL, false);
        assert_eq!((down.code, down.wparam, down.lparam as u32), (0x0201, 9, 0xffff_0003));
        assert_eq!((up.code, up.wparam, up.lparam), (0x0202, 8, down.lparam));
        assert_eq!(click(WINDOW, at, 0, true)[0].code, 0x0203);
        assert_eq!((moved(WINDOW, at, 0).code, moved(WINDOW, at, WITH_SHIFT).wparam), (0x0200, 4));
    }

    #[test]
    fn the_wheel_turns_both_ways() {
        let at = Point { x: 2000, y: 300 };
        let up = notch(WINDOW, at, false, true);
        assert_eq!((up.code, up.wparam, up.lparam), (0x020A, 0x0078_0000, 0x012C_07D0));
        assert_eq!(notch(WINDOW, at, false, false).wparam, 0xFF88_0000);
        assert_eq!(notch(WINDOW, at, true, true).code, 0x020E);
    }

    #[test]
    fn keys_say_which_of_two_they_are() {
        // Enter, and the arrow that differs from the number pad's only by a mark.
        let [down, up] = tap(WINDOW, 0x0D);
        assert_eq!((down.code, down.wparam, down.lparam as u32), (0x0100, 0x0D, 0x001C_0001));
        assert_eq!((up.code, up.lparam as u32), (0x0101, 0xC01C_0001));
        assert_eq!(tap(WINDOW, 0x25)[0].lparam as u32, 0x014B_0001);
        assert_eq!((character(WINDOW, 0x20AC).code, character(WINDOW, 0x20AC).wparam), (0x0102, 0x20AC));
    }

    #[test]
    fn hands_off_refuses_and_nothing_is_known_of_no_window() {
        crate::leave_session_alone();
        let none = Window::default();
        assert_eq!(post(character(none, 65)), Posted::No);
        assert!(attention(none).is_none() && to_client(none, Point::default()).is_none());
    }
}
