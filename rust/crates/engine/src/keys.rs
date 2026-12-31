//! Shortcuts as the numbers that a system gives their keys, ready to be pressed.

use crate::fault::{Result, failed};
use sidedesk_shared::keys::{self, Key};

pub use sidedesk_shared::keys::{ALT, CTRL, ENTER, SHIFT, TAB, WIN};
use sidedesk_shared::keys::{DELETE, INSERT};

/// Keys that are held together, in the order in which they go down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub codes: Vec<u16>,
}

impl Chord {
    /// Puts something into the clipboard: Ctrl with C, X or Insert, or Shift with Delete.
    pub fn copies(&self) -> bool {
        let has = |code: u16| self.codes.contains(&code);
        has(CTRL) && (has(b'C'.into()) || has(b'X'.into()) || has(INSERT)) || has(SHIFT) && has(DELETE)
    }

    /// Takes something out of it: Ctrl with V, or Shift with Insert.
    pub fn pastes(&self) -> bool {
        let has = |code: u16| self.codes.contains(&code);
        has(CTRL) && has(b'V'.into()) || has(SHIFT) && has(INSERT)
    }
}

pub fn no_key<T>(c: char) -> Result<T> {
    failed(format_args!("No key on this keyboard gives \"{c}\". Write it with type."))
}

/// For Windows, which refuses some. `key_of` gives a character's key and whether it takes Shift, Ctrl and Alt.
pub fn chords(text: &str, key_of: impl Fn(char) -> Option<(u16, [bool; 3])>) -> Result<Vec<Chord>> {
    let read = |chord: keys::Chord| {
        if let Some(why) = keys::refusal(&chord) {
            return failed(why);
        }
        let mut codes: Vec<u16> = Vec::new();
        for key in chord.keys {
            match key {
                Key::Named(named) => codes.push(named.code),
                Key::Character(c) => {
                    let Some((code, takes)) = key_of(c) else { return no_key(c) };
                    codes.extend([SHIFT, CTRL, ALT].into_iter().zip(takes).filter(|(_, taken)| *taken).map(|(modifier, _)| modifier));
                    codes.push(code);
                }
            }
        }
        let mut each = Vec::new();
        codes.into_iter().for_each(|code| {
            if !each.contains(&code) {
                each.push(code)
            }
        });
        Ok(Chord { codes: each })
    };
    keys::read(text)?.into_iter().map(read).collect()
}

/// The codes of modifiers such as "ctrl+shift".
pub fn modifiers(names: &str) -> Vec<u16> {
    keys::modifiers(names).into_iter().map(|named| named.code).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Fault;

    /// A part of the American keyboard, and a key of the German one.
    fn keyboard(c: char) -> Option<(u16, [bool; 3])> {
        let plain = |code: u16| Some((code, [false; 3]));
        match c {
            'a'..='z' => plain(c.to_ascii_uppercase() as u16),
            '-' => plain(0xBD),
            '+' => Some((0xBB, [true, false, false])),
            '?' => Some((0xBF, [true, false, false])),
            '@' => Some((0x51, [false, true, true])),
            _ => None,
        }
    }

    fn codes(text: &str) -> Vec<Vec<u16>> {
        chords(text, keyboard).unwrap().into_iter().map(|chord| chord.codes).collect()
    }

    #[test]
    fn chords_become_codes() {
        let a = u16::from(b'A');
        assert_eq!(codes("ctrl+a home A"), [vec![CTRL, a], vec![0x24], vec![a]]);
        assert_eq!(codes("ctrl++ + shift+plus"), [vec![CTRL, SHIFT, 0xBB], vec![SHIFT, 0xBB], vec![SHIFT, 0xBB]]);
        assert_eq!(codes("? shift+? @ minus"), [vec![SHIFT, 0xBF], vec![SHIFT, 0xBF], vec![CTRL, ALT, 0x51], vec![0xBD]]);
        assert_eq!((modifiers("ctrl+Shift+"), modifiers("")), (vec![CTRL, SHIFT], vec![]));
    }

    #[test]
    fn mistakes_are_named() {
        for (text, part) in [("a ctrl+漢", "\"漢\""), ("a hello", "\"hello\""), (" ", "empty"), ("a win+d", "win+d can't")] {
            assert!(matches!(chords(text, keyboard), Err(Fault::Failed(words)) if words.contains(part)), "{text}");
        }
    }

    #[test]
    fn chords_for_the_clipboard_are_known() {
        let one = |text: &str| chords(text, keyboard).unwrap().remove(0);
        for text in ["ctrl+c", "ctrl+x", "ctrl+shift+c", "ctrl+insert", "shift+delete"] {
            assert!(one(text).copies() && !one(text).pastes(), "{text}");
        }
        for text in ["ctrl+v", "ctrl+shift+v", "shift+insert"] {
            assert!(one(text).pastes() && !one(text).copies(), "{text}");
        }
        for text in ["c", "v", "insert", "delete", "alt+c", "ctrl+a"] {
            assert!(!one(text).pastes() && !one(text).copies(), "{text}");
        }
    }
}
