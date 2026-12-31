//! The commands that people and the installer type.

use crate::{agent, server};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use sidedesk_shared::agent_tools::{self, AgentTool};
use sidedesk_shared::client::{self, AgentClient};
use sidedesk_shared::connector::Connector;
use sidedesk_shared::desktop::Desktop;
use sidedesk_shared::linux_desktop::{self, Linux, LinuxDesktop};
use sidedesk_shared::{Failure, Json, state};
use sidedesk_win::{process, wts};
use std::io::{BufReader, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str = "\
SideDeskCli <command>

  up                     turn the Windows desktop on
  down                   turn it off; programs that are open on it are closed
  up linux <distro>      turn the desktops of a Linux in WSL on
  down linux [distro]    turn them off
  down all               turn everything off
  status                 show what is on, as JSON
  connect [tool|all]     let an AI tool use SideDesk; without a name, list the tools
  disconnect [tool|all]  undo that
  shot <file.png>        save a picture of the desktop
  call <op> [json]       send one request to the engine and show the answer
  enable, disable        allow Windows a second desktop or not; needs administrator rights
  end-helpers            end every other SideDeskCli.exe of this folder
  mcp                    the MCP server, which AI tools start themselves

shot and call take --linux or --linux=<distro> for a Linux that is on.
";

const LINUX_LIMIT: Duration = Duration::from_secs(30);
const ANSWER_LIMIT: Duration = Duration::from_secs(120);

enum Trouble {
    Usage,
    Failed(Failure),
    /// Everything has been said already.
    Told,
}

impl<E: Into<Failure>> From<E> for Trouble {
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}

type Done = Result<(), Trouble>;

pub fn run(arguments: &[String]) -> ExitCode {
    let done = act(&arguments.iter().map(String::as_str).collect::<Vec<_>>());
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(Trouble::Told) => ExitCode::from(1),
        Err(Trouble::Failed(why)) => {
            complain(&why.0);
            ExitCode::from(1)
        }
        Err(Trouble::Usage) => {
            complain(USAGE.trim_end());
            ExitCode::from(2)
        }
    }
}

// Not println!, which panics when nobody reads.
fn say(line: &str) {
    _ = writeln!(std::io::stdout(), "{line}");
}

fn complain(line: &str) {
    _ = writeln!(std::io::stderr(), "{line}");
}

fn act(arguments: &[&str]) -> Done {
    let linux = Arc::new(Linux::default());
    match arguments {
        ["mcp"] => {
            // It runs in the user's session and only talks to the engine.
            sidedesk_win::leave_session_alone();
            server::serve(agent::Place::default(), BufReader::new(std::io::stdin()), std::io::stdout());
            Ok(())
        }
        ["help" | "--help" | "-h" | "/?"] => {
            say(USAGE.trim_end());
            Ok(())
        }
        ["connect"] | ["disconnect"] => {
            list(&connector()?, say);
            Ok(())
        }
        ["connect", tool] => each(&connector()?, tool, true, say, complain),
        ["disconnect", tool] => each(&connector()?, tool, false, say, complain),
        ["up"] => {
            Desktop::default().ensure_up()?;
            say("The Windows desktop is on. Your AI tools can use it now.");
            Ok(())
        }
        ["up", "linux", distro] => {
            linux.named(distro).ensure_up(LINUX_LIMIT)?;
            say(&format!("{distro} ready"));
            Ok(())
        }
        ["down"] => Ok(Desktop::default().down()?),
        ["down", "linux", distro] => Ok(linux.named(distro).down()?),
        ["down", "linux"] => match linux.running().as_slice() {
            [] => Ok(()),
            [only] => Ok(only.down()?),
            several => Err(which(several).into()),
        },
        ["down", "all"] => down_all(&linux),
        ["status"] => {
            say(&status(&linux).to_string());
            Ok(())
        }
        // For the app, so it isn't in the usage text.
        ["tidy"] => Ok(Desktop::default().tidy()?),
        ["enable"] => allow(true),
        ["disable"] => allow(false),
        ["end-helpers"] => {
            let me = std::env::current_exe()?;
            let folder = me.parent().unwrap_or(&me);
            // Several times, because Windows' list of processes now and then lacks one that runs.
            for _ in 0..3 {
                helpers(folder).into_iter().for_each(|id| _ = process::kill(id, Duration::from_secs(5)));
            }
            match helpers(folder).as_slice() {
                [] => Ok(()),
                stay => Err(Failure::new(format!("These processes could not be ended: {stay:?}.")).into()),
            }
        }
        ["shot" | "call", ..] => on_a_desktop(arguments, &linux),
        _ => Err(Trouble::Usage),
    }
}

