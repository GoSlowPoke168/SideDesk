//! Finds the AI tool's process that an MCP server works for.

use crate::agent_tools;
use sidedesk_win::process;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub parent: u32,
    /// .NET UTC ticks.
    pub started: i64,
    /// Part of a desktop app or background service, which stopping one agent must not close.
    pub shared: bool,
}

/// The process id and start (.NET UTC ticks) of the tool above this process.
pub fn find_owner() -> Option<(u32, i64)> {
    find_owner_from(std::process::id(), look)
}

/// The nearest AI tool above the process, or None when it is not a terminal session of its own.
pub fn find_owner_from(id: u32, look: impl Fn(u32) -> Option<Info>) -> Option<(u32, i64)> {
    let mut child = look(id)?;
    loop {
        let parent = look(child.parent)?;
        // Windows reuses process ids: a "parent" younger than its child is another program.
        if parent.started > child.started {
            return None;
        }
        if agent_tools::all().iter().any(|t| !t.program.is_empty() && t.process().eq_ignore_ascii_case(&parent.name)) {
            return (!parent.shared).then_some((child.parent, parent.started));
        }
        child = parent;
    }
}

/// Whether a program of this name is among those above this process.
pub fn is_under(name: &str) -> bool {
    is_under_from(std::process::id(), name, look)
}

fn is_under_from(id: u32, name: &str, look: impl Fn(u32) -> Option<Info>) -> bool {
    let mut child = look(id);
    while let Some(process) = child {
        child = look(process.parent).filter(|parent| parent.started <= process.started);
        if child.as_ref().is_some_and(|parent| parent.name.eq_ignore_ascii_case(name)) {
            return true;
        }
    }
    false
}

fn look(id: u32) -> Option<Info> {
    if id <= 4 {
        return None;
    }
    let facts = process::facts(id)?;
    let shared = is_shared(facts.command_line.as_deref());
    Some(Info { name: name_of(&facts.name).into(), parent: facts.parent, started: facts.started, shared })
}

/// An update renames the program file of a tool that is running, such as to claude.exe.old.1, and Windows then names the
/// process so.
fn name_of(process: &str) -> &str {
    let end = process.to_ascii_lowercase().find(".exe.");
    &process[..end.unwrap_or(process.len())]
}

/// An unreadable command line counts as shared, so that Stop is not offered.
pub fn is_shared(command_line: Option<&str>) -> bool {
    let Some(line) = command_line else { return true };
    let (program, options) = line.split_at(program_length(line));
    let program = program.to_ascii_lowercase();
    if program.contains(r"\windowsapps\") || program.contains(r"\anthropicclaude\") {
        return true;
    }
    // Quoted parts are left out: a task's own text may mention these words.
    let options = without_quoted(options);
    let mut words = options.split_whitespace();
    while let Some(word) = words.next() {
        // A server that talks over its own input and output belongs to the session that started it.
        if matches!(word, "app-server" | "remote-control") || word == "serve" && !words.clone().any(|w| w.starts_with("--stdio")) {
            return true;
        }
    }
    false
}

/// The bytes up to the end of the program's name, which is quoted or ends at a space.
fn program_length(line: &str) -> usize {
    let name = line.trim_start();
    let quoted = name.strip_prefix('"').and_then(|rest| rest.find('"')).map(|end| end + 2);
    line.len() - name.len() + quoted.unwrap_or_else(|| name.find(char::is_whitespace).unwrap_or(name.len()))
}

fn without_quoted(text: &str) -> String {
    let mut kept = String::new();
    let mut rest = text;
    while let Some(quote) = rest.find('"') {
        kept.push_str(&rest[..quote]);
        rest = &rest[quote + 1..];
        match quoted_length(rest) {
            Some(length) => rest = &rest[length..],
            None => kept.push('"'),
        }
    }
    kept + rest
}

