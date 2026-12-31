//! The session's clipboard. One thread owns a hidden window for it, and only that thread opens it.

use crate::{Window, hands_off};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

/// Pasted from a picture's file rather than its pixels, or cut rather than copied: these say so.
const NAMED: [&str; 5] = ["Rich Text Format", "HTML Format", "PNG", "Preferred DropEffect", "Rich Text Format Without Objects"];
/// Keeps what is only moved from one desk to another out of the user's clipboard history.
const NOT_FOR_HISTORY: &str = "ExcludeClipboardContentFromMonitorProcessing";
const RING: u32 = WM_APP + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Files,
    Pixels,
    /// With transparency.
    Pixels5,
    Named(&'static str),
}

impl Format {
    fn code(self) -> u32 {
        match self {
            Format::Text => CF_UNICODETEXT.0.into(),
            Format::Files => CF_HDROP.0.into(),
            Format::Pixels => CF_DIB.0.into(),
            Format::Pixels5 => CF_DIBV5.0.into(),
            Format::Named(name) => named(name),
        }
    }

    fn all() -> impl Iterator<Item = Format> {
        [Format::Text, Format::Files, Format::Pixels, Format::Pixels5].into_iter().chain(NAMED.map(Format::Named))
    }

    fn name(self) -> &'static str {
        match self {
            Format::Text => "text",
            Format::Files => "files",
            Format::Pixels | Format::Pixels5 => "picture",
            Format::Named(name) => name,
        }
    }
}

/// The same number for a name in the whole session.
fn named(name: &str) -> u32 {
    // SAFETY: a string that outlives the call.
    unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) }
}

/// What somebody has copied, the most telling format first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Content(Vec<(Format, Arc<Vec<u8>>)>);

impl Content {
    pub fn of_text(text: &str) -> Content {
        let lines = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let bytes = lines.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        Content(vec![(Format::Text, Arc::new(bytes))])
    }

    /// Empty when there is none.
    pub fn text(&self) -> String {
        let Some((_, bytes)) = self.0.iter().find(|(format, _)| *format == Format::Text) else { return String::new() };
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).take_while(|unit| *unit != 0).collect();
        String::from_utf16_lossy(&units).replace("\r\n", "\n")
    }

    /// Its formats and their sizes, for finding faults.
    pub fn list(&self) -> String {
        let lines: Vec<String> = self.0.iter().map(|(format, bytes)| format!("{} ({} bytes)", format.name(), bytes.len())).collect();
        lines.join("\n")
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Counts the changes, without opening the clipboard.
pub fn number() -> u32 {
    // SAFETY: a plain call.
    unsafe { GetClipboardSequenceNumber() }
}

/// How often a program has read what `Board::give` put there.
pub fn reads() -> u64 {
    READS.load(SeqCst)
}

static READS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// What was given and is handed over when a program asks for it.
    static GIVEN: RefCell<Content> = RefCell::default();
}

/// Wakes the clipboard's thread.
#[derive(Clone, Copy)]
pub struct Bell(isize);

impl Bell {
    pub fn ring(self) {
        // SAFETY: a message without content to a window of this program; one that is gone makes it fail.
        unsafe { _ = PostMessageW(Some(HWND(self.0 as _)), RING, WPARAM(0), LPARAM(0)) };
    }
}

/// The clipboard as its thread sees it.
pub struct Board(HWND);

struct Open;

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened by this thread.
        unsafe { _ = CloseClipboard() };
    }
}

impl Board {
    /// None while another program has it open.
    fn open(&self) -> Option<Open> {
        // SAFETY: this thread's window.
        (!hands_off() && unsafe { OpenClipboard(Some(self.0)) }.is_ok()).then_some(Open)
    }

    /// The window that has put something there. None also when the program didn't say.
    pub fn owner(&self) -> Option<Window> {
        // SAFETY: a plain call.
        unsafe { GetClipboardOwner() }.ok().filter(|owner| !owner.is_invalid()).map(|owner| Window(owner.0 as isize))
    }

    pub fn is_ours(&self) -> bool {
        self.owner() == Some(Window(self.0.0 as isize))
    }

    /// A copy of what is there, as far as it can be kept. None while another program has it open. A program that puts data there
    /// only on request is asked for it now, and waited for.
    pub fn take(&self) -> Option<Content> {
        let _open = self.open()?;
        let known: Vec<(u32, Format)> = Format::all().map(|format| (format.code(), format)).collect();
        let mut content: Vec<(Format, Arc<Vec<u8>>)> = Vec::new();
        let mut code = 0;
        loop {
            // SAFETY: the clipboard is open; the formats come in the order in which they were put there.
            code = unsafe { EnumClipboardFormats(code) };
            if code == 0 {
                return Some(Content(content));
            }
            let Some((_, format)) = known.iter().find(|(known, _)| *known == code) else { continue };
            // Windows makes the other one from the one that is there.
            let is_pixels = |format: &Format| matches!(format, Format::Pixels | Format::Pixels5);
            if is_pixels(format) && content.iter().any(|(other, _)| is_pixels(other)) {
                continue;
            }
            // SAFETY: the clipboard is open, and all of these formats are pieces of memory, which stay Windows'.
            if let Ok(data) = unsafe { GetClipboardData(code) }
                && let Some(bytes) = copy(HGLOBAL(data.0))
            {
                content.push((*format, Arc::new(bytes)));
            }
        }
    }