fn connector() -> Result<Connector, Failure> {
    Ok(Connector::new(&std::env::current_exe()?.to_string_lossy()))
}

fn list(connector: &Connector, say: impl Fn(&str)) {
    let tools = connector.tools();
    if tools.is_empty() {
        say("No AI tool that SideDesk knows was found on this PC.");
    }
    for tool in &tools {
        let how = match connector.is_connected(tool) {
            Ok(true) => "connected".to_owned(),
            Ok(false) => "not connected".to_owned(),
            Err(why) => why.0,
        };
        say(&format!("{:<16}{:<20}{how}", tool.id, tool.name));
    }
    say(
        "\nTo change one: SideDeskCli connect <tool>, or SideDeskCli disconnect <tool>. The tool's open chats notice it when they are started again.",
    );
    say("Any other tool that supports MCP can use SideDesk with this setting:\n");
    say(&connector.other_setup());
}

/// `name`: a tool, or "all".
fn each(connector: &Connector, name: &str, connect: bool, say: impl Fn(&str), complain: impl Fn(&str)) -> Done {
    let tools: Vec<&AgentTool> = if name == "all" {
        if connect { connector.tools() } else { agent_tools::all().iter().filter(|tool| tool.connection.is_some()).collect() }
    } else {
        let tool = agent_tools::all().iter().find(|tool| tool.id.eq_ignore_ascii_case(name));
        let Some(tool) = tool else {
            let known: Vec<&str> = agent_tools::all().iter().filter(|tool| tool.connection.is_some()).map(|tool| tool.id.as_str()).collect();
            return Err(Failure::new(format!("SideDesk knows no tool called {name}. It knows: {}.", known.join(", "))).into());
        };
        if connect && tool.connection.is_some() && !connector.is_here(tool) {
            return Err(Failure::new(format!("{} isn't installed on this PC.", tool.name)).into());
        }
        vec![tool]
    };
    let mut failed = false;
    for tool in tools {
        // Tools that aren't here and have no setting are none of the user's business.
        let speaks = name != "all" || connector.is_here(tool) || connector.is_connected(tool) == Ok(true);
        match if connect { connector.connect(tool) } else { connector.disconnect(tool) } {
            Ok(()) if speaks => say(&format!("{}: {}", tool.name, if connect { "connected" } else { "not connected" })),
            Ok(()) => {}
            Err(why) => {
                failed = true;
                complain(&why.0);
            }
        }
    }
    if failed { Err(Trouble::Told) } else { Ok(()) }
}

fn down_all(linux: &Arc<Linux>) -> Done {
    let mut failed = false;
    let running = linux.running();
    for done in std::iter::once(Desktop::default().down()).chain(running.iter().map(LinuxDesktop::down)) {
        if let Err(why) = done {
            failed = true;
            complain(&why.0);
        }
    }
    if failed { Err(Trouble::Told) } else { Ok(()) }
}

fn status(linux: &Arc<Linux>) -> Value {
    let desktop = Desktop::default();
    let host = desktop.state();
    let linux: Vec<Value> = linux.known().iter().map(|linux| json!({ "ready": linux.ready(), "host": linux.state() })).collect();
    json!({
        "childSessionsEnabled": wts::child_sessions_enabled(),
        "hostAlive": state::host_alive(host.as_ref()),
        "host": host,
        "agentReachable": desktop.reachable(),
        "linux": linux,
    })
}

fn allow(on: bool) -> Done {
    wts::enable_child_sessions(on).map_err(|e| {
        let act = if on { "enable" } else { "disable" };
        Failure::new(format!("Windows refused. Run \"SideDeskCli {act}\" as administrator. ({})", e.message()))
    })?;
    say(if on { "Windows allows a second desktop now." } else { "Windows allows no second desktop now." });
    Ok(())
}

/// The other processes of SideDeskCli.exe in this folder, also those that an update has moved aside.
fn helpers(folder: &Path) -> Vec<u32> {
    let mut sessions = vec![process::current_session()];
    sessions.extend(wts::child_session());
    let is_one = |id: u32| {
        let Some(path) = process::path(id) else { return false };
        let path = Path::new(&path);
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        name.starts_with("sidedeskcli") && path.parent().is_some_and(|own| own.as_os_str().eq_ignore_ascii_case(folder))
    };
    let mut all: Vec<u32> = sessions.into_iter().flat_map(process::in_session).map(|(id, _)| id).collect();
    // From a third session, such as that of another terminal, by the name it usually has.
    all.extend(process::named("SideDeskCli"));
    all.sort_unstable();
    all.dedup();
    all.into_iter().filter(|id| *id != std::process::id() && is_one(*id)).collect()
}

