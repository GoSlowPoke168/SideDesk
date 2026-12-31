//! Putting a text into the text box of another program at once, as a paste does, but without the clipboard.

use crate::window::{handle, process};
use crate::{Window, hands_off};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_WINDOW_HANDLE, GetLastError, LPARAM, SetLastError, WIN32_ERROR, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::*;

const EM_GETSEL: u32 = 0x00B0;
const EM_SCROLLCARET: u32 = 0x00B7;
const EM_REPLACESEL: u32 = 0x00C2;
const EM_GETOPTIONS: u32 = WM_USER + 78;
/// The same bit in the options of a rich text box and in the style of any.
const READ_ONLY: usize = 0x0800;
const QUESTION_MS: u32 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Put {
    All,
    /// Some of it is there, or something else than expected has happened.
    Unsure,
    /// Certainly nothing has happened.
    Nothing,
    /// The program didn't answer in time and can still do it.
    Late,
}

/// The selection, where a line break counts as one, and how long the text is, where it counts as two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct State {
    from: u32,
    to: u32,
    length: usize,
}

fn send(window: Window, message: u32, wparam: usize, lparam: isize, ms: u32) -> Result<usize, WIN32_ERROR> {
    if hands_off() && process(window) != Some(std::process::id()) {
        return Err(ERROR_ACCESS_DENIED);
    }
    let mut answer = 0;
    // SAFETY: Windows carries these messages and what they point to over to the other program, and the callers' data outlive the call.
    unsafe {
        SetLastError(WIN32_ERROR(0));
        let sent = SendMessageTimeoutW(handle(window), message, WPARAM(wparam), LPARAM(lparam), SMTO_ABORTIFHUNG, ms, Some(&mut answer));
        if sent.0 == 0 { Err(GetLastError()) } else { Ok(answer) }
    }
}

fn state(window: Window) -> Option<State> {
    let (mut from, mut to) = (0u32, 0u32);
    send(window, EM_GETSEL, &raw mut from as usize, &raw mut to as isize, QUESTION_MS).ok()?;
    let length = send(window, WM_GETTEXTLENGTH, 0, 0, QUESTION_MS).ok()?;
    Some(State { from, to, length })
}

/// Both are of the text that was put there: `characters` as a selection counts, `length` as the whole does.
fn judge(before: State, after: State, characters: u32, length: usize) -> Put {
    if after == before {
        // A program that tells nothing of its selection says 0, and looks the same after a text that replaced one of its length.
        let is_certain = before.from == before.to && (before.to > 0 || before.length == 0);
        return if is_certain { Put::Nothing } else { Put::Unsure };
    }
    let is_past_it = after.from == after.to && after.to >= before.from + characters;
    let is_longer = before.from == before.to && after.length >= before.length + length;
    if is_past_it || is_longer { Put::All } else { Put::Unsure }
}

/// Whether it is a part of this window that the user sees and could type in.
pub fn takes_text(window: Window, top: Window) -> bool {
    // SAFETY: plain calls.
    let (is_seen, style) = unsafe {
        let window = handle(window);
        let is_seen = IsChild(handle(top), window).as_bool() && IsWindowVisible(window).as_bool() && IsWindowEnabled(window).as_bool();
        (is_seen && IsWindowEnabled(handle(top)).as_bool(), GetWindowLongPtrW(window, GWL_STYLE) as usize)
    };
    is_seen && style & READ_ONLY == 0 && send(window, EM_GETOPTIONS, 0, 0, QUESTION_MS).is_ok_and(|options| options & READ_ONLY == 0)
}

/// Whether a text has nothing in it that a text box would take otherwise than the keyboard's.
pub fn fits(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
}

