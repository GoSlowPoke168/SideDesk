//! Acting by messages to a window, without the session's mouse and keyboard, so that several desks can work at once. Only where the
//! result is certain to be the same. Once something has been sent, real input never repeats it.

use super::eyes::Eyes;
use super::stage::{Stage, Tile, aim, can_open};
use crate::fault::{Fault, Result, failed, lock};
use crate::keys::{ALT, CTRL, Chord, ENTER, SHIFT, TAB, WIN, modifiers};
use crate::screen::{Actor, Button, Done, Input, Order, Route};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::messages::{self, Message, Posted, WITH_CTRL, WITH_SHIFT};
use sidedesk_win::window::{Facts, Part};
use sidedesk_win::{Point, Size, Window, input, window};

const RESPONDS_MS: u32 = 100;
/// Chromium counts clicks by their time, which Windows gives in steps of 16 ms.
const BETWEEN_CLICKS_MS: u32 = 40;
const BETWEEN_KEYS_MS: u32 = 10;
const NOTCH_MS: u32 = 8;
const CHARACTERS: usize = 4;
const CHARACTERS_PAUSE_MS: u32 = 3;
/// How long a program may leave its messages unread, and another desk may hold a key or button, before this gives up.
const PATIENCE_MS: i64 = 5000;
const HELD_MS: i64 = 20_000;
/// Until it is said that nothing has changed.
const CHANGE_MS: i64 = 400;
const LOOK_MS: u32 = 40;

/// Those of a classic dialog that treat messages as they treat the mouse.
const CONTROLS: [&str; 7] = ["Button", "Edit", "ListBox", "Static", "SysListView32", "SysTabControl32", "SysTreeView32"];
/// The list of files and the tree of folders. What is newer in Explorer takes no mouse messages.
const FOLDERS: [&str; 2] = ["DirectUIHWND", "SysTreeView32"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Dialog,
    Explorer,
    Chromium,
    Console,
}

impl Kind {
    fn of(class: &str) -> Option<Kind> {
        match class {
            "#32770" => Some(Kind::Dialog),
            "CabinetWClass" => Some(Kind::Explorer),
            "Chrome_WidgetWin_1" => Some(Kind::Chromium),
            "ConsoleWindowClass" => Some(Kind::Console),
            _ => None,
        }
    }

    /// The parts of the window that get messages themselves. None: the window as a whole gets them.
    fn parts(self) -> Option<&'static [&'static str]> {
        match self {
            Kind::Dialog => Some(&CONTROLS),
            Kind::Explorer => Some(&FOLDERS),
            Kind::Chromium | Kind::Console => None,
        }
    }

    /// How large a blinking caret is at most, in agents' pixels. The console's is as large as a character.
    fn caret(self) -> Size {
        if self == Kind::Console { Size { width: 10, height: 20 } } else { Size { width: 3, height: 40 } }
    }

    /// Whether the mouse does the same as a message, on a part of this class.
    fn takes_mouse(self, action: &Input, part: &str) -> bool {
        let is_part = self.parts().is_none_or(|parts| parts.contains(&part));
        is_part
            && match action {
                Input::Click { button: Button::Left, count: 1..=3, modifiers, .. } => {
                    // Others ask Windows for the keys, where they aren't down.
                    modifiers.is_empty() || self == Kind::Chromium && with(modifiers).is_some()
                }
                Input::Wheel { sideways, modifiers, .. } => modifiers.is_empty() && self != Kind::Console && (!sideways || self == Kind::Chromium),
                Input::Hover { .. } => self == Kind::Chromium,
                _ => false,
            }
    }

    /// Whether the keyboard does the same as a message, when the part of this class has the focus.
    fn takes_keys(self, action: &Input, chords: &[Chord], part: &str) -> bool {
        match action {
            Input::Text(text) => self.parts().is_none() || part == "Edit" && !text.contains(['\n', '\r', '\t']),
            Input::Keys(_) => {
                (part == "Edit" || self.parts().is_none_or(|parts| parts.contains(&part))) && chords.iter().all(|chord| is_plain(&chord.codes))
            }
            _ => false,
        }
    }
}

