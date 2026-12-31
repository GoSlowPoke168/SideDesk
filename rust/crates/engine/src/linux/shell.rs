//! Runs a script in WSL and talks to it. Closing its input is what ends the desktop.

use crate::fault::{Fault, Result, failed, lock};
use base64::{Engine, prelude::BASE64_STANDARD};
use sidedesk_win::clock::{sleep, ticks};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const ANSWER: Duration = Duration::from_secs(10);
const CLOSE_MS: i64 = 8000;

/// Starts the display server and the window manager, and carries out commands. Every process that belongs to the desktop has
/// SIDEDESK=id in its environment, which is how they are found at the end. It is handed to bash as an argument, never saved.
const SCRIPT: &str = include_str!("desktop.sh");

/// The path is the same on both sides, so that the picture can connect without asking.
pub fn folder(id: &str) -> String {
    format!("/tmp/sidedesk-{id}")
}

/// Git may have changed the ends of the lines, which bash wouldn't take.
pub fn script(text: &str) -> String {
    text.replace('\r', "")
}

pub fn start(distro: &str, command: &[&str], errors: Stdio) -> Result<Child> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let system = std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from).join("System32");
    let mut wsl = Command::new(system.join("wsl.exe"));
    wsl.args(["-d", distro, "--exec"]).args(command).env("WSL_UTF8", "1").current_dir(system).creation_flags(CREATE_NO_WINDOW);
    let started = wsl.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(errors).spawn();
    started.map_err(|error| Fault::Failed(format!("WSL couldn't start: {error}")))
}

/// Waits for the end of a program whose input is closed, and ends it when that takes too long.
pub fn finish(child: &mut Child, most_ms: i64) {
    let until = ticks() + most_ms;
    while ticks() < until {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        sleep(20);
    }
    _ = child.kill();
    _ = child.wait();
}

type Answer = (i32, String);

pub struct Shell {
    /// None once it is closed.
    input: Mutex<Option<Box<dyn Write + Send>>>,
    asked: Mutex<HashMap<u32, Sender<Answer>>>,
    sequence: AtomicU32,
    child: Mutex<Option<Child>>,
    /// Where the desktop's X11 display listens.
    pub socket: String,
}

/// Throws with words for the user when this Linux lacks what a desktop needs. Otherwise whether it can also have a taskbar and
/// menu.
pub fn look(distro: &str, timeout: Duration) -> Result<bool> {
    let mut talk = Talk::begin(distro, &["look"])?;
    let said = talk.greeting(distro, timeout);
    talk.end();
    Ok(said? == "full")
}

/// A script that has been started, before it is known to work.
struct Talk {
    child: Child,
    lines: Receiver<String>,
    errors: Receiver<String>,
}

impl Talk {
    fn begin(distro: &str, arguments: &[&str]) -> Result<Talk> {
        let script = BASE64_STANDARD.encode(script(SCRIPT));
        let command = [&["bash", "-c", "eval \"$(echo $0 | base64 -d)\"", &script], arguments].concat();
        let mut child = start(distro, &command, Stdio::piped())?;
        let ((say, lines), (complain, errors)) = (channel(), channel());
        if let Some(output) = child.stdout.take() {
            thread::spawn(move || {
                let mut output = BufReader::new(output);
                let mut line = Vec::new();
                while output.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                    if say.send(String::from_utf8_lossy(&line).trim_end().to_owned()).is_err() {
                        break;
                    }
                    line.clear();
                }
            });
        }
        if let Some(mut output) = child.stderr.take() {
            thread::spawn(move || {
                let mut all = Vec::new();
                _ = output.read_to_end(&mut all);
                _ = complain.send(String::from_utf8_lossy(&all).into_owned());
            });
        }
        Ok(Talk { child, lines, errors })
    }

    /// What comes after "ready".
    fn greeting(&mut self, distro: &str, timeout: Duration) -> Result<String> {
        const REST: Duration = Duration::from_secs(1);
        let mut said = match self.lines.recv_timeout(timeout) {
            Ok(line) => line,
            Err(RecvTimeoutError::Disconnected) => String::new(),
            Err(RecvTimeoutError::Timeout) => {
                _ = self.child.kill();
                return failed("WSL didn't answer. Try again in a moment.");
            }
        };
        if !["ready", "missing ", "failed"].iter().any(|start| said.starts_with(start)) {
            // WSL itself explains what is wrong.
            said += &format!("\n{}\n", self.errors.recv_timeout(REST).unwrap_or_default());
            while let Ok(line) = self.lines.recv_timeout(REST) {
                said += &format!("{line}\n");
            }
        }
        understand(distro, &said)
    }

    fn end(&mut self) {
        drop(self.child.stdin.take());
        finish(&mut self.child, CLOSE_MS);
    }
}

