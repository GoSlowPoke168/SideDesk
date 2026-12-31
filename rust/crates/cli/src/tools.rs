//! What a language model reads before it uses the desktop. Every word here is paid for in each of its chats, so keep it short.

use crate::action::STEPS;
use serde_json::{Value, json};
use sidedesk_shared::tiling::{HEIGHT, WIDTH};

/// Some tools show a model only the first 2 KB.
pub const INSTRUCTIONS: &str = "\
These tools give you a desktop with a screen, mouse and keyboard that nobody else uses. It runs behind the user's own, so they can \
keep working. The disk is the same, though: files you save, move or delete there are the user's.

Open windows here, not on the user's screen, unless they ask for that: the app or page you are building, a browser, an installer, \
a dialog. What a shell command or a file edit can do needs no desktop.

Work in rounds. launch what you need and read the picture. Send every action you can foresee in one steps call, and read the \
picture it returns. Single actions (click, type, key...) return one line of text, so follow them with screenshot. x and y are \
pixels in the latest picture. When finished, desktop_stop.

Leave to the user, with ask_user: logins (browsers have a profile of their own without them, only Edge signs in with the Windows account), captchas, payments. They can also take over this \
desktop at any time; an answer then says what was not done and how to go on.

Only the user can turn a desktop on, in SideDesk from the Start menu. \
It is a Windows desktop; for a Linux program, set desktop to linux in launch.";

pub fn is_tool(name: &str) -> bool {
    list().iter().any(|tool| tool["name"] == name)
}