/// As mouse messages carry modifiers. None when there is one that they don't know.
fn with(names: &str) -> Option<usize> {
    modifiers(names).into_iter().try_fold(0, |all, code| match code {
        SHIFT => Some(all | WITH_SHIFT),
        CTRL => Some(all | WITH_CTRL),
        _ => None,
    })
}

/// One key alone, and none that changes the state of the keyboard or belongs to Windows.
fn is_plain(codes: &[u16]) -> bool {
    const F10: u16 = 0x79;
    // Backspace, Tab, Enter, Esc; space to the arrows; Insert, Delete; digits; letters; F keys; the characters beside the letters.
    matches!(codes, [0x08 | 0x09 | 0x0D | 0x1B | 0x20..=0x28 | 0x2D | 0x2E | 0x30..=0x39 | 0x41..=0x5A | 0x70..=0x87 | 0xBA..=0xC0 | 0xDB..=0xDF])
        && codes != [F10]
}

/// Why sending stopped.
enum Stop {
    /// The program may not be sent anything, and nothing has reached it.
    Refused,
    Fault(Fault),
}

impl From<Fault> for Stop {
    fn from(fault: Fault) -> Stop {
        Stop::Fault(fault)
    }
}

type Sent = std::result::Result<(), Stop>;

struct Sender<'a> {
    order: &'a Order<'a>,
    /// Something that can have an effect.
    has_sent: bool,
}

impl Sender<'_> {
    fn send(&mut self, message: Message, is_harmless: bool) -> Sent {
        self.wait_until_nothing_is_held()?;
        (self.order.check)()?;
        self.finish(message)?;
        self.has_sent |= !is_harmless;
        Ok(())
    }

    /// What goes down comes up again, whatever has happened meanwhile.
    fn pair(&mut self, [down, up]: [Message; 2]) -> Sent {
        self.send(down, false)?;
        self.finish(up)
    }

    fn finish(&mut self, message: Message) -> Sent {
        let start = ticks();
        loop {
            match messages::post(message) {
                Posted::Yes => return Ok(()),
                Posted::Full if ticks() - start < PATIENCE_MS => sleep(20),
                Posted::No if !self.has_sent => return Err(Stop::Refused),
                _ => return Err(Fault::Failed("The window took no more input before all was done. Look at a screenshot.".into()).into()),
            }
        }
    }

    /// Programs ask Windows whether these are down, and would take them for this desk's.
    fn wait_until_nothing_is_held(&self) -> Sent {
        let start = ticks();
        while is_something_held() {
            (self.order.check)()?;
            if !self.has_sent {
                return Err(Stop::Refused);
            }
            if ticks() - start > HELD_MS {
                return Err(Fault::Failed("Another desktop needed the keyboard before all was done. Look at a screenshot.".into()).into());
            }
            sleep(10);
        }
        Ok(())
    }
}

fn is_something_held() -> bool {
    [SHIFT, CTRL, ALT, WIN].into_iter().any(input::is_down) || is_button_down()
}

fn is_button_down() -> bool {
    input::Button::ALL.into_iter().any(input::is_button_down)
}

