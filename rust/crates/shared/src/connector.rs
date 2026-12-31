//! Tells an AI tool how to reach the agent desktop, by adding one MCP server to the tool's own settings.

mod json;

use crate::Failure;
use crate::agent_tools::{self, AgentConnection, AgentTool};
use json::Node;
use std::io::{ErrorKind, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SERVER: &str = "sidedesk";
const CLI_NAME: &str = "SideDeskCli.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct Entry {
    command: Option<String>,
    enabled: bool,
}

pub type Expand = Box<dyn Fn(&str) -> String>;
pub type Find = Box<dyn Fn(&AgentTool) -> Option<String>>;
pub type Run = Box<dyn Fn(&AgentTool, &str, &[String]) -> Result<(), Failure>>;

pub struct Connector {
    /// The full path of SideDeskCli.exe.
    cli: String,
    /// Fills in the variables of a path. Replaced in tests, like the next two.
    pub expand: Expand,
    /// Where a tool's program is, or None when it isn't installed.
    pub find: Find,
    /// Runs one of a tool's own commands.
    pub run: Run,
}

impl Connector {
    pub fn new(cli: &str) -> Self {
        Self { cli: cli.into(), expand: Box::new(sidedesk_win::shell::expand), find: Box::new(AgentTool::find), run: Box::new(run_command) }
    }

