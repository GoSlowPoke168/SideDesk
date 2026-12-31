//! Which chat of an AI tool this server works for, so that it can be opened again after it was closed.

use serde_core::de::{Deserializer as _, IgnoredAny, MapAccess, Visitor};
use serde_json::Value;
use sidedesk_shared::Json;
use sidedesk_shared::agent_tools::AgentTool;
use std::path::{Path, PathBuf};

/// Reads an environment variable. They are only right for the tool that started this server.
pub type Variable = dyn Fn(&str) -> Option<String> + Send + Sync;

/// The chat's id, when the tool says it, and its folder.
pub type Chat = (Option<String>, String);

/// `meta`: what the tool sent along with the call. `owner`: its own process. `last`: what was found before, for when the tool
/// is just writing its file, or doesn't say it this time.
pub fn find(tool: Option<&AgentTool>, meta: Option<&Json>, owner: Option<u32>, variable: &Variable, folder: &str, last: Option<&Chat>) -> Chat {
    if tool.is_some_and(|t| t.id == "claude") {
        // This file follows /clear and /resume, which the variables don't.
        let own = || PathBuf::from(variable("USERPROFILE").unwrap_or_default()).join(".claude");
        let home = variable("CLAUDE_CONFIG_DIR").map_or_else(own, PathBuf::from);
        if let Some((id, folder)) = owner.and_then(|pid| read(&home.join("sessions").join(format!("{pid}.json")))) {
            return (Some(id), folder);
        }
        if let Some(last) = last.filter(|last| last.0.is_some()) {
            return last.clone();
        }
        return (variable("CLAUDE_CODE_SESSION_ID").filter(|id| is_valid(id)), variable("CLAUDE_PROJECT_DIR").unwrap_or_else(|| folder.into()));
    }
    (sent(tool, meta).or_else(|| last?.0.clone()), folder.into())
}

/// The id that came along with a call.
pub fn sent(tool: Option<&AgentTool>, meta: Option<&Json>) -> Option<String> {
    tool.and_then(|t| meta?.get(t.chat_key.as_ref()?)?.as_str()).filter(|id| is_valid(id)).map(Into::into)
}

#[derive(Default)]
struct Session {
    id: Option<String>,
    folder: Option<String>,
}

/// Read as far as it goes: Claude Code can leave the end of this file off.
fn read(file: &Path) -> Option<(String, String)> {
    let bytes = std::fs::read(file).ok()?;
    let mut session = Session::default();
    _ = serde_json::Deserializer::from_slice(&bytes).deserialize_map(&mut session);
    Some((session.id?, session.folder.filter(|f| !f.is_empty())?))
}

impl<'de> Visitor<'de> for &mut Session {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while (self.id.is_none() || self.folder.is_none())
            && let Some(name) = map.next_key::<String>()?
        {
            match name.as_str() {
                "sessionId" => {
                    if let Value::String(id) = map.next_value()? {
                        self.id = Some(id).filter(|id| is_valid(id));
                    }
                }
                "cwd" => {
                    if let Value::String(folder) = map.next_value()? {
                        self.folder = Some(folder);
                    }
                }
                _ => _ = map.next_value::<IgnoredAny>()?,
            }
        }
        Ok(())
    }
}

