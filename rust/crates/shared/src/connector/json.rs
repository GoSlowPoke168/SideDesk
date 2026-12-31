//! JSON that is written back as it was read: order, numbers and repeated names stay, which serde_json's map
//! would lose. Written indented as System.Text.Json does with UnsafeRelaxedJsonEscaping.

use std::fmt::Write;

/// Deeper than this is refused, as by System.Text.Json.
const DEPTH: usize = 64;

#[derive(Debug, PartialEq)]
pub enum Node {
    /// A number, true, false or null, as written; and a string that holds half a character, which only its text can keep.
    Literal(String),
    String(String),
    Array(Vec<Node>),
    Object(Vec<(String, Node)>),
}

impl Node {
    pub fn text(text: &str) -> Self {
        Self::String(text.into())
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Literal(literal) if literal == "null")
    }

    /// The members of an object that names none of them twice.
    pub fn unique(&self) -> Option<&[(String, Node)]> {
        let Self::Object(members) = self else { return None };
        let mut names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
        names.sort_unstable();
        names.windows(2).all(|pair| pair[0] != pair[1]).then_some(members)
    }

    pub fn members_mut(&mut self) -> Option<&mut Vec<(String, Node)>> {
        self.unique()?;
        match self {
            Self::Object(members) => Some(members),
            _ => None,
        }
    }

    /// A member that is there and isn't null.
    pub fn get(&self, name: &str) -> Option<&Node> {
        self.unique()?.iter().find(|(key, _)| key == name).map(|(_, node)| node).filter(|node| !node.is_null())
    }

    /// `lenient` allows comments and a comma after the last item.
    pub fn parse(text: &str, lenient: bool) -> Option<Node> {
        let mut parser = Parser { text, at: 0, lenient };
        let node = parser.value(0)?;
        parser.space()?;
        (parser.at == text.len()).then_some(node)
    }

    pub fn indented(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let line = |out: &mut String, depth: usize| {
            out.push_str("\r\n");
            out.extend(std::iter::repeat_n("  ", depth));
        };
        match self {
            Self::Literal(literal) => out.push_str(literal),
            Self::String(text) => quoted(out, text),
            Self::Array(items) if items.is_empty() => out.push_str("[]"),
            Self::Object(members) if members.is_empty() => out.push_str("{}"),
            Self::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    out.push(if i == 0 { '[' } else { ',' });
                    line(out, depth + 1);
                    item.write(out, depth + 1);
                }
                line(out, depth);
                out.push(']');
            }
            Self::Object(members) => {
                for (i, (name, node)) in members.iter().enumerate() {
                    out.push(if i == 0 { '{' } else { ',' });
                    line(out, depth + 1);
                    quoted(out, name);
                    out.push_str(": ");
                    node.write(out, depth + 1);
                }
                line(out, depth);
                out.push('}');
            }
        }
    }
}

/// The text without the member `name` of the object at `path`, whose parts `/` separates. All else stays as it was written, except
/// for the comma that would be too much and the line that would be empty.
pub fn without(text: &str, path: &str, name: &str) -> Option<String> {
    let mut parser = Parser { text, at: 0, lenient: true };
    for part in path.split('/') {
        parser.go_to(part)?;
    }
    let (start, before) = parser.go_to(name)?;
    parser.value(0)?;
    let mut end = parser.at;
    parser.space()?;
    let after = parser.at;
    // The one after it, or else the one before.
    let comma = if parser.eat(",") { Some(after) } else { before };
    if comma == Some(after) && text[end..after].trim().is_empty() {
        end = after + 1;
    }
    let line = text[..start].trim_end_matches([' ', '\t']).len();
    let rest = text[end..].trim_start_matches([' ', '\t']);
    let next_line = rest.strip_prefix("\r\n").or(rest.strip_prefix('\n'));
    let cut = match next_line {
        Some(next_line) if text[..line].ends_with('\n') => line..text.len() - next_line.len(),
        _ => start..end,
    };
    Some(text.char_indices().filter(|(at, _)| !cut.contains(at) && Some(*at) != comma).map(|(_, c)| c).collect())
}

