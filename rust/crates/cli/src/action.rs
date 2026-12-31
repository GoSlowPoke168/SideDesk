//! Checks what a model sent for an action and turns it into a request to the engine. One place for single tools and for `steps`.

use serde_json::{Value, json};
use sidedesk_shared::tiling::{HEIGHT, WIDTH};
use sidedesk_shared::{Json, keys};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// `op` with its fields.
    Ask(Json),
    /// Milliseconds.
    Wait(u64),
}

pub const LONGEST_WAIT: i64 = 10_000;
const MOST_STEPS: usize = 20;

/// The tools that a step can be. `wait` is only one there.
pub const STEPS: [&str; 9] = ["click", "mouse_move", "drag", "scroll", "key", "type", "launch", "clipboard_write", "wait"];

/// The fields of one call, taken out one by one, so that what is left has no meaning.
struct Fields {
    of: String,
    left: Json,
}

type Checked<T> = Result<T, String>;

impl Fields {
    fn take(&mut self, name: &str) -> Option<Value> {
        self.left.remove(name).filter(|value| !value.is_null())
    }

    fn need(&mut self, name: &str) -> Checked<Value> {
        self.take(name).ok_or_else(|| format!("{name} is missing for {}", self.of))
    }

    fn number(&mut self, name: &str, from: i64, to: i64) -> Checked<Option<i64>> {
        self.take(name).map(|value| number(&value, name, from, to)).transpose()
    }

    fn point(&mut self) -> Checked<[i64; 2]> {
        let (x, y) = (self.need("x")?, self.need("y")?);
        Ok([across(&x, "x")?, down(&y, "y")?])
    }

    fn text(&mut self, name: &str) -> Checked<Option<String>> {
        match self.take(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(format!("{name} must be text")),
        }
    }

    /// Text that has to be there and to say something.
    fn words(&mut self, name: &str) -> Checked<String> {
        self.text(name)?.filter(|text| !text.trim().is_empty()).ok_or_else(|| format!("{name} is missing for {}", self.of))
    }

    fn one_of(&mut self, name: &str, known: &[&str]) -> Checked<Option<String>> {
        let Some(word) = self.text(name)?.map(|word| word.trim().to_lowercase()) else { return Ok(None) };
        if known.contains(&word.as_str()) { Ok(Some(word)) } else { Err(format!("{name} can only be {}", known.join(" or "))) }
    }

    fn modifiers(&mut self) -> Checked<Option<String>> {
        let Some(text) = self.text("modifiers")?.map(|text| text.to_lowercase()) else { return Ok(None) };
        let keys: Vec<&str> = text.split('+').map(str::trim).filter(|key| !key.is_empty()).collect();
        if keys.iter().all(|key| matches!(*key, "ctrl" | "control" | "shift" | "alt")) {
            return Ok((!keys.is_empty()).then(|| keys.join("+")));
        }
        Err("modifiers can only be ctrl, shift and alt, joined with + (ctrl+shift)".into())
    }

    fn done(self) -> Checked<()> {
        match self.left.keys().next() {
            Some(name) => Err(format!("{} doesn't take {name}", self.of)),
            None => Ok(()),
        }
    }
}

fn number(value: &Value, name: &str, from: i64, to: i64) -> Checked<i64> {
    let number = value.as_f64().ok_or_else(|| format!("{name} must be a number"))?.floor() as i64;
    if (from..=to).contains(&number) { Ok(number) } else { Err(format!("{name} can be {from} to {to}")) }
}

fn across(value: &Value, name: &str) -> Checked<i64> {
    number(value, name, 0, i64::from(WIDTH) - 1)
}

fn down(value: &Value, name: &str) -> Checked<i64> {
    number(value, name, 0, i64::from(HEIGHT) - 1)
}

