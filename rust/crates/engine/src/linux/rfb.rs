//! The viewer's side of VNC (RFB 3.8) over a local pipe, where plain pixels are the quickest. It asks for changes to the picture
//! only while somebody watches, or once for `sync`.

use crate::fault::{lock, wait};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::{Point, Rect, Size};
use std::io::{self, BufReader, Error, ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const ASK_AGAIN_MS: u64 = 150;
/// A program that insists on another resolution isn't fought more often than this, and the picture is taken as it is by then.
const SIZE_AGAIN: Duration = Duration::from_secs(1);
const MOST: usize = 64 << 20;

const RAW: i32 = 0;
const COPY_RECT: i32 = 1;
const CURSOR: i32 = -239;
/// The server ends the connection of a viewer that doesn't know it when a program changes the resolution.
const DESKTOP_SIZE: i32 = -308;
const EXTENDED_CLIPBOARD: i32 = 0xC0A1_E5CE_u32 as i32;

const TEXT: u32 = 1;
const CAPS: u32 = 1 << 24;
const REQUEST: u32 = 1 << 25;
const PEEK: u32 = 1 << 26;
const NOTIFY: u32 = 1 << 27;
const PROVIDE: u32 = 1 << 28;

/// The pointer as a picture: 32 bits a pixel, blue first, with the hot spot that is the place it points at.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PointerImage {
    pub width: i32,
    pub height: i32,
    pub hot_x: i32,
    pub hot_y: i32,
    pub pixels: Vec<u8>,
}

type Changed = Box<dyn Fn(Rect) + Send>;

pub struct Rfb {
    pub size: Size,
    /// None once the desktop is closed.
    output: Mutex<Option<Box<dyn Write + Send>>>,
    /// 32 bits a pixel, blue first, top row first.
    pixels: Mutex<Vec<u8>>,
    pointer: Mutex<Option<Arc<PointerImage>>>,
    watched: AtomicBool,
    /// How often a program has put a text on the clipboard.
    copies: AtomicU64,
    changed: Mutex<Option<Changed>>,
    news: Mutex<News>,
    told: Condvar,
}

#[derive(Default)]
struct News {
    syncs: u32,
    changes: u32,
    closed: bool,
    extended: bool,
    /// What is on the clipboard: our own text, theirs once it was fetched, or neither while theirs has only been announced.
    clipboard: Option<String>,
    theirs: bool,
}

/// What reads for it, on a thread of its own.
pub struct Reader {
    input: Input,
    client: Arc<Rfb>,
    /// How large the server's screen is now, and its number there.
    screen: (Size, u32),
    /// Since when it has a size that a program chose, and when the right one was last asked for.
    wrong: Option<(Instant, Instant)>,
}

struct Input(BufReader<Box<dyn Read + Send>>);

impl Input {
    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.0.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn many(&mut self, count: usize) -> io::Result<Vec<u8>> {
        if count > MOST {
            return Err(Error::other("the display server sent something of a wrong size"));
        }
        let mut bytes = vec![0; count];
        self.0.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn u16(&mut self) -> io::Result<i32> {
        Ok(u16::from_be_bytes(self.take()?).into())
    }

    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_be_bytes(self.take()?))
    }

    /// A text with its length in front.
    fn latin(&mut self) -> io::Result<String> {
        let length = self.u32()? as usize;
        Ok(self.many(length)?.into_iter().map(char::from).collect())
    }
}