impl Stage {
    /// None: nothing has been done, and it has to be real input.
    pub(super) fn quietly(&self, eyes: &Eyes, tile: Tile, action: &Input, chords: &[Chord], order: &Order) -> Result<Option<Done>> {
        let slot = tile.slot;
        if order.actor == Actor::User || order.real {
            return Ok(None);
        }
        // First, since it can wait, and what is found out after it has to be true when the message goes out.
        if let Input::Click { at, button, count, second: false, .. } = action {
            self.clicks(slot, tile.to_screen(*at), *button, *count, false, order)?;
        }
        if is_something_held() {
            return Ok(None);
        }
        // The desk has the real keyboard anyway, or something is open that real input has to deal with.
        let is_free = self.book.slot_of(window::foreground()) != Some(slot) && !lock(&self.lost_menus).contains_key(&slot);
        let Some(front) = self.book.front(slot).filter(|_| is_free && self.book.menus(slot).is_empty()) else { return Ok(None) };
        let Some(kind) = Kind::of(&front.class).filter(|_| !window::is_stretched(front.window)) else { return Ok(None) };
        let Some(attention) = messages::attention(front.window).filter(|attention| !attention.is_busy) else { return Ok(None) };
        let mouse = match action {
            Input::Click { at, .. } | Input::Wheel { at, .. } | Input::Hover { at } => Some(tile.to_screen(*at)),
            _ => None,
        };
        let target = match mouse {
            Some(at) if matches!(action, Input::Click { second: true, .. }) && !self.has_begun_quietly(slot, at) => None,
            Some(at) => mouse_target(kind, action, front.window, at),
            // What was launched last gets the keys, wherever the focus is.
            None if self.book.has_next(slot) => None,
            None => keys_target(kind, action, chords, front.window, attention.focus),
        };
        let Some(target) = target.filter(|target| window::responds(*target, RESPONDS_MS)) else { return Ok(None) };

        let look = (!matches!(action, Input::Hover { .. })).then(|| eyes.pixels(tile.rect)).flatten();
        self.book.acted(slot, can_open(action));
        self.will_open(slot, aim(action, chords));
        // Before anything can open that takes its place.
        if matches!(action, Input::Click { .. }) {
            self.book.take_next(slot);
        }
        self.book.set_front(slot, front.window);
        let mut sender = Sender { order, has_sent: false };
        let result = match action {
            Input::Text(text) => self.send_text(&mut sender, kind, &front, target, text),
            Input::Keys(_) => self.send_keys(&mut sender, kind, &front, target, chords),
            _ => self.send_mouse(&mut sender, tile, target, action, mouse.unwrap_or_default()),
        };
        self.book.acted(slot, can_open(action));
        match result {
            Ok(()) => {}
            Err(Stop::Refused) => return Ok(None),
            Err(Stop::Fault(fault)) => return Err(fault),
        }
        let changed = look.and_then(|before| self.has_changed(eyes, tile, &front, kind, &before));
        Ok(Some(Done { route: Route::InPlace, changed, notice: None }))
    }

    fn send_mouse(&self, sender: &mut Sender, tile: Tile, target: Window, action: &Input, at: Point) -> Sent {
        let Some(client) = messages::to_client(target, at) else { return Err(Stop::Refused) };
        match action {
            Input::Click { count, modifiers, second, .. } => {
                let with = with(modifiers).unwrap_or_default();
                // The first of the second half of a double click is its second one.
                let clicks = if *second { 1..2 } else { 0..*count };
                let first = clicks.start;
                sender.send(messages::moved(target, client, with), true)?;
                for n in clicks {
                    if n > first {
                        sleep(BETWEEN_CLICKS_MS);
                    }
                    sender.pair(messages::click(target, client, with, n % 2 == 1))?;
                }
                self.has_clicked(tile.slot, at, Button::Left, Route::InPlace);
            }
            Input::Wheel { sideways, positive, notches, .. } => {
                sender.send(messages::moved(target, client, 0), true)?;
                for n in 0..*notches {
                    if n > 0 {
                        sleep(NOTCH_MS);
                    }
                    sender.send(messages::notch(target, at, *sideways, *positive), false)?;
                }
            }
            _ => sender.send(messages::moved(target, client, 0), false)?,
        }
        self.pointer_left(tile.slot, at);
        Ok(())
    }

    fn send_keys(&self, sender: &mut Sender, kind: Kind, front: &Facts, target: Window, chords: &[Chord]) -> Sent {
        // The first key can move the focus, as Tab does, or open another window.
        let mut target = target;
        for (n, chord) in chords.iter().enumerate() {
            if n > 0 {
                sleep(BETWEEN_KEYS_MS);
                target = self.still(kind, front, target)?;
            }
            sender.pair(messages::tap(target, chord.codes[0]))?;
        }
        Ok(())
    }

