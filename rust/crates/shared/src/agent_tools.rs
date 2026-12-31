//! Everything SideDesk knows about the AI tools that can use the agent desktop, and those the user added in agents.json.

use serde_json::Value;
use sidedesk_win::shell;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where a tool keeps its MCP servers, or the arguments with which it adds and removes one itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentConnection {
    pub file: String,
    /// The path to the servers inside the file, such as "mcp/servers".
    pub key: String,
    /// None when the tool has no command for it, so the file is changed directly.
    pub add: Option<Vec<String>>,
    pub remove: Option<Vec<String>>,
    pub typed: bool,
    /// The folder of the file when the user has set the variable in it.
    pub folder: Option<String>,
    /// The file that a newer version of the tool uses, when its folder is there.
    pub newer: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentTool {
    pub id: String,
    pub name: String,
    /// What the names it gives itself over MCP start with.
    pub labels: Vec<String>,
    /// The name of its file, or a full path. Empty when it can't be given tasks.
    pub program: String,
    /// The folders where it can be besides those on PATH.
    pub places: Vec<String>,
    /// Where npm puts it, from npm's global folder on. That one is on PATH, but holds only scripts that start it.
    pub npm: Vec<String>,
    /// Under what name it sends the id of the chat along with every call.
    pub chat_key: Option<String>,
    pub connection: Option<AgentConnection>,
}

impl AgentTool {
    /// The name of its process, without ".exe".
    pub fn process(&self) -> &str {
        Path::new(&self.program).file_stem().and_then(|stem| stem.to_str()).unwrap_or_default()
    }

    /// Its program on this computer.
    pub fn find(&self) -> Option<String> {
        if self.program.is_empty() {
            return None;
        }
        self.find_on(&std::env::var("PATH").unwrap_or_default(), shell::expand)
    }

    /// In the order of PATH, as a terminal finds it, and then in the places.
    fn find_on(&self, path: &str, expand: impl Fn(&str) -> String) -> Option<String> {
        let on_path = path.split(';').map(|folder| folder.trim().trim_matches('"').to_string());
        on_path
            .chain(self.places.iter().map(|place| expand(place)))
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
            .flat_map(|folder| std::iter::once(folder.clone()).chain(self.npm.iter().map(move |inside| folder.join(inside))))
            .map(|folder| folder.join(&self.program))
            .find(|file| file.is_file())
            .map(|file| file.to_string_lossy().into_owned())
    }
}

/// The built-in tools and the user's own, read once.
pub fn all() -> &'static [AgentTool] {
    static ALL: OnceLock<Vec<AgentTool>> = OnceLock::new();
    ALL.get_or_init(|| with(&crate::state::local_app_data().join("SideDesk").join("agents.json")))
}

pub fn by_id(id: &str) -> Option<&'static AgentTool> {
    all().iter().find(|t| t.id == id)
}

/// The tool behind the name an MCP client gives itself. The longest match wins: "claude-ai" is not "claude".
pub fn by_label(label: &str) -> Option<&'static AgentTool> {
    longest(all(), label)
}

fn longest<'a>(tools: &'a [AgentTool], label: &str) -> Option<&'a AgentTool> {
    let starts = |start: &str| label.as_bytes().get(..start.len()).is_some_and(|head| head.eq_ignore_ascii_case(start.as_bytes()));
    let mut best: Option<(usize, &AgentTool)> = None;
    for tool in tools {
        for start in &tool.labels {
            if starts(start) && best.is_none_or(|(length, _)| start.len() > length) {
                best = Some((start.len(), tool));
            }
        }
    }
    best.map(|(_, tool)| tool)
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| w.to_string()).collect()
}

fn tool(id: &str, name: &str, program: &str, places: &[&str], npm: &[&str], connection: AgentConnection) -> AgentTool {
    AgentTool {
        id: id.into(),
        name: name.into(),
        labels: vec![id.into()],
        program: program.into(),
        places: words(places),
        npm: words(npm),
        chat_key: None,
        connection: Some(connection),
    }
}

fn file(file: &str, key: &str) -> AgentConnection {
    AgentConnection { file: file.into(), key: key.into(), ..Default::default() }
}

