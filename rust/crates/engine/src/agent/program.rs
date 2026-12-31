//! What `launch` starts for what it was asked to open.

use super::whose::Opener;
use crate::fault::{Result, failed};
use crate::screen::Program;
use sidedesk_shared::state;
use sidedesk_win::registry::{self, Hive};
use sidedesk_win::shell;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// What has to be looked up on the PC. Replaced in tests.
pub trait Pc {
    fn is_file(&self, path: &Path) -> bool;
    fn is_folder(&self, path: &Path) -> bool;
    /// The folders in which programs are found by name alone.
    fn search(&self) -> Vec<PathBuf>;
    /// A program registered under App Paths.
    fn app_path(&self, file: &str) -> Option<PathBuf>;
    /// The command registered for a kind of file (".txt") or address ("https"), with %1 where that goes.
    fn registered(&self, kind: &str) -> Option<String>;
    fn is_console(&self, program: &Path) -> bool;
    /// A browser or an app that is built on Chromium, and so takes its switches.
    fn is_chromium(&self, program: &Path) -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// For the reader, such as "notepad.exe".
    pub name: String,
    pub line: String,
    pub console: Option<bool>,
    /// Windows or a program that already runs opens the window, so the end of what is started here says nothing.
    pub from_outside: bool,
    /// Windows chose the program, which can be starting cold.
    pub is_patient: bool,
}

impl Plan {
    pub fn opener(&self) -> Opener {
        let program = split(&self.line).map(|(program, _)| name_of(Path::new(program)).to_lowercase());
        match program.as_deref() {
            Some("explorer.exe") => Opener::Explorer,
            _ if self.from_outside => Opener::Windows,
            _ => Opener::Itself,
        }
    }
}

pub struct Launcher<'a> {
    pub pc: &'a dyn Pc,
    /// This program, which has Windows open what it alone can.
    pub engine: PathBuf,
    /// Windows' own folder, so that no other program with the name of one of its is started.
    pub windows: PathBuf,
    /// The folder with the profiles.
    pub profiles: PathBuf,
    /// The desk's name in the names of its profiles.
    pub place: String,
}