    fn send_text(&self, sender: &mut Sender, kind: Kind, front: &Facts, target: Window, text: &str) -> Sent {
        let mut target = target;
        for (n, c) in text.replace("\r\n", "\n").chars().enumerate() {
            if n > 0 && n % CHARACTERS == 0 {
                sleep(CHARACTERS_PAUSE_MS);
                target = self.still(kind, front, target)?;
            }
            match c {
                '\n' | '\r' => sender.pair(messages::tap(target, ENTER))?,
                '\t' => sender.pair(messages::tap(target, TAB))?,
                c => {
                    for unit in c.encode_utf16(&mut [0; 2]) {
                        sender.send(messages::character(target, *unit), false)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Where the next key goes, as long as that is in the window in which this began.
    fn still(&self, kind: Kind, front: &Facts, target: Window) -> Result<Window> {
        let now = messages::attention(front.window).filter(|_| window::is_enabled(front.window)).and_then(|attention| attention.focus);
        match now {
            Some((focus, class)) if kind.parts().is_none_or(|parts| class == "Edit" || parts.contains(&class.as_str())) => Ok(focus),
            None if kind == Kind::Console && window::exists(front.window) => Ok(target),
            _ => failed("Another window or field took over before all was typed, so the rest was left out. Look at a screenshot."),
        }
    }

    /// Whether something visible has happened in the window, or a list has opened over it. None when that can't be seen.
    fn has_changed(&self, eyes: &Eyes, tile: Tile, front: &Facts, kind: Kind, before: &[u8]) -> Option<bool> {
        let start = ticks();
        let caret = Size { width: kind.caret().width * tile.scale / 100, height: kind.caret().height * tile.scale / 100 };
        loop {
            sleep(LOOK_MS);
            if eyes.differs(tile.rect, front.rect, before, caret)? || !self.book.menus(tile.slot).is_empty() {
                return Some(true);
            }
            if ticks() - start >= CHANGE_MS {
                return Some(false);
            }
        }
    }

    /// The user's pointer while others need the real one. Nothing waits for it.
    pub(super) fn hover_quietly(&self, tile: Tile, at: Point) -> bool {
        let at = tile.spot(Actor::User, at);
        let window = window::at(at);
        let is_right = window::class(window) == "Chrome_WidgetWin_1" && self.book.slot_of(window) == Some(tile.slot) && !is_button_down();
        if !is_right || window::part_at(window, at, RESPONDS_MS) != Some(Part::Inside) {
            return false;
        }
        let is_sent = messages::to_client(window, at).is_some_and(|client| messages::post(messages::moved(window, client, 0)) == Posted::Yes);
        if is_sent {
            self.pointer_left(tile.slot, at);
        }
        is_sent
    }
}

/// The part that the mouse would meet, when a message to it does the same.
fn mouse_target(kind: Kind, action: &Input, front: Window, at: Point) -> Option<Window> {
    if window::at(at) != front {
        return None;
    }
    let part = messages::part_under(at);
    let target = if kind.parts().is_some() { part } else { front };
    let is_right = kind.takes_mouse(action, &window::class(target)) && window::is_enabled(target);
    (is_right && window::part_at(target, at, RESPONDS_MS) == Some(Part::Inside)).then_some(target)
}

/// The part that has the window's focus, when a message to it does the same as a key.
fn keys_target(kind: Kind, action: &Input, chords: &[Chord], front: Window, focus: Option<(Window, String)>) -> Option<Window> {
    // Consoles have no parts, and say nothing of their focus while another window is in front.
    let (target, class) = match focus {
        None if kind == Kind::Console => (front, String::new()),
        focus => focus?,
    };
    kind.takes_keys(action, chords, &class).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::chords;

    fn click(modifiers: &str) -> Input {
        Input::Click { at: Point::default(), button: Button::Left, count: 1, modifiers: modifiers.into(), second: false }
    }

    fn wheel(sideways: bool, modifiers: &str) -> Input {
        Input::Wheel { at: Point::default(), sideways, positive: true, notches: 3, modifiers: modifiers.into() }
    }

    const HOVER: Input = Input::Hover { at: Point { x: 0, y: 0 } };

    #[test]
    fn only_known_windows_get_messages() {
        for class in ["Notepad", "MozillaWindowClass", "ApplicationFrameWindow", "Chrome_WidgetWin_0", ""] {
            assert_eq!(Kind::of(class), None, "{class}");
        }
        assert_eq!(Kind::of("Chrome_WidgetWin_1"), Some(Kind::Chromium));
    }

    #[test]
    fn the_mouse_goes_only_where_it_does_the_same() {
        use Kind::*;
        for (kind, part, clicks, held, turns, aside, hovers) in [
            (Dialog, "Button", true, false, true, false, false),
            (Dialog, "ComboBox", false, false, false, false, false),
            (Dialog, "#32770", false, false, false, false, false),
            (Explorer, "DirectUIHWND", true, false, true, false, false),
            (Explorer, "Microsoft.UI.Content.DesktopChildSiteBridge", false, false, false, false, false),
            (Chromium, "Chrome_WidgetWin_1", true, true, true, true, true),
            (Console, "ConsoleWindowClass", true, false, false, false, false),
        ] {
            assert_eq!(kind.takes_mouse(&click(""), part), clicks, "{part}");
            assert_eq!(kind.takes_mouse(&click("ctrl+shift"), part), held, "{part}");
            assert_eq!(kind.takes_mouse(&wheel(false, ""), part), turns, "{part}");
            assert_eq!(kind.takes_mouse(&wheel(true, ""), part), aside, "{part}");
            assert_eq!(kind.takes_mouse(&HOVER, part), hovers, "{part}");
            assert!(!kind.takes_mouse(&click("alt"), part) && !kind.takes_mouse(&wheel(false, "ctrl"), part), "{part}");
        }
        let other = |button, count| Input::Click { at: Point::default(), button, count, modifiers: String::new(), second: false };
        assert!(!Chromium.takes_mouse(&other(Button::Right, 1), "") && Chromium.takes_mouse(&other(Button::Left, 3), ""));
        let path = vec![Point::default(); 2];
        assert!(!Chromium.takes_mouse(&Input::Drag { path, button: Button::Left, modifiers: String::new() }, ""));
    }

    #[test]
    fn text_goes_only_where_it_does_the_same() {
        let text = |text: &str| Input::Text(text.into());
        for kind in [Kind::Dialog, Kind::Explorer] {
            assert!(kind.takes_keys(&text("größer"), &[], "Edit") && !kind.takes_keys(&text("x"), &[], "DirectUIHWND"));
            assert!(!kind.takes_keys(&text("a\tb"), &[], "Edit") && !kind.takes_keys(&text("a\nb"), &[], "Edit"));
        }
        assert!(Kind::Chromium.takes_keys(&text("a\nb"), &[], "Chrome_WidgetWin_1"));
    }

    #[test]
    fn only_single_plain_keys_go_as_messages() {
        let key_of = |c: char| Some((c.to_ascii_uppercase() as u16, [c.is_ascii_uppercase() || c == '?', false, false]));
        let goes = |keys: &str| Kind::Chromium.takes_keys(&Input::Keys(keys.into()), &chords(keys, key_of).unwrap(), "Chrome_WidgetWin_1");
        for keys in ["enter", "tab tab space", "esc", "a", "f5", "delete", "insert", "pagedown", "7"] {
            assert!(goes(keys), "{keys}");
        }
        for keys in ["ctrl+a", "ctrl+c", "shift+insert", "f10", "menu", "alt+f4", "pause", "tab ctrl+v", "?", "win+r", "shift", "altgr+a"] {
            assert!(!goes(keys), "{keys}");
        }
    }

    #[test]
    fn the_second_click_goes_the_way_of_the_first() {
        let stage = Stage::default();
        let at = Point { x: 300, y: 300 };
        let order = Order { actor: Actor::Agent, real: false, check: &|| Ok(()) };
        stage.has_clicked(1, at, Button::Left, Route::Real);
        assert!(!stage.has_begun_quietly(1, at));
        assert_eq!(stage.clicks(1, at, Button::Left, 1, true, &order).unwrap(), 1, "Windows makes a double click of the two");
        stage.has_clicked(1, at, Button::Left, Route::InPlace);
        assert!(stage.has_begun_quietly(1, at) && !stage.has_begun_quietly(2, at));
        assert_eq!(stage.clicks(1, at, Button::Left, 1, true, &order).unwrap(), 2, "Windows knows nothing of the first one");
    }

    #[test]
    fn keys_need_a_focus_but_a_console_says_nothing_of_it() {
        let target = |kind, focus: Option<(Window, String)>| keys_target(kind, &Input::Text("x".into()), &[], Window(1), focus);
        assert_eq!(target(Kind::Console, None), Some(Window(1)));
        assert_eq!(target(Kind::Chromium, None), None);
        assert_eq!(target(Kind::Dialog, Some((Window(2), "Edit".into()))), Some(Window(2)));
        assert_eq!(target(Kind::Dialog, Some((Window(2), "Button".into()))), None);
    }
}
