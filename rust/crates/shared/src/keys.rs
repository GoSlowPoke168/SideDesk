//! The names of keys, how they are joined to shortcuts, and which shortcuts a desktop on Windows may not press.

use crate::Failure;

/// Windows' virtual key codes, as far as others have to know them.
pub const SHIFT: u16 = 0x10;
pub const CTRL: u16 = 0x11;
pub const ALT: u16 = 0x12;
pub const ALTGR: u16 = 0xA5;
pub const WIN: u16 = 0x5B;
pub const ENTER: u16 = 0x0D;
pub const TAB: u16 = 0x09;
pub const ESCAPE: u16 = 0x1B;
pub const DELETE: u16 = 0x2E;
pub const INSERT: u16 = 0x2D;
const CAPS_LOCK: u16 = 0x14;
const NUM_LOCK: u16 = 0x90;
const SCROLL_LOCK: u16 = 0x91;
const PAUSE: u16 = 0x13;
const PRINT_SCREEN: u16 = 0x2C;

/// A key that writes nothing, or that has a number of its own.
#[derive(Debug, PartialEq, Eq)]
pub struct Named {
    /// Windows' virtual key code.
    pub code: u16,
    /// X11's key symbol.
    pub symbol: u16,
    /// In small letters and without `_`: from browsers, Playwright, xdotool, and what people say.
    names: &'static [&'static str],
}

const fn key(code: u16, symbol: u16, names: &'static [&'static str]) -> Named {
    Named { code, symbol, names }
}

/// Held together with others.
static MODIFIERS: [Named; 5] = [
    key(CTRL, 0xFFE3, &["ctrl", "control", "controlleft", "controlright", "controll", "controlr", "controlormeta"]),
    key(SHIFT, 0xFFE1, &["shift", "shiftleft", "shiftright", "shiftl", "shiftr"]),
    key(ALT, 0xFFE9, &["alt", "altleft", "altl"]),
    key(ALTGR, 0xFE03, &["altgr", "altgraph", "altright", "altr", "isolevel3shift"]),
    key(WIN, 0xFFEB, &["win", "windows", "meta", "metaleft", "metaright", "metal", "metar", "super", "superl", "superr", "cmd"]),
];

/// Moves the caret, the selection or the page.
static MOVING: [Named; 8] = [
    key(0x25, 0xFF51, &["left", "arrowleft"]),
    key(0x26, 0xFF52, &["up", "arrowup"]),
    key(0x27, 0xFF53, &["right", "arrowright"]),
    key(0x28, 0xFF54, &["down", "arrowdown"]),
    key(0x24, 0xFF50, &["home"]),
    key(0x23, 0xFF57, &["end"]),
    key(0x21, 0xFF55, &["pageup", "pgup", "prior"]),
    key(0x22, 0xFF56, &["pagedown", "pgdn", "pgdown", "next"]),
];

/// Changes text, or answers a dialog.
static EDITING: [Named; 7] = [
    key(ENTER, 0xFF0D, &["enter", "return", "numpadenter", "kpenter"]),
    key(TAB, 0xFF09, &["tab"]),
    key(0x20, 0x20, &["space", "spacebar"]),
    key(0x08, 0xFF08, &["backspace"]),
    key(DELETE, 0xFFFF, &["delete", "del"]),
    key(INSERT, 0xFF63, &["insert", "ins"]),
    key(ESCAPE, 0xFF1B, &["esc", "escape"]),
];

/// For the system or the keyboard itself.
static SYSTEM: [Named; 6] = [
    key(0x5D, 0xFF67, &["menu", "contextmenu", "apps"]),
    key(PRINT_SCREEN, 0xFF61, &["printscreen", "print", "prtsc", "prtscn"]),
    key(PAUSE, 0xFF13, &["pause", "break"]),
    key(CAPS_LOCK, 0xFFE5, &["capslock"]),
    key(NUM_LOCK, 0xFF7F, &["numlock"]),
    key(SCROLL_LOCK, 0xFF14, &["scrolllock"]),
];