/// The bytes up to and with the closing quote; a backslash takes the next character with it.
fn quoted_length(text: &str) -> Option<usize> {
    let mut characters = text.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '"' => return Some(at + 1),
            '\\' if characters.next().is_none_or(|(_, next)| next == '\n') => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, parent: u32, started: i64) -> Info {
        Info { name: name.into(), parent, started, shared: false }
    }

    fn find(from: u32, all: &[(u32, &str, u32, i64)]) -> Option<(u32, i64)> {
        find_owner_from(from, |id| all.iter().find(|p| p.0 == id).map(|p| info(p.1, p.2, p.3)))
    }

    #[test]
    fn walks_up_to_the_nearest_claude_or_codex() {
        let all = [(5, "sidedesk", 4, 50), (4, "cmd", 3, 40), (3, "codex", 2, 30), (2, "claude", 1, 20)];
        assert_eq!(find(5, &all), Some((3, 30)));
    }

    #[test]
    fn only_the_exact_name_counts() {
        let all = [(4, "sidedesk", 3, 40), (3, "codex-code-mode-host", 2, 30), (2, "Codex", 1, 20)];
        assert_eq!(find(4, &all), Some((2, 20)));
    }

    #[test]
    fn a_tool_that_updated_itself_while_it_runs_keeps_its_name() {
        assert_eq!(name_of("claude"), "claude");
        assert_eq!(name_of("claude.EXE.old.1798002290655.34796"), "claude");
        assert_eq!(name_of("codex-code-mode-host"), "codex-code-mode-host");
    }

    #[test]
    fn another_program_is_never_the_owner() {
        assert_eq!(find(4, &[(4, "sidedesk", 3, 40), (3, "node", 2, 30), (2, "explorer", 1, 20)]), None);
    }

    #[test]
    fn a_shared_app_is_never_the_owner() {
        let look = |id| match id {
            4 => Some(info("sidedesk", 3, 40)),
            3 => Some(Info { shared: true, ..info("codex", 2, 30) }),
            2 => Some(info("claude", 1, 20)),
            _ => None,
        };
        assert_eq!(find_owner_from(4, look), None);
    }

    #[test]
    fn tells_the_app_around_a_tool() {
        let under = |all: &[(u32, &str, u32, i64)]| is_under_from(4, "ChatGPT", |id| all.iter().find(|p| p.0 == id).map(|p| info(p.1, p.2, p.3)));
        assert!(under(&[(4, "sidedesk", 3, 40), (3, "codex", 2, 30), (2, "chatgpt", 1, 20)]));
        assert!(!under(&[(4, "sidedesk", 3, 40), (3, "codex", 2, 30), (2, "pwsh", 1, 20)]));
        assert!(!under(&[(4, "sidedesk", 3, 40), (3, "codex", 2, 30), (2, "ChatGPT", 1, 35)]), "an id that was used again");
    }

    #[test]
    fn desktop_apps_and_services_are_shared() {
        for (line, shared) in [
            (None, true),
            (Some(r#""C:\Program Files\WindowsApps\Claude_1_x64__a\app\claude.exe" "#), true),
            (Some(r#""C:\Users\a\AppData\Local\AnthropicClaude\app-1.0\claude.exe" "#), true),
            (Some(r"C:\Users\a\.codex\packages\app-server-daemon\bin\codex.exe app-server"), true),
            (Some(r#""C:\Users\a\.local\bin\claude.exe" "fix the button""#), false),
            (Some(r#""C:\a\codex.exe" -- "fix \"the\" app-server in \WindowsApps\ now""#), false),
            (Some(r#""C:\a\.vscode\extensions\openai\codex.exe" -c x=1 app-server"#), true),
        ] {
            assert_eq!(is_shared(line), shared, "{line:?}");
        }
    }

    #[test]
    fn a_private_server_is_part_of_its_session() {
        assert!(!is_shared(Some(r"C:\a\opencode.exe serve --stdio --port 0")));
        assert!(is_shared(Some(r"C:\a\opencode.exe serve --port 0")));
        assert!(is_shared(Some(r"C:\a\agy.exe remote-control start")));
    }

    #[test]
    fn odd_command_lines() {
        for (line, shared) in [
            ("", false),
            ("   ", false),
            (r"C:\a\app-server.exe", false),
            (r"C:\a\x.exe App-Server", false),
            (r"C:\a\x.exe app-servers", false),
            (r"C:\a\x.exe serve", true),
            (r"C:\a\x.exe --port 1 --stdio serve", true),
            (r"C:\a\x.exe serve --stdio serve", true),
            (r#""C:\a\x.exe"app-server"#, true),
            // A quote that never closes hides nothing.
            (r#"C:\a\x.exe "app-server"#, false),
            (r#"C:\a\x.exe " app-server"#, true),
            (r#"C:\a\x.exe "ä \" é" serve"#, true),
            (r#""C:\Program Files\WindowsApps\x.exe"#, false),
            (r"  C:\WINDOWSAPPS\x.exe", true),
        ] {
            assert_eq!(is_shared(Some(line)), shared, "{line}");
        }
    }

    #[test]
    fn a_reused_process_id_is_not_a_parent() {
        assert_eq!(find(4, &[(4, "sidedesk", 3, 40), (3, "claude", 2, 41)]), None);
        assert_eq!(find(4, &[(4, "sidedesk", 3, 40), (3, "node", 2, 30), (2, "claude", 1, 35)]), None);
    }

    #[test]
    fn reads_a_real_process() {
        let me = std::process::id();
        let info = look(me).unwrap();
        let program = std::env::current_exe().unwrap();
        assert_eq!(info.name, program.file_stem().unwrap().to_str().unwrap());
        assert!(info.parent > 0 && !info.shared);
        // .NET ticks of a moment within the last hour.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as i64 / 100;
        let age = 621_355_968_000_000_000 + now - info.started;
        assert!((0..36_000_000_000).contains(&age), "{age}");
    }
}