fn quoted(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            // zq: code points that Unicode hasn't assigned are written as they are, where .NET escapes them; both read the same.
            '\0'..='\u{1f}'
            | '\u{7f}'..='\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{e000}'..='\u{f8ff}'
            | '\u{feff}'
            | '\u{fffe}'.. => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, "\\u{unit:04X}");
                }
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    lenient: bool,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    /// Passes over white space, and comments where they are allowed. None for a comment that doesn't end.
    fn space(&mut self) -> Option<()> {
        loop {
            let rest = self.rest().trim_start_matches([' ', '\t', '\r', '\n']);
            self.at = self.text.len() - rest.len();
            if self.lenient && self.eat("//") {
                self.at += self.rest().find(['\n', '\r']).unwrap_or(self.rest().len());
            } else if self.lenient && self.eat("/*") {
                self.at += self.rest().find("*/")? + 2;
            } else {
                return Some(());
            }
        }
    }

    /// To the value of a member of the object that comes next. Where the member begins, and the comma before it.
    fn go_to(&mut self, name: &str) -> Option<(usize, Option<usize>)> {
        self.space()?;
        let mut comma = None;
        let mut goes_on = self.eat("{");
        while goes_on {
            self.space()?;
            let start = self.at;
            if !self.eat("\"") {
                return None;
            }
            let found = self.string()? == name;
            self.space()?;
            if !self.eat(":") {
                return None;
            }
            if found {
                return Some((start, comma));
            }
            self.value(0)?;
            self.space()?;
            comma = Some(self.at);
            goes_on = self.eat(",");
        }
        None
    }

    fn value(&mut self, depth: usize) -> Option<Node> {
        self.space()?;
        if self.eat("\"") {
            let start = self.at - 1;
            if let Some(text) = self.string() {
                return Some(Node::String(text));
            }
            let raw = &self.text[start..self.at];
            return serde_json::from_str::<String>(&crate::whole_characters(raw)).is_ok().then(|| Node::Literal(raw.into()));
        }
        let object = self.rest().starts_with('{');
        if !object && !self.rest().starts_with('[') {
            return self.literal();
        }
        if depth == DEPTH {
            return None;
        }
        self.at += 1;
        let close = if object { "}" } else { "]" };
        let (mut members, mut items) = (Vec::new(), Vec::new());
        let mut first = true;
        loop {
            self.space()?;
            if self.eat(close) {
                break;
            }
            if !first {
                if !self.eat(",") {
                    return None;
                }
                self.space()?;
                if self.lenient && self.eat(close) {
                    break;
                }
            }
            first = false;
            if object {
                if !self.eat("\"") {
                    return None;
                }
                let name = self.string()?;
                self.space()?;
                if !self.eat(":") {
                    return None;
                }
                members.push((name, self.value(depth + 1)?));
            } else {
                items.push(self.value(depth + 1)?);
            }
        }
        Some(if object { Node::Object(members) } else { Node::Array(items) })
    }

    /// The rest of a string, after its opening quote. serde_json knows the escapes.
    fn string(&mut self) -> Option<String> {
        let start = self.at - 1;
        let mut escaped = false;
        for (at, c) in self.rest().char_indices() {
            if !escaped && c == '"' {
                self.at += at + 1;
                return serde_json::from_str(&self.text[start..self.at]).ok();
            }
            escaped = !escaped && c == '\\';
        }
        None
    }

    fn literal(&mut self) -> Option<Node> {
        let length = self.rest().find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))).unwrap_or(self.rest().len());
        let word = &self.rest()[..length];
        let valid = matches!(word, "true" | "false" | "null")
            || word.starts_with(|c: char| c == '-' || c.is_ascii_digit()) && serde_json::from_str::<serde_json::Number>(word).is_ok();
        self.at += length;
        valid.then(|| Node::Literal(word.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::{Node, without};

    #[test]
    fn a_member_is_cut_out_and_nothing_else() {
        for (text, left) in [
            // The only one, the first, in the middle and the last.
            (r#"{"a":{"b":{"x":{"y":[1,2]}}}}"#, r#"{"a":{"b":{}}}"#),
            (r#"{"a":{"b":{"x":1, "z":2}}}"#, r#"{"a":{"b":{ "z":2}}}"#),
            (r#"{"a":{"b":{"w":0,"x":"}","z":2}}}"#, r#"{"a":{"b":{"w":0,"z":2}}}"#),
            (r#"{"a":{"b":{"w":0, "x":1}}}"#, r#"{"a":{"b":{"w":0 }}}"#),
            // Lines of its own.
            ("{\"a\":{\"b\":{\r\n\t\"w\":0,\r\n\t\"x\":{\r\n\t},  \r\n\t\"z\":2\r\n}}}", "{\"a\":{\"b\":{\r\n\t\"w\":0,\r\n\t\"z\":2\r\n}}}"),
            ("{\"a\":{\"b\":{\n  \"w\":0, // w,\n  \"x\":1\n}}}", "{\"a\":{\"b\":{\n  \"w\":0 // w,\n}}}"),
            // Commas that JSON doesn't allow stay as they are.
            ("{\"a\":{\"b\":{\n  \"w\":0,\n  \"x\":1,\n},},}", "{\"a\":{\"b\":{\n  \"w\":0,\n},},}"),
            // Comments all around.
            (
                "// é \"x\":1,\n{\"a\":{/*{*/\"b\":{\n  // before\n  \"x\" /*1*/ : /*2*/ 1 /*3*/ , // after\n  \"z\":2\n}}} // end",
                "// é \"x\":1,\n{\"a\":{/*{*/\"b\":{\n  // before\n   /*3*/  // after\n  \"z\":2\n}}} // end",
            ),
        ] {
            assert_eq!(without(text, "a/b", "x").as_deref(), Some(left), "{text}");
            assert!(Node::parse(left, true).is_some(), "{left}");
        }
        for text in ["{}", r#"{"a":1}"#, r#"{"a":{"b":{}}}"#, r#"{"a":{"b":{"x":}}}"#, "[]"] {
            assert_eq!(without(text, "a/b", "x"), None, "{text}");
        }
    }

    #[test]
    fn writes_back_what_it_read() {
        let read = Node::parse(r#"{"a":{"x":1,"x":2},"n":[1.50,1E5,-0,"A\/é 😀\u007f \u3000\ufeff<>&'+`\u0001\"\\"],"e":{},"f":[],"z":null}"#, false)
            .unwrap();
        // What System.Text.Json writes for the same text.
        let same = "{\r\n  \"a\": {\r\n    \"x\": 1,\r\n    \"x\": 2\r\n  },\r\n  \"n\": [\r\n    1.50,\r\n    1E5,\r\n    -0,\r\n    \"A/é \\uD83D\\uDE00\\u007F \\u3000\\uFEFF<>&'+`\\u0001\\\"\\\\\"\r\n  ],\r\n  \"e\": {},\r\n  \"f\": [],\r\n  \"z\": null\r\n}";
        assert_eq!(read.indented(), same);
    }

    #[test]
    fn half_a_character_is_kept() {
        let text = "[\r\n  \"cut \\ud83d\",\r\n  \"\\\\ud83d\"\r\n]";
        assert_eq!(Node::parse(text, false).unwrap().indented(), text);
    }

    #[test]
    fn refuses_what_is_not_json() {
        for text in [
            "",
            "{",
            "[1,]",
            "{\"a\":1,}",
            "// x\n{}",
            "{} {}",
            "01",
            "1.",
            "+1",
            "tru",
            "'a'",
            "\"a\nb\"",
            "\"\\x\"",
            "\"\\ud800\\x\"",
            "{\"\\ud800\":1}",
            "{a:1}",
        ] {
            assert_eq!(Node::parse(text, false), None, "{text:?}");
        }
        for text in ["{/*", "[,]", "{,}", "[1,,]"] {
            assert_eq!(Node::parse(text, true), None, "{text:?}");
        }
        assert!(Node::parse("/* a */ {\"a\": [1, // b\r\n], } // c", true).is_some());
        assert!(Node::parse(&format!("{}{}", "[".repeat(64), "]".repeat(64)), false).is_some());
        assert!(Node::parse(&format!("{}{}", "[".repeat(65), "]".repeat(65)), false).is_none());
    }
}