/// Returns when both sides have agreed on the picture; nothing is read after that until `Reader::run`.
pub fn open(input: Box<dyn Read + Send>, mut output: Box<dyn Write + Send>) -> io::Result<(Arc<Rfb>, Reader)> {
    let mut input = Input(BufReader::with_capacity(65_536, input));
    let mut send = |message: &[u8]| output.write_all(message).and_then(|()| output.flush());
    let refused = |why: String| Error::other(format!("the display server refused: {why}"));
    if !input.take::<12>()?.starts_with(b"RFB 003.") {
        return Err(Error::other("not a display server"));
    }
    send(b"RFB 003.008\n")?;
    let [count] = input.take()?;
    let kinds = input.many(count.into())?;
    if !kinds.contains(&1) {
        return Err(refused(if kinds.is_empty() { input.latin()? } else { "it asks for a password".into() }));
    }
    send(&[1])?;
    if input.u32()? != 0 {
        return Err(refused(input.latin()?));
    }
    send(&[1])?; // others may look too
    let size = Size { width: input.u16()?, height: input.u16()? };
    input.take::<16>()?;
    input.latin()?;

    send(&[0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0])?;
    let encodings = [COPY_RECT, RAW, CURSOR, DESKTOP_SIZE, EXTENDED_CLIPBOARD];
    let mut message = vec![2, 0, 0, encodings.len() as u8];
    message.extend(encodings.iter().flat_map(|e| e.to_be_bytes()));
    send(&message)?;

    let client = Arc::new(Rfb {
        size,
        output: Mutex::new(Some(output)),
        pixels: Mutex::new(vec![0; (size.width * size.height * 4) as usize]),
        pointer: Mutex::default(),
        watched: AtomicBool::new(false),
        copies: AtomicU64::new(0),
        changed: Mutex::default(),
        news: Mutex::new(News { clipboard: Some(String::new()), ..News::default() }),
        told: Condvar::new(),
    });
    Ok((client.clone(), Reader { input, client, screen: (size, 0), wrong: None }))
}

impl Reader {
    /// Reads until the server goes away.
    pub fn run(mut self) {
        while self.message().is_ok() {}
        lock(&self.client.news).closed = true;
        self.client.told.notify_all();
    }

    fn message(&mut self) -> io::Result<()> {
        match self.input.take()? {
            [0] => self.update(),
            [1] => {
                self.input.take::<3>()?;
                let colours = self.input.u16()? as usize;
                self.input.many(colours * 6).map(drop)
            }
            [2] => Ok(()),
            [3] => {
                self.input.take::<3>()?;
                let length = self.input.u32()? as i32;
                self.cut_text(length)
            }
            [other] => Err(Error::other(format!("unknown message {other}"))),
        }
    }

    fn update(&mut self) -> io::Result<()> {
        self.input.take::<1>()?;
        let (mut sync, mut changed) = (false, false);
        for _ in 0..self.input.u16()? {
            let (x, y, width, height) = (self.input.u16()?, self.input.u16()?, self.input.u16()?, self.input.u16()?);
            let kind = self.input.u32()? as i32;
            if kind == CURSOR {
                self.read_pointer(x, y, width, height)?;
                continue;
            }
            if kind == DESKTOP_SIZE {
                self.read_size(Size { width, height }, y == 0)?;
                continue;
            }
            let part = Rect::new(x, y, width, height);
            self.must_hold(part)?;
            match kind {
                RAW => self.read_pixels(part)?,
                COPY_RECT => {
                    let from = Rect::new(self.input.u16()?, self.input.u16()?, width, height);
                    self.must_hold(from)?;
                    // After a change of size everything is sent anew, so nothing is missed.
                    if self.client.seen_of(from) == from && self.client.seen_of(part) == part {
                        self.client.copy(from, part);
                    }
                }
                _ => return Err(Error::other(format!("unknown picture format {kind}"))),
            }
            sync |= x == 0 && y == 0;
            if width * height <= 1 {
                continue;
            }
            // A blinking caret isn't something that still happens.
            changed |= width > 3 || height > 40;
            let seen = self.client.seen_of(part);
            if let Some(tell) = &*lock(&self.client.changed)
                && !seen.is_empty()
            {
                tell(seen);
            }
        }
        sync &= self.has_right_size()?;
        let mut news = lock(&self.client.news);
        news.syncs = news.syncs.wrapping_add(sync.into());
        news.changes = news.changes.wrapping_add(changed.into());
        drop(news);
        self.client.told.notify_all();
        if self.client.watched.load(SeqCst) {
            self.client.ask(true, self.client.size)?;
        }
        Ok(())
    }

    /// Several rows at a time, and never waiting for the pipe while the picture is locked.
    fn read_pixels(&mut self, part: Rect) -> io::Result<()> {
        let row = part.width as usize * 4;
        if row == 0 {
            return Ok(());
        }
        let seen = self.client.seen_of(part);
        let kept = seen.width as usize * 4;
        let mut some = vec![0; (65_536 / row).clamp(1, part.height.max(1) as usize) * row];
        let mut y = 0;
        while y < part.height {
            let rows = ((part.height - y) as usize * row).min(some.len());
            self.input.0.read_exact(&mut some[..rows])?;
            let mut pixels = lock(&self.client.pixels);
            for line in some[..rows].chunks(row) {
                if y < seen.height && kept > 0 {
                    let at = self.client.at(part.x, part.y + y);
                    pixels[at..at + kept].copy_from_slice(&line[..kept]);
                }
                y += 1;
            }
        }
        Ok(())
    }

