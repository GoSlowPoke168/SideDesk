//! The commands that change nothing, as they are typed.

use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

fn run(arguments: &[&str]) -> Output {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!("sidedesk-status-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
    std::fs::create_dir_all(folder.join("SideDesk")).unwrap();
    std::fs::write(folder.join(r"SideDesk\linux-debian.json"), r#"{"pid":0,"state":"stopped","distro":"Debian"}"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_SideDeskCli")).args(arguments).env("LOCALAPPDATA", &folder).output().unwrap();
    _ = std::fs::remove_dir_all(folder);
    output
}

#[test]
fn status_is_one_line_of_json() {
    let output = run(&["status"]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success() && text.trim_end().lines().count() == 1);
    assert!(text.contains(r#""hostAlive":false"#) && text.contains(r#""host":null"#), "{text}");
    let status: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(status["childSessionsEnabled"].is_boolean() && status["agentReachable"].is_boolean());
    assert_eq!((&status["linux"][0]["ready"], &status["linux"][0]["host"]["distro"]), (&false.into(), &"Debian".into()));
}

#[test]
fn what_is_not_known_shows_the_usage() {
    for arguments in [&[][..], &["fly"], &["mcp", "x"], &["up", "x"], &["help", "x"]] {
        let output = run(arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(output.stdout.is_empty() && String::from_utf8_lossy(&output.stderr).contains("SideDeskCli <command>"));
    }
    let output = run(&["help"]);
    assert!(output.status.success() && String::from_utf8_lossy(&output.stdout).contains("end-helpers"));
}
