//! Reads the fields of a request.

use crate::fault::{Result, failed};
use crate::screen::{Button, Input};
use serde_json::Value;
use sidedesk_shared::{Json, tiling};
use sidedesk_win::{Point, Size};
use std::ops::RangeInclusive;

/// None when it is missing or null.
pub fn number(request: &Json, name: &str, range: RangeInclusive<i64>) -> Result<Option<i64>> {
    match request.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => in_range(name, number.as_f64(), range).map(Some),
        Some(_) => failed(format_args!("{name} must be a number")),
    }
}

/// For a number that has no sensible end.
pub fn at_least(request: &Json, name: &str, least: i64) -> Result<Option<i64>> {
    match number(request, name, i64::MIN..=i64::MAX)? {
        Some(n) if n < least => failed(format_args!("{name} must be {least} or more")),
        other => Ok(other),
    }
}

fn needed(request: &Json, name: &str, range: RangeInclusive<i64>) -> Result<i32> {
    match number(request, name, range)? {
        Some(number) => Ok(number as i32),
        None => failed(format_args!("{name} is missing")),
    }
}

fn in_range(name: &str, number: Option<f64>, range: RangeInclusive<i64>) -> Result<i64> {
    match number.map(f64::floor) {
        Some(n) if *range.start() as f64 <= n && n <= *range.end() as f64 => Ok(n as i64),
        _ => failed(format_args!("{name} can be {} to {}", range.start(), range.end())),
    }
}

/// None when it is missing or null.
pub fn text<'a>(request: &'a Json, name: &str) -> Result<Option<&'a str>> {
    match request.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => failed(format_args!("{name} must be a text")),
    }
}

pub fn needed_text<'a>(request: &'a Json, name: &str) -> Result<&'a str> {
    match text(request, name)? {
        Some(text) if !text.is_empty() => Ok(text),
        _ => failed(format_args!("{name} is missing")),
    }
}

pub fn is_set(request: &Json, name: &str) -> bool {
    request.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// `input: "real"`.
pub fn wants_real(request: &Json) -> bool {
    request.get("input").and_then(Value::as_str) == Some("real")
}

/// About a second of turning. Whoever wants to go further drags the scroll bar or presses End.
const MOST_NOTCHES: i64 = 100;
const X: RangeInclusive<i64> = 0..=tiling::WIDTH as i64 - 1;
const Y: RangeInclusive<i64> = 0..=tiling::HEIGHT as i64 - 1;

fn at(request: &Json) -> Result<Point> {
    Ok(Point { x: needed(request, "x", X)?, y: needed(request, "y", Y)? })
}

fn button(request: &Json) -> Result<Button> {
    match text(request, "button")? {
        None | Some("left") => Ok(Button::Left),
        Some("right") => Ok(Button::Right),
        Some("middle") => Ok(Button::Middle),
        Some(_) => failed("button must be left, right or middle"),
    }
}

fn modifiers(request: &Json) -> Result<String> {
    let names = text(request, "modifiers")?.unwrap_or_default().to_lowercase();
    match names.split('+').map(str::trim).find(|name| !matches!(*name, "" | "ctrl" | "control" | "shift" | "alt")) {
        Some(_) => failed("modifiers must be ctrl, shift or alt, joined with +"),
        None => Ok(names),
    }
}

/// The wheel at a point, for agents and the user.
fn wheel(request: &Json, at: Point, modifiers: String) -> Result<Input> {
    let (sideways, positive) = match text(request, "direction")? {
        None | Some("down") => (false, false),
        Some("up") => (false, true),
        Some("left") => (true, false),
        Some("right") => (true, true),
        Some(_) => return failed("there is no such direction; use up, down, left or right"),
    };
    let notches = number(request, "amount", 1..=MOST_NOTCHES)?.unwrap_or(3) as u32;
    Ok(Input::Wheel { at, sideways, positive, notches, modifiers })
}

fn path(request: &Json) -> Result<Vec<Point>> {
    let Some(Value::Array(points)) = request.get("path") else { return failed("path must be a list of [x, y]") };
    if points.len() < 2 {
        return failed("path takes two or more points");
    }
    let point = |point: &Value| match point.as_array().map(Vec::as_slice) {
        Some([x, y]) => Ok(Point { x: in_range("x", x.as_f64(), X)? as i32, y: in_range("y", y.as_f64(), Y)? as i32 }),
        _ => failed("each point of path must be [x, y]"),
    };
    points.iter().map(point).collect()
}

/// What the user does in the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserInput {
    Act(Input),
    Down {
        at: Point,
        button: Button,
        modifiers: String,
    },
    Move {
        at: Point,
    },
    Up {
        at: Point,
    },
    /// A window to bring to the front.
    Front(i64),
}