    fn read_size(&mut self, size: Size, is_done: bool) -> io::Result<()> {
        let [screens, ..] = self.input.take::<4>()?;
        let screens = self.input.many(usize::from(screens) * 16)?;
        // Otherwise it only says that a wish was refused.
        if is_done {
            let number = screens.first_chunk().map_or(0, |number| u32::from_be_bytes(*number));
            self.screen = (size, number);
        }
        Ok(())
    }

    /// Asks for the right size when a program has changed it. True also when that has not helped for a while.
    fn has_right_size(&mut self) -> io::Result<bool> {
        let (size, number) = self.screen;
        if size == self.client.size {
            self.wrong = None;
            return Ok(true);
        }
        let now = Instant::now();
        let (since, asked) = self.wrong.unzip();
        if asked.is_none_or(|asked| now - asked >= SIZE_AGAIN) {
            self.client.ask_for_size(number)?;
            self.wrong = Some((since.unwrap_or(now), now));
        }
        Ok(since.is_some_and(|since| now - since >= SIZE_AGAIN))
    }

    /// Between two changes of size the server's screen can be larger than the picture.
    fn must_hold(&self, part: Rect) -> io::Result<()> {
        let (size, _) = self.screen;
        let holds = part.x + part.width <= size.width && part.y + part.height <= size.height;
        if holds { Ok(()) } else { Err(Error::other("a picture outside the screen")) }
    }

    fn read_pointer(&mut self, hot_x: i32, hot_y: i32, width: i32, height: i32) -> io::Result<()> {
        let (across, stride) = (width as usize, (width as usize).div_ceil(8));
        let mut pixels = self.input.many(across * height as usize * 4)?;
        let mask = self.input.many(stride * height as usize)?;
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % across, i / across);
            let is_solid = mask[y * stride + x / 8] >> (7 - x % 8) & 1 != 0;
            *pixel = if is_solid { [pixel[0], pixel[1], pixel[2], 255] } else { [0; 4] };
        }
        *lock(&self.client.pointer) = Some(Arc::new(PointerImage { width, height, hot_x, hot_y, pixels }));
        Ok(())
    }

    /// Text comes as Latin-1, or with a negative length as the extension that carries Unicode, packed and only when asked for.
    fn cut_text(&mut self, length: i32) -> io::Result<()> {
        let client = self.client.clone();
        let data = self.input.many(length.unsigned_abs() as usize)?;
        if length >= 0 {
            let mut news = lock(&client.news);
            if !news.extended {
                client.copies.fetch_add(1, SeqCst);
                (news.clipboard, news.theirs) = (Some(data.into_iter().map(char::from).collect()), true);
            }
            return Ok(());
        }
        let Some((flags, data)) = data.split_first_chunk() else { return Err(Error::other("a clipboard of a wrong size")) };
        let flags = u32::from_be_bytes(*flags);
        let has = |flag| flags & flag != 0;
        match () {
            () if has(CAPS) => {
                lock(&client.news).extended = true;
                client.tell_clipboard(CAPS | REQUEST | PEEK | NOTIFY | PROVIDE | TEXT, &[0; 4])
            }
            () if has(REQUEST) => {
                let ours = Some(lock(&client.news)).filter(|n| !n.theirs).and_then(|n| n.clipboard.clone());
                ours.map_or(Ok(()), |ours| client.tell_clipboard(PROVIDE | TEXT, &pack(&ours)))
            }
            () if has(PEEK) => {
                let any = Some(lock(&client.news)).is_some_and(|n| !n.theirs && n.clipboard.as_ref().is_some_and(|c| !c.is_empty()));
                client.tell_clipboard(NOTIFY | if any { TEXT } else { 0 }, &[])
            }
            () if has(NOTIFY) => {
                let mut news = lock(&client.news);
                // Nothing announced while the text is ours only says that nobody else has any.
                if has(TEXT) {
                    client.copies.fetch_add(1, SeqCst);
                    (news.clipboard, news.theirs) = (None, true);
                } else if news.theirs {
                    news.clipboard = Some(String::new());
                }
                Ok(())
            }
            () if has(PROVIDE) && has(TEXT) => {
                let text = unpack(data)?;
                let mut news = lock(&client.news);
                (news.clipboard, news.theirs) = (Some(text), true);
                client.told.notify_all();
                Ok(())
            }
            () => Ok(()),
        }
    }
}