    /// The tools on this PC that can be connected.
    pub fn tools(&self) -> Vec<&'static AgentTool> {
        agent_tools::all().iter().filter(|tool| self.is_here(tool)).collect()
    }

    /// A tool without a program that SideDesk can start is here when it has a folder for its settings.
    pub fn is_here(&self, tool: &AgentTool) -> bool {
        tool.connection
            .as_ref()
            .is_some_and(|connection| if tool.program.is_empty() { has_folder(&self.file_of(connection)) } else { (self.find)(tool).is_some() })
    }

    pub fn is_connected(&self, tool: &AgentTool) -> Result<bool, Failure> {
        Ok(matches!(self.read(tool)?, Some(Entry { enabled: true, command: Some(command) })
            if command.rsplit(['\\', '/']).next().is_some_and(|name| name.eq_ignore_ascii_case(CLI_NAME)) && Path::new(&command).is_file()))
    }

    pub fn connect(&self, tool: &AgentTool) -> Result<(), Failure> {
        let connection = need(tool)?;
        let entry = self.read(tool)?;
        if self.is_connected(tool)? && entry.as_ref().and_then(|e| e.command.as_deref()).is_some_and(|c| same_ignoring_case(c, &self.cli)) {
            return Ok(());
        }
        if let Some(add) = &connection.add {
            // Some tools refuse to add a name that is already there.
            if entry.is_some() {
                self.remove(tool, connection)?;
            }
            self.command(tool, add)?;
        } else {
            let mut value = if connection.typed { vec![("type".into(), Node::text("stdio"))] } else { Vec::new() };
            value.extend(self.server());
            self.edit(tool, connection, Some(Node::Object(value)))?;
        }
        if !self.is_connected(tool)? {
            return Err(Failure::new(format!("{} didn't keep the new setting, so it isn't connected.", tool.name)));
        }
        Ok(())
    }

    /// Does nothing when the tool has no entry for SideDesk.
    pub fn disconnect(&self, tool: &AgentTool) -> Result<(), Failure> {
        let connection = need(tool)?;
        if self.read(tool)?.is_none() {
            return Ok(());
        }
        self.remove(tool, connection)?;
        if self.read(tool)?.is_some() {
            return Err(Failure::new(format!("{} still has the setting, so it is still connected.", tool.name)));
        }
        Ok(())
    }

    /// The settings to paste into any other tool that supports MCP.
    pub fn other_setup(&self) -> String {
        let servers = Node::Object(vec![(SERVER.into(), Node::Object(self.server()))]);
        Node::Object(vec![("mcpServers".into(), servers)]).indented()
    }

    fn server(&self) -> Vec<(String, Node)> {
        vec![("command".into(), Node::text(&self.cli)), ("args".into(), Node::Array(vec![Node::text("mcp")]))]
    }

    fn remove(&self, tool: &AgentTool, connection: &AgentConnection) -> Result<(), Failure> {
        // Without its program, the tool's own command can't run.
        match &connection.remove {
            Some(remove) if (self.find)(tool).is_some() => self.command(tool, remove),
            _ => self.edit(tool, connection, None),
        }
    }

    fn command(&self, tool: &AgentTool, arguments: &[String]) -> Result<(), Failure> {
        let program = (self.find)(tool).ok_or_else(|| Failure::new(format!("{} isn't installed on this PC.", tool.name)))?;
        let arguments: Vec<String> = arguments.iter().map(|a| a.replace("{name}", SERVER).replace("{cli}", &self.cli)).collect();
        (self.run)(tool, &program, &arguments)
    }

    /// The settings file. A tool may use ".jsonc" for one with comments.
    fn file_of(&self, connection: &AgentConnection) -> String {
        let mut file = (self.expand)(&connection.file);
        if let Some(newer) = &connection.newer {
            let newer = (self.expand)(newer);
            if has_folder(&newer) {
                file = newer;
            }
        }
        if let Some(folder) = &connection.folder {
            let folder = (self.expand)(folder);
            if !folder.contains('%') {
                let name = Path::new(&file).file_name().unwrap_or_default();
                file = Path::new(&folder).join(name).to_string_lossy().into_owned();
            }
        }
        let commented = format!("{file}c");
        if !Path::new(&file).is_file() && Path::new(&commented).is_file() { commented } else { file }
    }

    fn read(&self, tool: &AgentTool) -> Result<Option<Entry>, Failure> {
        let Some(connection) = &tool.connection else { return Ok(None) };
        let file = self.file_of(connection);
        let text = match std::fs::read(&file) {
            Ok(bytes) => crate::decode(&bytes),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Failure::new(format!("{}'s settings can't be read: {}", tool.name, io_words(&e, Some(Path::new(&file)))))),
        };
        if connection.file.to_ascii_lowercase().ends_with(".toml") {
            return Ok(read_toml(&text, &connection.key));
        }
        Ok(read_json(&text, &connection.key))
    }

    /// Sets SideDesk's entry in a JSON file, or removes it.
    fn edit(&self, tool: &AgentTool, connection: &AgentConnection, entry: Option<Node>) -> Result<(), Failure> {
        let file = PathBuf::from(self.file_of(connection));
        let name = &tool.name;
        let act = if entry.is_some() { "Add" } else { "Remove" };
        let by_hand = || {
            Failure::new(format!("SideDesk would damage {name}'s settings, so it left it alone. {act} \"{SERVER}\" in {} yourself.", file.display()))
        };
        let failed = |e: std::io::Error| Failure::new(format!("{name}'s settings can't be changed: {}", io_words(&e, Some(&file))));
        // The file that a link leads to is replaced, not the link.
        let target = match std::fs::canonicalize(&file) {
            Ok(target) => target,
            Err(e) if e.kind() == ErrorKind::NotFound && std::fs::symlink_metadata(&file).is_err() => file.clone(),
            Err(e) => return Err(failed(e)),
        };
        let before = match std::fs::read(&target) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(failed(e)),
        };
        let bytes = before.as_deref().unwrap_or_default();
        let (mark, bytes) = bytes.strip_prefix(b"\xEF\xBB\xBF").map_or(("", bytes), |rest| ("\u{feff}", rest));
        let text = std::str::from_utf8(bytes).map_err(|_| by_hand())?;
        // An entry can be cut out without a loss, but writing one would lose the user's comments.
        let cuts = entry.is_none();
        let mut root = if text.trim().is_empty() { Node::Object(Vec::new()) } else { Node::parse(text, cuts).ok_or_else(by_hand)? };
        if !put(&mut root, &connection.key, entry).ok_or_else(by_hand)? {
            return Ok(());
        }
        let after = if cuts { json::without(text, &connection.key, SERVER).ok_or_else(by_hand)? } else { root.indented() };
        if Node::parse(&after, cuts).as_ref() != Some(&root) {
            return Err(by_hand());
        }
        let backup = with_suffix(&file, ".bak-sidedesk");
        if let Some(before) = &before
            && !backup.exists()
        {
            replace(&backup, &with_suffix(&file, ".new-sidedesk"), before).map_err(failed)?;
        }
        replace(&target, &with_suffix(&target, ".new-sidedesk"), format!("{mark}{after}").as_bytes()).map_err(failed)
    }
}

