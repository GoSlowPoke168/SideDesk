//! Real mouse and keyboard input, which goes to whatever is in front in this session.

use crate::{Point, Rect, hands_off};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    pub const ALL: [Button; 3] = [Button::Left, Button::Right, Button::Middle];

    fn key(self) -> u16 {
        match self {
            Button::Left => VK_LBUTTON.0,
            Button::Right => VK_RBUTTON.0,
            Button::Middle => VK_MBUTTON.0,
        }
    }
}

/// None when the session has no pointer at the moment.
pub fn pointer() -> Option<Point> {
    let mut at = POINT::default();
    // SAFETY: a place for the answer.
    unsafe { GetCursorPos(&mut at) }.ok().map(|()| Point { x: at.x, y: at.y })
}

/// What the pointer looks like, as one of Windows' own; a program's own pointer counts as an arrow.
pub fn shape() -> &'static str {
    const SHAPES: [(PCWSTR, &str); 14] = [
        (IDC_ARROW, "Arrow"),
        (IDC_IBEAM, "Text"),
        (IDC_WAIT, "Wait"),
        (IDC_CROSS, "Cross"),
        (IDC_UPARROW, "Up"),
        (IDC_SIZENWSE, "SizeNWSE"),
        (IDC_SIZENESW, "SizeNESW"),
        (IDC_SIZEWE, "SizeWE"),
        (IDC_SIZENS, "SizeNS"),
        (IDC_SIZEALL, "Move"),
        (IDC_NO, "No"),
        (IDC_HAND, "Hand"),
        (IDC_APPSTARTING, "Busy"),
        (IDC_HELP, "Help"),
    ];
    let mut now = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    // SAFETY: the structure with its size. Windows' own pointers are shared, so loading one gives the same handle each time.
    unsafe {
        if GetCursorInfo(&mut now).is_err() || now.hCursor.is_invalid() {
            return "Arrow";
        }
        SHAPES.iter().find(|(name, _)| LoadCursorW(None, *name).is_ok_and(|shape| shape == now.hCursor)).map_or("Arrow", |(_, shape)| shape)
    }
}

/// False when Windows didn't take it, as while it shows its secure desktop.
#[must_use]
pub fn move_to(at: Point) -> bool {
    let (dx, dy) = share(at, crate::screen::whole());
    mouse(dx, dy, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)
}

#[must_use]
pub fn button(button: Button, down: bool) -> bool {
    let flags = match (button, down) {
        (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (Button::Left, false) => MOUSEEVENTF_LEFTUP,
        (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
        (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    };
    mouse(0, 0, 0, flags)
}

/// One notch. Away from the user or to the right is positive.
#[must_use]
pub fn notch(sideways: bool, positive: bool) -> bool {
    let delta = if positive { WHEEL_DELTA as i32 } else { -(WHEEL_DELTA as i32) };
    mouse(0, 0, delta, if sideways { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL })
}

/// An event without content. Windows lets the program that sent the last input choose the window in front.
#[must_use]
pub fn nothing() -> bool {
    mouse(0, 0, 0, MOUSE_EVENT_FLAGS(0))
}

/// A virtual key code.
#[must_use]
pub fn key(code: u16, down: bool) -> bool {
    let mut flags = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    if is_extended(code) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    // SAFETY: a plain call.
    let scan = unsafe { MapVirtualKeyW(code.into(), MAPVK_VK_TO_VSC) } as u16;
    keyboard(code, scan, flags)
}

/// Half of a character, or a whole one, as UTF-16 counts, whatever keys the keyboard has.
#[must_use]
pub fn character(unit: u16, down: bool) -> bool {
    keyboard(0, unit, if down { KEYEVENTF_UNICODE } else { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP })
}

/// The key that gives a character on this session's keyboard, and whether it takes Shift, Ctrl and Alt.
pub fn key_of(c: char) -> Option<(u16, [bool; 3])> {
    let unit = u16::try_from(u32::from(c)).ok()?;
    // SAFETY: a plain call.
    let found = unsafe { VkKeyScanW(unit) };
    let state = found >> 8;
    (found != -1).then_some((found as u16 & 0xff, [state & 1 != 0, state & 2 != 0, state & 4 != 0]))
}

/// Whether a key or button is down now, by its virtual key code.
pub fn is_down(code: u16) -> bool {
    // SAFETY: a plain call. The highest bit says so.
    unsafe { GetAsyncKeyState(code.into()) < 0 }
}

pub fn is_button_down(button: Button) -> bool {
    is_down(button.key())
}

pub fn double_click_ms() -> u32 {
    // SAFETY: a plain call.
    unsafe { GetDoubleClickTime() }
}

/// Windows counts in 65536ths of the screen and rounds down, so this rounds up.
fn share(at: Point, screen: Rect) -> (i32, i32) {
    let share = |from_edge: i32, length: i32| {
        let length = i64::from(length.max(1));
        let from_edge = i64::from(from_edge).clamp(0, length - 1);
        ((from_edge * 65536 + length - 1) / length) as i32
    };
    (share(at.x - screen.x, screen.width), share(at.y - screen.y, screen.height))
}

/// Those that Windows tells from the same keys of the number pad only by this mark.
pub(crate) fn is_extended(code: u16) -> bool {
    matches!(
        VIRTUAL_KEY(code),
        VK_PRIOR
            | VK_NEXT
            | VK_END
            | VK_HOME
            | VK_LEFT
            | VK_UP
            | VK_RIGHT
            | VK_DOWN
            | VK_INSERT
            | VK_DELETE
            | VK_LWIN
            | VK_RWIN
            | VK_APPS
            | VK_RCONTROL
            | VK_RMENU
            | VK_SNAPSHOT
            | VK_NUMLOCK
            | VK_DIVIDE
    )
}

fn mouse(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> bool {
    let mi = MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, ..Default::default() };
    send(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } })
}

fn keyboard(code: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> bool {
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(code), wScan: scan, dwFlags: flags, ..Default::default() };
    send(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } })
}

fn send(event: INPUT) -> bool {
    // SAFETY: one event of the size said.
    !hands_off() && unsafe { SendInput(&[event], size_of::<INPUT>() as i32) } == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pixel_is_hit_exactly() {
        for screen in [Rect::new(0, 0, 1680, 1188), Rect::new(0, 0, 4800, 6372), Rect::new(-1920, 0, 5760, 2160)] {
            for x in 0..screen.width {
                let (dx, _) = share(Point { x: screen.x + x, y: 0 }, screen);
                assert_eq!(i64::from(dx) * i64::from(screen.width) / 65536, i64::from(x));
            }
        }
    }

    #[test]
    fn hands_off_refuses() {
        crate::leave_session_alone();
        assert!(!move_to(Point::default()) && !button(Button::Left, false) && !key(VK_SHIFT.0, false));
        assert!(!character(0x20, false) && !notch(false, true) && !nothing());
    }

    #[test]
    fn the_pointer_has_a_shape() {
        assert!(shape().starts_with(|c: char| c.is_ascii_uppercase()));
    }

    #[test]
    fn letters_have_keys() {
        assert_eq!(key_of('a').unwrap(), (u16::from(b'A'), [false; 3]));
        assert_eq!(key_of('A').unwrap(), (u16::from(b'A'), [true, false, false]));
        assert_eq!(key_of('漢'), None);
        assert_eq!(key_of('😀'), None);
    }
}