/// Puts a text in place of the selection. Undo takes it back.
pub fn put(window: Window, text: &str, wait_ms: u32) -> Put {
    let lines = text.replace("\r\n", "\n").replace('\r', "\n");
    let characters = lines.encode_utf16().count() as u32;
    let wide: Vec<u16> = lines.replace('\n', "\r\n").encode_utf16().chain([0]).collect();
    let Some(before) = state(window).filter(|_| fits(text)) else { return Put::Nothing };
    match send(window, EM_REPLACESEL, 1, wide.as_ptr() as isize, wait_ms) {
        Ok(_) => {}
        Err(ERROR_ACCESS_DENIED | ERROR_INVALID_WINDOW_HANDLE) => return Put::Nothing,
        Err(_) => return Put::Late,
    }
    _ = send(window, EM_SCROLLCARET, 0, 0, QUESTION_MS);
    state(window).map_or(Put::Unsure, |after| judge(before, after, characters, wide.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::{class, of};
    use std::sync::mpsc::channel;
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
    use windows::core::w;

    const READ_ONLY_FROM_NOW: u32 = 0x00CF;
    const SELECT: u32 = 0x00B1;
    const UNDO: u32 = 0x00C7;

    /// Its text box, in a window that nobody sees and that takes neither focus nor mouse. A thread of its own answers until the test ends.
    fn started() -> Window {
        let (tell, told) = channel();
        std::thread::spawn(move || {
            // SAFETY: the windows are this thread's; the strings are constants.
            unsafe {
                LoadLibraryW(w!("msftedit.dll")).unwrap();
                let module = GetModuleHandleW(None).unwrap().into();
                let make = |extra, class, style, parent| CreateWindowExW(extra, class, None, style, 0, 0, 200, 100, parent, None, Some(module), None);
                let unseen = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
                let top = make(unseen, w!("Static"), WS_POPUP, None).unwrap();
                SetLayeredWindowAttributes(top, COLORREF(0), 0, LWA_ALPHA).unwrap();
                // Several lines.
                let part = make(WINDOW_EX_STYLE(0), w!("RICHEDIT50W"), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x0004), Some(top)).unwrap();
                _ = ShowWindow(top, SW_SHOWNOACTIVATE);
                tell.send(of(part)).unwrap();
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {
                    DispatchMessageW(&message);
                }
            }
        });
        told.recv().unwrap()
    }

    fn content(window: Window) -> String {
        let mut text = [0u16; 200];
        let length = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize, 1000).unwrap();
        String::from_utf16_lossy(&text[..length])
    }

    #[test]
    fn a_text_arrives_as_it_is() {
        crate::leave_session_alone();
        let window = started();
        assert_eq!(class(window), "RICHEDIT50W");
        for (text, there) in
            [("one\ntwo\tthree", "one\r\ntwo\tthree"), ("\n end\r\n", "\r\n end\r\n"), ("äöü€ß é 😀\r", "äöü€ß é 😀\r\n"), ("  \n\n", "  \r\n\r\n")]
        {
            assert_eq!(put(window, text, 1000), Put::All, "{text:?}");
            assert_eq!(content(window), there);
            send(window, UNDO, 0, 0, 1000).unwrap();
            assert_eq!(content(window), "");
        }
    }

    #[test]
    fn a_selection_is_replaced() {
        crate::leave_session_alone();
        let window = started();
        assert_eq!(put(window, "a\nbcd", 1000), Put::All);
        send(window, SELECT, 2, 5, 1000).unwrap();
        assert_eq!(put(window, "xyz", 1000), Put::All, "as long as what was there");
        assert_eq!(content(window), "a\r\nxyz");
        send(window, SELECT, 0, -1, 1000).unwrap();
        assert_eq!(put(window, "q", 1000), Put::All);
        assert_eq!(content(window), "q");
    }

    #[test]
    fn nothing_is_put_where_it_cannot_go() {
        crate::leave_session_alone();
        let window = started();
        assert_eq!(put(window, "a\0b", 1000), Put::Nothing);
        assert_eq!(put(Window::NONE, "a", 1000), Put::Nothing);
    }

    #[test]
    fn a_box_that_nobody_can_type_in_takes_no_text() {
        crate::leave_session_alone();
        let window = started();
        // SAFETY: plain calls for our own windows.
        let top = unsafe { of(GetAncestor(handle(window), GA_ROOT)) };
        assert!(takes_text(window, top) && !takes_text(top, top) && !takes_text(window, window));
        send(window, READ_ONLY_FROM_NOW, 1, 0, 1000).unwrap();
        assert!(!takes_text(window, top));
        send(window, READ_ONLY_FROM_NOW, 0, 0, 1000).unwrap();
        // SAFETY: as above.
        _ = unsafe { ShowWindow(handle(window), SW_HIDE) };
        assert!(!takes_text(window, top), "as a tab behind another one");
    }

    #[test]
    fn only_what_certainly_did_nothing_may_be_typed_again() {
        let state = |from, to, length| State { from, to, length };
        assert_eq!(judge(state(4, 4, 9), state(4, 4, 9), 3, 3), Put::Nothing);
        assert_eq!(judge(state(4, 7, 9), state(4, 7, 9), 3, 3), Put::Unsure);
        assert_eq!(judge(state(4, 7, 9), state(7, 7, 9), 3, 3), Put::All);
        assert_eq!(judge(state(4, 4, 9), state(6, 6, 11), 3, 3), Put::Unsure);
        assert_eq!(judge(state(0, 0, 0), state(0, 0, 0), 3, 3), Put::Nothing);
        // One that tells nothing of its selection.
        assert_eq!(judge(state(0, 0, 9), state(0, 0, 9), 3, 3), Put::Unsure);
        assert_eq!(judge(state(0, 0, 9), state(0, 0, 13), 3, 4), Put::All);
        assert_eq!(judge(state(0, 0, 9), state(0, 0, 8), 3, 4), Put::Unsure);
    }
}
