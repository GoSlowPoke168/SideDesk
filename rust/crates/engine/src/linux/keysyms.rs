//! Shortcuts as X11 key symbols.

use crate::fault::Result;
use crate::keys::{Chord, ENTER, TAB, no_key};
use sidedesk_shared::keys::{self, Key, Named};

const SHIFT: u16 = 0xFFE1;

// The display server has an American keyboard.
const PLAIN: &str = "`1234567890-=[]\\;',./";
const SHIFTED: &str = "~!@#$%^&*()_+{}|:\"<>?";

/// Chords separated by spaces. Nothing is refused: a desktop here has a keyboard and a window manager of its own.
pub fn chords(text: &str) -> Result<Vec<Chord>> {
    keys::read(text)?.into_iter().map(|chord| Ok(Chord { codes: codes(&chord.keys)? })).collect()
}

/// The symbols of modifiers such as "ctrl+shift".
pub fn held(names: &str) -> Vec<u16> {
    keys::modifiers(names).into_iter().map(|named| named.symbol).collect()
}

/// The symbol for a code of `Hands`, which has Enter and Tab as Windows counts them.
pub fn of_code(code: u16) -> u32 {
    match code {
        ENTER | TAB => 0xFF00 | u32::from(code),
        code => code.into(),
    }
}

/// In the order in which they go down.
fn codes(keys: &[Key]) -> Result<Vec<u16>> {
    let symbol = |key: &Key| match key {
        Key::Named(Named { symbol, .. }) => Ok(*symbol),
        // `Hands` counts in 16 bits. Only letters from outside Western Europe have longer symbols, and no key here.
        Key::Character(c) => of_character(*c).and_then(|symbol| u16::try_from(symbol).ok()).map_or_else(|| no_key(*c), Ok),
    };
    let mut codes = keys.iter().map(symbol).collect::<Result<Vec<u16>>>()?;
    // The server lets go of Shift for a symbol that the key gives without it.
    if !codes.contains(&SHIFT) {
        if !codes.last().and_then(|last| char::from_u32((*last).into())).is_some_and(|c| SHIFTED.contains(c)) {
            return Ok(codes);
        }
        codes.insert(codes.len() - 1, SHIFT);
    }
    Ok(codes.into_iter().map(with_shift).collect())
}

/// None for a character that no key gives.
pub fn of_character(c: char) -> Option<u32> {
    match c {
        ' '..='~' | '\u{A0}'..='\u{FF}' => Some(c.into()),
        ..'\u{A0}' => None,
        _ => Some(0x0100_0000 + u32::from(c)),
    }
}

fn with_shift(symbol: u16) -> u16 {
    match char::from_u32(symbol.into()) {
        Some(c) if c.is_ascii_lowercase() => c.to_ascii_uppercase() as u16,
        Some(c) => PLAIN.find(c).map_or(symbol, |at| SHIFTED.as_bytes()[at].into()),
        None => symbol,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chord_is_the_keys_that_go_down() {
        let c = |c: char| c as u16;
        #[rustfmt::skip]
        let cases = [
            ("ctrl+a", vec![0xFFE3, c('a')]), ("CTRL+C", vec![0xFFE3, c('c')]), ("Return", vec![0xFF0D]), ("alt+F4", vec![0xFFE9, 0xFFC1]),
            ("ctrl+shift+t", vec![0xFFE3, SHIFT, c('T')]), ("shift+tab", vec![SHIFT, 0xFF09]), ("shift+1", vec![SHIFT, c('!')]), ("?", vec![SHIFT, c('?')]),
            ("ctrl++", vec![0xFFE3, SHIFT, c('+')]), ("ctrl+plus", vec![0xFFE3, SHIFT, c('+')]), ("ctrl+-", vec![0xFFE3, c('-')]),
            ("super+r", vec![0xFFEB, c('r')]), ("é", vec![0xE9]), ("alt+tab", vec![0xFFE9, 0xFF09]), ("space", vec![c(' ')]),
        ];
        for (name, keys) in cases {
            assert_eq!(chords(name).unwrap()[0].codes, keys, "{name}");
        }
    }

    #[test]
    fn all_of_them_are_read_before_the_first_is_pressed() {
        assert_eq!(chords(" a  alt+tab pgdn").unwrap().len(), 3);
        assert!(chords("a f25").is_err() && chords("  ").is_err() && chords("a ctrl+漢").is_err());
        assert_eq!((held("ctrl + shift"), held("")), (vec![0xFFE3, SHIFT], vec![]));
        assert_eq!([ENTER, TAB, 0x61, 0xFFC1].map(of_code), [0xFF0D, 0xFF09, 0x61, 0xFFC1]);
    }

    #[test]
    fn every_character_has_a_symbol() {
        let symbols: Vec<u32> = "hé€漢😀".chars().filter_map(of_character).collect();
        assert_eq!(symbols, [0x68, 0xE9, 0x0100_20AC, 0x0100_6F22, 0x0101_F600]);
        assert_eq!(of_character('\u{7}'), None);
    }
}