fn built_in() -> Vec<AgentTool> {
    const NPM: &str = r"%APPDATA%\npm";
    const CLAUDE_NPM: [&str; 2] = [
        r"node_modules\@anthropic-ai\claude-code\node_modules\@anthropic-ai\claude-code-win32-x64",
        r"node_modules\@anthropic-ai\claude-code\node_modules\@anthropic-ai\claude-code-win32-arm64",
    ];
    const CODEX_NPM: [&str; 2] = [
        r"node_modules\@openai\codex\node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc\bin",
        r"node_modules\@openai\codex\node_modules\@openai\codex-win32-arm64\vendor\aarch64-pc-windows-msvc\bin",
    ];
    let claude = AgentConnection {
        add: Some(words(&["mcp", "add", "{name}", "-s", "user", "--", "{cli}", "mcp"])),
        remove: Some(words(&["mcp", "remove", "{name}", "-s", "user"])),
        folder: Some("%CLAUDE_CONFIG_DIR%".into()),
        ..file(r"%USERPROFILE%\.claude.json", "mcpServers")
    };
    let codex = AgentConnection {
        add: Some(words(&["mcp", "add", "{name}", "--", "{cli}", "mcp"])),
        remove: Some(words(&["mcp", "remove", "{name}"])),
        folder: Some("%CODEX_HOME%".into()),
        ..file(r"%USERPROFILE%\.codex\config.toml", "mcp_servers")
    };
    let antigravity = AgentConnection {
        add: Some(words(&["mcp", "add", "{name}", "{cli}", "mcp"])),
        remove: Some(words(&["mcp", "remove", "{name}"])),
        ..file(r"%USERPROFILE%\.gemini\config\mcp_config.json", "mcpServers")
    };
    let opencode = AgentConnection {
        add: Some(words(&["mcp", "add", "--global", "{name}", "--", "{cli}", "mcp"])),
        folder: Some(r"%XDG_CONFIG_HOME%\opencode".into()),
        ..file(r"%USERPROFILE%\.config\opencode\opencode.json", "mcp/servers")
    };
    let desktop = AgentConnection {
        newer: Some(r"%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc\claude_desktop_config.json".into()),
        ..file(r"%APPDATA%\Claude\claude_desktop_config.json", "mcpServers")
    };
    let typed = |name: &str, key: &str| AgentConnection { typed: true, ..file(name, key) };
    let chats = |key: &str, tool: AgentTool| AgentTool { chat_key: Some(key.into()), ..tool };
    vec![
        tool("claude", "Claude Code", "claude.exe", &[r"%USERPROFILE%\.local\bin", NPM], &CLAUDE_NPM, claude),
        chats("sessionId", tool("codex", "Codex", "codex.exe", &[r"%LOCALAPPDATA%\Programs\OpenAI\Codex\bin", NPM], &CODEX_NPM, codex)),
        chats("antigravity.google/conversation_id", tool("antigravity", "Antigravity", "agy.exe", &[r"%LOCALAPPDATA%\agy\bin"], &[], antigravity)),
        chats(
            "ai.opencode/sessionID",
            tool("opencode", "OpenCode", "opencode.exe", &[r"%USERPROFILE%\.opencode\bin", NPM], &[r"node_modules\@opencode\cli\bin"], opencode),
        ),
        AgentTool { labels: words(&["claude-ai"]), ..tool("claude-desktop", "Claude Desktop", "", &[], &[], desktop) },
        tool("cursor", "Cursor", "", &[], &[], typed(r"%USERPROFILE%\.cursor\mcp.json", "mcpServers")),
        AgentTool {
            labels: words(&["visual studio code", "vscode"]),
            ..tool("vscode", "VS Code (Copilot)", "", &[], &[], typed(r"%APPDATA%\Code\User\mcp.json", "servers"))
        },
        tool("windsurf", "Windsurf", "", &[], &[], file(r"%USERPROFILE%\.codeium\windsurf\mcp_config.json", "mcpServers")),
    ]
}

/// The built-in tools with those of a file added. A damaged file or entry is skipped.
fn with(file: &Path) -> Vec<AgentTool> {
    let mut tools = built_in();
    for added in crate::read_text(file).ok().and_then(|text| added(&text)).unwrap_or_default() {
        if added.id.is_empty() || added.name.is_empty() || tools.iter().any(|t| t.id == added.id) {
            continue;
        }
        // A .cmd or .bat file would run parts of a task's text as commands.
        let program = match added.program {
            Some(program) if program.to_ascii_lowercase().ends_with(".exe") => shell::expand(&program),
            _ => String::new(),
        };
        let labels = added.labels.unwrap_or_else(|| vec![added.id.clone()]);
        tools.push(AgentTool { id: added.id, name: added.name, labels, program, ..Default::default() });
    }
    tools
}

