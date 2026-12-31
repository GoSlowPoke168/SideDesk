//! Whether starting something again could do work again, such as a script or an installer. True for all that isn't known to be
//! harmless.

use std::path::{Component, Path};

/// They only show what they are given.
#[rustfmt::skip]
const APPS: [&str; 48] = [
    "chrome", "msedge", "firefox", "vivaldi", "brave", "opera", "notepad", "notepad++", "wordpad", "write", "mspaint", "calc", "winword", "excel", "powerpnt", "acrobat", "acrord32", "code",
    "firefox-esr", "librewolf", "chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "brave-browser", "microsoft-edge", "epiphany",
    "gedit", "gnome-text-editor", "mousepad", "kate", "kwrite", "xed", "pluma", "featherpad", "leafpad", "evince", "okular", "atril", "eog", "ristretto",
    "thunar", "nautilus", "nemo", "caja", "dolphin", "pcmanfm", "pcmanfm-qt",
];

/// Harmless only without arguments.
#[rustfmt::skip]
const BARE: [&str; 24] = [
    "cmd", "powershell", "pwsh", "wt", "wsl", "conhost", "explorer",
    "xterm", "qterminal", "x-terminal-emulator", "xfce4-terminal", "mate-terminal", "gnome-terminal", "konsole", "kitty", "alacritty", "lxterminal",
    "gimp", "inkscape", "libreoffice", "gnome-calculator", "galculator", "wireshark", "burpsuite",
];

#[rustfmt::skip]
const DOCUMENTS: [&str; 26] = [
    "txt", "md", "log", "csv", "json", "xml", "pdf", "htm", "html", "png", "jpg", "jpeg", "gif", "bmp", "webp", "svg",
    "docx", "xlsx", "pptx", "odt", "ods", "odp", "mp3", "wav", "mp4", "mkv",
];

/// `console`: whether it is a console program or a batch file, or None when that isn't known.
pub fn on_windows(command: &str, args: &str, console: Option<bool>) -> bool {
    let (command, args) = (command.trim_matches(['"', ' ']), args.trim());
    let is_page = is_page(command);
    let file = match command.as_bytes() {
        // The drive of "C:file"
        [drive, b':', ..] if drive.is_ascii_alphabetic() => &command[2..],
        _ => command,
    };
    // A share such as \\server\code is no program called code.
    let file = Path::new(command).file_name().and(file.rsplit(['\\', '/']).next()).unwrap_or_default();
    let name =
        file.len().checked_sub(4).filter(|&end| file.get(end..).is_some_and(|e| e.eq_ignore_ascii_case(".exe"))).map_or(file, |end| &file[..end]);
    if args.is_empty() && (is_page || begins(command, "ms-settings:") || is(&BARE, name)) {
        return false;
    }
    if command.contains("://") {
        return true;
    }
    if name.eq_ignore_ascii_case("explorer") {
        return !Path::new(args.trim_matches('"')).is_dir();
    }
    if is(&APPS, name) {
        return console == Some(true);
    }
    if !args.is_empty() {
        return true;
    }
    let extension = file.rsplit_once('.').map_or("", |parts| parts.1);
    let path = Path::new(command);
    // One that isn't there can be a command line that only ends like a document.
    let rooted = matches!(path.components().next(), Some(Component::Prefix(_) | Component::RootDir));
    if rooted && (path.is_dir() || is(&DOCUMENTS, extension) && path.is_file()) {
        return false;
    }
    // A program with windows of its own, such as the one that the agent is testing.
    let installs = ["setup", "install", "update", "patch"].iter().any(|word| name.to_ascii_lowercase().contains(word));
    console != Some(false) || !is(&["", "exe"], extension) || installs
}