fn which(several: &[LinuxDesktop]) -> Failure {
    let names: Vec<&str> = several.iter().map(|linux| linux.distro.as_str()).collect();
    Failure::new(format!("More than one Linux is on. Say which: {}.", names.join(", ")))
}

/// The Linux that `--linux` or `--linux=<distro>` means. It is never turned on here.
fn chosen(linux: &Arc<Linux>, name: &str) -> Result<LinuxDesktop, Failure> {
    if !name.is_empty() {
        let one = linux.named(name);
        return if one.ready() { Ok(one) } else { Err(Failure::new(linux_desktop::OFF.replacen("Linux", name, 1))) };
    }
    let mut on: Vec<LinuxDesktop> = linux.running().into_iter().filter(LinuxDesktop::ready).collect();
    match on.len() {
        0 => Err(Failure::new(linux_desktop::OFF)),
        1 => Ok(on.remove(0)),
        _ => Err(which(&on)),
    }
}

fn on_a_desktop(arguments: &[&str], linux: &Arc<Linux>) -> Done {
    let is_option = |argument: &&str| *argument == "--linux" || argument.starts_with("--linux=");
    let (options, rest): (Vec<&str>, Vec<&str>) = arguments.iter().copied().partition(is_option);
    let pipe = match options.as_slice() {
        [] => None,
        [one] => Some(one.strip_prefix("--linux=").unwrap_or_default()),
        _ => return Err(Trouble::Usage),
    };
    let request = match rest.as_slice() {
        ["shot", _] => request("screenshot", None)?,
        ["call", op] => request(op, None)?,
        ["call", op, fields] => request(op, Some(fields))?,
        _ => return Err(Trouble::Usage),
    };
    let pipe = match pipe {
        Some(name) => chosen(linux, name)?.pipe(),
        None => {
            if rest[0] == "shot" {
                Desktop::default().ensure_up()?;
            }
            client::PIPE.into()
        }
    };
    let client =
        AgentClient::connect(&pipe, Duration::from_secs(1)).map_err(|_| Failure::new("The desktop is off. Turn it on with \"SideDeskCli up\"."))?;
    let answer = client.call(&request, ANSWER_LIMIT)?;
    if rest[0] == "shot" {
        return save(answer, Path::new(rest[1]));
    }
    say(&Value::from(answer.clone()).to_string());
    if client::good(answer).is_ok() { Ok(()) } else { Err(Trouble::Told) }
}

fn request(op: &str, fields: Option<&str>) -> Result<Json, Failure> {
    let fields = fields.map_or(Ok(Json::new()), serde_json::from_str);
    let mut request = fields.map_err(|_| Failure::new("The fields must be a JSON object, such as {\"x\": 5}."))?;
    request.insert("op".into(), op.into());
    Ok(request)
}