/// Whether there was anything to change; None when the file isn't as it should be. `key`: the way to the servers.
fn put(root: &mut Node, key: &str, entry: Option<Node>) -> Option<bool> {
    let mut node = root;
    for part in key.split('/') {
        let members = node.members_mut()?;
        let mut at = members.iter().position(|(name, _)| name == part);
        if at.is_none_or(|at| members[at].1.is_null()) {
            if entry.is_none() {
                return Some(false);
            }
            let new = Node::Object(Vec::new());
            match at {
                Some(at) => members[at].1 = new,
                None => {
                    at = Some(members.len());
                    members.push((part.into(), new));
                }
            }
        }
        node = &mut members[at?].1;
    }
    let servers = node.members_mut()?;
    let at = servers.iter().position(|(name, _)| name == SERVER);
    match (at, entry) {
        (Some(at), Some(entry)) => servers[at].1 = entry,
        (None, Some(entry)) => servers.push((SERVER.into(), entry)),
        (Some(at), None) => _ = servers.remove(at),
        (None, None) => return Some(false),
    }
    Some(true)
}

/// By way of `new`, so that a failure in the middle leaves the old file whole.
fn replace(file: &Path, new: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let write = || {
        let mut out = std::fs::File::create(new)?;
        out.write_all(bytes)?;
        out.sync_all()?;
        drop(out);
        std::fs::rename(new, file)
    };
    write().inspect_err(|_| _ = std::fs::remove_file(new))
}

/// The common file errors in .NET's words, which name the file where .NET knows it.
pub fn io_words(error: &std::io::Error, file: Option<&Path>) -> String {
    let named = file.map_or_else(String::new, |file| format!(" '{}'", file.display()));
    match error.raw_os_error() {
        Some(3) => format!("Could not find a part of the path{named}."),
        Some(5) => format!("Access to the path{named} is denied."),
        Some(32) => format!("The process cannot access the file{named} because it is being used by another process."),
        _ => error.to_string(),
    }
}

fn need(tool: &AgentTool) -> Result<&AgentConnection, Failure> {
    tool.connection.as_ref().ok_or_else(|| Failure::new(format!("SideDesk can't change {}'s settings. Add it there yourself.", tool.name)))
}

fn has_folder(file: &str) -> bool {
    Path::new(file).parent().is_some_and(Path::is_dir)
}

fn same_ignoring_case(a: &str, b: &str) -> bool {
    a.to_uppercase() == b.to_uppercase()
}