/// The number pad, for programs that tell its keys from the others.
static NUMBER_PAD: [Named; 15] = [
    key(0x60, 0xFFB0, &["numpad0", "kp0"]),
    key(0x61, 0xFFB1, &["numpad1", "kp1"]),
    key(0x62, 0xFFB2, &["numpad2", "kp2"]),
    key(0x63, 0xFFB3, &["numpad3", "kp3"]),
    key(0x64, 0xFFB4, &["numpad4", "kp4"]),
    key(0x65, 0xFFB5, &["numpad5", "kp5"]),
    key(0x66, 0xFFB6, &["numpad6", "kp6"]),
    key(0x67, 0xFFB7, &["numpad7", "kp7"]),
    key(0x68, 0xFFB8, &["numpad8", "kp8"]),
    key(0x69, 0xFFB9, &["numpad9", "kp9"]),
    key(0x6A, 0xFFAA, &["numpadmultiply", "kpmultiply"]),
    key(0x6B, 0xFFAB, &["numpadadd", "kpadd"]),
    key(0x6D, 0xFFAD, &["numpadsubtract", "kpsubtract"]),
    key(0x6E, 0xFFAE, &["numpaddecimal", "kpdecimal"]),
    key(0x6F, 0xFFAF, &["numpaddivide", "kpdivide"]),
];

/// F1 to F24 have numbers one after another in both systems.
static FUNCTION: [Named; 24] = {
    let mut keys = [const { key(0, 0, &[]) }; 24];
    let mut n = 0;
    while n < 24 {
        keys[n] = key(0x70 + n as u16, 0xFFBE + n as u16, &[]);
        n += 1;
    }
    keys
};

/// Characters that also have a name, since `+` joins keys and some look like a mistake.
static CHARACTERS: [(char, &[&str]); 32] = [
    ('+', &["plus"]),
    ('-', &["minus"]),
    ('=', &["equal", "equals"]),
    ('_', &["underscore"]),
    ('.', &["period", "dot"]),
    (',', &["comma"]),
    (';', &["semicolon"]),
    (':', &["colon"]),
    ('/', &["slash"]),
    ('\\', &["backslash"]),
    ('|', &["bar"]),
    ('\'', &["apostrophe", "quote"]),
    ('"', &["quotedbl"]),
    ('`', &["grave", "backquote"]),
    ('~', &["asciitilde"]),
    ('^', &["asciicircum"]),
    ('[', &["bracketleft"]),
    (']', &["bracketright"]),
    ('{', &["braceleft"]),
    ('}', &["braceright"]),
    ('(', &["parenleft"]),
    (')', &["parenright"]),
    ('<', &["less"]),
    ('>', &["greater"]),
    ('?', &["question"]),
    ('!', &["exclam"]),
    ('@', &["at"]),
    ('#', &["numbersign"]),
    ('$', &["dollar"]),
    ('%', &["percent"]),
    ('&', &["ampersand"]),
    ('*', &["asterisk"]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Named(&'static Named),
    /// Which key gives it, and whether that takes Shift, depends on the keyboard.
    Character(char),
}

impl Key {
    fn is(self, code: u16) -> bool {
        matches!(self, Key::Named(named) if named.code == code)
    }
}

/// Keys that are held together, in the order in which they go down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    /// As it was written.
    pub name: String,
    pub keys: Vec<Key>,
}

/// None when there is no such key.
pub fn find(name: &str) -> Option<Key> {
    let lower = name.to_lowercase();
    // A capital letter means just its key.
    let mut characters = lower.chars();
    if let (Some(c), None) = (characters.next(), characters.next()) {
        return Some(Key::Character(c));
    }
    let plain = lower.replace('_', "");
    let groups: [&'static [Named]; 5] = [&MODIFIERS, &MOVING, &EDITING, &SYSTEM, &NUMBER_PAD];
    if let Some(named) = groups.into_iter().flatten().find(|named| named.names.contains(&plain.as_str())) {
        return Some(Key::Named(named));
    }
    if let Some((c, _)) = CHARACTERS.iter().find(|(_, names)| names.contains(&plain.as_str())) {
        return Some(Key::Character(*c));
    }
    if let Some(number) = plain.strip_prefix('f').and_then(|number| number.parse::<usize>().ok()) {
        return FUNCTION.get(number.checked_sub(1)?).map(Key::Named);
    }
    // Playwright's names for keys by their place: KeyA, Digit1.
    let mut single = plain.strip_prefix("key").or(plain.strip_prefix("digit"))?.chars();
    single.next().filter(|c| c.is_ascii_alphanumeric() && single.next().is_none()).map(Key::Character)
}

/// Chords separated by spaces, each of keys joined with "+". All are read before the first is pressed.
pub fn read(text: &str) -> Result<Vec<Chord>, Failure> {
    let chords: Vec<Chord> = text.split_whitespace().map(chord).collect::<Result<_, _>>()?;
    if chords.is_empty() { Err(Failure::new("keys is empty. Name a key such as enter, or a shortcut such as ctrl+s.")) } else { Ok(chords) }
}

fn chord(text: &str) -> Result<Chord, Failure> {
    // "+" is also a key: it ends the chord then, as in "ctrl++".
    let (names, plus) = match text.strip_suffix('+') {
        Some(names) => (names.strip_suffix('+').unwrap_or(names), Some(Key::Character('+'))),
        None => (text, None),
    };
    let mut keys: Vec<Key> = Vec::new();
    for name in names.split('+').filter(|_| !names.is_empty()) {
        let within = if name == text { String::new() } else { format!(" (in {text})") };
        let key = find(name).ok_or_else(|| {
            Failure(format!("There is no key called \"{name}\"{within}. Join keys with +, such as ctrl+s, and write text with type."))
        })?;
        keys.push(key);
    }
    keys.extend(plus);
    let mut each = Vec::new();
    keys.into_iter().for_each(|key| {
        if !each.contains(&key) {
            each.push(key)
        }
    });
    Ok(Chord { name: text.to_owned(), keys: each })
}

/// The Windows codes of modifiers such as "ctrl+shift" for a click or the wheel. Everything but Ctrl, Shift and Alt is left out.
pub fn modifiers(names: &str) -> Vec<&'static Named> {
    let known = names.split('+').filter_map(|name| find(name.trim()));
    known
        .filter_map(|key| match key {
            Key::Named(named) if [CTRL, SHIFT, ALT].contains(&named.code) => Some(named),
            _ => None,
        })
        .collect()
}

/// Why a desktop on Windows may not press this: it would do something to the others, which share the session. None when it may.
pub fn refusal(chord: &Chord) -> Option<String> {
    let harm = harm(&chord.keys)?;
    let (does, instead) = harm.words();
    Some(format!("{} can't be used here: it {does}. {instead}", chord.name))
}

/// What a shortcut of Windows does to desktops that didn't ask for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Harm {
    Covers,
    Switches,
    Arranges,
    Locks,
    Captures,
    ShowsClipboard,
    ChangesKeyboard,
    /// With the Windows key, and not known to be harmless: new ones come with every version of Windows.
    Unknown,
}