impl Launcher<'_> {
    pub fn plan(&self, program: &Program) -> Result<Plan> {
        let command = shell::expand(program.command.trim().trim_matches('"'));
        if command.is_empty() {
            return failed("command is missing");
        }
        if command.contains(['"', '\0']) {
            return failed("command must be a program, a file, a folder or an address; its arguments go into args");
        }
        let arguments = &program.arguments;
        if let Some(scheme) = scheme(&command) {
            // Quotes and spaces would become arguments of their own.
            let address = command.replace(' ', "%20");
            let is_web = matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https");
            let browser = if is_web { self.registered("https", &address, true) } else { None };
            return Ok(browser.unwrap_or_else(|| self.by_windows(&address)));
        }
        let folder = program.folder.as_deref().unwrap_or(Path::new(""));
        let Some(path) = self.find(&command, folder) else {
            return failed(format_args!("there is no program, file or folder called {command}"));
        };
        let quoted = format!("\"{}\"", path.display());
        if self.pc.is_folder(&path) {
            // A backslash before the last quote would swallow it. Only "C:\\" needs its own.
            let path = path.display().to_string();
            let explorer = self.of_windows("explorer.exe");
            let line = match path.trim_end_matches('\\') {
                drive if drive.ends_with(':') => format!("{explorer} /n,{drive}\\"),
                folder => format!("{explorer} /n,\"{folder}\""),
            };
            let path = PathBuf::from(path);
            return Ok(Plan { name: name_of(&path), line, console: Some(false), from_outside: true, is_patient: true });
        }
        Ok(match extension(&path).as_str() {
            "exe" | "com" => self.program(&path, arguments, false),
            // The outer quotes are for cmd, which takes away the first and the last.
            "bat" | "cmd" => {
                let (conhost, cmd) = (self.of_windows(r"System32\conhost.exe"), self.of_windows(r"System32\cmd.exe"));
                let line = format!("{conhost} {cmd} /c \"{}\"", with(&quoted, arguments));
                Plan { name: name_of(&path), line, console: Some(true), from_outside: false, is_patient: false }
            }
            // A link's target isn't known, and it can have arguments of its own.
            "lnk" | "url" | "appref-ms" => self.by_windows(&path.display().to_string()),
            "" => self.by_windows(&path.display().to_string()),
            kind => {
                let path = path.display().to_string();
                self.registered(&format!(".{kind}"), &path, false).unwrap_or_else(|| self.by_windows(&path))
            }
        })
    }

    fn of_windows(&self, program: &str) -> String {
        format!("\"{}\"", self.windows.join(program).display())
    }

    fn program(&self, path: &Path, arguments: &str, is_patient: bool) -> Plan {
        let quoted = format!("\"{}\"", path.display());
        let name = name_of(path);
        if self.pc.is_console(path) {
            let line = with(&format!("{} {quoted}", self.of_windows(r"System32\conhost.exe")), arguments);
            return Plan { name, line, console: Some(true), from_outside: false, is_patient };
        }
        let line = with(&with(&quoted, &self.own_profile(path, arguments)), arguments);
        Plan { name, line, console: Some(false), from_outside: false, is_patient }
    }

    /// The switches that keep a browser from handing the start over to the user's own.
    fn own_profile(&self, path: &Path, arguments: &str) -> String {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        if !self.pc.is_chromium(path) || arguments.to_lowercase().contains("--user-data-dir") {
            return String::new();
        }
        let folder = self.profiles.join(format!("{stem}-{}", self.place));
        format!("--user-data-dir=\"{}\" --no-first-run", folder.display())
    }

    /// Started here, not by Windows, when the registered program is an ordinary one.
    fn registered(&self, kind: &str, target: &str, is_web: bool) -> Option<Plan> {
        let command = self.pc.registered(kind)?;
        let (program, rest) = split(&command)?;
        let program = PathBuf::from(shell::expand(program));
        if !self.pc.is_file(&program) || extension(&program) != "exe" {
            return None;
        }
        let rest = fill_in(rest, target)?;
        // Otherwise a browser that is open on this desk shows the page in a tab, and no window comes.
        let new_window = if is_web && self.pc.is_chromium(&program) { "--new-window" } else { "" };
        Some(Plan { console: if is_web { Some(false) } else { None }, ..self.program(&program, &with(new_window, &rest), true) })
    }

    /// Through a program that is in the desk's job, so that what Windows starts is there too.
    fn by_windows(&self, target: &str) -> Plan {
        let name = target.trim_end_matches('\\').rsplit('\\').next().unwrap_or(target).to_owned();
        let line = format!("\"{}\" open \"{target}\"", self.engine.display());
        Plan { name, line, console: None, from_outside: true, is_patient: true }
    }

    fn find(&self, command: &str, folder: &Path) -> Option<PathBuf> {
        let there = |path: PathBuf| (self.pc.is_file(&path) || self.pc.is_folder(&path)).then_some(path);
        let given = Path::new(command);
        // Joining keeps a full path as it is.
        if command.contains(['\\', '/', ':']) || !folder.as_os_str().is_empty() && matches!(command, "." | "..") {
            let full = folder.join(given);
            return if full.is_absolute() { with_ending(&full).into_iter().find_map(there) } else { None };
        }
        if folder.is_absolute()
            && let Some(found) = there(folder.join(given))
        {
            return Some(found);
        }
        let is_program = |path: PathBuf| self.pc.is_file(&path).then_some(path);
        let on_path = self.pc.search().iter().flat_map(|folder| with_ending(&folder.join(given))).find_map(is_program);
        let file = if given.extension().is_some() { command.to_owned() } else { format!("{command}.exe") };
        on_path.or_else(|| self.pc.app_path(&file).filter(|path| self.pc.is_file(path)))
    }
}

