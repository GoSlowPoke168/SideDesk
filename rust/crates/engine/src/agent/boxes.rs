//! Text put straight into a program's text box. Windows 11's Notepad loses typed letters when the keyboard leaves it too early, and
//! takes no letters as messages while another desk is in front.

use super::stage::Stage;
use super::turn::Aim;
use crate::fault::{Result, failed, lock};
use crate::screen::{Actor, Done, Input, Order, Route};
use sidedesk_win::clock::{sleep, ticks};
use sidedesk_win::text_box::{self, Put};
use sidedesk_win::{Window, messages, reading, window};

/// A window that has just opened or come to the front gives the keyboard on to its text box.
const FOCUS_MS: i64 = 300;
/// How long the program may take for a text, and more for each character.
const PUT_MS: u32 = 5000;
const CHARACTER_MS: u32 = 1;
const UNSURE: &str = "Not all of the text may be there. Take a screenshot to see before you type any of it again.";

/// The text box that had the keyboard when the desk's input had been read. Windows doesn't tell that of a window behind others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TextBox {
    top: Window,
    part: Window,
}

/// Others could mean something else by Enter, as chats do.
fn has_text_box(top: &str) -> bool {
    top == "Notepad"
}

fn is_text_box(top: &str, part: &str) -> bool {
    has_text_box(top) && part == "RichEditD2DPT"
}

/// The text, when it may go into a text box at once.
pub(super) fn text_to_put<'a>(input: &'a Input, order: &Order) -> Option<&'a str> {
    match input {
        Input::Text(text) if order.actor == Actor::Agent && !order.real && text_box::fits(text) => Some(text),
        _ => None,
    }
}

/// None: nothing has been done, so it can be typed.
fn answer(put: Put) -> Result<Option<Done>> {
    let notice = match put {
        Put::Nothing => return Ok(None),
        Put::Late => return failed("The program is busy, and the text may still arrive. Look at a screenshot before you type it again."),
        Put::All => None,
        Put::Unsure => Some(UNSURE.to_owned()),
    };
    Ok(Some(Done { route: Route::InPlace, changed: Some(true), notice }))
}

impl Stage {
    /// Whether the desk's next text could go into a text box, once it is known that this has the focus.
    pub(super) fn has_text_box(&self, slot: i32) -> bool {
        self.book.front(slot).is_some_and(|front| has_text_box(&front.class))
    }

    /// Only while the desk has the keyboard and its program has read its input.
    pub(super) fn note_text_box(&self, slot: i32) {
        if let Some(text_box) = self.text_box_with_keys(slot) {
            lock(&self.text_boxes).insert(slot, text_box);
        }
    }

    fn text_box_with_keys(&self, slot: i32) -> Option<TextBox> {
        let (top, part) = (window::foreground(), reading::with_keys());
        let is_right = is_text_box(&window::class(top), &window::class(part)) && self.book.slot_of(top) == Some(slot);
        is_right.then_some(TextBox { top, part })
    }

    /// Without a turn, while other desks use the keyboard.
    pub(super) fn put_quietly(&self, slot: i32, text: &str, order: &Order) -> Result<Option<Done>> {
        let Some(text_box) = lock(&self.text_boxes).get(&slot).copied() else { return Ok(None) };
        let is_front =
            self.book.front(slot).is_some_and(|front| front.window == text_box.top && is_text_box(&front.class, &window::class(text_box.part)));
        let has_lost = lock(&self.lost_menus).contains_key(&slot);
        let is_free = !has_lost && !self.book.has_next(slot) && !lock(&self.slow).contains(&slot);
        // Something in the window can have taken the focus by itself.
        let has_focus = window::foreground() != text_box.top || reading::with_keys() == text_box.part;
        if !is_front || !is_free || !has_focus {
            return Ok(None);
        }
        self.book.acted(slot, false);
        self.will_open(slot, Some(Aim::Other));
        self.book.set_front(slot, text_box.top);
        self.put(slot, text_box, text, order)
    }

    /// Within the turn, when the program has read what the desk sent before.
    pub(super) fn put_in_turn(&self, slot: i32, text: &str, order: &Order) -> Result<Option<Done>> {
        self.go_to_new_window(slot);
        self.keep_keyboard(slot, false)?;
        let start = ticks();
        while self.has_text_box(slot) && reading::with_keys() == window::foreground() && ticks() - start < FOCUS_MS {
            sleep(10);
        }
        match self.text_box_with_keys(slot) {
            Some(text_box) => self.put(slot, text_box, text, order),
            None => Ok(None),
        }
    }

    fn put(&self, slot: i32, text_box: TextBox, text: &str, order: &Order) -> Result<Option<Done>> {
        let TextBox { top, part } = text_box;
        let is_busy = messages::attention(top).is_none_or(|attention| attention.is_busy) || !self.book.menus(slot).is_empty();
        if is_busy || !text_box::takes_text(part, top) {
            return Ok(None);
        }
        (order.check)()?;
        let done = answer(text_box::put(part, text, PUT_MS + CHARACTER_MS * text.len() as u32));
        if matches!(done, Ok(Some(_))) {
            lock(&self.text_boxes).insert(slot, text_box);
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENT: Order = Order { actor: Actor::Agent, real: false, check: &|| Ok(()) };

    #[test]
    fn only_notepads_own_text_box_is_known() {
        assert!(is_text_box("Notepad", "RichEditD2DPT"));
        for (top, part) in
            [("Notepad", "Windows.UI.Input.InputSite.WindowClass"), ("Notepad", "Notepad"), ("Chat", "RichEditD2DPT"), ("Notepad", "Edit")]
        {
            assert!(!is_text_box(top, part), "{top} {part}");
        }
    }

    #[test]
    fn the_user_and_real_input_type() {
        let text = |text: &str| Input::Text(text.into());
        assert_eq!(text_to_put(&text("\nä\tb\r\n"), &AGENT), Some("\nä\tb\r\n"));
        assert_eq!(text_to_put(&text("a"), &Order { real: true, ..AGENT }), None);
        assert_eq!(text_to_put(&text("a"), &Order { actor: Actor::User, ..AGENT }), None);
        for input in [text(""), text("a\u{8}"), text("\u{1b}[A"), Input::Keys("a".into())] {
            assert_eq!(text_to_put(&input, &AGENT), None);
        }
    }

    #[test]
    fn nothing_is_typed_twice() {
        assert!(answer(Put::Nothing).unwrap().is_none());
        assert!(answer(Put::Late).is_err());
        assert_eq!([Put::All, Put::Unsure].map(|put| answer(put).unwrap().unwrap().notice.is_some()), [false, true]);
    }

    #[test]
    fn a_box_counts_only_while_its_window_is_in_front() {
        sidedesk_win::leave_session_alone();
        let stage = Stage::default();
        assert!(stage.put_quietly(1, "a", &AGENT).unwrap().is_none(), "nothing is known of a box");
        lock(&stage.text_boxes).insert(1, TextBox { top: Window(7), part: Window(8) });
        assert!(stage.put_quietly(1, "a", &AGENT).unwrap().is_none(), "the desk has no such window");
        stage.forget(1);
        assert!(lock(&stage.text_boxes).is_empty());
    }
}