impl Rfb {
    // ---- picture ----

    pub fn on_change(&self, changed: Option<Changed>) {
        *lock(&self.changed) = changed;
    }

    pub fn watch(&self, watched: bool) {
        if !self.watched.swap(watched, SeqCst) && watched {
            _ = self.ask(true, self.size);
        }
    }

    pub fn pointer(&self) -> Option<Arc<PointerImage>> {
        lock(&self.pointer).clone()
    }

    /// While this runs, nothing is added to the picture.
    pub fn with_pixels<T>(&self, use_them: impl FnOnce(&[u8]) -> T) -> T {
        use_them(&lock(&self.pixels))
    }

    fn ask(&self, changes_only: bool, size: Size) -> io::Result<()> {
        let [width, height] = [size.width, size.height].map(|n| (n as u16).to_be_bytes());
        self.send(&[3, changes_only.into(), 0, 0, 0, 0, width[0], width[1], height[0], height[1]])
    }

    /// Waits until the picture is as it is now. False when nothing but a caret had changed. A request for changes stays unanswered while
    /// there are none, so one pixel that is sent in any case goes with it.
    pub fn sync(&self, timeout_ms: i64) -> io::Result<bool> {
        let mut news = lock(&self.news);
        let (syncs, changes) = (news.syncs, news.changes);
        let until = ticks() + timeout_ms;
        while news.syncs == syncs {
            if news.closed {
                return Err(closed());
            }
            if ticks() >= until {
                return Err(Error::new(ErrorKind::TimedOut, "the Linux desktop did not answer"));
            }
            // The server can let a request lie that came while it was sending a large picture, until the next one.
            self.ask(true, self.size)?;
            self.ask(false, Size { width: 1, height: 1 })?;
            news = wait(&self.told, news, ASK_AGAIN_MS);
        }
        Ok(news.changes != changes)
    }

    /// Waits until nothing has changed for a moment, but not for long: some pictures never rest.
    pub fn settle(&self, quiet_ms: i64, most_ms: i64) -> io::Result<()> {
        const ANSWER_MS: i64 = 3000;
        let start = ticks();
        self.sync(ANSWER_MS)?;
        let mut quiet = ticks();
        while ticks() - quiet < quiet_ms && ticks() - start < most_ms {
            sleep(30);
            if self.sync(ANSWER_MS)? {
                quiet = ticks();
            }
        }
        Ok(())
    }

    fn at(&self, x: i32, y: i32) -> usize {
        (y * self.size.width + x) as usize * 4
    }

    /// The part of it that is in the picture.
    fn seen_of(&self, part: Rect) -> Rect {
        let (right, bottom) = (part.right().min(self.size.width), part.bottom().min(self.size.height));
        Rect::new(part.x, part.y, (right - part.x).max(0), (bottom - part.y).max(0))
    }

    /// One screen, as large as the picture.
    fn ask_for_size(&self, number: u32) -> io::Result<()> {
        let [width, height] = [self.size.width, self.size.height].map(|n| (n as u16).to_be_bytes());
        let size = [width, height].concat();
        self.send(&[&[251, 0], &size[..], &[1, 0], &number.to_be_bytes(), &[0; 4], &size, &[0; 4]].concat())
    }

    fn copy(&self, from: Rect, to: Rect) {
        let mut pixels = lock(&self.pixels);
        let row = to.width as usize * 4;
        for i in 0..to.height {
            // Down the screen starts at the bottom, so that no row is overwritten before it is read.
            let line = if from.y < to.y { to.height - 1 - i } else { i };
            let source = self.at(from.x, from.y + line);
            pixels.copy_within(source..source + row, self.at(to.x, to.y + line));
        }
    }

    // ---- input ----