/// A name without an ending can be that of a program.
fn with_ending(path: &Path) -> Vec<PathBuf> {
    let mut all = vec![path.to_owned()];
    if path.extension().is_none_or(|end| end.len() > 4 || end.is_empty()) {
        all.extend(["exe", "com", "bat", "cmd"].map(|end| PathBuf::from(format!("{}.{end}", path.display()))));
    }
    // Without its ending it is no program, though maybe a folder.
    all
}

fn with(line: &str, more: &str) -> String {
    if line.is_empty() || more.is_empty() { format!("{line}{more}") } else { format!("{line} {more}") }
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// Of an address such as "mailto:someone". A single letter is a drive.
pub fn scheme(command: &str) -> Option<&str> {
    let (scheme, _) = command.split_once(':')?;
    let is_one = scheme.len() > 1 && scheme.starts_with(|c: char| c.is_ascii_alphabetic());
    (is_one && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))).then_some(scheme)
}

/// The program of a registered command, and the rest.
fn split(command: &str) -> Option<(&str, &str)> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split_once('"').map(|(program, rest)| (program, rest.trim()));
    }
    // Without quotes a path with spaces ends at ".exe".
    let end = command.to_ascii_lowercase().find(".exe")? + 4;
    Some((command.get(..end)?, command.get(end..)?.trim()))
}

/// None for a command that wants more than the file's name.
fn fill_in(rest: &str, target: &str) -> Option<String> {
    let quoted = format!("\"{target}\"");
    // Chromium takes all that follows this word as it is, with any quotes.
    let mut filled = rest.replace("--single-argument %1", &format!("--single-argument {target}"));
    for mark in ["%1", "%L", "%l"] {
        filled = filled.replace(&format!("\"{mark}\""), &quoted).replace(mark, &quoted);
    }
    let has_it = filled != rest;
    let filled = filled.replace(" %*", "");
    if has_it { Some(filled) } else { rest.is_empty().then_some(quoted) }
}

pub struct ThisPc;

impl Pc for ThisPc {
    fn is_file(&self, path: &Path) -> bool {
        // The links to Store apps in WindowsApps are files that can't be followed.
        fs::symlink_metadata(path).is_ok_and(|facts| !facts.is_dir()) && !self.is_folder(path)
    }

    fn is_folder(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn search(&self) -> Vec<PathBuf> {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).filter(|folder| folder.is_absolute()).collect()
    }

    fn app_path(&self, file: &str) -> Option<PathBuf> {
        let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{file}");
        let found = registry::get(Hive::User, &key, "").or_else(|| registry::get(Hive::Machine, &key, ""))?;
        Some(shell::expand(found.trim().trim_matches('"')).into())
    }

    fn registered(&self, kind: &str) -> Option<String> {
        shell::registered(kind)
    }

    fn is_console(&self, program: &Path) -> bool {
        subsystem(program) == Some(3)
    }

    fn is_chromium(&self, program: &Path) -> bool {
        let Some(folder) = program.parent() else { return false };
        // Browsers and some apps keep these in a folder for each version, so that an update can wait.
        // Windows' own folder has thousands of others in it, and no such program.
        if folder.starts_with(windows_folder()) {
            return false;
        }
        let entries = || fs::read_dir(folder).into_iter().flatten().flatten();
        let below = || entries().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path());
        if is_sandboxed(program) {
            return has_chromium(folder) || below().any(|folder| has_chromium(&folder));
        }
        // A small one that only starts the newest version, and passes the switches on.
        let Some(name) = program.file_name() else { return false };
        below().any(|folder| is_sandboxed(&folder.join(name)) && has_chromium(&folder))
    }
}

/// Without the library for programs that only show pages somewhere in their windows, and know nothing of the switches.
fn has_chromium(folder: &Path) -> bool {
    let has = |file: &str| folder.join(file).is_file();
    has("icudtl.dat") && has("resources.pak") && (has("v8_context_snapshot.bin") || has("snapshot_blob.bin")) && !has("libcef.dll")
}

/// Chromium's own programs tell each other by this function whether they run in its sandbox. Its helpers and installers lack it.
fn is_sandboxed(program: &Path) -> bool {
    exports(program).is_some_and(|names| names.windows(20).any(|name| name == b"\0IsSandboxedProcess\0"))
}