/// `tool` is one of the actions.
pub fn read(tool: &str, fields: &Json) -> Checked<Action> {
    let mut fields = Fields { of: tool.into(), left: fields.clone() };
    let mut ask = Json::new();
    ask.insert("op".into(), tool.into());
    let mut set = |name: &str, value: Option<Value>| _ = value.map(|value| ask.insert(name.into(), value));
    match tool {
        "click" => {
            let [x, y] = fields.point()?;
            set("x", Some(x.into()));
            set("y", Some(y.into()));
            set("button", fields.one_of("button", &["left", "right", "middle"])?.map(Value::from));
            set("count", fields.number("count", 1, 3)?.map(Value::from));
            set("modifiers", fields.modifiers()?.map(Value::from));
            set("input", fields.one_of("input", &["real"])?.map(Value::from));
        }
        "mouse_move" => {
            let [x, y] = fields.point()?;
            set("x", Some(x.into()));
            set("y", Some(y.into()));
            set("input", fields.one_of("input", &["real"])?.map(Value::from));
        }
        "drag" => {
            let wrong = || "path takes two or more points, written as [[10, 20], [300, 20]]".to_owned();
            let path = fields.need("path")?;
            let points = path.as_array().filter(|points| points.len() >= 2).ok_or_else(wrong)?;
            let point = |point: &Value| match point.as_array().map(Vec::as_slice) {
                Some([x, y]) => Ok(json!([across(x, "x in path")?, down(y, "y in path")?])),
                _ => Err(wrong()),
            };
            set("path", Some(points.iter().map(point).collect::<Checked<Vec<Value>>>()?.into()));
            set("button", fields.one_of("button", &["left", "right", "middle"])?.map(Value::from));
            set("modifiers", fields.modifiers()?.map(Value::from));
        }
        "scroll" => {
            let [x, y] = fields.point()?;
            set("x", Some(x.into()));
            set("y", Some(y.into()));
            set("direction", fields.one_of("direction", &["up", "down", "left", "right"])?.map(Value::from));
            set("amount", fields.number("amount", 1, 100)?.map(Value::from));
            set("input", fields.one_of("input", &["real"])?.map(Value::from));
        }
        "key" => {
            let wanted = fields.words("keys")?;
            keys::read(&wanted).map_err(|failure| failure.0)?;
            set("keys", Some(wanted.into()));
            set("input", fields.one_of("input", &["real"])?.map(Value::from));
        }
        "type" => {
            let text = fields.text("text")?.filter(|text| !text.is_empty()).ok_or("text is missing for type")?;
            set("text", Some(text.into()));
            set("input", fields.one_of("input", &["real"])?.map(Value::from));
        }
        "launch" => {
            set("command", Some(fields.words("command")?.into()));
            set("args", fields.text("args")?.map(Value::from));
            set("cwd", fields.text("cwd")?.map(Value::from));
            set("desktop", fields.one_of("desktop", &["windows", "linux"])?.map(Value::from));
        }
        "clipboard_write" => set("text", Some(fields.text("text")?.ok_or("text is missing for clipboard_write")?.into())),
        "wait" => {
            let ms = fields.number("ms", 0, LONGEST_WAIT)?.ok_or("ms is missing for wait")?;
            fields.done()?;
            return Ok(Action::Wait(ms as u64));
        }
        _ => return Err(format!("{tool} is no action")),
    }
    fields.done()?;
    Ok(Action::Ask(ask))
}

/// All of them, or what is wrong with the first that can't be done.
pub fn read_steps(fields: &Json) -> Checked<Vec<Action>> {
    let mut fields = Fields { of: "steps".into(), left: fields.clone() };
    let steps = fields.need("steps")?;
    fields.done()?;
    let steps = steps.as_array().ok_or("steps has to be a list of actions")?;
    if steps.is_empty() || steps.len() > MOST_STEPS {
        return Err(format!("steps takes 1 to {MOST_STEPS} actions, not {}", steps.len()));
    }
    let read_one = |(at, step): (usize, &Value)| {
        let wrong = |why: String| refused(at, &why);
        let mut fields = step.as_object().ok_or_else(|| wrong("it has to be an object with \"do\"".into()))?.clone();
        let tool = fields.remove("do").as_ref().and_then(Value::as_str).map(str::to_owned).filter(|tool| STEPS.contains(&tool.as_str()));
        let tool = tool.ok_or_else(|| wrong(format!("do can only be {}", STEPS.join(", "))))?;
        read(&tool, &fields).map_err(wrong)
    };
    steps.iter().enumerate().map(read_one).collect()
}

/// `at`: counted from 0.
fn refused(at: usize, why: &str) -> String {
    format!("No step was done, because of step {}: {} Correct that and send them all again.", at + 1, sentence(why))
}

/// Why these steps can't be done on Windows, where some shortcuts are refused. The engine would say so only at that step.
pub fn refusal(steps: &[Action]) -> Option<String> {
    steps.iter().enumerate().find_map(|(at, step)| {
        let Action::Ask(ask) = step else { return None };
        let chords = keys::read(ask.get("keys")?.as_str()?).ok()?;
        Some(refused(at, &chords.iter().find_map(keys::refusal)?))
    })
}

pub fn sentence(text: &str) -> String {
    if text.ends_with(['.', '!', '?']) { text.into() } else { format!("{text}.") }
}

/// The tool that a step is.
pub fn name(action: &Action) -> &str {
    match action {
        Action::Wait(_) => "wait",
        Action::Ask(ask) => ask.get("op").and_then(Value::as_str).unwrap_or_default(),
    }
}

