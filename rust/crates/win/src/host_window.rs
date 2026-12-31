//! The window that holds a picture of the desktops for the app to show parts of. Nobody sees it, clicks it or finds it in the
//! taskbar. One per process; it belongs to the thread that made it, and only `Waker` is for others.

use crate::rdp::Event;
use crate::{Point, Rect, Size, Window, hands_off};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, CreateSolidBrush, DIB_RGB_COLORS, DeleteObject, EndPaint, FillRect, HDC, InvalidateRect,
    PAINTSTRUCT, SRCCOPY, StretchDIBits,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

const WOKEN: u32 = WM_APP + 1;
const CONTROL: u32 = WM_APP + 2;
const TRAY: u32 = WM_APP + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// A window of the app starts (true) or stops showing it live.
    Viewer(Window, bool),
    /// Another second has passed.
    Second,
    /// The user signs out.
    Close,
    /// From `Waker::wake`.
    Woken,
    DisplayChanged,
    /// From `Waker::control`.
    Control(Event),
    /// The icon beside the clock was clicked.
    TrayMenu,
}

type Painter = Box<dyn Fn(&Canvas, Rect)>;
type Farewell = Box<dyn Fn()>;

// The window's own thread only. No borrow is held across a call that can send the window a message.
thread_local! {
    static MESSAGES: RefCell<VecDeque<Message>> = const { RefCell::new(VecDeque::new()) };
    static PAINTER: RefCell<Option<Painter>> = const { RefCell::new(None) };
    static FAREWELL: RefCell<Option<Farewell>> = const { RefCell::new(None) };
    static ICON: RefCell<Option<NOTIFYICONDATAW>> = const { RefCell::new(None) };
    static NAMED: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
}

/// Can be kept and used by any thread.
#[derive(Clone, Copy, Debug)]
pub struct Waker(Window);

impl Waker {
    pub fn wake(self) {
        self.post(WOKEN, 0, 0);
    }

    pub fn control(self, event: Event) {
        let (kind, code) = pack(event);
        self.post(CONTROL, kind, code as isize);
    }

    fn post(self, message: u32, wparam: usize, lparam: isize) {
        // SAFETY: a message of our own without pointers. It fails when the window is gone.
        unsafe { _ = PostMessageW(Some(HWND(self.0.0 as _)), message, WPARAM(wparam), LPARAM(lparam)) };
    }
}

fn pack(event: Event) -> (usize, i32) {
    match event {
        Event::Connected => (0, 0),
        Event::LoginComplete => (1, 0),
        Event::Disconnected(code) => (2, code),
        Event::FatalError(code) => (3, code),
        Event::LogonError(code) => (4, code),
    }
}

fn unpack(kind: usize, code: i32) -> Option<Event> {
    Some(match kind {
        0 => Event::Connected,
        1 => Event::LoginComplete,
        2 => Event::Disconnected(code),
        3 => Event::FatalError(code),
        4 => Event::LogonError(code),
        _ => return None,
    })
}

pub struct HostWindow(HWND);

impl Drop for HostWindow {
    fn drop(&mut self) {
        // SAFETY: made by `new` on this thread, since HostWindow isn't Send.
        unsafe { _ = DestroyWindow(self.0) };
        PAINTER.set(None);
        FAREWELL.set(None);
    }
}

impl HostWindow {
    pub fn new(size: Size) -> Result<HostWindow> {
        // SAFETY: the class, the window and its timer belong to this thread; the strings are constants.
        unsafe {
            NAMED.set((RegisterWindowMessageW(w!("SideDesk.View")), RegisterWindowMessageW(w!("TaskbarCreated"))));
            let module = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module, lpszClassName: w!("SideDesk.Host"), ..Default::default() };
            RegisterClassW(&class);
            let at = spot(false, size, crate::screen::whole());
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.lpszClassName,
                w!("SideDesk"),
                WS_POPUP | WS_CLIPCHILDREN,
                at.x,
                at.y,
                at.width,
                at.height,
                None,
                None,
                Some(module),
                None,
            )?;
            let made = HostWindow(window);
            SetLayeredWindowAttributes(window, COLORREF(0), 0, LWA_ALPHA)?;
            if SetTimer(Some(window), 1, 1000, None) == 0 {
                return Err(Error::from_thread());
            }
            Ok(made)
        }
    }

    pub fn window(&self) -> Window {
        Window(self.0.0 as isize)
    }

    pub fn waker(&self) -> Waker {
        Waker(self.window())
    }

    /// What draws its parts. Without one nothing is drawn, as when a child window fills it.
    pub fn paint_with(&self, painter: Painter) {
        PAINTER.set(Some(painter));
    }

    /// What has to be done when the user signs out. Windows can end the program right after it.
    pub fn at_sign_out(&self, farewell: Farewell) {
        FAREWELL.set(Some(farewell));
    }

    pub fn show(&self) {
        // SAFETY: our own window.
        unsafe { _ = ShowWindow(self.0, SW_SHOWNOACTIVATE) };
    }

    /// Windows draws only what overlaps the screen, so it lies there while it is watched, behind everything.
    pub fn place(&self, watched: bool, size: Size) {
        let to = spot(watched, size, crate::screen::whole());
        // Without NOSENDCHANGING Windows makes it no larger than the screen.
        let flags = SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_SHOWWINDOW;
        // SAFETY: our own window.
        unsafe {
            if IsIconic(self.0).as_bool() {
                _ = ShowWindow(self.0, SW_SHOWNOACTIVATE);
            }
            _ = SetWindowPos(self.0, Some(HWND_BOTTOM), to.x, to.y, to.width, to.height, flags);
        }
    }
}