impl Harm {
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Harm::Covers => ("opens something of Windows over all desktops", "Open programs, files and settings with launch."),
            Harm::Switches => {
                ("switches between the windows of all desktops", "Click the window that you want, or bring its program up with launch.")
            }
            Harm::Arranges => (
                "moves or hides the windows of all desktops",
                "Drag the window's title bar or edge, or double-click the title bar to fill the desktop.",
            ),
            Harm::Locks => ("locks the session, and every desktop would stop", "Nobody but you can use this desktop, so leave it open."),
            Harm::Captures => ("takes a picture of all desktops", "Use screenshot, or alt+printscreen to copy the window in front."),
            Harm::ShowsClipboard => ("shows what other desktops have copied", "Use clipboard_read and clipboard_write."),
            Harm::ChangesKeyboard => ("changes the keyboard for all desktops", "Use type, which writes every character as it is, capitals too."),
            Harm::Unknown => ("belongs to Windows and acts on all desktops", "Use the program's own menus, or launch."),
        }
    }
}

/// After Microsoft's list "Keyboard shortcuts in Windows", by what they do to others.
fn harm(keys: &[Key]) -> Option<Harm> {
    let has = |code: u16| keys.iter().any(|key| key.is(code));
    let alt = has(ALT) || has(ALTGR);
    if has(WIN) {
        return harm_with_windows_key(keys);
    }
    if [CAPS_LOCK, NUM_LOCK, SCROLL_LOCK].into_iter().any(has) {
        return Some(Harm::ChangesKeyboard);
    }
    if has(PRINT_SCREEN) {
        // With Alt it only copies the window in front; Shift besides turns on high contrast.
        return if alt && !has(SHIFT) { None } else { Some(Harm::Captures) };
    }
    if alt && (has(TAB) || has(ESCAPE)) {
        return Some(Harm::Switches);
    }
    if has(CTRL) && alt && has(DELETE) {
        return Some(Harm::Locks);
    }
    // With Shift it is the task manager, an ordinary window.
    if has(CTRL) && has(ESCAPE) && !has(SHIFT) {
        return Some(Harm::Covers);
    }
    // Two modifiers and nothing else change the language of the keyboard.
    let is_only = |allowed: &[u16]| keys.len() == 2 && allowed.iter().all(|code| has(*code));
    (is_only(&[ALT, SHIFT]) || is_only(&[CTRL, SHIFT])).then_some(Harm::ChangesKeyboard)
}