    /// `buttons`: left 1, middle 2, right 4, wheel up 8, down 16, left 32, right 64.
    pub fn move_to(&self, at: Point, buttons: u8) -> io::Result<()> {
        let [x, y] = [at.x, at.y].map(|n| (n as u16).to_be_bytes());
        self.send(&[5, buttons, x[0], x[1], y[0], y[1]])
    }

    pub fn key(&self, keysym: u32, down: bool) -> io::Result<()> {
        let [a, b, c, d] = keysym.to_be_bytes();
        self.send(&[4, down.into(), 0, 0, a, b, c, d])
    }

    // ---- clipboard ----

    pub fn read_clipboard(&self, timeout_ms: i64) -> io::Result<String> {
        let mut news = lock(&self.news);
        if news.clipboard.is_none() {
            self.tell_clipboard(REQUEST | TEXT, &[])?;
            let until = ticks() + timeout_ms;
            while news.clipboard.is_none() && !news.closed && ticks() < until {
                news = wait(&self.told, news, 100);
            }
        }
        Ok(news.clipboard.clone().unwrap_or_default())
    }

    pub fn copies(&self) -> u64 {
        self.copies.load(SeqCst)
    }

    pub fn write_clipboard(&self, text: &str) -> io::Result<()> {
        let extended = {
            let mut news = lock(&self.news);
            (news.clipboard, news.theirs) = (Some(text.into()), false);
            news.extended
        };
        if extended {
            return self.tell_clipboard(NOTIFY | if text.is_empty() { 0 } else { TEXT }, &[]);
        }
        let latin: Vec<u8> = text.replace("\r\n", "\n").chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
        self.send(&[&[6, 0, 0, 0], &(latin.len() as u32).to_be_bytes()[..], &latin].concat())
    }

    fn tell_clipboard(&self, flags: u32, data: &[u8]) -> io::Result<()> {
        let length = -(data.len() as i32 + 4);
        self.send(&[&[6, 0, 0, 0], &length.to_be_bytes()[..], &flags.to_be_bytes(), data].concat())
    }

    // ---- wire ----

    fn send(&self, message: &[u8]) -> io::Result<()> {
        let mut output = lock(&self.output);
        let output = output.as_mut().ok_or_else(closed)?;
        output.write_all(message)?;
        output.flush()
    }

    /// The server then ends the connection.
    pub fn close(&self) {
        lock(&self.output).take();
    }
}

fn closed() -> Error {
    Error::new(ErrorKind::BrokenPipe, "the desktop was closed")
}

fn pack(text: &str) -> Vec<u8> {
    let text = text.replace("\r\n", "\n").replace('\n', "\r\n") + "\0";
    miniz_oxide::deflate::compress_to_vec_zlib(&[&(text.len() as u32).to_be_bytes()[..], text.as_bytes()].concat(), 1)
}