fn spot(watched: bool, size: Size, screen: Rect) -> Rect {
    let (x, y) = if watched { (0, 0) } else { (screen.x - size.width - 100, screen.y) };
    Rect::new(x, y, size.width, size.height)
}

/// Waits for the next thing that happens to this thread's window.
pub fn next() -> Message {
    loop {
        if let Some(message) = MESSAGES.with_borrow_mut(VecDeque::pop_front) {
            return message;
        }
        let mut message = MSG::default();
        // SAFETY: this thread's message loop.
        unsafe {
            if GetMessageW(&mut message, None, 0, 0).0 <= 0 {
                return Message::Close;
            }
            _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

pub fn is_window(window: Window) -> bool {
    crate::window::exists(window)
}

/// Has a part of our own window drawn anew. From any thread.
pub fn invalidate(window: Window, part: Rect) {
    let part = RECT { left: part.x, top: part.y, right: part.right(), bottom: part.bottom() };
    // SAFETY: the rectangle lives through the call.
    unsafe { _ = InvalidateRect(Some(HWND(window.0 as _)), Some(&part), false) };
}

/// What a painter draws on.
pub struct Canvas(HDC);

impl Canvas {
    pub fn fill(&self, part: Rect, grey: u8) {
        let area = RECT { left: part.x, top: part.y, right: part.right(), bottom: part.bottom() };
        let colour = COLORREF(u32::from_be_bytes([0, grey, grey, grey]));
        // SAFETY: the DC is valid while a painter runs; the brush is deleted after its only use.
        unsafe {
            let brush = CreateSolidBrush(colour);
            FillRect(self.0, &area, brush);
            _ = DeleteObject(brush.into());
        }
    }

    /// Copies pixels (4 bytes each, blue first, `width` in a row) that begin at `from` in their picture.
    pub fn copy(&self, to: Rect, pixels: &[u8], width: i32, from: Point) {
        if to.width <= 0 || to.height <= 0 || from.x < 0 || from.y < 0 || from.x + to.width > width {
            return;
        }
        // From the first row that is wanted on, so that it is row 0 whichever way Windows counts.
        let first = from.y as usize * width as usize * 4;
        let Some(rows) = pixels.get(first..first + to.height as usize * width as usize * 4) else { return };
        let head = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -to.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
        // SAFETY: the rows are as many as the description says.
        unsafe {
            StretchDIBits(
                self.0,
                to.x,
                to.y,
                to.width,
                to.height,
                from.x,
                0,
                to.width,
                to.height,
                Some(rows.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let tell = |message| {
        MESSAGES.with_borrow_mut(|messages| messages.push_back(message));
        // GetMessageW doesn't return for a message that was sent and not posted.
        // SAFETY: an empty message to our own window.
        unsafe { _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0)) };
    };
    let (view, taskbar) = NAMED.get();
    match message {
        WM_PAINT => {
            paint(window);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        // Only the tray menu, the app and a sign-out end it.
        WM_CLOSE => return LRESULT(0),
        WM_SYSCOMMAND if wparam.0 & 0xfff0 == SC_MINIMIZE as usize => return LRESULT(0),
        WM_ENDSESSION if wparam.0 != 0 => {
            if let Some(farewell) = FAREWELL.take() {
                farewell();
            }
            tell(Message::Close);
        }
        WM_TIMER => tell(Message::Second),
        WM_DISPLAYCHANGE => tell(Message::DisplayChanged),
        // SAFETY: with this message Windows passes a MINMAXINFO that may be changed.
        WM_GETMINMAXINFO => unsafe {
            (*(lparam.0 as *mut MINMAXINFO)).ptMaxTrackSize = windows::Win32::Foundation::POINT { x: 32767, y: 32767 };
            return LRESULT(0);
        },
        WOKEN => tell(Message::Woken),
        CONTROL => _ = unpack(wparam.0, lparam.0 as i32).map(|event| tell(Message::Control(event))),
        TRAY if matches!(lparam.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) => tell(Message::TrayMenu),
        _ if message != 0 && message == view => tell(Message::Viewer(Window(wparam.0 as isize), lparam.0 != 0)),
        // The shell was started again and has forgotten the icon.
        _ if message != 0 && message == taskbar => {
            if let Some(icon) = ICON.with_borrow(|icon| *icon) {
                // SAFETY: the structure lives through the call.
                unsafe { _ = Shell_NotifyIconW(NIM_ADD, &icon) };
            }
        }
        _ => {}
    }
    // SAFETY: the arguments are the ones Windows gave.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn paint(window: HWND) {
    let mut info = PAINTSTRUCT::default();
    // SAFETY: called for WM_PAINT of our own window; the DC is good until EndPaint.
    let canvas = Canvas(unsafe { BeginPaint(window, &mut info) });
    let part = info.rcPaint;
    PAINTER.with_borrow(|painter| {
        if let Some(painter) = painter {
            painter(&canvas, Rect::from_edges(part.left, part.top, part.right, part.bottom));
        }
    });
    // SAFETY: pairs with BeginPaint.
    unsafe { _ = EndPaint(window, &info) };
}

/// The program's icon beside the clock, until it is dropped.
pub struct Tray(HWND);

impl Tray {
    pub fn new(window: &HostWindow, tip: &str) -> Tray {
        let mut icon = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window.0,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY,
            ..Default::default()
        };
        // The last place stays zero.
        for (place, unit) in icon.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
            *place = unit;
        }
        // SAFETY: the icon with the number 1 is in the program's resources; the structure lives through the call.
        unsafe {
            let module = GetModuleHandleW(None).unwrap_or_default().into();
            let size = GetSystemMetrics(SM_CXSMICON);
            let load = |from, name: PCWSTR| LoadImageW(from, name, IMAGE_ICON, size, size, LR_DEFAULTCOLOR);
            if let Ok(image) = load(Some(module), PCWSTR(std::ptr::without_provenance(1))) {
                icon.hIcon = HICON(image.0);
            }
            ICON.set(Some(icon));
            _ = Shell_NotifyIconW(NIM_ADD, &icon);
        }
        Tray(window.0)
    }

    /// Shows a menu at the pointer and waits for the user's choice.
    pub fn choose(&self, items: &[&str]) -> Option<usize> {
        if hands_off() {
            return None;
        }
        // SAFETY: the menu is destroyed after its only use; the texts live through the calls.
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            for (number, item) in items.iter().enumerate() {
                _ = AppendMenuW(menu, MF_STRING, number + 1, &HSTRING::from(*item));
            }
            let at = crate::input::pointer().unwrap_or_default();
            // Otherwise the menu stays open when the user clicks elsewhere.
            _ = SetForegroundWindow(self.0);
            let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, None, self.0, None);
            _ = DestroyMenu(menu);
            usize::try_from(chosen.0).ok()?.checked_sub(1)
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if let Some(icon) = ICON.take() {
            // SAFETY: the structure lives through the call.
            unsafe { _ = Shell_NotifyIconW(NIM_DELETE, &icon) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_lies_on_the_screen_only_while_it_is_watched() {
        let (size, screen) = (Size { width: 1680, height: 1188 }, Rect::new(-1920, -100, 4480, 1440));
        assert_eq!(spot(true, size, screen), Rect::new(0, 0, 1680, 1188));
        let away = spot(false, size, screen);
        assert!(!away.intersects(screen) && away.size() == size);
    }

    #[test]
    fn events_of_the_control_go_through_a_message() {
        for event in [Event::Connected, Event::LoginComplete, Event::Disconnected(2055), Event::FatalError(-5), Event::LogonError(-2)] {
            let (kind, code) = pack(event);
            assert_eq!(unpack(kind, (code as isize) as i32), Some(event));
        }
        assert_eq!(unpack(9, 0), None);
    }

    /// Never shown. It is larger than any screen, and hears what its waker says.
    #[test]
    fn a_window_and_its_waker() {
        let size = Size { width: 9000, height: 7000 };
        let window = HostWindow::new(size).unwrap();
        assert!(crate::window::facts(window.window()).is_some_and(|f| f.rect.size() == size && !f.visible && f.never_active));
        let waker = window.waker();
        std::thread::spawn(move || {
            waker.control(Event::Disconnected(3));
            waker.wake();
        });
        let mut heard = Vec::new();
        while !heard.contains(&Message::Woken) {
            heard.push(next());
        }
        assert!(heard.contains(&Message::Control(Event::Disconnected(3))));
        // A sent message is heard at once too, not with the next one that is posted.
        let to = window.window().0;
        let start = std::time::Instant::now();
        for _ in 0..3 {
            // SAFETY: a message without pointers to a window of this test.
            let sender = std::thread::spawn(move || unsafe {
                _ = SendMessageTimeoutW(HWND(to as _), WM_DISPLAYCHANGE, WPARAM(0), LPARAM(0), SMTO_NORMAL, 5000, None);
            });
            while next() != Message::DisplayChanged {}
            sender.join().unwrap();
        }
        // Waiting for the timer each time would take two seconds at least.
        assert!(start.elapsed().as_millis() < 1500);
        let gone = window.window();
        drop(window);
        assert!(!is_window(gone));
    }
}