/// `size` is that of the desk on the session's screen.
pub fn user_input(request: &Json, size: Size) -> Result<UserInput> {
    let (x, y) = (0..=i64::from(size.width) - 1, 0..=i64::from(size.height) - 1);
    let at = || -> Result<Point> { Ok(Point { x: needed(request, "x", x.clone())?, y: needed(request, "y", y.clone())? }) };
    // Outside the view the pointer is at its edge: a button that goes up there has to go up here too.
    let near = || -> Result<Point> {
        let anywhere = -1_000_000..=1_000_000;
        let (x, y) = (needed(request, "x", anywhere.clone())?, needed(request, "y", anywhere)?);
        Ok(Point { x: x.clamp(0, size.width - 1), y: y.clamp(0, size.height - 1) })
    };
    let modifiers = || -> Result<String> {
        let names = text(request, "modifiers")?.unwrap_or_default().to_lowercase();
        let known: Vec<&str> = names.split('+').map(str::trim).filter(|name| matches!(*name, "ctrl" | "control" | "shift" | "alt")).collect();
        Ok(known.join("+"))
    };
    Ok(match needed_text(request, "kind")? {
        "click" => UserInput::Act(Input::Click {
            at: at()?,
            button: button(request)?,
            count: number(request, "count", 1..=3)?.unwrap_or(1) as u32,
            modifiers: modifiers()?,
            second: is_set(request, "double"),
        }),
        "down" => UserInput::Down { at: at()?, button: button(request)?, modifiers: modifiers()? },
        "move" => UserInput::Move { at: near()? },
        "up" => UserInput::Up { at: near()? },
        "wheel" => UserInput::Act(wheel(request, at()?, modifiers()?)?),
        "key" => UserInput::Act(Input::Keys(needed_text(request, "keys")?.to_owned())),
        "text" => UserInput::Act(Input::Text(needed_text(request, "text")?.to_owned())),
        "window" => match number(request, "hwnd", i64::MIN..=i64::MAX)? {
            Some(window) => UserInput::Front(window),
            None => return failed("hwnd is missing"),
        },
        kind => return failed(format_args!("unknown kind {kind}")),
    })
}