/// What the program tells of its functions, with their names.
fn exports(program: &Path) -> Option<Vec<u8>> {
    const MOST: u32 = 1 << 20;
    let mut file = fs::File::open(program).ok()?;
    let start = header(&mut file)?;
    let number = |bytes: &[u8], at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let head = read(&mut file, start, 24)?;
    let (sections, length) = (u16::from_le_bytes([head[6], head[7]]), u16::from_le_bytes([head[20], head[21]]));
    let optional = read(&mut file, start + 24, length.into())?;
    let is_64_bit = optional.get(..2)? == [0x0B, 0x02];
    let list = if is_64_bit { 112 } else { 96 };
    let (at, size) = (number(&optional, list)?, number(&optional, list + 4)?);
    let table = read(&mut file, start + 24 + u64::from(length), usize::from(sections) * 40)?;
    let (from, place) = table.as_chunks::<40>().0.iter().find_map(|section| {
        let (from, size, place) = (number(section, 12)?, number(section, 16)?, number(section, 20)?);
        (from..from.checked_add(size)?).contains(&at).then_some((from, place))
    })?;
    read(&mut file, u64::from(place) + u64::from(at - from), size.min(MOST) as usize)
}

fn read(file: &mut fs::File, at: u64, length: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; length];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// Where the description of a program starts in its file.
fn header(file: &mut fs::File) -> Option<u64> {
    let start = u64::from(u32::from_le_bytes(read(file, 0x3C, 4)?.try_into().ok()?));
    (read(file, 0, 2)? == b"MZ" && read(file, start, 4)? == b"PE\0\0").then_some(start)
}

/// From the program's own description of itself: 2 has windows, 3 is for a console.
fn subsystem(program: &Path) -> Option<u16> {
    let mut file = fs::File::open(program).ok()?;
    let start = header(&mut file)?;
    // The signature, the file header of 20 bytes, and 68 bytes of the optional header.
    Some(u16::from_le_bytes(read(&mut file, start + 4 + 20 + 68, 2)?.try_into().ok()?))
}

pub fn windows_folder() -> PathBuf {
    shell::expand("%SystemRoot%").into()
}

