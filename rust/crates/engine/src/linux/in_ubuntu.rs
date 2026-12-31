//! What only a real desktop shows. Not part of the usual run, since it starts Ubuntu in WSL:
//! `cargo test -p sidedesk-engine in_ubuntu -- --ignored --test-threads=1`

use super::desktop::LinuxDesktop;
use super::shell;
use super::wallpaper::Wallpaper;
use crate::fault::Result;
use crate::screen::{Input, Launched, Program};
use sidedesk_win::clock::{sleep, ticks};
use std::io::Read;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::mpsc::channel;

const DISTRO: &str = "Ubuntu";

/// In an xterm: writes down every byte that is typed.
const TERMINAL: &str = r#"import os, tty
tty.setraw(0)
f = open(os.path.dirname(os.environ["DBUS_SESSION_BUS_ADDRESS"][10:]) + "/typed", "wb", 0)
print("ready", flush=True)
while True: f.write(os.read(0, 65536))"#;

/// A text box of GTK 3, which is what Firefox and XFCE are made with.
const TEXT_BOX: &str = r#"import os
from ctypes import *
gtk, glib = CDLL("libgtk-3.so.0"), CDLL("libglib-2.0.so.0")
for f in (gtk.gtk_window_new, gtk.gtk_text_view_new, gtk.gtk_text_view_get_buffer, gtk.gtk_scrolled_window_new): f.restype = c_void_p
gtk.gtk_text_buffer_get_text.restype = c_char_p
gtk.gtk_init(None, None)
window, scroll, view = gtk.gtk_window_new(0), gtk.gtk_scrolled_window_new(None, None), gtk.gtk_text_view_new()
gtk.gtk_text_view_set_wrap_mode(c_void_p(view), 2)
gtk.gtk_window_set_default_size(c_void_p(window), 900, 700)
gtk.gtk_container_add(c_void_p(scroll), c_void_p(view))
gtk.gtk_container_add(c_void_p(window), c_void_p(scroll))
gtk.gtk_widget_show_all(c_void_p(window))
buffer = c_void_p(gtk.gtk_text_view_get_buffer(c_void_p(view)))
path = os.path.dirname(os.environ["DBUS_SESSION_BUS_ADDRESS"][10:]) + "/typed"
def save(_):
    a, b = create_string_buffer(256), create_string_buffer(256)
    gtk.gtk_text_buffer_get_bounds(buffer, a, b)
    text = gtk.gtk_text_buffer_get_text(buffer, a, b, 1)
    open(path + ".new", "wb").write(text)
    os.rename(path + ".new", path)
    return 1
save = CFUNCTYPE(c_int, c_void_p)(save)
glib.g_timeout_add(100, save, None)
gtk.gtk_main()"#;

/// What `xrandr -s` does, which isn't there.
const RESOLUTION: &str = r#"import sys, time
from ctypes import *
x, r = CDLL("libX11.so.6"), CDLL("libXrandr.so.2")
x.XOpenDisplay.restype = r.XRRGetScreenInfo.restype = r.XRRConfigSizes.restype = c_void_p
x.XDefaultRootWindow.restype = c_ulong
d = c_void_p(x.XOpenDisplay(None))
root = c_ulong(x.XDefaultRootWindow(d))
a, b = c_int(), c_int()
if not r.XRRQueryExtension(d, byref(a), byref(b)): sys.exit("no RANDR")
if not sys.argv[1:]: sys.exit("now %dx%d" % (x.XDisplayWidth(d, 0), x.XDisplayHeight(d, 0)))
info, n = c_void_p(r.XRRGetScreenInfo(d, root)), c_int()
sizes = cast(r.XRRConfigSizes(info, byref(n)), POINTER(c_int * 4))
wanted = [int(p) for p in sys.argv[1].split("x")]
all = [list(sizes[i][:2]) for i in range(n.value)]
print(all)
print("set", r.XRRSetScreenConfig(d, info, root, all.index(wanted), 1, 0))
x.XSync(d, 0)
time.sleep(float(sys.argv[2]))"#;

/// One desktop, closed at the end.
struct Desk(Arc<LinuxDesktop>);

impl Drop for Desk {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl Desk {
    fn open(slot: i32) -> Desk {
        Desk(LinuxDesktop::open(DISTRO, slot, false, &Wallpaper::none()).unwrap())
    }

    fn launch(&self, command: &str, folder: Option<&str>) -> Result<Launched> {
        self.0.launch(&Program { command: command.into(), arguments: String::new(), folder: folder.map(Into::into) }, &|| Ok(()))
    }

    fn python(&self, program: &str, arguments: &str) -> Launched {
        self.launch(&format!("python3 -c '{program}' {arguments}"), None).unwrap()
    }

    fn write_down(&self, program: &str) {
        let command = if program == TERMINAL {
            format!("env LC_ALL=C.UTF-8 xterm -u8 -e python3 -c '{program}'")
        } else {
            format!("env LC_ALL=C.UTF-8 python3 -c '{program}'")
        };
        self.launch(&command, None).unwrap();
        sleep(1000);
    }