fn understand(distro: &str, said: &str) -> Result<String> {
    if let Some(more) = said.strip_prefix("ready") {
        return Ok(more.trim().into());
    }
    if let Some(missing) = said.strip_prefix("missing ") {
        let packages: Vec<&str> = missing.split(' ').map(|p| if p == "Xvnc" { "tigervnc-standalone-server" } else { p }).collect();
        return failed(format_args!("{distro} needs these packages for a desktop: {}.", packages.join(", ")));
    }
    if let Some(why) = said.strip_prefix("failed") {
        return failed(format_args!("The Linux display server didn't start: {}", why.trim()));
    }
    if said.contains("WSL_E_DISTRO_NOT_FOUND") {
        return failed(format_args!("There is no Linux called {distro} in WSL."));
    }
    match said.lines().map(str::trim).find(|line| !line.is_empty()) {
        Some(line) => failed(format_args!("WSL couldn't start: {line}")),
        None => failed("WSL couldn't start."),
    }
}

impl Shell {
    /// Starts a desktop. Returns when its display server runs. `ended` is called when Linux ended it.
    pub fn desktop(
        distro: &str,
        id: &str,
        [width, height, slot]: [i32; 3],
        full: bool,
        timeout: Duration,
        ended: impl FnOnce() + Send + 'static,
    ) -> Result<Arc<Shell>> {
        let numbers = [width, height, slot].map(|n| n.to_string());
        let mut talk = Talk::begin(distro, &[id, &numbers[0], &numbers[1], &numbers[2], if full { "full" } else { "" }])?;
        let display = match talk.greeting(distro, timeout) {
            Ok(display) => display,
            Err(fault) => {
                talk.end();
                return Err(fault);
            }
        };
        let socket = match display.strip_prefix(':') {
            Some(number) => format!("/tmp/.X11-unix/X{number}"),
            None => display.split_once(':').map_or(&*display, |parts| parts.1).to_owned(),
        };
        let input: Option<Box<dyn Write + Send>> = talk.child.stdin.take().map(|input| Box::new(input) as _);
        Ok(Shell::over(input, talk.lines, Some(talk.child), socket, ended))
    }

    fn over(
        input: Option<Box<dyn Write + Send>>,
        lines: Receiver<String>,
        child: Option<Child>,
        socket: String,
        ended: impl FnOnce() + Send + 'static,
    ) -> Arc<Shell> {
        let shell = Shell { input: Mutex::new(input), asked: Mutex::default(), sequence: AtomicU32::new(0), child: Mutex::new(child), socket };
        let shell = Arc::new(shell);
        let me = shell.clone();
        thread::spawn(move || {
            for line in lines {
                me.hear(&line);
            }
            // Whoever still waits for an answer hears that there will be none.
            lock(&me.asked).clear();
            drop(me);
            ended();
        });
        shell
    }

    fn hear(&self, line: &str) {
        let mut parts = line.split(' ');
        let mut number = || parts.next()?.parse::<i32>().ok();
        let (Some(id), Some(code)) = (number(), number()) else { return };
        let text = BASE64_STANDARD.decode(parts.next().unwrap_or("")).unwrap_or_default();
        if let Some(asked) = lock(&self.asked).remove(&(id as u32)) {
            _ = asked.send((code, String::from_utf8_lossy(&text).into_owned()));
        }
    }