fn harm_with_windows_key(keys: &[Key]) -> Option<Harm> {
    const ARROWS_HOME: std::ops::RangeInclusive<u16> = 0x24..=0x28;
    let others: Vec<Key> = keys.iter().copied().filter(|key| !key.is(WIN)).collect();
    let is_alone = others.len() == 1;
    let mut rest = others.iter().copied().rev().filter(|key| !matches!(key, Key::Named(named) if [SHIFT, CTRL, ALT, ALTGR].contains(&named.code)));
    let ctrl = others.iter().any(|key| key.is(CTRL));
    let shift = others.iter().any(|key| key.is(SHIFT));
    let Some(key) = rest.next() else { return Some(Harm::Covers) };
    Some(match key {
        // Run, Explorer, Settings, its pages for accessibility and about this PC: windows like any other.
        Key::Character('r' | 'e' | 'i' | 'u') if is_alone => return None,
        Key::Named(named) if is_alone && named.code == PAUSE => return None,
        Key::Character('l') => Harm::Locks,
        Key::Character('s' | 'r' | 't') if shift => Harm::Captures,
        Key::Character('v') if !ctrl && !shift => Harm::ShowsClipboard,
        Key::Character('0'..='9' | 't') => Harm::Switches,
        Key::Character('d') if ctrl => Harm::Switches,
        Key::Character('d' | 'm' | 'z' | ',') => Harm::Arranges,
        Key::Character('a' | 'c' | 'g' | 'h' | 'j' | 'k' | 'n' | 'p' | 'q' | 's' | 'w' | 'x' | '.' | ';') => Harm::Covers,
        Key::Named(named) => match named.code {
            TAB => Harm::Switches,
            code if ARROWS_HOME.contains(&code) => {
                if ctrl {
                    Harm::Switches
                } else {
                    Harm::Arranges
                }
            }
            PRINT_SCREEN => Harm::Captures,
            0x20 => Harm::ChangesKeyboard,
            _ => Harm::Unknown,
        },
        Key::Character(_) => Harm::Unknown,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(name: &str) -> u16 {
        match find(name) {
            Some(Key::Named(named)) => named.code,
            other => panic!("{name}: {other:?}"),
        }
    }

    #[test]
    fn a_key_has_the_names_that_others_give_it() {
        for (name, others) in [
            ("esc", "Escape ESC"),
            ("enter", "Return Enter KP_Enter NumpadEnter"),
            ("pagedown", "PageDown Page_Down page_down Next pgdn"),
            ("left", "ArrowLeft Left arrow_left"),
            ("backspace", "BackSpace Backspace back_space"),
            ("ctrl", "Control Control_L ControlRight ControlOrMeta"),
            ("win", "Meta super Super_L MetaLeft cmd"),
            ("altgr", "AltGraph ISO_Level3_Shift"),
            ("capslock", "Caps_Lock CapsLock"),
            ("menu", "ContextMenu Menu"),
            ("numpad7", "KP_7"),
        ] {
            others.split(' ').for_each(|other| assert_eq!(code(other), code(name), "{other}"));
        }
        assert_eq!(["f1", "F10", "f24"].map(code), [0x70, 0x79, 0x87]);
        for (name, c) in [("A", 'a'), ("KeyA", 'a'), ("Digit1", '1'), ("plus", '+'), ("BracketLeft", '['), ("period", '.'), ("_", '_'), ("É", 'é')]
        {
            assert_eq!(find(name), Some(Key::Character(c)), "{name}");
        }
        for name in ["", "hello", "f0", "f25", "keyab", "key", "ab"] {
            assert_eq!(find(name), None, "{name}");
        }
    }

    #[test]
    fn the_app_and_the_engine_mean_the_same() {
        for name in "backspace tab enter esc space pageup pagedown end home left up right down insert delete menu plus ctrl alt shift".split(' ') {
            assert!(find(name).is_some(), "{name}");
        }
    }

    #[test]
    fn no_name_and_no_number_is_there_twice() {
        let groups: [&[Named]; 6] = [&MODIFIERS, &MOVING, &EDITING, &SYSTEM, &NUMBER_PAD, &FUNCTION];
        let mut names: Vec<&str> = groups.into_iter().flatten().flat_map(|named| named.names).copied().collect();
        names.extend(CHARACTERS.iter().flat_map(|(_, names)| *names));
        let mut codes: Vec<u16> = groups.into_iter().flatten().map(|named| named.code).collect();
        let mut symbols: Vec<u16> = groups.into_iter().flatten().map(|named| named.symbol).collect();
        let (all, count) = (names.len(), codes.len());
        names.sort_unstable();
        names.dedup();
        [&mut codes, &mut symbols].into_iter().for_each(|numbers| {
            numbers.sort_unstable();
            numbers.dedup();
        });
        assert_eq!((names.len(), codes.len(), symbols.len()), (all, count, count));
    }

    fn keys(text: &str) -> Vec<Vec<Key>> {
        read(text).unwrap().into_iter().map(|chord| chord.keys).collect()
    }

    #[test]
    fn chords_are_read() {
        let (ctrl, shift, plus) = (find("ctrl").unwrap(), find("shift").unwrap(), Key::Character('+'));
        assert_eq!(keys("ctrl+a  Shift+END"), [vec![ctrl, Key::Character('a')], vec![shift, find("end").unwrap()]]);
        assert_eq!(keys("ctrl++ + ctrl+plus ctrl+"), [vec![ctrl, plus], vec![plus], vec![ctrl, plus], vec![ctrl, plus]]);
        assert_eq!(keys("ctrl+Control+a"), [vec![ctrl, Key::Character('a')]]);
        assert_eq!(read("ctrl+S").unwrap()[0].name, "ctrl+S");
        for (text, wrong) in [("a hello", "\"hello\""), ("ctrl+nope", "\"nope\" (in ctrl+nope)"), ("a++b", "\"\" (in a++b)")] {
            assert!(read(text).unwrap_err().0.contains(wrong), "{text}");
        }
        assert!(read("  ").is_err());
        let codes = |names: &str| modifiers(names).into_iter().map(|named| named.code).collect::<Vec<_>>();
        assert_eq!((codes("Ctrl + shift+"), codes("win+a+alt"), codes("")), (vec![CTRL, SHIFT], vec![ALT], vec![]));
    }

    fn harm_of(text: &str) -> Option<Harm> {
        harm(&read(text).unwrap()[0].keys)
    }

    #[test]
    fn what_windows_does_to_other_desktops_is_refused() {
        for (harm, chords) in [
            (Harm::Covers, "win ctrl+esc win+s win+a win+x win+. win+shift win+ctrl+s"),
            (Harm::Switches, "alt+tab alt+shift+tab ctrl+alt+tab Alt+Escape win+tab win+1 win+shift+3 win+t win+ctrl+d win+ctrl+left altgr+tab"),
            (Harm::Arranges, "win+d win+m win+shift+m win+up win+shift+left win+home win+z win+,"),
            (Harm::Locks, "win+l Meta+L ctrl+alt+delete ctrl+alt+shift+del"),
            (Harm::Captures, "printscreen ctrl+printscreen alt+shift+printscreen win+shift+s win+shift+r win+printscreen"),
            (Harm::ShowsClipboard, "win+v"),
            (Harm::ChangesKeyboard, "capslock numlock scrolllock alt+shift ctrl+shift win+space win+shift+space"),
            (Harm::Unknown, "win+f win+o win+plus win+ctrl+enter win+ctrl+f4 win+esc win+ctrl+shift+b win+y"),
        ] {
            chords.split(' ').for_each(|chord| assert_eq!(harm_of(chord), Some(harm), "{chord}"));
        }
    }

    #[test]
    fn what_stays_on_the_desk_is_allowed() {
        let allowed = "win+r win+e super+i win+u win+pause ctrl+shift+esc esc shift+esc alt+f4 alt+space alt+printscreen ctrl+tab \
                       ctrl+shift+tab ctrl+delete ctrl+alt+a alt+enter alt+left shift ctrl alt f11 altgr+q ctrl+shift+t menu pause";
        for chord in allowed.split_whitespace() {
            assert_eq!(harm_of(chord), None, "{chord}");
        }
    }

    #[test]
    fn a_refusal_names_the_shortcut_and_the_way_out() {
        let words = refusal(&read("Alt+Tab").unwrap()[0]).unwrap();
        assert!(words.starts_with("Alt+Tab ") && words.contains("launch"), "{words}");
        assert_eq!(refusal(&read("ctrl+c").unwrap()[0]), None);
    }
}