/// It becomes an argument of the tool and part of a file's name, so it must not look like an option or a path.
fn is_valid(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.chars().count() <= 100
        && id.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sidedesk_shared::agent_tools;
    use std::collections::HashMap;

    struct Home {
        folder: PathBuf,
        variables: HashMap<&'static str, String>,
    }

    impl Home {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("sidedesk-chat-{}-{name}", std::process::id()));
            std::fs::create_dir_all(folder.join(r".claude\sessions")).unwrap();
            let home = folder.to_str().unwrap().to_owned();
            let variables = [("USERPROFILE", home), ("CLAUDE_CODE_SESSION_ID", "old-1".into()), ("CLAUDE_PROJECT_DIR", r"C:\old".into())];
            Self { folder, variables: variables.into() }
        }

        fn sessions(&self, text: &str) {
            std::fs::write(self.folder.join(r".claude\sessions\42.json"), text).unwrap();
        }

        fn find(&self, tool: &str, meta: &str, owner: Option<u32>) -> (Option<String>, String) {
            let variables = self.variables.clone();
            let meta: Option<Json> = serde_json::from_str(meta).ok();
            find(agent_tools::by_id(tool), meta.as_ref(), owner, &move |name| variables.get(name).cloned(), r"C:\here", None)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    fn chat(id: &str, folder: &str) -> (Option<String>, String) {
        (Some(id.into()), folder.into())
    }

    #[test]
    fn claude_says_in_a_file_which_chat_is_open_now() {
        let mut home = Home::new("file");
        assert_eq!(home.find("claude", "", Some(42)), chat("old-1", r"C:\old"));
        home.sessions(r#"{"pid":42,"sessionId":"new-2","cwd":"C:\\new","name":"secret"}"#);
        assert_eq!(home.find("claude", "", Some(42)), chat("new-2", r"C:\new"));
        assert_eq!(home.find("claude", "", None), chat("old-1", r"C:\old"));
        // Without its end.
        home.sessions(r#"{"pid":42,"sessionId":"new-3","cwd":"C:\\new","peer":{"sessionId":"no"},"updatedAt":17980"#);
        assert_eq!(home.find("claude", "", Some(42)), chat("new-3", r"C:\new"));
        // Its files can be elsewhere.
        std::fs::rename(home.folder.join(".claude"), home.folder.join("moved")).unwrap();
        assert_eq!(home.find("claude", "", Some(42)), chat("old-1", r"C:\old"));
        home.variables.insert("CLAUDE_CONFIG_DIR", home.folder.join("moved").to_str().unwrap().into());
        assert_eq!(home.find("claude", "", Some(42)), chat("new-3", r"C:\new"));
    }

    #[test]
    fn a_damaged_file_is_as_none() {
        let home = Home::new("damaged");
        for text in [
            "",
            r#"{"sessionId":"new-2","cw"#,
            r#"{"sessionId":"new-2"}"#,
            r#"{"sessionId":7,"cwd":"C:\\new"}"#,
            r#"{"sessionId":"--help","cwd":"C:\\new"}"#,
            r#"{"sessionId":"..\\x","cwd":"C:\\new"}"#,
            r#"{"sessionId":"new-2","cwd":""}"#,
            "[]",
        ] {
            home.sessions(text);
            assert_eq!(home.find("claude", "", Some(42)), chat("old-1", r"C:\old"), "{text}");
        }
        // It is just being written: that doesn't change the chat.
        let last = chat("new-2", r"C:\new");
        let folder = home.folder.to_str().unwrap().to_owned();
        let variable = move |name: &str| (name == "USERPROFILE").then(|| folder.clone());
        assert_eq!(find(agent_tools::by_id("claude"), None, Some(42), &variable, r"C:\here", Some(&last)), last);
    }

    /// As Codex 0.179 and OpenCode 2.2 send it. The variables of a Claude Code around them mean nothing.
    #[test]
    fn others_send_it_with_each_call() {
        let home = Home::new("others");
        for (tool, meta, id) in [
            ("codex", r#"{"callId":"c1","threadId":"t-2","sessionId":"s-1","progressToken":1}"#, Some("s-1")),
            ("opencode", r#"{"ai.opencode/sessionID":"ses_1"}"#, Some("ses_1")),
            ("antigravity", r#"{"antigravity.google/conversation_id":"c-1"}"#, Some("c-1")),
            ("codex", r#"{"sessionId":7}"#, None),
            ("codex", r#"{"sessionId":"-c x=y"}"#, None),
            ("codex", "", None),
            ("cursor", r#"{"sessionId":"s-1"}"#, None),
            ("no such tool", r#"{"sessionId":"s-1"}"#, None),
        ] {
            assert_eq!(home.find(tool, meta, Some(42)), (id.map(Into::into), r"C:\here".into()), "{tool} {meta}");
        }
    }
}