    pub fn ask(&self, verb: &str, arguments: &[&str]) -> Result<Answer> {
        let closed = "This desktop was closed.";
        let number = self.sequence.fetch_add(1, Relaxed);
        let (tell, told) = channel();
        lock(&self.asked).insert(number, tell);
        let arguments: String = arguments.iter().map(|a| format!(" .{}", BASE64_STANDARD.encode(a))).collect();
        let sent = match &mut *lock(&self.input) {
            Some(input) => input.write_all(format!("{number} {verb}{arguments}\n").as_bytes()).and_then(|()| input.flush()).is_ok(),
            None => false,
        };
        let answer = if sent { told.recv_timeout(ANSWER) } else { Err(RecvTimeoutError::Disconnected) };
        lock(&self.asked).remove(&number);
        match answer {
            Ok(answer) => Ok(answer),
            Err(RecvTimeoutError::Timeout) => failed("This desktop doesn't answer. Try again in a moment."),
            Err(RecvTimeoutError::Disconnected) => failed(closed),
        }
    }

    /// Returns when everything of the desktop has ended. Harmless when it is closed already.
    pub fn close(&self) {
        lock(&self.input).take();
        let child = lock(&self.child).take();
        if let Some(mut child) = child {
            finish(&mut child, CLOSE_MS);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A shell whose script is a function: what it answers to a verb and its arguments.
    pub fn pretend(answer: impl Fn(&str, &[String]) -> Answer + Send + 'static, ended: impl FnOnce() + Send + 'static) -> Arc<Shell> {
        struct Script<F>(F, Sender<String>);
        impl<F: Fn(&str, &[String]) -> Answer> Write for Script<F> {
            fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
                let text = String::from_utf8_lossy(line).trim_end().to_owned();
                let mut parts = text.split(' ');
                let (number, verb) = (parts.next().unwrap(), parts.next().unwrap());
                let read = |a: &str| String::from_utf8(BASE64_STANDARD.decode(&a[1..]).unwrap()).unwrap();
                let (code, text) = (self.0)(verb, &parts.map(read).collect::<Vec<_>>());
                _ = self.1.send(format!("{number} {code} {}", BASE64_STANDARD.encode(text)));
                Ok(line.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (tell, lines) = channel();
        Shell::over(Some(Box::new(Script(answer, tell))), lines, None, String::new(), ended)
    }

    #[test]
    fn each_question_gets_its_answer_until_it_is_closed() {
        let (tell, told) = channel();
        let shell = pretend(|verb, arguments| (arguments.len() as i32, format!("{verb} {}\n", arguments.join("|"))), move || _ = tell.send(()));
        assert_eq!(shell.ask("launch", &["hé llo", ""]), Ok((2, "launch hé llo|\n".into())));
        assert_eq!(shell.ask("title", &[]), Ok((0, "title \n".into())));
        shell.close();
        assert_eq!(told.recv_timeout(Duration::from_secs(5)), Ok(()));
        assert_eq!(shell.ask("title", &[]), failed("This desktop was closed."));
        shell.close();
    }

    #[test]
    fn what_is_wrong_is_said_in_words_for_the_user() {
        let cases = [
            ("missing Xvnc socat", "Debian needs these packages for a desktop: tigervnc-standalone-server, socat."),
            ("failed no display ", "The Linux display server didn't start: no display"),
            ("\nx Error code: Wsl/WSL_E_DISTRO_NOT_FOUND\n", "There is no Linux called Debian in WSL."),
            ("\n\n  The service is off.\nmore", "WSL couldn't start: The service is off."),
            ("", "WSL couldn't start."),
        ];
        for (said, words) in cases {
            assert_eq!(understand("Debian", said), failed(words));
        }
        assert_eq!((understand("Debian", "ready"), understand("Debian", "ready full")), (Ok("".into()), Ok("full".into())));
    }

    #[test]
    fn the_script_is_whole() {
        let whole = script(SCRIPT);
        assert!(whole.starts_with("id=$1 width=$2") && whole.ends_with("done\n") && !whole.contains('\r'));
    }
}