fn save(answer: Json, file: &Path) -> Done {
    let answer = client::good(answer)?;
    let png = answer.get("png").and_then(Value::as_str).and_then(|png| BASE64_STANDARD.decode(png).ok());
    let png = png.ok_or_else(|| Failure::new("The desktop sent no picture."))?;
    std::fs::write(file, png).map_err(|e| Failure::new(format!("{} can't be written: {e}", file.display())))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("sidedesk-commands-{}-{name}", std::process::id()));
            std::fs::create_dir_all(folder.join("app")).unwrap();
            Self(folder)
        }

        /// For a made-up home, in which no tool has a program.
        fn connector(&self) -> Connector {
            let cli = self.0.join(r"app\SideDeskCli.exe");
            std::fs::write(&cli, "").unwrap();
            let mut connector = Connector::new(cli.to_str().unwrap());
            let home = self.0.to_str().unwrap().to_owned();
            connector.expand =
                Box::new(move |path| ["%USERPROFILE%", "%LOCALAPPDATA%", "%APPDATA%"].iter().fold(path.to_owned(), |p, name| p.replace(name, &home)));
            connector.find = Box::new(|_| None);
            connector.run = Box::new(|_, _, _| panic!("a real tool would be run"));
            connector
        }

        fn write(&self, file: &str, text: &str) {
            let file = self.0.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }

        fn read(&self, file: &str) -> String {
            std::fs::read_to_string(self.0.join(file)).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What was said, what was complained of, and whether it went well.
    fn change(connector: &Connector, name: &str, connect: bool) -> (Vec<String>, Vec<String>, bool) {
        let (said, wrong) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let done = each(connector, name, connect, |line| said.borrow_mut().push(line.into()), |line| wrong.borrow_mut().push(line.into()));
        if let Err(Trouble::Failed(why)) = &done {
            wrong.borrow_mut().push(why.0.clone());
        }
        (said.into_inner(), wrong.into_inner(), done.is_ok())
    }

    #[test]
    fn one_that_fails_does_not_stop_the_others() {
        let folder = Folder::new("all");
        folder.write(r".cursor\mcp.json", "{ // mine\n}");
        folder.write(r"Code\User\mcp.json", "{}");
        let connector = folder.connector();
        let (said, wrong, well) = change(&connector, "all", true);
        assert_eq!((said, well), (vec!["VS Code (Copilot): connected".to_owned()], false));
        assert!(wrong.len() == 1 && wrong[0].contains("Cursor") && wrong[0].contains("mcp.json"), "{wrong:?}");
        assert_eq!(folder.read(r".cursor\mcp.json"), "{ // mine\n}");
        // Its file is all right now, so nothing fails; tools that were never here aren't spoken of.
        let (said, wrong, well) = change(&connector, "all", false);
        assert_eq!((said, wrong, well), (vec!["Cursor: not connected".to_owned(), "VS Code (Copilot): not connected".into()], vec![], true));
        assert!(!folder.read(r"Code\User\mcp.json").contains("sidedesk"));
    }

    #[test]
    fn a_tool_that_is_gone_loses_its_setting_too() {
        let folder = Folder::new("gone");
        // OpenCode has no command for this, and its program isn't there any more.
        folder.write(r".config\opencode\opencode.json", r#"{"mcp":{"servers":{"sidedesk":{"command":["x"]},"keep":{}}}}"#);
        assert!(change(&folder.connector(), "all", false).2);
        let left = folder.read(r".config\opencode\opencode.json");
        assert!(left.contains("keep") && !left.contains("sidedesk"));
    }

    #[test]
    fn a_tool_that_is_not_there_is_not_connected() {
        let folder = Folder::new("missing");
        assert_eq!(change(&folder.connector(), "cursor", true).1, ["Cursor isn't installed on this PC."]);
        let (_, wrong, well) = change(&folder.connector(), "nonesuch", true);
        assert!(!well && wrong[0].starts_with("SideDesk knows no tool called nonesuch. It knows: claude, codex"));
    }

    #[test]
    fn the_list_says_how_each_tool_stands_and_what_others_need() {
        let folder = Folder::new("list");
        folder.write(r".cursor\mcp.json", "{}");
        std::fs::create_dir_all(folder.0.join(r"Code\User\mcp.json")).unwrap();
        let connector = folder.connector();
        change(&connector, "Cursor", true);
        let said = RefCell::new(String::new());
        list(&connector, |line| *said.borrow_mut() += &format!("{line}\n"));
        let said = said.into_inner();
        let line = |id: &str| said.lines().find(|line| line.starts_with(id)).unwrap().to_owned();
        assert!(line("cursor").ends_with(" connected") && !line("cursor").ends_with("not connected"));
        assert!(line("vscode").contains("settings can't be read"), "{said}");
        assert!(said.contains("SideDeskCli connect <tool>") && said.contains(r#""mcpServers""#));
    }

    #[test]
    fn helpers_are_those_of_the_same_folder_whatever_an_update_named_them() {
        let (folder, other) = (Folder::new("helpers"), Folder::new("elsewhere"));
        let start = |folder: &Folder, name: &str| {
            let program = folder.0.join("app").join(name);
            std::fs::copy(r"C:\Windows\System32\cmd.exe", &program).unwrap();
            Command::new(program).args(["/d", "/q", "/k"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap()
        };
        let mut all = [
            start(&folder, "SideDeskCli.exe"),
            start(&folder, "SideDeskCli.old-1.exe"),
            start(&folder, "Other.exe"),
            start(&other, "SideDeskCli.exe"),
        ];
        let mut expected = [all[0].id(), all[1].id()];
        expected.sort_unstable();
        // Windows' list of processes now and then lacks one that runs.
        let found = (0..5).map(|_| helpers(&folder.0.join("APP"))).max_by_key(Vec::len).unwrap();
        for child in &mut all {
            _ = child.kill();
            _ = child.wait();
        }
        assert_eq!(found, expected);
    }

    #[test]
    fn a_request_takes_its_fields_from_json() {
        let sent = request("click", Some(r#"{"x": 5, "op": "no"}"#)).unwrap();
        assert_eq!((sent["op"].as_str(), sent["x"].as_i64()), (Some("click"), Some(5)));
        assert!(request("click", Some("[5]")).unwrap_err().0.contains("JSON object"));
        let folder = Folder::new("shot");
        let file = folder.0.join("a.png");
        assert!(save(request("x", Some(r#"{"ok": true, "png": "aGk="}"#)).unwrap(), &file).is_ok());
        assert_eq!(std::fs::read(file).unwrap(), b"hi");
    }
}
