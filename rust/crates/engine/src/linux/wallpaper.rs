//! The distro's own wallpaper, fetched once and drawn on each desktop. Kept compressed, since a plain one takes 5 MB.

use super::shell::{self, Shell, finish};
use super::x_background;
use crate::fault::lock;
use sidedesk_shared::{linux_desktop, state, tiling};
use sidedesk_win::Size;
use sidedesk_win::picture::Picture;
use std::error::Error;
use std::fs;
use std::io::{BufWriter, Read};
use std::process::{Child, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

const FETCH: Duration = Duration::from_secs(30);
const DRAW: Duration = Duration::from_secs(10);

/// The desktop's own choice first, then what usually is one. Only JPEG and PNG can be read here.
const FIND: &str = include_str!("wallpaper.sh");

pub struct Wallpaper {
    distro: String,
    jpeg: OnceLock<Option<Vec<u8>>>,
}

type Maybe<T> = Result<T, Box<dyn Error>>;

impl Wallpaper {
    /// Returns at once. A desktop works without a wallpaper, so nothing about it is worth an error.
    pub fn fetch(distro: &str) -> Arc<Wallpaper> {
        let wallpaper = Arc::new(Wallpaper { distro: distro.into(), jpeg: OnceLock::new() });
        let me = wallpaper.clone();
        thread::spawn(move || _ = me.jpeg.set(fetch(&me.distro).ok()));
        wallpaper
    }

    /// Fetches nothing and writes no card.
    #[cfg(test)]
    pub fn none() -> Arc<Wallpaper> {
        Arc::new(Wallpaper { distro: String::new(), jpeg: OnceLock::from(None) })
    }

    /// Returns at once. `id`: the mark of the desktop's processes, which makes the one for this end with it.
    pub fn draw(self: &Arc<Self>, desktop: &Arc<Shell>, id: &str) {
        let (me, desktop, id) = (self.clone(), desktop.clone(), id.to_owned());
        thread::spawn(move || {
            if let Some(jpeg) = me.jpeg.wait() {
                _ = draw(&me.distro, &desktop, &id, jpeg);
            }
        });
    }
}

/// Uses a program that is ended when that takes too long.
fn within<T>(limit: Duration, child: Child, use_it: impl FnOnce(&Mutex<Child>) -> Maybe<T>) -> Maybe<T> {
    let child = Arc::new(Mutex::new(child));
    let (done, waits) = channel::<()>();
    let late = child.clone();
    thread::spawn(move || {
        if waits.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            _ = lock(&late).kill();
        }
    });
    let result = use_it(&child);
    drop(done);
    finish(&mut lock(&child), 2000);
    result
}

fn draw(distro: &str, desktop: &Shell, id: &str, jpeg: &[u8]) -> Maybe<()> {
    // It answers only once it has drawn its plain background, which would otherwise come on top.
    desktop.ask("title", &[]).map_err(|fault| fault.to_string())?;
    let picture = Picture::decode(jpeg)?;
    let pixels = picture.pixels().ok_or("no pixels")?;
    let (mark, address) = (format!("SIDEDESK={id}"), format!("UNIX-CONNECT:{}", desktop.socket));
    let wire = shell::start(distro, &["env", &mark, "socat", "-b", "65536", "-", &address], Stdio::null()).map_err(|fault| fault.to_string())?;
    within(DRAW, wire, |wire| {
        let (mut from, to) = {
            let mut wire = lock(wire);
            (wire.stdout.take().ok_or("no output")?, wire.stdin.take().ok_or("no input")?)
        };
        Ok(x_background::draw(&mut from, &mut BufWriter::with_capacity(65_536, to), &pixels, picture.size())?)
    })
}

fn fetch(distro: &str) -> Maybe<Vec<u8>> {
    let linux = shell::start(distro, &["bash", "-c", &shell::script(FIND)], Stdio::null()).map_err(|fault| fault.to_string())?;
    let file = within(FETCH, linux, |linux| {
        let mut output = {
            let mut linux = lock(linux);
            drop(linux.stdin.take());
            linux.stdout.take().ok_or("no output")?
        };
        let mut file = Vec::new();
        output.read_to_end(&mut file)?;
        Ok(file)
    })?;
    let whole = Picture::decode(&file)?;
    let card = state::data_dir().join(linux_desktop::file_of(distro, "jpg"));
    let temporary = card.with_added_extension("tmp");
    fs::write(&temporary, whole.covering(Size { width: 960, height: 600 })?.jpeg(85)?)?;
    fs::rename(&temporary, &card)?;
    Ok(whole.covering(Size { width: tiling::WIDTH, height: tiling::HEIGHT })?.jpeg(92)?)
}
