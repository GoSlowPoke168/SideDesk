//! The entries with which Windows starts the agent when its session logs on. They are there only while a session starts.

use crate::{Failure, state};
use sidedesk_win::registry::{self, Hive};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const SCRIPT: &str = "UserInitMprLogonScript";
const RUN: &str = "SideDeskAgent";

/// Where the entries are. Replaced in tests.
pub struct Entries {
    pub environment: String,
    pub run: String,
    /// The user's own logon script, while SideDesk's is in its place.
    pub kept: PathBuf,
}

impl Default for Entries {
    fn default() -> Self {
        Self {
            environment: "Environment".into(),
            run: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            kept: state::data_dir().join("logon-script.txt"),
        }
    }
}

impl Entries {
    /// The one that runs early in a logon.
    pub fn add_script(&self, engine: &Path) -> Result<(), Failure> {
        if let Some(own) = registry::get(Hive::User, &self.environment, SCRIPT).filter(|s| !s.is_empty() && !is_ours(s)) {
            state::replace(&self.kept, own.as_bytes())?;
        }
        set(&self.environment, SCRIPT, &command(engine), false)
    }

    /// The one that runs late, with the user's startup apps.
    pub fn add_run(&self, engine: &Path) -> Result<(), Failure> {
        set(&self.run, RUN, &command(engine), false)
    }

    /// Takes both away and puts the user's own script back, also after a crash.
    pub fn remove(&self) -> Result<(), Failure> {
        let run = if self.has(&self.run, RUN) { delete(&self.run, RUN) } else { Ok(()) };
        self.restore().and(run)
    }

    fn restore(&self) -> Result<(), Failure> {
        if self.has(&self.environment, SCRIPT) {
            match crate::read_text(&self.kept) {
                Ok(own) if !own.is_empty() => set(&self.environment, SCRIPT, &own, own.contains('%'))?,
                Ok(_) => delete(&self.environment, SCRIPT)?,
                Err(e) if e.kind() == ErrorKind::NotFound => delete(&self.environment, SCRIPT)?,
                Err(e) => return Err(Failure::new(format!("Your own logon script couldn't be put back from {}: {e}", self.kept.display()))),
            }
        }
        match std::fs::remove_file(&self.kept) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    fn has(&self, key: &str, name: &str) -> bool {
        registry::get(Hive::User, key, name).is_some_and(|value| is_ours(&value))
    }
}

fn set(key: &str, name: &str, value: &str, expand: bool) -> Result<(), Failure> {
    registry::set(Hive::User, key, name, value, expand).map_err(|e| Failure::new(format!("Windows refused a start entry: {}", e.message())))
}

fn delete(key: &str, name: &str) -> Result<(), Failure> {
    registry::delete(Hive::User, key, name).map_err(|e| Failure::new(format!("Windows didn't remove a start entry: {}", e.message())))
}

fn command(engine: &Path) -> String {
    format!("\"{}\" agent", engine.display())
}

/// Also one of an older version in another folder.
fn is_ours(value: &str) -> bool {
    let program = value.trim().strip_prefix('"').and_then(|rest| rest.split_once('"'));
    program.is_some_and(|(path, arguments)| {
        arguments.trim() == "agent" && path.rsplit(['\\', '/']).next().is_some_and(|n| n.eq_ignore_ascii_case("SideDeskEngine.exe"))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Scratch;

    /// Entries in a key of the test's own, which goes with it.
    pub(crate) struct Own(pub Entries, String, #[allow(dead_code)] Scratch);

    impl Own {
        pub(crate) fn new() -> Self {
            let folder = Scratch::new();
            let key = format!(r"Software\SideDeskTest-{}", folder.0.file_name().unwrap().to_str().unwrap());
            Self(
                Entries { environment: format!(r"{key}\Environment"), run: format!(r"{key}\Run"), kept: folder.0.join("logon-script.txt") },
                key,
                folder,
            )
        }

        fn script(&self) -> Option<String> {
            registry::get(Hive::User, &self.0.environment, SCRIPT)
        }

        fn write(&self, script: &str) {
            registry::set(Hive::User, &self.0.environment, SCRIPT, script, true).unwrap();
        }
    }

    impl Drop for Own {
        fn drop(&mut self) {
            _ = registry::delete_tree(&self.1);
        }
    }

    const ENGINE: &str = r"C:\Program Files\SideDesk\engine\SideDeskEngine.exe";

    #[test]
    fn entries_come_and_go() {
        let own = Own::new();
        own.0.add_script(Path::new(ENGINE)).unwrap();
        own.0.add_run(Path::new(ENGINE)).unwrap();
        let line = format!("\"{ENGINE}\" agent");
        assert_eq!((own.script(), registry::get(Hive::User, &own.0.run, RUN)), (Some(line.clone()), Some(line)));
        own.0.remove().unwrap();
        assert_eq!((own.script(), registry::get(Hive::User, &own.0.run, RUN)), (None, None));
        own.0.remove().unwrap();
    }

    #[test]
    fn the_users_own_script_comes_back() {
        let own = Own::new();
        for script in [r"%USERPROFILE%\mine é.cmd", r"C:\mine.cmd"] {
            own.write(script);
            own.0.add_script(Path::new(ENGINE)).unwrap();
            // As after a crash: SideDesk's is still there when it is added again.
            own.0.add_script(Path::new(r"D:\new\SideDeskEngine.exe")).unwrap();
            own.0.remove().unwrap();
            assert_eq!(own.script().as_deref(), Some(script));
            assert!(!own.0.kept.exists());
        }
    }

    #[test]
    fn what_is_not_sidedesks_stays() {
        let own = Own::new();
        own.write("first.cmd");
        own.0.add_script(Path::new(ENGINE)).unwrap();
        // The user sets another one meanwhile.
        own.write("second.cmd");
        registry::set(Hive::User, &own.0.run, RUN, "other.exe", false).unwrap();
        own.0.remove().unwrap();
        assert_eq!((own.script().as_deref(), own.0.kept.exists()), (Some("second.cmd"), false));
        assert_eq!(registry::get(Hive::User, &own.0.run, RUN).as_deref(), Some("other.exe"));
        for (value, ours) in [
            (r#""C:\old\sidedeskengine.EXE" agent"#, true),
            (r#""C:\old\SideDeskEngine.exe" host"#, false),
            (r#""C:\x\MySideDeskEngine.exe" agent"#, false),
            ("SideDeskEngine.exe agent", false),
        ] {
            assert_eq!(is_ours(value), ours, "{value}");
        }
    }
}
