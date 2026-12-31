//! Gives every tile a wallpaper of its own. Windows stretches one wallpaper and one set of icons over the whole
//! canvas, of which a tile would show a cropped corner. This window lies over those and under everything else. It
//! never takes the focus and has no title or owner, so nothing that looks for an agent's windows finds it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};

use crate::picture::{Graphics, Picture, RGB32};
use crate::{Rect, Size, Window};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, COLOR_DESKTOP, EndPaint, GetSysColor, InvalidateRect, PAINTSTRUCT};
use windows::Win32::Graphics::GdiPlus::{InterpolationModeHighQualityBicubic, PixelOffsetModeHighQuality};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub const CLASS: &str = "SideDesk.Backdrop";
const BETWEEN: u32 = 0xff1c_1c1c;

static WINDOW: AtomicIsize = AtomicIsize::new(0);

// The window's own thread only. No borrow is held across a call that can send the window a message.
thread_local! {
    static TILES: RefCell<Vec<Rect>> = const { RefCell::new(Vec::new()) };
    static PICTURE: RefCell<Option<Picture>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// Shows the window from a thread of its own, over the whole screen.
pub fn start(tiles: Vec<Rect>) {
    if tiles.is_empty() {
        return;
    }
    // Without the thread there is no backdrop, which is all that failing would mean anyway.
    _ = std::thread::Builder::new().name("backdrop".into()).spawn(|| show(tiles));
}

/// `Window::NONE` while it isn't there.
pub fn window() -> Window {
    Window(WINDOW.load(Ordering::Acquire))
}

struct Gone;

impl Drop for Gone {
    fn drop(&mut self) {
        WINDOW.store(0, Ordering::Release);
    }
}

fn show(tiles: Vec<Rect>) {
    let size = tiles[0].size();
    TILES.set(tiles);
    PICTURE.set(wallpaper().and_then(|picture| fit(&picture, size)));
    // SAFETY: the class, the window and its message loop all belong to this thread; the strings are constants.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("SideDesk.Backdrop"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return;
        }
        let area = screen();
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            None,
            WS_POPUP,
            area.x,
            area.y,
            area.width,
            area.height,
            None,
            None,
            Some(class.hInstance),
            None,
        ) else {
            return;
        };
        let _gone = Gone;
        WINDOW.store(window.0 as isize, Ordering::Release);
        // A window as large as the screen is otherwise taken for a full-screen program, and the taskbar gives way to it.
        _ = SetPropW(window, w!("NonRudeHWND"), Some(HANDLE(std::ptr::without_provenance_mut(1))));
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        place(window, true);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
}

fn screen() -> Rect {
    // SAFETY: plain calls.
    let metric = |which| unsafe { GetSystemMetrics(which) };
    Rect::new(metric(SM_XVIRTUALSCREEN), metric(SM_YVIRTUALSCREEN), metric(SM_CXVIRTUALSCREEN), metric(SM_CYVIRTUALSCREEN))
}

/// Above the shell's desktop, which Windows always keeps last, and below all else.
fn place(window: HWND, show: bool) {
    let area = screen();
    let flags = if show { SWP_NOACTIVATE | SWP_SHOWWINDOW } else { SWP_NOACTIVATE };
    // SAFETY: a window that is gone makes the call fail.
    unsafe { _ = SetWindowPos(window, Some(HWND_BOTTOM), area.x, area.y, area.width, area.height, flags) };
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            paint_window(window);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN..=WM_MOUSEHWHEEL | WM_CONTEXTMENU => return LRESULT(0),
        // SAFETY: with this message Windows passes a WINDOWPOS that may be changed.
        WM_WINDOWPOSCHANGING => unsafe { (*(lparam.0 as *mut WINDOWPOS)).hwndInsertAfter = HWND_BOTTOM },
        WM_DISPLAYCHANGE => place(window, false),
        WM_SETTINGCHANGE if wparam.0 == SPI_SETDESKWALLPAPER.0 as usize => {
            if let Some(size) = TILES.with_borrow(|tiles| tiles.first().map(Rect::size)) {
                let picture = wallpaper().and_then(|picture| fit(&picture, size));
                PICTURE.set(picture);
                // SAFETY: our own window.
                unsafe { _ = InvalidateRect(Some(window), None, false) };
            }
        }
        // SAFETY: a plain call.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // The shell was started again.
        _ if message != 0 && message == TASKBAR_CREATED.get() => place(window, false),
        _ => {}
    }
    // SAFETY: the arguments are the ones Windows gave.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn paint_window(window: HWND) {
    let mut paint_info = PAINTSTRUCT::default();
    // SAFETY: called for WM_PAINT of our own window, and ended below.
    let dc = unsafe { BeginPaint(window, &mut paint_info) };
    // SAFETY: the DC is good until EndPaint, and the graphics is dropped before that.
    if let Ok(graphics) = unsafe { Graphics::from_dc(dc) } {
        let r = paint_info.rcPaint;
        let origin = screen();
        let tiles = TILES.with_borrow(|tiles| tiles.iter().map(|t| Rect::new(t.x - origin.x, t.y - origin.y, t.width, t.height)).collect::<Vec<_>>());
        PICTURE.with_borrow(|picture| paint(&graphics, Rect::from_edges(r.left, r.top, r.right, r.bottom), &tiles, picture.as_ref()));
    }
    // SAFETY: pairs with BeginPaint.
    unsafe { _ = EndPaint(window, &paint_info) };
}

