use serde_json::{Value, json};
use sidedesk_shared::Failure;
use sidedesk_shared::agent_tools::{self, AgentTool};
use sidedesk_shared::connector::Connector;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

fn tool(id: &str) -> &'static AgentTool {
    agent_tools::by_id(id).unwrap()
}

type Act = Rc<dyn Fn(&Home, &[String])>;

/// A temporary folder in place of the user's own.
#[derive(Clone)]
struct Home {
    folder: PathBuf,
    cli: String,
    ran: Rc<RefCell<Vec<String>>>,
    /// A variable that the user has set, and its folder.
    moved: Option<(&'static str, PathBuf)>,
}

impl Drop for Home {
    fn drop(&mut self) {
        // Clones live in a connector's closures; the last one removes the folder.
        if Rc::strong_count(&self.ran) == 1 {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

impl Home {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("sidedesk-test-home-{}-{name}", std::process::id()));
        let cli = folder.join(r"app\SideDeskCli.exe").to_string_lossy().into_owned();
        write(&cli, "");
        Self { folder, cli, ran: Rc::default(), moved: None }
    }

    fn expand(&self, path: &str) -> String {
        let path = self.moved.as_ref().map_or_else(|| path.to_owned(), |(name, folder)| path.replace(name, &folder.to_string_lossy()));
        let home = self.folder.to_string_lossy();
        ["%USERPROFILE%", "%LOCALAPPDATA%", "%APPDATA%"].iter().fold(path, |path, name| path.replace(name, &home))
    }

    fn file(&self, id: &str) -> String {
        self.expand(&tool(id).connection.as_ref().unwrap().file)
    }

    fn settings(&self, id: &str, text: &str) -> String {
        write(&self.file(id), text)
    }

    fn connector(&self, installed: &'static [&'static str]) -> Connector {
        self.connector_with(installed, Rc::new(|_, _| {}))
    }

    fn connector_with(&self, installed: &'static [&'static str], act: Act) -> Connector {
        let mut connector = Connector::new(&self.cli);
        let (expand, run) = (self.clone(), self.clone());
        connector.expand = Box::new(move |path| expand.expand(path));
        connector.find = Box::new(move |t| installed.contains(&t.id.as_str()).then(|| format!("{}.exe", t.id)));
        connector.run = Box::new(move |_, program, arguments| {
            run.ran.borrow_mut().push(format!("{program} {}", arguments.join(" ")));
            act(&run, arguments);
            Ok(())
        });
        connector
    }