fn with_suffix(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// None also when the file isn't JSON, or repeats a name in an object that is looked into.
fn read_json(text: &str, key: &str) -> Option<Entry> {
    if text.trim().is_empty() {
        return None;
    }
    let root = Node::parse(text, true)?;
    let mut node = &root;
    for part in key.split('/') {
        node = node.get(part)?;
    }
    let entry = node.get(SERVER)?;
    // An entry that repeats a name is refused as a whole, whichever name is asked for.
    entry.unique()?;
    let mut command = entry.get("command");
    if let Some(Node::Array(line)) = command
        && !line.is_empty()
    {
        command = line.first();
    }
    let is = |name: &str, wanted: &str| matches!(entry.get(name), Some(Node::Literal(actual)) if actual == wanted);
    Some(Entry {
        command: match command {
            Some(Node::String(path)) => Some(path.clone()),
            _ => None,
        },
        enabled: !is("enabled", "false") && !is("disabled", "true"),
    })
}

fn blanks(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

/// What follows `[key.sidedesk]` on a line that is that table's header.
fn header<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let quote = |text: &'a str| text.strip_prefix(['"', '\'']).unwrap_or(text);
    let rest = blanks(blanks(line).strip_prefix('[')?).strip_prefix(key)?;
    let rest = blanks(blanks(rest).strip_prefix('.')?);
    let rest = quote(quote(rest).strip_prefix(SERVER)?);
    blanks(rest).strip_prefix(']')
}

/// The value of `name = ` at the start of a line.
fn assigned<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    Some(blanks(blanks(blanks(line).strip_prefix(name)?).strip_prefix('=')?))
}

/// The string at the start of a text: a literal one as it is, or a basic one with its backslashes and quotes unescaped.
/// Between three quotes it can have line breaks and quotes of its own.
fn toml_string(text: &str) -> Option<String> {
    let mark = ["'''", "\"\"\"", "'", "\""].into_iter().find(|mark| text.starts_with(mark))?;
    let (is_long, is_basic) = (mark.len() == 3, mark.starts_with('"'));
    let mut inside = &text[mark.len()..];
    if is_long {
        // A line break right at the start doesn't count.
        inside = inside.strip_prefix("\r\n").or(inside.strip_prefix('\n')).unwrap_or(inside);
    }
    let mut end = 0;
    while !inside[end..].starts_with(mark) {
        let mut chars = inside[end..].chars();
        let c = chars.next()?;
        end += c.len_utf8();
        if is_basic && c == '\\' {
            end += chars.next()?.len_utf8();
        }
    }
    if is_long {
        // Up to two quotes can stand before the closing three.
        end += inside[end + 3..].chars().take(2).take_while(|c| mark.starts_with(*c)).count();
    }
    let inside = &inside[..end];
    if !is_long && inside.contains(['\r', '\n']) {
        return None;
    }
    if !is_basic {
        return Some(inside.into());
    }
    let (mut read, mut chars) = (String::new(), inside.chars().peekable());
    while let Some(c) = chars.next() {
        read.push(if c == '\\' { chars.next_if(|next| matches!(next, '\\' | '"')).unwrap_or(c) } else { c });
    }
    Some(read)
}

fn read_toml(text: &str, key: &str) -> Option<Entry> {
    // Each from the start of its line to the end of the file, since a string can go on in the next line.
    let mut lines = std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).map(|at| &text[at..]);
    lines.find(|line| header(line, key).is_some())?;
    let body: Vec<&str> = lines.take_while(|line| !blanks(line).starts_with('[')).collect();
    let off = |line: &&str| {
        assigned(line, "enabled")
            .and_then(|v| v.strip_prefix("false"))
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    };
    Some(Entry { command: body.iter().find_map(|line| toml_string(assigned(line, "command")?)), enabled: !body.iter().any(off) })
}