/// There the command is a whole line for the shell.
pub fn on_linux(command: &str, args: &str) -> bool {
    if is_page(command) {
        return !args.trim().is_empty();
    }
    let line = format!("{command} {args}");
    if line.trim().contains([';', '&', '|', '$', '`', '<', '>', '(', '\\', '\n']) {
        return true;
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    let Some(first) = words.first() else {
        return true;
    };
    let name = first.strip_prefix("/usr/bin/").unwrap_or(first);
    if is(&APPS, name) || words.len() == 1 && is(&BARE, name) {
        return false;
    }
    let extension = name.rsplit('/').next().and_then(|file| file.rsplit_once('.')).map_or("", |parts| parts.1);
    words.len() > 1 || !name.starts_with(['/', '~']) || !is(&DOCUMENTS, extension)
}

fn is(list: &[&str], name: &str) -> bool {
    list.iter().any(|known| known.eq_ignore_ascii_case(name))
}

fn begins(command: &str, start: &str) -> bool {
    command.get(..start.len()).is_some_and(|c| c.eq_ignore_ascii_case(start))
}

fn is_page(command: &str) -> bool {
    begins(command, "http://") || begins(command, "https://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_runs_commands() {
        for (command, args, console, runs) in [
            ("notepad", "a.txt", Some(false), false),
            (r"C:\docs\gone.docx", "", None, true),
            ("cmd /c build > out.txt", "", None, true),
            (r"C:\x\tool.exe all out.txt", "", None, true),
            ("https://example.com/?a=1&b=2", "", Some(false), false),
            ("ms-settings:", "", Some(false), false),
            ("shell://x", "", Some(false), true),
            ("powershell", "", Some(true), false),
            ("powershell", "-File x.ps1", Some(true), true),
            (r"C:\x\run.bat", "", Some(true), true),
            (r"C:\x\app.msi", "", Some(false), true),
            ("tool.exe", "", Some(true), true),
            ("pythonw", "app.py", Some(false), true),
            (r"C:\work\MyApp.exe", "", Some(false), false),
            (r"C:\work\MyApp.exe", "--job 5", Some(false), true),
            (r"C:\work\deploy.exe", "", None, true),
            (r"C:\x\VSCodeUserSetup.exe", "", Some(false), true),
            (r"C:\x\app.msixbundle", "", None, true),
            ("explorer.exe", r"C:\x\deploy.bat", Some(false), true),
            ("explorer.exe", r"C:\Windows", Some(false), false),
            (r"C:\Windows", "", None, false),
            ("javaw", "-jar x.jar", Some(false), true),
            ("git-bash.exe", "-c make", Some(false), true),
            ("winget", "install x", None, true),
            ("https://x", "; y", None, true),
            (r#""C:\Program Files\Google\Chrome\Application\chrome.exe""#, "https://example.com", Some(false), false),
            ("alacritty", "-e x.bat", Some(false), true),
            (r"\\server\code", "x", None, true),
            (r"\\server\share\code.exe", "x", Some(false), false),
            ("C:notepad.exe", "a.txt", Some(false), false),
            ("C:cmd", "", None, false),
            (r"C:\x\notepad\", "x", None, true),
            ("é", "", None, true),
            ("", "", None, true),
        ] {
            assert_eq!(on_windows(command, args, console), runs, "{command} {args}");
        }
    }

    #[test]
    fn knows_what_runs_commands_on_linux() {
        for (command, args, runs) in [
            ("mousepad notes.txt", "", false),
            ("https://example.com/?a=1&b=2", "", false),
            ("xterm", "", false),
            ("/usr/bin/firefox https://example.com", "", false),
            ("/home/me/plan.pdf", "", false),
            ("xterm -fa Monospace -fs 11", "", true),
            ("bash deploy.sh", "", true),
            ("bash -lc \"make\"", "", true),
            ("kitty make", "", true),
            ("xfce4-terminal --command=make", "", true),
            ("/home/me/My Projects/deploy.sh", "", true),
            ("/home/me/tool notes.txt", "", true),
            ("/home/me/firefox", "", true),
            ("./deploy", "", true),
            ("python3.12 x.py", "", true),
            ("java -jar x.jar", "", true),
            ("xterm -e make", "", true),
            ("cd app && npm run dev", "", true),
            ("A=1 app", "", true),
            ("/usr/bin/python3 app.py", "", true),
            ("./run.sh", "", true),
            ("", "", true),
            ("https://x", "; ./deploy.sh", true),
        ] {
            assert_eq!(on_linux(command, args), runs, "{command} {args}");
        }
    }

    #[test]
    fn a_document_that_is_there_is_harmless() {
        let file = std::env::temp_dir().join(format!("sidedesk my plan {}.txt", std::process::id()));
        std::fs::write(&file, "").unwrap();
        let name = file.to_str().unwrap();
        let runs = (on_windows(name, "", None), on_windows(name, "x", None));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(runs, (false, true));
    }
}