/// What an agent asks to have done with the mouse or the keyboard.
pub fn input(op: &str, request: &Json) -> Result<Input> {
    Ok(match op {
        "click" => Input::Click {
            at: at(request)?,
            button: button(request)?,
            count: number(request, "count", 1..=3)?.unwrap_or(1) as u32,
            modifiers: modifiers(request)?,
            second: is_set(request, "double"),
        },
        "mouse_move" => Input::Hover { at: at(request)? },
        "drag" => Input::Drag { path: path(request)?, button: button(request)?, modifiers: modifiers(request)? },
        "scroll" => wheel(request, at(request)?, modifiers(request)?)?,
        "key" => Input::Keys(needed_text(request, "keys")?.to_owned()),
        "type" => Input::Text(needed_text(request, "text")?.to_owned()),
        _ => return failed(format_args!("unknown op {op}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Fault;
    use serde_json::json;

    fn read(op: &str, request: Value) -> Result<Input> {
        input(op, request.as_object().unwrap())
    }

    fn refusal(op: &str, request: Value) -> String {
        match read(op, request) {
            Err(Fault::Failed(words)) => words,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_click_has_its_usual_values() {
        let click = Input::Click { at: Point { x: 5, y: 899 }, button: Button::Left, count: 1, modifiers: String::new(), second: false };
        assert_eq!(read("click", json!({ "x": 5.9, "y": 899 })), Ok(click));
        let wheel = Input::Wheel { at: Point { x: 0, y: 0 }, sideways: false, positive: false, notches: 3, modifiers: String::new() };
        assert_eq!(read("scroll", json!({ "x": 0, "y": 0, "amount": null })), Ok(wheel));
    }

    const VIEW: Size = Size { width: 2160, height: 1350 };

    fn user(request: Value) -> Result<UserInput> {
        user_input(request.as_object().unwrap(), VIEW)
    }

    #[test]
    fn the_user_counts_in_the_pixels_of_the_screen() {
        let click = |request| match user(request) {
            Ok(UserInput::Act(Input::Click { at, modifiers, second, .. })) => (at.x, at.y, modifiers, second),
            other => panic!("{other:?}"),
        };
        let request = json!({ "kind": "click", "x": 2159, "y": 1349, "modifiers": "Ctrl+Meta+shift", "double": true });
        assert_eq!(click(request), (2159, 1349, "ctrl+shift".into(), true));
        assert_eq!(user(json!({ "kind": "down", "x": 2160, "y": 5 })), failed("x can be 0 to 2159"));
        // The pointer can leave the view while a button is down.
        assert_eq!(user(json!({ "kind": "up", "x": -7, "y": 9999 })), Ok(UserInput::Up { at: Point { x: 0, y: 1349 } }));
        assert_eq!(user(json!({ "kind": "window", "hwnd": 77 })), Ok(UserInput::Front(77)));
        for request in [json!({ "kind": "dance" }), json!({}), json!({ "kind": "window" }), json!({ "kind": "text", "text": "" })] {
            assert!(user(request).is_err());
        }
    }

    #[test]
    fn the_users_wheel_is_that_of_the_agents() {
        for more in [json!({}), json!({ "direction": "left", "amount": 100, "modifiers": "ctrl" })] {
            let mut request = json!({ "kind": "wheel", "x": 5, "y": 5 });
            more.as_object().unwrap().iter().for_each(|(name, value)| request[name] = value.clone());
            assert_eq!(user(request.clone()), read("scroll", request).map(UserInput::Act));
        }
        assert!(user(json!({ "kind": "wheel", "x": 5, "y": 5, "amount": 0 })).is_err());
    }

    #[test]
    fn mistakes_are_named() {
        assert_eq!(refusal("click", json!({ "x": 1440, "y": 5 })), "x can be 0 to 1439");
        assert_eq!(refusal("click", json!({ "x": 5, "y": -1 })), "y can be 0 to 899");
        assert_eq!(refusal("click", json!({ "x": 5 })), "y is missing");
        assert_eq!(refusal("click", json!({ "x": "5", "y": 5 })), "x must be a number");
        assert_eq!(refusal("click", json!({ "x": 5, "y": 5, "count": 4 })), "count can be 1 to 3");
        assert_eq!(refusal("click", json!({ "x": 5, "y": 5, "modifiers": "ctrl+x" })), "modifiers must be ctrl, shift or alt, joined with +");
        assert_eq!(refusal("click", json!({ "x": 5, "y": 5, "button": "x1" })), "button must be left, right or middle");
        assert_eq!(refusal("drag", json!({ "path": [[1, 1]] })), "path takes two or more points");
        assert_eq!(refusal("drag", json!({ "path": [[1, 1], [1, 900]] })), "y can be 0 to 899");
        assert_eq!(refusal("type", json!({ "text": "" })), "text is missing");
        assert_eq!(refusal("nonsense", json!({})), "unknown op nonsense");
    }
}