pub fn profiles() -> PathBuf {
    state::data_dir().join("profiles")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Fault;

    /// A PC on which files are named as in the list; a name with a backslash at its end is a folder.
    struct Paper;

    const THERE: [&str; 9] = [
        r"C:\Windows\System32\notepad.exe",
        r"C:\Windows\System32\cmd.exe",
        r"C:\tools\build.cmd",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\apps\Code.exe",
        r"D:\work\",
        r"D:\work\a b.txt",
        r"D:\work\page.html",
        r"D:\work\link.lnk",
    ];

    impl Pc for Paper {
        fn is_file(&self, path: &Path) -> bool {
            THERE.iter().any(|there| there.eq_ignore_ascii_case(&path.display().to_string()))
        }

        fn is_folder(&self, path: &Path) -> bool {
            let path = path.display().to_string();
            THERE.iter().any(|there| there.ends_with('\\') && there.trim_end_matches('\\').eq_ignore_ascii_case(path.trim_end_matches('\\')))
        }

        fn search(&self) -> Vec<PathBuf> {
            vec![r"C:\Windows\System32".into(), r"C:\tools".into()]
        }

        fn app_path(&self, file: &str) -> Option<PathBuf> {
            (file == "chrome.exe").then(|| THERE[3].into())
        }

        fn registered(&self, kind: &str) -> Option<String> {
            match kind {
                "https" | ".html" => Some(format!("\"{}\" --single-argument %1", THERE[3])),
                ".txt" => Some(r"C:\Windows\System32\notepad.exe %1".into()),
                _ => None,
            }
        }

        fn is_console(&self, program: &Path) -> bool {
            program.ends_with("cmd.exe")
        }

        fn is_chromium(&self, program: &Path) -> bool {
            program.ends_with("Code.exe") || program.ends_with("chrome.exe")
        }
    }

    fn plan(command: &str, arguments: &str, folder: Option<&str>) -> Result<Plan> {
        let launcher =
            Launcher { pc: &Paper, engine: r"C:\sd\SideDeskEngine.exe".into(), windows: r"C:\W".into(), profiles: r"C:\p".into(), place: "2".into() };
        launcher.plan(&Program { command: command.into(), arguments: arguments.into(), folder: folder.map(Into::into) })
    }

    fn line(command: &str, arguments: &str) -> String {
        plan(command, arguments, None).unwrap().line
    }

    #[test]
    fn programs_are_found_by_path_and_by_name() {
        let notepad = r#""C:\Windows\System32\notepad.exe""#;
        assert_eq!([line("notepad", ""), line("notepad.exe", ""), line(notepad, ""), line(r"C:\Windows\System32\notepad", "")], [notepad; 4]);
        assert_eq!(line("notepad", r#""a b.txt""#), format!(r#"{notepad} "a b.txt""#));
        assert_eq!(plan("no-such", "", None), failed("there is no program, file or folder called no-such"));
        assert!(plan("work.txt", "", Some(r"D:\work")).is_err() && plan("a b.txt", "", Some(r"D:\work")).is_ok());
        assert!(matches!(plan("notepad\" x \"", "", None), Err(Fault::Failed(_))));
    }

    #[test]
    fn a_console_has_a_window_of_its_own() {
        let cmd = plan("cmd.exe", "/k title Con", None).unwrap();
        assert_eq!((cmd.line.as_str(), cmd.console), (r#""C:\W\System32\conhost.exe" "C:\Windows\System32\cmd.exe" /k title Con"#, Some(true)));
        assert_eq!(line("build", "all"), r#""C:\W\System32\conhost.exe" "C:\W\System32\cmd.exe" /c ""C:\tools\build.cmd" all""#);
    }

    #[test]
    fn browsers_and_electron_get_a_profile_per_desk() {
        let chrome = r#""C:\Program Files\Google\Chrome\Application\chrome.exe" --user-data-dir="C:\p\chrome-2" --no-first-run"#;
        assert_eq!(line("chrome", "--incognito"), format!("{chrome} --incognito"));
        assert_eq!(line("chrome", "--user-data-dir=C:\\mine"), format!("\"{}\" --user-data-dir=C:\\mine", THERE[3]));
        assert_eq!(line(r"C:\apps\Code.exe", ""), r#""C:\apps\Code.exe" --user-data-dir="C:\p\code-2" --no-first-run"#);
        let page = plan("https://example.com/a b?c=\u{20ac}", "", None).unwrap();
        assert_eq!(page.line, format!("{chrome} --new-window --single-argument https://example.com/a%20b?c=\u{20ac}"));
        assert!(page.is_patient && !page.from_outside && page.opener() == Opener::Itself);
        assert_eq!(line(r"D:\work\page.html", ""), format!(r#"{chrome} --single-argument D:\work\page.html"#));
    }

    #[test]
    fn documents_folders_and_other_addresses() {
        let text = plan(r"D:\work\a b.txt", "", None).unwrap();
        assert_eq!((text.line.as_str(), text.is_patient), (r#""C:\Windows\System32\notepad.exe" "D:\work\a b.txt""#, true));
        let folder = plan(r"D:\work", "", None).unwrap();
        assert_eq!((folder.line.as_str(), folder.from_outside), (r#""C:\W\explorer.exe" /n,"D:\work""#, true));
        assert_eq!(folder.opener(), Opener::Explorer);
        assert_eq!(line(r"D:\work\", ""), r#""C:\W\explorer.exe" /n,"D:\work""#);
        assert_eq!(line("mailto:a@b.c", ""), r#""C:\sd\SideDeskEngine.exe" open "mailto:a@b.c""#);
        assert_eq!(line(r"D:\work\link.lnk", ""), r#""C:\sd\SideDeskEngine.exe" open "D:\work\link.lnk""#);
        assert_eq!(scheme(r"C:\x"), None);
        assert_eq!(plan("ms-settings:display", "", None).unwrap().console, None);
    }

    #[test]
    fn registered_commands_are_taken_apart() {
        assert_eq!(split(r#""C:\a b\x.exe" -o "%1""#), Some((r"C:\a b\x.exe", r#"-o "%1""#)));
        assert_eq!(split(r"C:\a b\x.EXE /p %1"), Some((r"C:\a b\x.EXE", "/p %1")));
        assert_eq!(split("rundll32 x"), None);
        assert_eq!(fill_in(r#"-o "%1" %*"#, "f"), Some(r#"-o "f""#.into()));
        assert_eq!((fill_in("", "f"), fill_in("/dde", "f")), (Some("\"f\"".into()), None));
    }

    /// Only as much of a program as is read here, with one function.
    fn program_with(function: &str) -> Vec<u8> {
        let mut file = vec![0; 0x400];
        let mut put = |at: usize, bytes: &[u8]| file[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, b"MZ");
        put(0x3C, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        put(0x86, &1u16.to_le_bytes());
        put(0x94, &240u16.to_le_bytes());
        put(0x98, &[0x0B, 0x02]);
        put(0x98 + 112, &[0x1010u32.to_le_bytes(), 0x40u32.to_le_bytes()].concat());
        // Its only section: 0x1000 in memory is 0x200 in the file.
        put(0x188 + 12, &[0x1000u32, 0x200, 0x200].map(u32::to_le_bytes).concat());
        put(0x212, function.as_bytes());
        file
    }

    #[test]
    fn chromium_is_known_by_its_files() {
        let root = std::env::temp_dir().join(format!("sidedesk-chromium-{}", std::process::id()));
        let (own, other) = (program_with("IsSandboxedProcess"), program_with("GetHandleVerifier"));
        let put = |path: &str, bytes: &[u8]| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        };
        let bring =
            |folder: &str| ["icudtl.dat", "resources.pak", "v8_context_snapshot.bin"].iter().for_each(|file| put(&format!("{folder}/{file}"), b""));
        // An app, and what its installer leaves beside it.
        bring("app");
        put("app/Notes.exe", &own);
        put("app/Uninstall Notes.exe", &other);
        put("app/broken.exe", b"MZ");
        // A browser with a folder for its version.
        bring("browser/9.1.2");
        put("browser/anything.exe", &own);
        put("browser/anything_proxy.exe", &other);
        // One that starts the newest version.
        bring("chat/app-2.0");
        put("chat/Chat.exe", &other);
        put("chat/Update.exe", &other);
        put("chat/app-2.0/Chat.exe", &own);
        put("chat/app-2.0/Update.exe", &other);
        // One that shows pages in its windows, and one whose sandbox comes from Chromium.
        bring("game");
        put("game/libcef.dll", b"");
        put("game/game.exe", &own);
        put("reader/reader.exe", &own);
        put("reader/pages/icudtl.dat", b"");
        let found = |path: &str| ThisPc.is_chromium(&root.join(path));
        let yes = ["app/Notes.exe", "browser/anything.exe", "chat/Chat.exe", "chat/app-2.0/Chat.exe"];
        let no = [
            "app/Uninstall Notes.exe",
            "app/broken.exe",
            "app/none.exe",
            "browser/anything_proxy.exe",
            "chat/Update.exe",
            "game/game.exe",
            "reader/reader.exe",
        ];
        let results = (yes.map(found), no.map(found));
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(results, ([true; 4], [false; 7]));
    }

    #[test]
    fn this_pc_knows_its_programs() {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        assert!(ThisPc.is_console(&system.join("cmd.exe")) && !ThisPc.is_console(&system.join("mstsc.exe")));
        assert!(!ThisPc.is_console(&system.join("drivers")) && !ThisPc.is_chromium(&system.join("cmd.exe")));
        assert!(ThisPc.is_file(&system.join("cmd.exe")) && ThisPc.is_folder(&system) && !ThisPc.is_file(&system));
        assert!(ThisPc.search().iter().any(|folder| folder.join("cmd.exe").exists()));
    }
}