/// The desktop's plain colour, opaque. Windows has it as blue, green, red.
fn desktop_colour() -> u32 {
    // SAFETY: a plain call.
    let [red, green, blue, _] = unsafe { GetSysColor(COLOR_DESKTOP) }.to_le_bytes();
    u32::from_be_bytes([0xff, red, green, blue])
}

/// Without a picture the tiles get the plain background colour.
fn paint(graphics: &Graphics, dirty: Rect, tiles: &[Rect], picture: Option<&Picture>) {
    graphics.fill(BETWEEN, dirty);
    let plain = desktop_colour();
    graphics.copy_pixels();
    for &tile in tiles.iter().filter(|tile| tile.intersects(dirty)) {
        match picture {
            None => graphics.fill(plain, tile),
            Some(picture) => _ = graphics.draw(picture, tile),
        }
    }
}

/// The part of a picture (x, y, width, height) that covers `size`, with what sticks out cut off evenly.
fn cover(picture: Size, size: Size) -> [f32; 4] {
    let scale = (f64::from(size.width) / f64::from(picture.width)).max(f64::from(size.height) / f64::from(picture.height));
    let (width, height) = ((f64::from(size.width) / scale) as f32, (f64::from(size.height) / scale) as f32);
    [(picture.width as f32 - width) / 2.0, (picture.height as f32 - height) / 2.0, width, height]
}

/// The picture scaled to cover the size.
fn fit(picture: &Picture, size: Size) -> Option<Picture> {
    let mut fitted = Picture::blank(size, RGB32).ok()?;
    let graphics = Graphics::of(&mut fitted).ok()?;
    graphics.clear(desktop_colour());
    graphics.smoothing(InterpolationModeHighQualityBicubic, PixelOffsetModeHighQuality);
    // Without mirroring, the edges are mixed with what lies outside the picture.
    graphics.draw_part(picture, Rect::new(0, 0, size.width, size.height), cover(picture.size(), size)).ok()?;
    drop(graphics);
    Some(fitted)
}

/// The user's wallpaper, or None when a plain colour is set or no picture can be read.
fn wallpaper() -> Option<Picture> {
    let mut path = [0u16; 1024];
    // SAFETY: the length passed is that of the buffer.
    unsafe {
        _ = SystemParametersInfoW(SPI_GETDESKWALLPAPER, path.len() as u32, Some(path.as_mut_ptr().cast()), Default::default());
    }
    let path = String::from_utf16_lossy(&path[..path.iter().position(|&c| c == 0).unwrap_or(0)]);
    if path.is_empty() {
        return None;
    }
    // Windows keeps its own copy, for a wallpaper in a format that GDI+ does not know or a file that is gone.
    let copy = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    // Read whole first: an open file could not be replaced by a new wallpaper.
    let read = |file: PathBuf| Picture::decode(&std::fs::read(file).ok()?).ok();
    read(PathBuf::from(path)).or_else(|| read(copy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::tests::{pixel, plain};

    const fn size(width: i32, height: i32) -> Size {
        Size { width, height }
    }

    #[test]
    fn a_wallpaper_covers_the_tile_and_is_cut_evenly() {
        assert_eq!(cover(size(200, 100), size(100, 100)), [50.0, 0.0, 100.0, 100.0]);
        assert_eq!(cover(size(100, 200), size(100, 100)), [0.0, 50.0, 100.0, 100.0]);
        assert_eq!(cover(size(720, 450), size(1440, 900)), [0.0, 0.0, 720.0, 450.0]);
        assert_eq!(cover(size(1920, 1080), size(1440, 900)), [96.0, 0.0, 1728.0, 1080.0]);
    }

    #[test]
    fn fitting_leaves_no_background_at_the_edges() {
        let fitted = fit(&plain(30, 10, 0xff22_8833), size(16, 16)).unwrap();
        assert_eq!(fitted.size(), size(16, 16));
        for (x, y) in [(0, 0), (15, 0), (0, 15), (15, 15), (8, 8)] {
            assert_eq!(pixel(&fitted, x, y), 0xff22_8833);
        }
    }

    #[test]
    fn tiles_are_painted_and_the_gaps_between_them() {
        let mut canvas = plain(60, 20, 0xff00_0000);
        let tiles = [Rect::new(0, 0, 20, 20), Rect::new(24, 0, 20, 20)];
        let picture = plain(20, 20, 0xffcc_0000);
        let graphics = Graphics::of(&mut canvas).unwrap();
        paint(&graphics, Rect::new(0, 0, 30, 20), &tiles, Some(&picture));
        drop(graphics);
        // Both tiles touch the dirty part; past them and outside it nothing is painted.
        assert_eq!(
            [0, 19, 20, 23, 24, 43, 50].map(|x| pixel(&canvas, x, 10)),
            [0xffcc_0000, 0xffcc_0000, BETWEEN, BETWEEN, 0xffcc_0000, 0xffcc_0000, 0xff00_0000,]
        );

        let graphics = Graphics::of(&mut canvas).unwrap();
        paint(&graphics, Rect::new(0, 0, 60, 20), &tiles, None);
        drop(graphics);
        assert_eq!(pixel(&canvas, 5, 5), desktop_colour());
        assert_eq!(pixel(&canvas, 50, 5), BETWEEN);
    }
}