fn run_command(tool: &AgentTool, program: &str, arguments: &[String]) -> Result<(), Failure> {
    let start = |e: std::io::Error| Failure::new(format!("Windows couldn't start {}: {e}", tool.name));
    let mut command = Command::new(program);
    command.args(arguments).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Not a project folder, whose own settings the tool would read or change.
    if let Some(home) = std::env::var_os("USERPROFILE") {
        command.current_dir(home);
    }
    let mut process = command.spawn().map_err(start)?;
    let (send, said) = mpsc::channel();
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [process.stderr.take().map(|p| Box::new(p) as _), process.stdout.take().map(|p| Box::new(p) as _)];
    for (which, mut pipe) in pipes.into_iter().enumerate().filter_map(|(which, pipe)| Some((which, pipe?))) {
        let send = send.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if pipe.read_to_end(&mut bytes).is_ok() {
                let _ = send.send((which, crate::decode(&bytes)));
            }
        });
    }
    drop(send);
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = process.try_wait().map_err(start)? {
            break status;
        }
        if Instant::now() >= deadline {
            kill_tree(&mut process);
            return Err(Failure::new(format!("{} took too long to change its settings.", tool.name)));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if status.success() {
        return Ok(());
    }
    // A helper it left running can keep the output open.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut outputs = [String::new(), String::new()];
    while let Ok((which, text)) = said.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        outputs[which] = text;
    }
    let line = outputs.iter().flat_map(|text| plain(text).split('\n').map(|l| l.trim().to_owned()).collect::<Vec<_>>()).find(|l| !l.is_empty());
    let said = line.map_or_else(|| ".".into(), |line| format!(": {line}"));
    Err(Failure::new(format!("{} couldn't change its settings{said}", tool.name)))
}

fn kill_tree(process: &mut std::process::Child) {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let _ = Command::new(Path::new(&windows).join(r"System32\taskkill.exe"))
        .args(["/T", "/F", "/PID", &process.id().to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = process.kill();
    let _ = process.wait();
}

/// Without the terminal's colour codes.
fn plain(text: &str) -> String {
    let mut parts = text.split("\x1B[");
    let mut result = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let rest = part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';' || c == '?');
        match rest.strip_prefix(|c: char| c.is_ascii_alphabetic()) {
            Some(rest) => result.push_str(rest),
            None => {
                result.push_str("\x1B[");
                result.push_str(part);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_codes_are_left_out_of_what_a_tool_said() {
        assert_eq!(plain("\x1B[31;1merror\x1B[0m: no \x1B[?25h \x1B[ x"), "error: no  \x1B[ x");
    }

    #[test]
    fn a_tools_own_command_says_why_it_failed() {
        let tool = AgentTool { name: "Tool".into(), ..Default::default() };
        let cmd = std::env::var("ComSpec").unwrap();
        let run = |line: &str| run_command(&tool, &cmd, &["/d".into(), "/c".into(), line.into()]);
        assert_eq!(run("exit 0"), Ok(()));
        assert_eq!(run("echo out& echo err>&2& exit 1").unwrap_err().0, "Tool couldn't change its settings: err");
        assert_eq!(run("exit 1").unwrap_err().0, "Tool couldn't change its settings.");
        assert!(run_command(&tool, r"C:\no\such.exe", &[]).unwrap_err().0.starts_with("Windows couldn't start Tool: "));
    }

    #[test]
    fn a_toml_command_is_read_as_it_was_written() {
        assert_eq!(toml_string(r#""C:\\a \"b\".exe" # x"#).as_deref(), Some(r#"C:\a "b".exe"#));
        assert_eq!(toml_string("'C:\\a.exe'").as_deref(), Some("C:\\a.exe"));
        assert_eq!(toml_string("\"open"), None);
        assert_eq!(toml_string(r"'''C:\Users\O'Brien\a.exe''' # x").as_deref(), Some(r"C:\Users\O'Brien\a.exe"));
        assert_eq!(toml_string(r#""""C:\\O'Brien\\"a".exe""""#).as_deref(), Some(r#"C:\O'Brien\"a".exe"#));
        assert_eq!(toml_string("'''\r\nC:\\a.exe'''\r\n").as_deref(), Some(r"C:\a.exe"));
        assert_eq!(toml_string(r#""""a \""""""#).as_deref(), Some(r#"a """#));
        assert_eq!((toml_string("''").as_deref(), toml_string("''''''").as_deref()), (Some(""), Some("")));
        for open in ["'a\n'", "'a\r\n'", "\"a\n\"", "'''a''", "\"\"\"a\\\"\"\"", "\"a\\", "a"] {
            assert_eq!(toml_string(open), None, "{open:?}");
        }
    }
}
