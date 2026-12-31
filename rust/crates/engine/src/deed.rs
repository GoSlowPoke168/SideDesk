//! What was done on a desk, as data: the app puts it into words, in the user's language.

use crate::screen::{Button, Input};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deed {
    Click(Button, u32),
    /// The user pressed a button and holds it.
    Hold(Button),
    LetGo(Button),
    Point,
    Drag,
    Scroll(&'static str),
    Keys(String),
    /// How many characters, never which.
    Type(usize),
    Look,
    Windows,
    Front,
    ReadClipboard,
    WriteClipboard(usize),
    /// None when the name could hold something private.
    Start(Option<String>),
    Browse(String),
    Ask,
}

impl Deed {
    pub fn of(input: &Input) -> Deed {
        match input {
            Input::Click { button, count, .. } => Deed::Click(*button, *count),
            Input::Hover { .. } => Deed::Point,
            Input::Drag { .. } => Deed::Drag,
            Input::Wheel { sideways, positive, .. } => Deed::Scroll(match (sideways, positive) {
                (false, false) => "down",
                (false, true) => "up",
                (true, false) => "left",
                (true, true) => "right",
            }),
            Input::Keys(keys) => Deed::Keys(keys.clone()),
            Input::Text(text) => Deed::Type(text.chars().count()),
        }
    }

    /// `is_line`: the command is a line for a shell, of which only the first word is told.
    pub fn of_launch(command: &str, is_line: bool) -> Deed {
        let first = if is_line { command.split_whitespace().next().unwrap_or_default() } else { command };
        let address = first.trim_matches(['"', '\'']);
        match address.split_once("://") {
            Some((scheme, rest)) if ["http", "https"].iter().any(|web| scheme.eq_ignore_ascii_case(web)) => {
                let host = rest.split(['/', '?', '#', '\\', ' ']).next().unwrap_or_default();
                let host = host.rsplit('@').next().unwrap_or_default();
                Deed::Browse(host.split(':').next().unwrap_or_default().to_owned())
            }
            Some(_) => Deed::Start(None),
            None => Deed::Start(program_of(first).map(|name| match name.to_ascii_lowercase().strip_suffix(".exe") {
                Some(plain) if !plain.is_empty() => name[..plain.len()].to_owned(),
                _ => name.to_owned(),
            })),
        }
    }

    pub fn json(&self) -> Value {
        let button = |name: &str, button: Button| match button {
            Button::Left => json!({ "do": name }),
            Button::Right => json!({ "do": name, "button": "right" }),
            Button::Middle => json!({ "do": name, "button": "middle" }),
        };
        match self {
            Deed::Click(of, times) => {
                let mut click = button("click", *of);
                if *times > 1 {
                    click["times"] = (*times).into();
                }
                click
            }
            Deed::Hold(of) => button("hold", *of),
            Deed::LetGo(of) => button("let-go", *of),
            Deed::Point => json!({ "do": "point" }),
            Deed::Drag => json!({ "do": "drag" }),
            Deed::Scroll(to) => json!({ "do": "scroll", "to": to }),
            Deed::Keys(keys) => json!({ "do": "keys", "keys": keys }),
            Deed::Type(length) => json!({ "do": "type", "length": length }),
            Deed::Look => json!({ "do": "look" }),
            Deed::Windows => json!({ "do": "windows" }),
            Deed::Front => json!({ "do": "front" }),
            Deed::ReadClipboard => json!({ "do": "read-clipboard" }),
            Deed::WriteClipboard(length) => json!({ "do": "write-clipboard", "length": length }),
            Deed::Start(Some(program)) => json!({ "do": "start", "program": program }),
            Deed::Start(None) => json!({ "do": "start" }),
            Deed::Browse(site) => json!({ "do": "browse", "site": site }),
            Deed::Ask => json!({ "do": "ask" }),
        }
    }
}

/// The program's name without its folder. None for what isn't clearly one: an address, a variable or another word of a shell, which
/// can hold anything.
pub fn program_of(command: &str) -> Option<&str> {
    let whole = command.trim_matches(['"', '\'']);
    let name = whole.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    let is_strange = name.is_empty() || name.contains(':') || whole.contains("://") || whole.contains(['=', '$', '`', '<', '>', '|', ';', '?']);
    (!is_strange).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sidedesk_win::Point;

    #[test]
    fn inputs_say_only_what_matters() {
        let at = Point { x: 5, y: 6 };
        let click = |button, count| Deed::of(&Input::Click { at, button, count, modifiers: "ctrl".into(), second: false }).json();
        assert_eq!(
            [click(Button::Left, 1), click(Button::Right, 1), click(Button::Left, 2)],
            [json!({ "do": "click" }), json!({ "do": "click", "button": "right" }), json!({ "do": "click", "times": 2 })]
        );
        let wheel = Input::Wheel { at, sideways: true, positive: false, notches: 3, modifiers: String::new() };
        assert_eq!(Deed::of(&wheel).json(), json!({ "do": "scroll", "to": "left" }));
        assert_eq!(Deed::of(&Input::Text("Größe".into())).json(), json!({ "do": "type", "length": 5 }));
        assert_eq!(Deed::of(&Input::Keys("ctrl+s".into())).json(), json!({ "do": "keys", "keys": "ctrl+s" }));
        assert_eq!(Deed::LetGo(Button::Middle).json(), json!({ "do": "let-go", "button": "middle" }));
    }

    #[test]
    fn a_start_tells_the_program_and_nothing_private() {
        let start = |name: &str| Deed::Start(Some(name.into()));
        let site = || Deed::Browse("example.com".into());
        for (command, deed) in [
            (r"C:\Windows\notepad.exe", start("notepad")),
            (r"C:\Program Files (x86)\Some App\App.EXE", start("App")),
            (r#""C:\Program Files\a.exe""#, start("a")),
            (r"D:\work\", start("work")),
            (r"C:\Users\me\my notes.txt", start("my notes.txt")),
            ("https://me:secret@example.com:8080/private?token=1", site()),
            ("HTTP://example.com", site()),
            ("mailto:me@example.com", Deed::Start(None)),
            ("app://secret", Deed::Start(None)),
        ] {
            assert_eq!(Deed::of_launch(command, false), deed, "{command}");
        }
        for (line, deed) in [
            ("gimp /home/me/a.png", start("gimp")),
            ("/usr/bin/gimp --new", start("gimp")),
            ("~/work/", start("work")),
            ("firefox https://example.com/private?token=1", start("firefox")),
            ("https://example.com/private?token=1 --new", site()),
            ("'https://example.com/private?token=1'", site()),
            ("file:///home/me/private.html", Deed::Start(None)),
            ("KEY=https:/x/secret foot", Deed::Start(None)),
            ("foot>/tmp/secret", Deed::Start(None)),
            ("mailto:me@example.com", Deed::Start(None)),
        ] {
            assert_eq!(Deed::of_launch(line, true), deed, "{line}");
        }
    }
}