#[derive(Default)]
struct Added {
    id: String,
    name: String,
    program: Option<String>,
    labels: Option<Vec<String>>,
}

/// None when the file is damaged: as with .NET's serializer, one value of a wrong type rejects all of it.
fn added(text: &str) -> Option<Vec<Added>> {
    let entries = match serde_json::from_str(&plain_json(text)).ok()? {
        Value::Null => return Some(Vec::new()),
        Value::Array(entries) => entries,
        _ => return None,
    };
    let mut all = Vec::new();
    for entry in entries {
        let fields = match entry {
            Value::Null => continue,
            Value::Object(fields) => fields,
            _ => return None,
        };
        let mut added = Added::default();
        for (name, value) in fields {
            match name.to_ascii_lowercase().as_str() {
                "id" => added.id = string(value)?.unwrap_or_default(),
                "name" => added.name = string(value)?.unwrap_or_default(),
                "program" => added.program = string(value)?,
                "labels" => added.labels = strings(value)?,
                // Only the app uses these two, but a wrong type there makes the file a damaged one for all.
                "icon" => drop(string(value)?),
                "args" => drop(strings(value)?),
                _ => {}
            }
        }
        all.push(added);
    }
    Some(all)
}

fn string(value: Value) -> Option<Option<String>> {
    match value {
        Value::Null => Some(None),
        Value::String(text) => Some(Some(text)),
        _ => None,
    }
}

fn strings(value: Value) -> Option<Option<Vec<String>>> {
    match value {
        Value::Null => Some(None),
        Value::Array(items) => Some(Some(items.into_iter().map(string).collect::<Option<Vec<_>>>()?.into_iter().flatten().collect())),
        _ => None,
    }
}

/// JSON without the comments and trailing commas that the user may have written.
fn plain_json(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    // Where a comma is that only space and comments have followed, and whether a value stands before the next one.
    let (mut comma, mut value) = (None, false);
    let mut rest = text;
    while let Some(next) = rest.chars().next() {
        let mut length = next.len_utf8();
        if rest.starts_with("//") {
            length = rest.find(['\n', '\r']).unwrap_or(rest.len());
            plain.push(' ');
        } else if let Some(end) = rest.strip_prefix("/*").and_then(|inside| inside.find("*/")) {
            length = end + 4;
            plain.push(' ');
        } else if next == '"' {
            length = 1 + quoted(&rest[1..]);
            plain.push_str(&rest[..length]);
            (comma, value) = (None, true);
        } else {
            match next {
                ',' => (comma, value) = (value.then_some(plain.len()), false),
                ']' | '}' => {
                    if let Some(at) = comma.take() {
                        plain.replace_range(at..=at, " ");
                    }
                    value = true;
                }
                '[' | '{' => (comma, value) = (None, false),
                c if c.is_whitespace() => {}
                _ => (comma, value) = (None, true),
            }
            plain.push(next);
        }
        rest = &rest[length..];
    }
    plain
}

