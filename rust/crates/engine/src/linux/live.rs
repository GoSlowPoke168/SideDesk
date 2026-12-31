//! All Linux desktops in one window that nobody sees, for the app to show parts of. As large as the ones in use need.

use super::desktop::LinuxDesktop;
use sidedesk_shared::tiling;
use sidedesk_win::host_window::{self, Canvas, HostWindow, Message, Waker};
use sidedesk_win::{Point, Rect, Size, Window};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

pub const ROOM: i32 = 6;
const COLUMNS: i32 = 3;
/// A picture that is scaled down takes in a little of what is next to it.
const GAP: i32 = 8;
const BETWEEN: u8 = 28;

pub fn tile_of(slot: i32) -> Rect {
    Rect::new(slot % COLUMNS * (tiling::WIDTH + GAP), slot / COLUMNS * (tiling::HEIGHT + GAP), tiling::WIDTH, tiling::HEIGHT)
}

pub(super) enum News {
    Add(Arc<LinuxDesktop>, Sender<()>),
    Remove(Arc<LinuxDesktop>, Sender<()>),
    Quit,
}

/// How other threads reach the window.
pub struct Live {
    pub window: Window,
    news: Sender<News>,
    waker: Option<Waker>,
}

impl Live {
    fn tell(&self, news: News) {
        if self.news.send(news).is_ok()
            && let Some(waker) = self.waker
        {
            waker.wake();
        }
    }

    /// Returns when the window has room for it, so that the app never shows a place that isn't there yet.
    pub fn add(&self, desktop: &Arc<LinuxDesktop>) {
        let (tell, told) = channel();
        self.tell(News::Add(desktop.clone(), tell));
        _ = told.recv();
    }

    pub fn remove(&self, desktop: &Arc<LinuxDesktop>) {
        let (tell, told) = channel();
        self.tell(News::Remove(desktop.clone(), tell));
        _ = told.recv();
    }

    pub fn quit(&self) {
        self.tell(News::Quit);
    }
}

type Shown = Rc<RefCell<Vec<Arc<LinuxDesktop>>>>;

pub struct Loop {
    window: HostWindow,
    news: Receiver<News>,
    shown: Shown,
    viewers: HashSet<Window>,
    size: Size,
    watched: bool,
}

impl Loop {
    pub fn new() -> windows_core::Result<(Loop, Live)> {
        let size = Size { width: 1, height: 1 };
        let window = HostWindow::new(size)?;
        let shown = Shown::default();
        let to_paint = shown.clone();
        window.paint_with(Box::new(move |canvas, part| paint(canvas, part, &to_paint.borrow())));
        let (tell, news) = channel();
        let live = Live { window: window.window(), news: tell, waker: Some(window.waker()) };
        Ok((Loop { window, news, shown, viewers: HashSet::new(), size, watched: false }, live))
    }

    /// What has to be done when the user signs out, on this thread.
    pub fn at_sign_out(&self, farewell: Box<dyn Fn()>) {
        self.window.at_sign_out(farewell);
    }

    /// Until it is told to quit.
    pub fn run(mut self) {
        self.window.show();
        loop {
            match host_window::next() {
                Message::Viewer(viewer, true) => _ = self.viewers.insert(viewer),
                Message::Viewer(viewer, false) => _ = self.viewers.remove(&viewer),
                Message::Second => self.viewers.retain(|&viewer| host_window::is_window(viewer)),
                Message::Close => return,
                Message::Woken => {
                    while let Ok(news) = self.news.try_recv() {
                        match news {
                            News::Add(desktop, done) => self.add(desktop, &done),
                            News::Remove(desktop, done) => self.remove(&desktop, &done),
                            News::Quit => return,
                        }
                    }
                }
                Message::DisplayChanged | Message::Control(_) | Message::TrayMenu => {}
            }
            self.place();
        }
    }

    fn add(&mut self, desktop: Arc<LinuxDesktop>, done: &Sender<()>) {
        let (window, tile) = (self.window.window(), tile_of(desktop.slot));
        desktop.on_change(Some(Box::new(move |part| {
            host_window::invalidate(window, Rect::new(tile.x + part.x, tile.y + part.y, part.width, part.height));
        })));
        desktop.watch(self.watched);
        self.shown.borrow_mut().push(desktop);
        self.fit();
        _ = done.send(());
    }

    fn remove(&mut self, desktop: &Arc<LinuxDesktop>, done: &Sender<()>) {
        desktop.on_change(None);
        self.shown.borrow_mut().retain(|d| !Arc::ptr_eq(d, desktop));
        self.fit();
        _ = done.send(());
    }

    fn fit(&mut self) {
        self.size = self.shown.borrow().iter().fold(Rect::new(0, 0, 1, 1), |all, d| all.union(tile_of(d.slot))).size();
        self.place();
        self.repaint();
    }

    fn repaint(&self) {
        host_window::invalidate(self.window.window(), Rect::new(0, 0, self.size.width, self.size.height));
    }

    fn place(&mut self) {
        let watched = !self.viewers.is_empty();
        if watched != self.watched {
            self.watched = watched;
            self.shown.borrow().iter().for_each(|desktop| desktop.watch(watched));
            if watched {
                self.repaint();
            }
        }
        self.window.place(watched, self.size);
    }
}

fn paint(canvas: &Canvas, part: Rect, shown: &[Arc<LinuxDesktop>]) {
    if !shown.iter().any(|d| tile_of(d.slot).contains(part)) {
        canvas.fill(part, BETWEEN);
    }
    for desktop in shown {
        let tile = tile_of(desktop.slot);
        let (left, top) = (part.x.max(tile.x), part.y.max(tile.y));
        let (right, bottom) = (part.right().min(tile.right()), part.bottom().min(tile.bottom()));
        if left < right && top < bottom {
            let here = Rect::new(left, top, right - left, bottom - top);
            let from = Point { x: left - tile.x, y: top - tile.y };
            desktop.with_pixels(|pixels| canvas.copy(here, pixels, desktop.size().width, from));
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// One without a window. What it is told is answered here, and `Quit` ends it.
    pub fn pretend() -> Live {
        let (news, told) = channel();
        std::thread::spawn(move || {
            for news in told {
                match news {
                    News::Add(_, done) | News::Remove(_, done) => _ = done.send(()),
                    News::Quit => return,
                }
            }
        });
        Live { window: Window::NONE, news, waker: None }
    }

    #[test]
    fn tiles_lie_side_by_side_with_a_gap() {
        assert_eq!([0, 2, 3].map(tile_of), [(0, 0), (2896, 0), (0, 908)].map(|(x, y)| Rect::new(x, y, 1440, 900)));
    }
}