    fn entry(&self, cli: Option<&str>) -> String {
        format!(r#"{{ "command": {}, "args": ["mcp"] }}"#, json!(cli.unwrap_or(&self.cli)))
    }

    fn connected_claude(&self) -> String {
        format!(r#"{{ "mcpServers": {{ "sidedesk": {} }} }}"#, self.entry(None))
    }
}

fn write(file: &str, text: &str) -> String {
    std::fs::create_dir_all(Path::new(file).parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    file.into()
}

fn read(file: &str) -> String {
    std::fs::read_to_string(file).unwrap()
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn failure(result: Result<(), Failure>) -> String {
    result.unwrap_err().0
}

#[test]
fn uses_the_newer_settings_folder_when_the_tool_has_it() {
    let home = Home::new("newer");
    let old = home.settings("claude-desktop", "{}");
    let file = write(&home.expand(tool("claude-desktop").connection.as_ref().unwrap().newer.as_ref().unwrap()), "{}");
    home.connector(&[]).connect(tool("claude-desktop")).unwrap();
    assert!(read(&file).contains("sidedesk"));
    assert_eq!(read(&old), "{}");
}

#[test]
fn lists_the_tools_that_are_here() {
    let home = Home::new("list");
    home.settings("cursor", "{}");
    let ids: Vec<&str> = home.connector(&["codex"]).tools().iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["codex", "cursor"]);
}

#[test]
fn reads_whether_a_tool_is_connected() {
    let cases: &[(&'static str, &str, bool)] = &[
        ("claude", r#"{ "mcpServers": { "sidedesk": ENTRY } }"#, true),
        ("claude", r#"{ /* mine */ "mcpServers": { "sidedesk": ENTRY, }, }"#, true),
        ("claude", r#"{ "mcpServers": { "other": ENTRY } }"#, false),
        ("claude", r#"{ "projects": { "sidedesk": ENTRY } }"#, false),
        ("claude", r#"{ "mcpServers": { "sidedesk": { "command": "C:\\gone\\SideDeskCli.exe" } } }"#, false),
        ("claude", r#"{ "mcpServers": { "sidedesk": { "command": 5 } } }"#, false),
        ("claude", r#"{ "mcpServers": [] }"#, false),
        ("claude", "{ not json", false),
        ("claude", "", false),
        ("claude", r#"{ "mcpServers": { "sidedesk": ENTRY }, "mcpServers": {} }"#, false),
        ("claude", r#"{ "x": { "a": 1, "a": 2 }, "mcpServers": { "sidedesk": ENTRY } }"#, true),
        ("claude", "\u{feff}{ \"mcpServers\": { \"sidedesk\": ENTRY } }", true),
        ("opencode", r#"{ "mcp": { "servers": { "sidedesk": { "type": "local", "command": [CLI, "mcp"] } } } }"#, true),
        ("opencode", r#"{ "mcp": { "servers": { "sidedesk": { "type": "local", "command": [CLI, "mcp"], "enabled": false } } } }"#, false),
        ("opencode", r#"{ "mcp": { "servers": { "sidedesk": { "type": "local", "command": [] } } } }"#, false),
        ("antigravity", r#"{ "mcpServers": { "sidedesk": { "command": CLI, "disabled": true } } }"#, false),
        ("codex", "model = \"x\"\r\n\r\n[mcp_servers.sidedesk]\r\nargs = [\"mcp\"]\r\ncommand = 'RAW'\r\n\r\n[other]\r\nenabled = false\r\n", true),
        ("codex", "[mcp_servers.sidedesk]\ncommand = CLI", true),
        ("codex", "[mcp_servers.sidedesk]\r\ncommand = '''RAW'''\r\nargs = [\"mcp\"]\r\n", true),
        ("codex", "[mcp_servers.sidedesk]\ncommand = \"\"\"\nESCAPED\"\"\"\n", true),
        ("opencode", "{ // mine\n \"mcp\": { \"servers\": { /* a */ \"sidedesk\": { \"command\": [CLI, \"mcp\",], }, }, }, }", true),
        ("codex", " [ mcp_servers . 'sidedesk' ] # mine\ncommand = 'RAW'\nenabled = falsehood\n", true),
        ("codex", "[mcp_servers.sidedesk]\ncommand = 'RAW'\nenabled = false\n", false),
        ("codex", "[mcp_servers.sidedesk]\nargs = []\n[mcp_servers.other]\ncommand = 'RAW'\n", false),
        ("codex", "# [mcp_servers.sidedesk]\ncommand = 'RAW'\n", false),
        ("codex", "[mcp_servers.sidedesk_old]\ncommand = 'RAW'\n", false),
    ];
    let home = Home::new("reads");
    for (id, text, connected) in cases {
        let text = text.replace("ENTRY", &home.entry(None)).replace("CLI", &json!(home.cli).to_string()).replace("RAW", &home.cli);
        let text = text.replace("ESCAPED", &home.cli.replace('\\', r"\\"));
        home.settings(id, &text);
        let installed: &'static [&'static str] = vec![*id].leak();
        assert_eq!(home.connector(installed).is_connected(tool(id)), Ok(*connected), "{id} {text}");
    }
}

#[test]
fn settings_that_cannot_be_read_are_said_to_be_so() {
    let home = Home::new("unreadable");
    std::fs::create_dir_all(home.file("cursor")).unwrap();
    assert!(home.connector(&[]).is_connected(tool("cursor")).unwrap_err().0.starts_with("Cursor's settings can't be read: "));
}

#[test]
fn follows_a_settings_folder_that_the_user_moved() {
    let mut home = Home::new("moved");
    let elsewhere = home.folder.join("elsewhere");
    write(&elsewhere.join("config.toml").to_string_lossy(), &format!("[mcp_servers.sidedesk]\ncommand = '{}'\n", home.cli));
    home.moved = Some(("%CODEX_HOME%", elsewhere.clone()));
    assert_eq!(home.connector(&["codex"]).is_connected(tool("codex")), Ok(true));

    // OpenCode has a folder of its own in that one.
    let usual = home.settings("opencode", "{}");
    let entry = format!(r#"{{ "mcp": {{ "servers": {{ "sidedesk": {} }} }} }}"#, home.entry(None));
    let file = write(&elsewhere.join(r"opencode\opencode.jsonc").to_string_lossy(), &entry);
    assert_eq!(home.connector(&["opencode"]).is_connected(tool("opencode")), Ok(false));
    home.moved = Some(("%XDG_CONFIG_HOME%", elsewhere));
    assert_eq!(home.connector(&["opencode"]).is_connected(tool("opencode")), Ok(true));
    home.connector(&["opencode"]).disconnect(tool("opencode")).unwrap();
    assert!(!read(&file).contains("sidedesk") && read(&usual) == "{}");
}

#[test]
fn connects_with_the_tools_own_command() {
    let home = Home::new("own");
    let connector = home.connector_with(
        &["claude"],
        Rc::new(|home, _| {
            home.settings("claude", &home.connected_claude());
        }),
    );
    connector.connect(tool("claude")).unwrap();
    assert_eq!(*home.ran.borrow(), [format!("claude.exe mcp add sidedesk -s user -- {} mcp", home.cli)]);
}

#[test]
fn an_old_entry_is_removed_first_and_a_right_one_is_left() {
    let home = Home::new("old");
    home.settings("claude", &format!(r#"{{ "mcpServers": {{ "sidedesk": {} }} }}"#, home.entry(Some(r"C:\gone\SideDeskCli.exe"))));
    let connector = home.connector_with(
        &["claude"],
        Rc::new(|home, a| {
            let text = if a[1] == "add" { home.connected_claude() } else { "{}".into() };
            home.settings("claude", &text);
        }),
    );
    connector.connect(tool("claude")).unwrap();
    connector.connect(tool("claude")).unwrap();
    assert_eq!(home.ran.borrow().iter().map(|r| r.split(' ').nth(2).unwrap().to_owned()).collect::<Vec<_>>(), ["remove", "add"]);
}

#[test]
fn a_command_that_changes_nothing_is_a_failure() {
    let home = Home::new("nothing");
    assert!(failure(home.connector(&["claude"]).connect(tool("claude"))).contains("isn't connected"));
    home.settings("claude", &home.connected_claude());
    assert!(failure(home.connector(&["claude"]).disconnect(tool("claude"))).contains("still connected"));
}

#[test]
fn edits_only_its_own_entry_and_keeps_a_copy() {
    let before = r#"{ "servers": { "other": { "command": "naïve \u003C日本\u003E.exe", "n": 1.50 } }, "inputs": [1, null] }"#;
    let home = Home::new("edits");
    let file = home.settings("vscode", before);
    let connector = home.connector(&[]);
    connector.connect(tool("vscode")).unwrap();
    let root = parsed(&read(&file));
    assert_eq!(connector.is_connected(tool("vscode")), Ok(true));
    assert_eq!(root["servers"]["sidedesk"]["type"], "stdio");
    assert_eq!(read(&format!("{file}.bak-sidedesk")), before);
    let entry = format!(
        "    \"sidedesk\": {{\r\n      \"type\": \"stdio\",\r\n      \"command\": {},\r\n      \"args\": [\r\n        \"mcp\"\r\n      ]\r\n    }}",
        json!(home.cli)
    );
    assert!(read(&file).contains(&entry), "{}", read(&file));

    connector.disconnect(tool("vscode")).unwrap();
    // The same members, in the same order, with the same numbers.
    assert_eq!(parsed(&read(&file)).to_string(), parsed(before).to_string());
    assert_eq!(read(&format!("{file}.bak-sidedesk")), before);
    assert!(!Path::new(&format!("{file}.new-sidedesk")).exists());
    assert!(home.ran.borrow().is_empty());
}

#[test]
fn an_entry_in_the_middle_is_changed_and_removed_in_place() {
    let home = Home::new("middle");
    let file = home.settings("cursor", r#"{"a":1,"mcpServers":{"x":{},"sidedesk":{},"y":{"k":1,"k":2}},"z":2}"#);
    let names =
        |text: &str| ["\"a\"", "\"x\"", "\"sidedesk\"", "\"y\"", "\"z\""].iter().filter_map(|n| Some((text.find(n)?, *n))).collect::<Vec<_>>();
    let in_order = |text: &str| names(text).windows(2).all(|w| w[0].0 < w[1].0);
    home.connector(&[]).connect(tool("cursor")).unwrap();
    assert!(in_order(&read(&file)) && read(&file).matches("\"k\"").count() == 2, "{}", read(&file));
    home.connector(&[]).disconnect(tool("cursor")).unwrap();
    assert!(in_order(&read(&file)) && !read(&file).contains("sidedesk"), "{}", read(&file));
}

#[test]
fn a_file_it_would_damage_is_left_alone() {
    let home = Home::new("damage");
    for text in ["{ // my note\n \"mcpServers\": {} }", r#"{ "mcpServers": [] }"#, "[]", r#"{ "a": 1, "a": 2 }"#, r#"{ "mcpServers": {}, }"#] {
        let file = home.settings("cursor", text);
        assert!(failure(home.connector(&[]).connect(tool("cursor"))).contains("left it alone"), "{text}");
        assert_eq!(read(&file), text);
        assert!(!Path::new(&format!("{file}.bak-sidedesk")).exists());
    }
}

#[test]
fn a_null_or_empty_place_is_filled_and_the_mark_at_the_start_stays() {
    let home = Home::new("null");
    for (text, start) in [("", "{"), (r#"{"mcpServers":null,"z":1}"#, "{"), ("\u{feff}{}", "\u{feff}{")] {
        let file = home.settings("cursor", text);
        home.connector(&[]).connect(tool("cursor")).unwrap();
        assert!(read(&file).starts_with(start), "{text:?}");
        assert_eq!(home.connector(&[]).is_connected(tool("cursor")), Ok(true), "{text:?}");
    }
}

#[test]
fn a_link_stays_a_link() {
    let home = Home::new("link");
    let real = write(&home.folder.join(r"dotfiles\mcp.json").to_string_lossy(), r#"{"a":1}"#);
    let link = home.file("cursor");
    std::fs::create_dir_all(Path::new(&link).parent().unwrap()).unwrap();
    // Windows allows links only to administrators and in developer mode.
    if std::os::windows::fs::symlink_file(&real, &link).is_err() {
        eprintln!("not tested: Windows allows no links here");
        return;
    }
    home.connector(&[]).connect(tool("cursor")).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(read(&real).contains("sidedesk") && read(&format!("{link}.bak-sidedesk")) == r#"{"a":1}"#);
}

#[test]
fn a_file_that_can_only_be_changed_by_hand_is_named() {
    let home = Home::new("hand");
    // Codex was uninstalled, so its own command can't do it.
    let text = format!("[mcp_servers.sidedesk]\ncommand = '{}'\n", home.cli);
    let file = home.settings("codex", &text);
    let said = failure(home.connector(&[]).disconnect(tool("codex")));
    assert!(said.contains(&file) && said.contains("Remove \"sidedesk\""), "{said}");
    assert_eq!(read(&file), text);
    write(&home.file("cursor"), "");
    std::fs::write(home.file("cursor"), b"{\"a\":\"\xE9\"}").unwrap();
    assert!(failure(home.connector(&[]).connect(tool("cursor"))).contains("Add \"sidedesk\""));
}

#[test]
fn makes_the_file_when_there_is_none() {
    let home = Home::new("none");
    std::fs::create_dir_all(Path::new(&home.file("cursor")).parent().unwrap()).unwrap();
    home.connector(&[]).connect(tool("cursor")).unwrap();
    assert_eq!(home.connector(&[]).is_connected(tool("cursor")), Ok(true));
}

#[test]
fn removes_from_a_tool_without_a_command_for_it() {
    let home = Home::new("remove");
    home.settings("opencode", r#"{ "mcp": { "servers": { "sidedesk": { "command": ["x"] }, "keep": {} } } }"#);
    home.connector(&["opencode"]).disconnect(tool("opencode")).unwrap();
    assert!(home.ran.borrow().is_empty());
    assert!(read(&home.file("opencode")).contains("keep"));
    home.connector(&["opencode"]).disconnect(tool("opencode")).unwrap();
}

#[test]
fn comments_around_the_entry_survive_disconnecting() {
    let home = Home::new("comments");
    let own = format!("      \"sidedesk\": {},\r\n", home.entry(None));
    let text = |own: &str| {
        let servers = format!("    \"servers\": {{\r\n      \"keep\": {{}}, // keep\r\n{own}    }},\r\n");
        format!("\u{feff}{{\r\n  // my model\r\n  \"model\": \"x\", /* 1.50 */ \"n\": 1.50,\r\n  \"mcp\": {{\r\n{servers}  }},\r\n}}\r\n")
    };
    let file = write(&format!("{}c", home.file("opencode")), &text(&own));
    let connector = home.connector(&["opencode"]);
    assert_eq!(connector.is_connected(tool("opencode")), Ok(true));
    connector.disconnect(tool("opencode")).unwrap();
    assert_eq!(read(&file), text(""));
    assert_eq!(read(&format!("{file}.bak-sidedesk")), text(&own));
}

#[test]
fn an_entry_that_cannot_be_cut_out_safely_is_named() {
    let home = Home::new("unsafe");
    let file = home.settings("opencode", "");
    let text = format!(r#"{{ "mcp": {{ "servers": {{ "sidedesk": {} }} }}, "a": ""#, home.entry(None));
    // Not UTF-8, so it can't be written back as it was.
    let bytes = [text.as_bytes(), b"\xE9\" }"].concat();
    std::fs::write(&file, &bytes).unwrap();
    let said = failure(home.connector(&["opencode"]).disconnect(tool("opencode")));
    assert!(said.contains(&file) && said.contains("Remove \"sidedesk\""), "{said}");
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
}

#[test]
fn setup_for_other_tools_is_valid_json() {
    let home = Home::new("setup");
    assert_eq!(parsed(&home.connector(&[]).other_setup())["mcpServers"]["sidedesk"]["command"], home.cli);
}