    /// Puts this there instead, and says which number the clipboard has then. Programs get the data when they ask for it.
    pub fn give(&self, content: &Content) -> Option<u32> {
        let _open = self.open()?;
        // SAFETY: the clipboard is open, and this thread's window becomes its owner. Without data Windows asks the owner later;
        // that this gives no handle back is no failure.
        unsafe {
            EmptyClipboard().ok()?;
            for (format, _) in &content.0 {
                _ = SetClipboardData(format.code(), None);
            }
        }
        if !content.is_empty() {
            put(named(NOT_FOR_HISTORY), &[0; 4]);
        }
        GIVEN.set(content.clone());
        Some(number())
    }
}

/// None when it isn't memory.
fn copy(memory: HGLOBAL) -> Option<Vec<u8>> {
    // SAFETY: Windows says how large it is, and it stays where it is while it is locked.
    unsafe {
        let size = GlobalSize(memory);
        let start = if size == 0 { std::ptr::null_mut() } else { GlobalLock(memory) };
        if start.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(start.cast::<u8>(), size).to_vec();
        _ = GlobalUnlock(memory);
        Some(bytes)
    }
}

/// Only while the clipboard is open, or Windows is asking for this format.
fn put(code: u32, bytes: &[u8]) {
    // SAFETY: memory of that size, which belongs to Windows once it has taken it.
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else { return };
        let start = GlobalLock(memory);
        if !start.is_null() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), start.cast(), bytes.len());
            _ = GlobalUnlock(memory);
        }
        if start.is_null() || SetClipboardData(code, Some(HANDLE(memory.0))).is_err() {
            _ = GlobalFree(Some(memory));
        }
    }
}

/// Calls `work` on this thread when the clipboard has changed, when the bell was rung, and after as many ms as it said last time.
/// Returns when Windows doesn't give a window or the news.
pub fn run(ready: impl FnOnce(Bell), mut work: impl FnMut(&Board) -> Option<u32>) {
    if hands_off() {
        return;
    }
    // SAFETY: the class, the window and its message loop all belong to this thread; the strings are constants.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class =
            WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module.into(), lpszClassName: w!("SideDesk.Clipboard"), ..Default::default() };
        if RegisterClassW(&class) == 0 {
            return;
        }
        let parent = Some(HWND_MESSAGE);
        let none = WINDOW_EX_STYLE(0);
        let Ok(window) = CreateWindowExW(none, class.lpszClassName, None, WS_POPUP, 0, 0, 0, 0, parent, None, Some(class.hInstance), None) else {
            return;
        };
        if AddClipboardFormatListener(window).is_err() {
            return;
        }
        ready(Bell(window.0 as isize));
        let board = Board(window);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.hwnd == window && matches!(message.message, WM_CLIPBOARDUPDATE | RING | WM_TIMER) {
                match work(&board) {
                    Some(ms) => _ = SetTimer(Some(window), 1, ms, None),
                    None => _ = KillTimer(Some(window), 1),
                }
            } else {
                DispatchMessageW(&message);
            }
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // The clipboard is open already, by the program that asks.
        WM_RENDERFORMAT => {
            let data = GIVEN.with_borrow(|given| given.0.iter().find(|(format, _)| format.code() as usize == wparam.0).map(|(_, data)| data.clone()));
            if let Some(data) = data {
                put(wparam.0 as u32, &data);
                READS.fetch_add(1, SeqCst);
            }
            LRESULT(0)
        }
        WM_DESTROYCLIPBOARD => {
            drop(GIVEN.take());
            LRESULT(0)
        }
        // SAFETY: the arguments that Windows gave.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_goes_in_and_out() {
        for text in ["", "one", "two\nlines", "größer \u{1F600}"] {
            assert_eq!(Content::of_text(text).text(), text);
        }
        let content = Content::of_text("a\nb\r\nc");
        assert_eq!((content.text().as_str(), content.list().as_str()), ("a\nb\nc", "text (16 bytes)"));
        assert_eq!(Content::default().text(), "");
    }

    #[test]
    fn data_can_be_longer_than_its_text() {
        let mut bytes: Vec<u8> = "ab".encode_utf16().chain([0, 0x41]).flat_map(u16::to_le_bytes).collect();
        bytes.push(7);
        assert_eq!(Content(vec![(Format::Text, Arc::new(bytes))]).text(), "ab");
    }

    #[test]
    fn hands_off_refuses() {
        crate::leave_session_alone();
        run(|_| panic!("a window for the clipboard"), |_| panic!("the clipboard"));
        let board = Board(HWND::default());
        assert!(board.take().is_none() && board.give(&Content::of_text("x")).is_none());
    }
}