    fn typed(&self) -> String {
        // A program can be far behind.
        let mut before = None;
        loop {
            let now = linux("cat /tmp/sidedesk-*/typed").replace('\r', "\n");
            if before.as_ref() == Some(&now) {
                return now;
            }
            before = Some(now);
            sleep(1500);
        }
    }
}

fn linux(line: &str) -> String {
    let mut child = shell::start(DISTRO, &["env", "HISTFILE=/dev/null", "bash", "-c", line], Stdio::null()).unwrap();
    drop(child.stdin.take());
    let mut all = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut all).unwrap();
    child.wait().unwrap();
    String::from_utf8_lossy(&all).into_owned()
}

#[test]
#[ignore = "starts Ubuntu"]
fn a_program_that_changes_the_resolution_leaves_the_desktop_alive() {
    let desk = Desk::open(5);
    let (tell, told) = channel();
    desk.0.when_over(Some(Box::new(move || _ = tell.send(()))));
    desk.launch("xterm -e sleep 999", None).unwrap();
    for size in ["1024x768", "1920x1200", "640x480"] {
        let said = desk.python(RESOLUTION, &format!("{size} 0")).note.unwrap();
        assert!(said.contains("set 0"), "{said}");
        let picture = desk.0.picture().unwrap();
        assert_eq!(picture.size(), desk.0.size());
        let said = desk.python(RESOLUTION, "").note.unwrap();
        assert!(said.contains("now 1440x900"), "{said}");
        assert_eq!(desk.0.windows().unwrap().len(), 1);
    }
    desk.write_down(TEXT_BOX);
    desk.0.act(&Input::Text("still here".into()), &|| Ok(())).unwrap();
    assert_eq!(desk.typed(), "still here");
    assert!(told.try_recv().is_err());
}

#[test]
#[ignore = "starts Ubuntu"]
fn a_program_goes_before_a_file_of_the_same_name() {
    let desk = Desk::open(5);
    let folder = linux(
        "cd /tmp/sidedesk-*/ && mkdir names names/xterm names/data && echo 'echo wrong >&2; exit 1' >names/sleep && printf '#!/bin/sh\necho right; exit 3' >names/mine && chmod +x names/* && printf $PWD/names",
    );
    let launch = |command: &str, arguments: &str| {
        let program = Program { command: command.into(), arguments: arguments.into(), folder: Some(folder.clone().into()) };
        desk.0.launch(&program, &|| Ok(()))
    };
    // A folder of that name, with the arguments kept.
    assert_eq!(launch("xterm", "-title kept -e sleep 999").unwrap().note, None);
    assert!(desk.0.windows().unwrap().iter().any(|window| window.title == "kept"));
    // A file of that name, and a program that shows nothing.
    let quiet = launch("sleep", "20").unwrap();
    assert_eq!((quiet.note, quiet.shown), (None, Some(false)));
    for named in ["mine", "./mine", &format!("{folder}/mine")] {
        assert!(launch(named, "").unwrap().note.unwrap().contains("right"), "{named}");
    }
    // What is no program, or has a slash, is still opened. Ubuntu lacks what opens it, and says so.
    for opened in ["data", "./xterm"] {
        let result = launch(opened, "");
        assert!(matches!(&result, Err(fault) if fault.to_string().contains("xdg-open")), "{result:?}");
    }
}

#[test]
#[ignore = "starts Ubuntu"]
fn a_text_is_typed_as_a_whole_or_not_at_all() {
    let long = "The quick brown Fox jumps over the lazy Dog. ".repeat(66) + "é";
    let mixed = "Où est passé le garçon? À l'école!\n\tÇa ira, 漢字 😀.\n".repeat(20);
    for program in [TERMINAL, TEXT_BOX] {
        let desk = Desk::open(5);
        desk.write_down(program);
        let act = |input| desk.0.act(&input, &|| Ok(()));
        let start = ticks();
        assert!(act(Input::Text(long.clone())).is_err());
        assert!(ticks() - start < 1000);
        assert_eq!(desk.typed(), "");
        act(Input::Text(mixed.clone())).unwrap();
        println!("{} characters took {} ms", mixed.chars().count(), ticks() - start);
        let typed = desk.typed();
        // Known: a program that falls behind for a moment misses characters that the keyboard lacks. All else is there, in its order.
        let mut there = typed.chars().peekable();
        let lost: Vec<char> = mixed.chars().filter(|c| there.next_if_eq(c).is_none()).collect();
        println!("lost: {lost:?}");
        assert!(there.next().is_none() && lost.len() <= 10 && lost.iter().all(|c| !c.is_ascii()), "{typed}");
        if program == TEXT_BOX {
            // What the answer advises.
            desk.0.set_clipboard(&long).unwrap();
            act(Input::Keys("ctrl+v".into())).unwrap();
            assert_eq!(desk.typed(), typed + &long);
        }
    }
}

#[test]
#[ignore = "starts Ubuntu"]
fn only_what_a_program_copies_is_counted() {
    let desk = Desk::open(5);
    desk.write_down(TEXT_BOX);
    let keys = |keys: &str| {
        desk.0.act(&Input::Keys(keys.into()), &|| Ok(())).unwrap();
        desk.0.settle(1000).unwrap();
    };
    desk.0.set_clipboard("ours é").unwrap();
    keys("ctrl+v");
    desk.0.set_clipboard("ours again").unwrap();
    keys("ctrl+a");
    assert_eq!(desk.0.copies(), 0);
    keys("ctrl+c");
    assert_eq!((desk.0.copies(), desk.0.clipboard().unwrap().as_str()), (1, "ours é"));
    keys("ctrl+c");
    keys("ctrl+v");
    assert_eq!(desk.0.copies(), 2);
}