fn unpack(packed: &[u8]) -> io::Result<String> {
    // The server doesn't end the stream, which counts as an error here though all of it has arrived.
    let data = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, MOST).unwrap_or_else(|unfinished| unfinished.output);
    let Some((size, text)) = data.split_first_chunk() else { return Err(Error::other("a clipboard that can't be read")) };
    let text = &text[..text.len().min(u32::from_be_bytes(*size) as usize)];
    Ok(String::from_utf8_lossy(text).trim_end_matches('\0').replace("\r\n", "\n"))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{PipeReader, PipeWriter, pipe};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    pub const SIZE: Size = Size { width: 8, height: 6 };
    const ALL: [u8; 10] = [3, 1, 0, 0, 0, 0, 0, 8, 0, 6];
    const ONE: [u8; 10] = [3, 0, 0, 0, 0, 0, 0, 1, 0, 1];

    /// The other side.
    pub struct Server {
        to_client: Option<PipeWriter>,
        from_client: PipeReader,
    }

    impl Server {
        pub fn start(size: Size) -> (Arc<Rfb>, Server) {
            let ((client_reads, to_client), (from_client, client_writes)) = (pipe().unwrap(), pipe().unwrap());
            let mut server = Server { to_client: Some(to_client), from_client };
            let opened = thread::spawn(|| open(Box::new(client_reads), Box::new(client_writes)).unwrap());
            server.say(b"RFB 003.008\n");
            assert_eq!(server.hear::<12>(), *b"RFB 003.008\n");
            server.say(&[1, 1]);
            assert_eq!(server.hear(), [1]);
            server.say(&[0; 4]);
            assert_eq!(server.hear(), [1]);
            server.say(&[size.width as u16, size.height as u16].map(u16::to_be_bytes).concat());
            server.say(&[&[0; 16][..], &[0, 0, 0, 4], b"test"].concat());
            assert_eq!(server.hear::<20>()[4..17], [32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0]);
            assert_eq!(server.hear(), [2, 0, 0, 5]);
            server.hear::<20>();
            let (client, reader) = opened.join().unwrap();
            thread::spawn(|| reader.run());
            (client, server)
        }

        fn say(&mut self, bytes: &[u8]) {
            self.to_client.as_mut().unwrap().write_all(bytes).unwrap();
        }

        pub fn hear<const N: usize>(&mut self) -> [u8; N] {
            let mut bytes = [0; N];
            self.from_client.read_exact(&mut bytes).unwrap();
            bytes
        }

        /// Answers by itself from now on, with a picture in which nothing changes, and writes down the input: buttons, x and y, or a
        /// key and whether it went down.
        pub fn serve(mut self) -> Arc<Mutex<Vec<(u32, i32, i32)>>> {
            let heard = Arc::new(Mutex::new(Vec::new()));
            let log = heard.clone();
            thread::spawn(move || {
                let mut kind = [0];
                while self.from_client.read_exact(&mut kind).is_ok() {
                    match kind[0] {
                        3 => {
                            if self.hear::<9>()[0] == 0 {
                                self.update(&[corner(0)]);
                            }
                        }
                        4 => {
                            let [down, _, _, a, b, c, d] = self.hear();
                            lock(&log).push((u32::from_be_bytes([a, b, c, d]), down.into(), -1));
                        }
                        5 => {
                            let [buttons, a, b, c, d] = self.hear();
                            lock(&log).push((buttons.into(), u16::from_be_bytes([a, b]).into(), u16::from_be_bytes([c, d]).into()));
                        }
                        6 => {
                            let [_, _, _, a, b, c, d] = self.hear();
                            for _ in 0..u32::from_be_bytes([a, b, c, d]) {
                                self.hear::<1>();
                            }
                        }
                        other => panic!("message {other}"),
                    }
                }
            });
            heard
        }

        fn hear_clipboard(&mut self) -> (u32, Vec<u8>) {
            let [kind, _, _, _, a, b, c, d, e, f, g, h] = self.hear();
            assert_eq!(kind, 6);
            let mut data = vec![0; (-i32::from_be_bytes([a, b, c, d]) - 4) as usize];
            self.from_client.read_exact(&mut data).unwrap();
            (u32::from_be_bytes([e, f, g, h]), data)
        }

        fn say_clipboard(&mut self, flags: u32, data: &[u8]) {
            let length = -(data.len() as i32 + 4);
            self.say(&[&[3, 0, 0, 0], &length.to_be_bytes()[..], &flags.to_be_bytes(), data].concat());
        }

        fn update(&mut self, parts: &[(Rect, i32, Vec<u8>)]) {
            let mut message = vec![0, 0, 0, parts.len() as u8];
            for (part, kind, data) in parts {
                message.extend([part.x, part.y, part.width, part.height].iter().flat_map(|n| (*n as u16).to_be_bytes()));
                message.extend(kind.to_be_bytes());
                message.extend(data);
            }
            self.say(&message);
        }

        /// The client asks for the picture as it is now.
        fn asked(&mut self, client: &Arc<Rfb>) -> mpsc::Receiver<io::Result<bool>> {
            let (tell, told) = mpsc::channel();
            let client = client.clone();
            thread::spawn(move || _ = tell.send(client.sync(3000)));
            assert_eq!((self.hear(), self.hear()), (ALL, ONE));
            told
        }
    }

    fn filled(pixels: usize, value: u8) -> Vec<u8> {
        vec![value; pixels * 4]
    }

    fn corner(value: u8) -> (Rect, i32, Vec<u8>) {
        (Rect::new(0, 0, 1, 1), RAW, filled(1, value))
    }

    fn pixel(client: &Rfb, x: usize, y: usize) -> u8 {
        client.with_pixels(|pixels| pixels[(y * SIZE.width as usize + x) * 4])
    }

    const SOON: Duration = Duration::from_secs(5);

    #[test]
    fn parts_and_whole_rows_are_drawn() {
        let (client, mut server) = Server::start(SIZE);
        let sync = server.asked(&client);
        server.update(&[(Rect::new(0, 1, 8, 1), RAW, filled(8, 7)), (Rect::new(2, 3, 2, 2), RAW, filled(4, 9)), corner(1)]);
        assert!(sync.recv_timeout(SOON).unwrap().unwrap());
        assert_eq!([(0, 1), (7, 1), (2, 3), (3, 4), (4, 3), (0, 0)].map(|(x, y)| pixel(&client, x, y)), [7, 7, 9, 9, 0, 1]);
        // An update that was on its way does not end the wait, and one pixel alone is no change.
        let sync = server.asked(&client);
        server.update(&[(Rect::new(3, 3, 4, 2), RAW, filled(8, 5))]);
        assert!(sync.recv_timeout(Duration::from_millis(80)).is_err());
        server.update(&[corner(0)]);
        assert!(sync.recv_timeout(SOON).unwrap().unwrap());
        let (again, mut server) = Server::start(SIZE);
        let sync = server.asked(&again);
        server.update(&[(Rect::new(5, 0, 2, 5), RAW, filled(10, 8)), corner(0)]);
        assert!(!sync.recv_timeout(SOON).unwrap().unwrap(), "a caret, which is drawn all the same");
        assert_eq!(pixel(&again, 6, 4), 8);
    }

    /// What the server says about its size: why, whether that went well, and its one screen, number 7.
    fn size(why: i32, status: i32, width: i32, height: i32) -> (Rect, i32, Vec<u8>) {
        (Rect::new(why, status, width, height), DESKTOP_SIZE, [&[1, 0, 0, 0, 0, 0, 0, 7][..], &[0; 12]].concat())
    }

    const RIGHT_SIZE: [u8; 24] = [251, 0, 0, 8, 0, 6, 1, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 8, 0, 6, 0, 0, 0, 0];

    #[test]
    fn another_resolution_is_undone_and_no_picture_of_it_is_taken() {
        for (width, height) in [(4, 3), (16, 12)] {
            let (client, mut server) = Server::start(SIZE);
            let sync = server.asked(&client);
            server.update(&[size(0, 0, 8, 6), corner(1)]);
            assert!(!sync.recv_timeout(SOON).unwrap().unwrap(), "that was no other one");
            let sync = server.asked(&client);
            server.update(&[size(0, 0, width, height)]);
            assert_eq!(server.hear(), RIGHT_SIZE);
            let all = (width * height) as usize;
            server.update(&[(Rect::new(0, 0, width, height), RAW, filled(all, 3))]);
            assert!(sync.recv_timeout(Duration::from_millis(80)).is_err());
            server.update(&[size(1, 0, 8, 6)]);
            server.update(&[(Rect::new(0, 0, 8, 6), RAW, filled(48, width as u8))]);
            assert!(sync.recv_timeout(SOON).unwrap().unwrap());
            assert_eq!([(0, 0), (7, 5)].map(|(x, y)| pixel(&client, x, y)), [width as u8; 2]);
        }
    }

    #[test]
    fn a_program_that_insists_on_its_resolution_gets_a_picture_all_the_same() {
        let (client, mut server) = Server::start(SIZE);
        let sync = server.asked(&client);
        server.update(&[size(0, 0, 16, 3)]);
        assert_eq!(server.hear(), RIGHT_SIZE);
        server.update(&[size(1, 1, 8, 6), (Rect::new(6, 0, 4, 3), RAW, filled(12, 5))]);
        assert_eq!((pixel(&client, 0, 1), sync.recv_timeout(SIZE_AGAIN).is_err()), (0, true));
        server.update(&[corner(2)]);
        assert!(sync.recv_timeout(SOON).unwrap().unwrap());
        assert_eq!([(7, 2), (0, 0), (0, 3)].map(|(x, y)| pixel(&client, x, y)), [5, 2, 0]);
    }

    #[test]
    fn a_part_that_overlaps_itself_is_moved() {
        for (from, to) in [(0, 1), (1, 0)] {
            let (client, mut server) = Server::start(SIZE);
            let sync = server.asked(&client);
            server.update(&[(Rect::new(0, 0, 8, 6), RAW, (1..=6).flat_map(|y| filled(8, y)).collect())]);
            assert!(sync.recv_timeout(SOON).unwrap().unwrap());
            let sync = server.asked(&client);
            server.update(&[(Rect::new(0, to, 8, 5), COPY_RECT, vec![0, 0, 0, from as u8]), corner(99)]);
            assert!(sync.recv_timeout(SOON).unwrap().unwrap());
            let rows: Vec<u8> = (0..5).map(|y| pixel(&client, 1, y + to as usize)).collect();
            assert_eq!(rows, (0..5).map(|y| y + from as u8 + 1).collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_pointer_is_kept_apart_from_the_picture() {
        let (client, mut server) = Server::start(SIZE);
        let sync = server.asked(&client);
        // Two pixels wide: the mask has the left one only.
        server.update(&[(Rect::new(1, 0, 2, 1), CURSOR, vec![1, 2, 3, 0, 4, 5, 6, 0, 0x80]), corner(0)]);
        assert!(!sync.recv_timeout(SOON).unwrap().unwrap());
        let expected = PointerImage { width: 2, height: 1, hot_x: 1, hot_y: 0, pixels: vec![1, 2, 3, 255, 0, 0, 0, 0] };
        assert_eq!(client.pointer().as_deref(), Some(&expected));
    }

    #[test]
    fn changes_are_asked_for_only_while_someone_watches() {
        let (client, mut server) = Server::start(SIZE);
        let (tell, told) = mpsc::channel();
        client.on_change(Some(Box::new(move |part| _ = tell.send(part))));
        client.watch(true);
        assert_eq!(server.hear(), ALL);
        let part = Rect::new(3, 3, 2, 2);
        server.update(&[(part, RAW, filled(4, 5))]);
        assert_eq!((server.hear(), told.recv_timeout(SOON)), (ALL, Ok(part)));
        client.watch(false);
        server.update(&[(part, RAW, filled(4, 6))]);
        told.recv_timeout(SOON).unwrap();
        // The next thing it says is about something else.
        thread::sleep(Duration::from_millis(50));
        client.move_to(Point { x: 300, y: 2 }, 1).unwrap();
        assert_eq!(server.hear(), [5, 1, 1, 44, 0, 2]);
    }

    #[test]
    fn a_request_that_lies_is_sent_again_and_a_server_that_goes_away_is_an_error() {
        let (client, mut server) = Server::start(SIZE);
        let sync = server.asked(&client);
        assert_eq!((server.hear(), server.hear()), (ALL, ONE));
        server.update(&[corner(0)]);
        assert!(!sync.recv_timeout(SOON).unwrap().unwrap());
        let (client, mut server) = Server::start(SIZE);
        let sync = server.asked(&client);
        server.to_client = None;
        assert_eq!(sync.recv_timeout(SOON).unwrap().unwrap_err().to_string(), "the desktop was closed");
        client.close();
        assert!(client.key(1, true).is_err());
    }

    #[test]
    fn any_text_goes_both_ways_on_the_clipboard() {
        let text = "héllo €漢\nsecond 😀";
        let (client, mut server) = Server::start(SIZE);
        server.say_clipboard(0x1F00_0001, &[0; 4]);
        assert_eq!(server.hear_clipboard().0, 0x1F00_0001);

        client.write_clipboard(text).unwrap();
        assert_eq!(server.hear_clipboard().0, 0x0800_0001);
        server.say_clipboard(0x0200_0001, &[]);
        let (flags, data) = server.hear_clipboard();
        assert_eq!((flags, unpack(&data).unwrap().as_str()), (0x1000_0001, text));
        assert_eq!((client.read_clipboard(2000).unwrap().as_str(), client.copies()), (text, 0));

        server.say_clipboard(0x0800_0001, &[]);
        thread::sleep(Duration::from_millis(80));
        let reading = client.clone();
        let read = thread::spawn(move || reading.read_clipboard(5000).unwrap());
        assert_eq!(server.hear_clipboard().0, 0x0200_0001);
        // As the server sends it: the stream has no end.
        let whole = pack(&format!("other {text}"));
        server.say_clipboard(0x1000_0001, &whole[..whole.len() - 4]);
        assert_eq!((read.join().unwrap(), client.copies()), (format!("other {text}"), 1));
    }
}