pub fn list() -> Vec<Value> {
    let x = || json!({ "type": "integer", "minimum": 0, "maximum": WIDTH - 1 });
    let y = || json!({ "type": "integer", "minimum": 0, "maximum": HEIGHT - 1 });
    let word = |of: &[&str], what: &str| json!({ "type": "string", "enum": of, "description": what });
    let text = |what: &str| json!({ "type": "string", "description": what });
    let button = || word(&["left", "right", "middle"], "left if omitted.");
    let count = || json!({ "type": "integer", "minimum": 1, "maximum": 3, "description": "2 for a double click, 3 for a triple click." });
    let modifiers = || text("ctrl, shift or alt, or several as in ctrl+shift, for a click or drag with those keys.");
    let input = || {
        word(
            &["real"],
            "Set this only to repeat an action that the program ignored. It then gets real mouse and keyboard input, which may wait for other agents.",
        )
    };
    let direction = || word(&["up", "down", "left", "right"], "down if omitted.");
    let amount = || json!({ "type": "integer", "minimum": 1, "maximum": 100, "description": "Wheel notches, 3 if omitted." });
    let point = json!({ "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2 });
    let path = || json!({ "type": "array", "items": point, "minItems": 2, "description": "Corners of the way as [x, y], from where to grab to where to drop." });
    let keys = || text("One shortcut, or several with spaces between: \"enter\", \"ctrl+s\", \"ctrl+a delete\".");
    let command = || text("Program name or path, file, folder or URL: \"notepad\", \"C:\\work\\report.pdf\", \"http://localhost:3000\".");
    let args = || text("Command-line arguments.");
    let cwd = || text("Working folder, as a full path.");
    vec![
        tool(
            "launch",
            "Open a program, file, folder or URL on your desktop. Returns a picture once its window is usable. A program that ends without a window is an error, so run console commands in your own shell.",
            json!({
                "command": command(),
                "args": args(),
                "cwd": cwd(),
                "desktop": word(&["windows", "linux"], "linux for a Linux program (WSL), with a Linux command, path or URL. All other tools then work there too, until you launch with windows."),
            }),
            &["command"],
        ),
        tool(
            "screenshot",
            "See your desktop as it is now. Call it after single actions, which return no picture, and whenever the screen may have changed since the last one.",
            json!({}),
            &[],
        ),
        tool(
            "steps",
            "The fastest way to work: up to 20 actions in one call, with one picture at the end. Include everything you can foresee, such as launch a program, type, press enter. The screen settles after each. If one fails or isn't done, the later ones are left out, and the answer says how far it came. A malformed step is found before anything is done.",
            json!({ "steps": {
                "type": "array",
                "minItems": 1,
                "maxItems": 20,
                "description": "[{\"do\": \"click\", \"x\": 300, \"y\": 80}, {\"do\": \"type\", \"text\": \"hello\"}, {\"do\": \"key\", \"keys\": \"enter\"}]",
                "items": {
                    "type": "object",
                    "properties": {
                        "do": word(&STEPS, "The tool to use, with its fields beside it. wait takes ms."),
                        "x": x(), "y": y(), "button": button(), "count": count(), "modifiers": modifiers(),
                        "path": path(), "direction": direction(), "amount": amount(), "keys": keys(),
                        "text": text("For type and clipboard_write."),
                        "command": command(), "args": args(), "cwd": cwd(), "desktop": word(&["windows", "linux"], "For launch: linux for a Linux program."),
                        "ms": { "type": "integer", "minimum": 0, "maximum": 10000, "description": "For something that needs time, such as a page that loads." },
                        "input": word(&["real"], "Only to repeat an action that the program ignored."),
                    },
                    "required": ["do"],
                    "additionalProperties": false,
                },
            } }),
            &["steps"],
        ),
        tool(
            "click",
            "Click something in the latest picture; aim at its middle. If you know what comes after the click, use steps instead.",
            json!({ "x": x(), "y": y(), "button": button(), "count": count(), "modifiers": modifiers(), "input": input() }),
            &["x", "y"],
        ),
        tool(
            "type",
            "Type into the field that has the cursor; click it first. Works in any language. A line break is the Enter key, so it can submit a form.",
            json!({ "text": text("Exactly what to type."), "input": input() }),
            &["text"],
        ),
        tool(
            "key",
            "Press keys in the window in front. Key names as in browsers, Playwright or xdotool. What switches windows, opens Start or locks the PC doesn't work here; you are told another way if you try.",
            json!({ "keys": keys(), "input": input() }),
            &["keys"],
        ),
        tool(
            "scroll",
            "Turn the mouse wheel over whatever should scroll. In a browser, one notch is about 100 pixels.",
            json!({ "x": x(), "y": y(), "direction": direction(), "amount": amount(), "input": input() }),
            &["x", "y"],
        ),
        tool(
            "drag",
            "Hold a mouse button along a path: move or resize a window, select text, set a slider, drop a file, draw.",
            json!({ "path": path(), "button": button(), "modifiers": modifiers() }),
            &["path"],
        ),
        tool(
            "mouse_move",
            "Hover over a point, for tooltips and menus that open under the mouse. They need a moment: in steps, add a wait of 700 ms.",
            json!({ "x": x(), "y": y(), "input": input() }),
            &["x", "y"],
        ),
        tool(
            "list_windows",
            "The open windows as JSON, front one first, with title, process and rect [left, top, right, bottom] in picture pixels. Finds what is hidden behind another window.",
            json!({}),
            &[],
        ),
        tool(
            "clipboard_write",
            "Set the text on this desktop's own clipboard; the user's stays as it is. With ctrl+v after it, quicker than type for long text. On Linux also surer for text with accents or other scripts, of which type can lose a character now and then.",
            json!({ "text": text("The new content.") }),
            &["text"],
        ),
        tool(
            "clipboard_read",
            "The text on this desktop's own clipboard; the user's is separate. After ctrl+a ctrl+c, this gives you long text exactly, which a picture doesn't.",
            json!({}),
            &[],
        ),
        tool(
            "ask_user",
            "Have the user do a step for you, right here on this desktop, when it needs them in person: a payment, a sign-in, proof of being human. Never have them tell you a password. The call lasts until they are finished, at most 50 seconds; repeat it with the same message if they need longer. Go on from a new screenshot.",
            json!({ "message": text("What to do and where on the screen, up to 400 characters.") }),
            &["message"],
        ),
        tool(
            "switch_desktop",
            "Only for Linux programs (WSL): switch to linux before you open or test one, and all other tools then work on a Linux desktop until you switch back. What you have open on the other desktop stays open.",
            json!({
                "to": { "type": "string", "enum": ["windows", "linux"] },
                "distro": text("Which Linux, by its name in WSL. Only needed when more than one is on."),
            }),
            &["to"],
        ),
        tool(
            "desktop_stop",
            "Close this desktop and every program on it, once you no longer need it. Save first: programs don't get to ask.",
            json!({}),
            &[],
        ),
    ]
}

/// Claude Code otherwise takes a turn to look for tools before the first call.
const FROM_THE_START: [&str; 4] = ["launch", "steps", "screenshot", "desktop_stop"];

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({ "type": "object", "properties": properties, "additionalProperties": false });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    let mut tool = json!({ "name": name, "description": description, "inputSchema": schema });
    if FROM_THE_START.contains(&name) {
        tool["_meta"] = json!({ "anthropic/alwaysLoad": true });
    }
    tool
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_instructions_fit_and_end_as_agreed() {
        assert!(INSTRUCTIONS.len() < 2048, "{}", INSTRUCTIONS.len());
        assert!(INSTRUCTIONS.ends_with(" It is a Windows desktop; for a Linux program, set desktop to linux in launch."));
        assert!(!INSTRUCTIONS.contains("  "));
    }

    #[test]
    fn every_tool_is_there_with_its_fields() {
        let fields = |name: &str| {
            let tool = list().into_iter().find(|tool| tool["name"] == name).unwrap();
            let names = tool["inputSchema"]["properties"].as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
            (names, tool["inputSchema"]["required"].as_array().map_or(0, Vec::len))
        };
        for (name, all, required) in [
            ("screenshot", "", 0),
            ("click", "x y button count modifiers input", 2),
            ("mouse_move", "x y input", 2),
            ("drag", "path button modifiers", 1),
            ("scroll", "x y direction amount input", 2),
            ("key", "keys input", 1),
            ("type", "text input", 1),
            ("launch", "command args cwd desktop", 1),
            ("steps", "steps", 1),
            ("list_windows", "", 0),
            ("clipboard_read", "", 0),
            ("clipboard_write", "text", 1),
            ("ask_user", "message", 1),
            ("switch_desktop", "to distro", 1),
            ("desktop_stop", "", 0),
        ] {
            assert_eq!(fields(name), (all.into(), required), "{name}");
        }
        assert_eq!(list().len(), 15);
        assert!(is_tool("steps") && !is_tool("wait"));
        assert_eq!(list().iter().filter(|tool| tool["_meta"]["anthropic/alwaysLoad"] == true).count(), FROM_THE_START.len());
    }
}