/// What to answer when this tool has done it. The model knows what it asked for.
pub fn done(tool: &str) -> &'static str {
    match tool {
        "click" => "Clicked.",
        "mouse_move" => "The mouse is there.",
        "drag" => "Dragged.",
        "scroll" => "Scrolled.",
        "key" => "Pressed.",
        "type" => "Typed.",
        "clipboard_write" => "The clipboard has it.",
        _ => "Done.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(value: Value) -> Json {
        value.as_object().unwrap().clone()
    }

    fn ask(tool: &str, fields: Value) -> Value {
        match read(tool, &object(fields)).unwrap() {
            Action::Ask(ask) => ask.into(),
            Action::Wait(ms) => ms.into(),
        }
    }

    #[test]
    fn what_is_right_goes_to_the_engine() {
        for (tool, fields, sent) in [
            ("click", json!({"x": 5, "y": 6}), json!({"op": "click", "x": 5, "y": 6})),
            (
                "click",
                json!({"x": 1439.0, "y": 899, "button": "Right", "count": 2, "modifiers": "Ctrl + Shift", "input": "real"}),
                json!({"op": "click", "x": 1439, "y": 899, "button": "right", "count": 2, "modifiers": "ctrl+shift", "input": "real"}),
            ),
            ("click", json!({"x": 5, "y": 6, "button": null, "modifiers": ""}), json!({"op": "click", "x": 5, "y": 6})),
            ("drag", json!({"path": [[1, 2], [3, 4.6]]}), json!({"op": "drag", "path": [[1, 2], [3, 4]]})),
            (
                "scroll",
                json!({"x": 1, "y": 2, "direction": "up", "amount": 5}),
                json!({"op": "scroll", "x": 1, "y": 2, "direction": "up", "amount": 5}),
            ),
            ("type", json!({"text": " "}), json!({"op": "type", "text": " "})),
            ("clipboard_write", json!({"text": ""}), json!({"op": "clipboard_write", "text": ""})),
            ("launch", json!({"command": "notepad", "args": "a.txt"}), json!({"op": "launch", "command": "notepad", "args": "a.txt"})),
            ("wait", json!({"ms": 200}), json!(200)),
        ] {
            assert_eq!(ask(tool, fields), sent);
        }
    }

    #[test]
    fn what_is_wrong_is_named() {
        for (tool, fields, why) in [
            ("click", json!({"x": 1440, "y": 6}), "x can be 0 to 1439"),
            ("click", json!({"x": 1, "y": -1}), "y can be 0 to 899"),
            ("click", json!({"x": 1}), "y is missing for click"),
            ("click", json!({"x": "a", "y": 1}), "x must be a number"),
            ("click", json!({"x": 1, "y": 1, "modifers": "ctrl"}), "click doesn't take modifers"),
            ("click", json!({"x": 1, "y": 1, "modifiers": "ctrl+a"}), "modifiers can only be ctrl, shift and alt, joined with + (ctrl+shift)"),
            ("click", json!({"x": 1, "y": 1, "button": "back"}), "button can only be left or right or middle"),
            ("click", json!({"x": 1, "y": 1, "input": "fast"}), "input can only be real"),
            ("drag", json!({"path": [[1, 2]]}), "path takes two or more points, written as [[10, 20], [300, 20]]"),
            ("drag", json!({"path": [[1, 2], [3, 900]]}), "y in path can be 0 to 899"),
            ("key", json!({"keys": "ctrl+s hello"}), "There is no key called \"hello\". Join keys with +, such as ctrl+s, and write text with type."),
            ("launch", json!({"command": " "}), "command is missing for launch"),
            ("launch", json!({"command": "a", "args": ["b"]}), "args must be text"),
            ("type", json!({}), "text is missing for type"),
            ("wait", json!({"ms": 10_001}), "ms can be 0 to 10000"),
            ("fly", json!({}), "fly is no action"),
        ] {
            assert_eq!(read(tool, &object(fields)).unwrap_err(), why);
        }
    }

    #[test]
    fn a_shortcut_that_reaches_other_desktops_is_found_beforehand() {
        let of = |keys: &str| refusal(&read_steps(&object(json!({ "steps": [{"do": "wait", "ms": 1}, {"do": "key", "keys": keys}] }))).unwrap());
        assert_eq!(of("ctrl+s win+r alt+F4"), None);
        let why = of("ctrl+s alt+tab").unwrap();
        assert!(why.starts_with("No step was done, because of step 2: alt+tab can't be used here: "), "{why}");
        assert!(why.ends_with(" Correct that and send them all again."), "{why}");
    }

    #[test]
    fn a_mistake_in_a_later_step_is_found_before_the_first_is_done() {
        let of = |steps: Value| read_steps(&object(json!({ "steps": steps })));
        assert_eq!(of(json!([{"do": "click", "x": 1, "y": 2}, {"do": "wait", "ms": 5}])).unwrap().len(), 2);
        let wrong = of(json!([{"do": "click", "x": 1, "y": 2}, {"do": "click", "x": 1}])).unwrap_err();
        assert_eq!(wrong, "No step was done, because of step 2: y is missing for click. Correct that and send them all again.");
        for steps in
            [json!([]), json!(5), json!([{"do": "screenshot"}]), json!([5]), json!([{"x": 5}]), json!(vec![json!({"do": "wait", "ms": 1}); 21])]
        {
            assert!(of(steps.clone()).is_err(), "{steps}");
        }
    }

    #[test]
    fn every_step_says_that_it_was_done() {
        for tool in STEPS.iter().filter(|tool| !["launch", "wait"].contains(tool)) {
            assert_ne!(done(tool), "Done.", "{tool}");
        }
    }
}