/// The bytes of a string after its opening quote, with the closing one.
fn quoted(text: &str) -> usize {
    let mut escaped = false;
    for (at, byte) in text.bytes().enumerate() {
        if byte == b'"' && !escaped {
            return at + 1;
        }
        escaped = byte == b'\\' && !escaped;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scratch;

    fn read(json: &str) -> Vec<AgentTool> {
        let folder = Scratch::new();
        let file = folder.0.join("agents.json");
        std::fs::write(&file, json).unwrap();
        with(&file)
    }

    fn of(json: &str, id: &str) -> Option<AgentTool> {
        read(json).into_iter().find(|t| t.id == id)
    }

    #[test]
    fn the_user_can_add_a_tool() {
        let json = r#"[{ "id": "mine", "name": "My agent", "program": "C:\\tools\\mine.exe", "args": ["run", "--task={prompt}"], "labels": ["my-client"] },]"#;
        let tool = of(json, "mine").unwrap();
        assert_eq!((tool.name.as_str(), tool.process(), tool.program.as_str()), ("My agent", "mine", r"C:\tools\mine.exe"));
        assert_eq!(tool.labels, ["my-client"]);
        assert_eq!(tool.connection, None);
    }

    #[test]
    fn a_batch_file_is_never_given_a_task() {
        assert_eq!(of(r#"[{ "id": "mine", "name": "Mine", "program": "C:\\tools\\mine.cmd" }]"#, "mine").unwrap().program, "");
    }

    #[test]
    fn a_damaged_file_leaves_the_built_in_tools() {
        for json in ["{ not json", r#"[null, { "id": "x" }]"#, "null", "[,]", "{}", "[1]", r#"[{"id":"x","name":"X","args":"no"}]"#, "[] /* open"] {
            assert_eq!(read(json), built_in(), "{json}");
        }
        assert_eq!(with(Path::new(r"C:\no\such\agents.json")), built_in());
    }

    #[test]
    fn comments_trailing_commas_and_any_case_are_read() {
        let json = "\u{feff}// mine\n[ /* one */ { \"ID\": \"mine\", \"Name\": \"a // , ] \\\" b\", \"unknown\": [1,], }, // last\n ]";
        let tool = of(json, "mine").unwrap();
        assert_eq!((tool.name.as_str(), &tool.labels[..]), ("a // , ] \" b", &["mine".to_string()][..]));
    }

    #[test]
    fn a_built_in_tool_is_not_replaced() {
        assert_eq!(of(r#"[{ "id": "claude", "name": "Other" }]"#, "claude").unwrap().name, "Claude Code");
    }

    #[test]
    fn ids_and_labels_are_unique() {
        let tools = built_in();
        let mut ids: Vec<_> = tools.iter().map(|t| &t.id).collect();
        let mut labels: Vec<_> = tools.iter().flat_map(|t| &t.labels).collect();
        let counts = (ids.len(), labels.len());
        ids.sort();
        ids.dedup();
        labels.sort();
        labels.dedup();
        assert_eq!(counts, (ids.len(), labels.len()));
    }

    #[test]
    fn the_longest_label_wins() {
        let tools = built_in();
        let id = |label| longest(&tools, label).map(|t| t.id.as_str());
        assert_eq!(id("Claude-AI/1.0"), Some("claude-desktop"));
        assert_eq!(id("claude-code"), Some("claude"));
        assert_eq!(id("Visual Studio Code - Insiders"), Some("vscode"));
        assert_eq!((id("clau"), id("é"), id("")), (None, None, None));
    }

    #[test]
    fn what_npm_installed_is_found_in_any_of_its_folders() {
        let folder = Scratch::new();
        let (home, nvm) = (folder.0.join("home"), folder.0.join("nodejs"));
        let of_home = home.to_str().unwrap();
        let expand = |place: &str| place.replace("%USERPROFILE%", of_home).replace("%APPDATA%", of_home).replace("%LOCALAPPDATA%", of_home);
        let path = format!(r"relative;; {} ;C:\no\such", nvm.display());
        let tools = built_in();
        let find = |id: &str| tools.iter().find(|t| t.id == id).unwrap().find_on(&path, expand).map(PathBuf::from);
        let write = |root: &Path, file: &str| {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "").unwrap();
            Some(root.join(file))
        };
        for (id, own, npm) in [
            (
                "claude",
                r".local\bin\claude.exe",
                r"node_modules\@anthropic-ai\claude-code\node_modules\@anthropic-ai\claude-code-win32-arm64\claude.exe",
            ),
            (
                "codex",
                r"Programs\OpenAI\Codex\bin\codex.exe",
                r"node_modules\@openai\codex\node_modules\@openai\codex-win32-arm64\vendor\aarch64-pc-windows-msvc\bin\codex.exe",
            ),
            ("opencode", r".opencode\bin\opencode.exe", r"node_modules\@opencode\cli\bin\opencode.exe"),
        ] {
            write(&nvm, &format!("{id}.cmd"));
            assert_eq!(find(id), None);
            assert_eq!(write(&home, &format!(r"npm\{npm}")), find(id));
            // Its own folder comes before npm's usual one, and PATH before both.
            assert_eq!(write(&home, own), find(id));
            assert_eq!(write(&nvm, npm), find(id));
            let x64 = npm.replace("arm64", "x64").replace("aarch64", "x86_64");
            assert_eq!(write(&nvm, &x64), find(id));
        }
    }

    #[test]
    fn a_program_is_found_in_its_places() {
        let folder = Scratch::new();
        std::fs::write(folder.0.join("sidedesk-test-tool.exe"), "").unwrap();
        let place = folder.0.to_string_lossy().into_owned();
        let tool = AgentTool { program: "sidedesk-test-tool.exe".into(), places: vec!["relative".into(), place], ..Default::default() };
        assert_eq!(tool.find(), Some(folder.0.join(&tool.program).to_string_lossy().into_owned()));
        assert_eq!(AgentTool::default().find(), None);
    }
}
