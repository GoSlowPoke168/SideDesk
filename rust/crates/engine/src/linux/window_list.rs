//! Reads what the script says about the open windows.

use sidedesk_win::Size;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinuxWindow {
    /// The X window id.
    pub id: i64,
    pub title: String,
    /// Left, top, right, bottom.
    pub edges: [i32; 4],
    pub process: String,
    pub program: Option<String>,
    pub minimized: bool,
}

/// The window in front comes first.
pub fn parse(text: &str, screen: Size) -> Vec<LinuxWindow> {
    let lines: Vec<&str> = text.lines().collect();
    let value = |lines: &[&str], name: &str| {
        let found = lines.iter().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
        found.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned)
    };
    let active: i64 = value(&lines, "ACTIVE").and_then(|id| id.parse().ok()).unwrap_or(0);
    let mut windows: Vec<LinuxWindow> = Vec::new();
    for part in lines.chunk_by(|_, next| !next.starts_with("ID=") && !next.starts_with("ACTIVE=")) {
        let number = |name| value(part, name).and_then(|n| n.parse::<i32>().ok()).unwrap_or(0);
        let Some(id) = value(part, "ID").and_then(|id| id.parse().ok()) else { continue };
        let Some(title) = value(part, "NAME") else { continue };
        let (mut left, mut top) = (number("X"), number("Y"));
        let (mut right, mut bottom) = (left + number("WIDTH"), top + number("HEIGHT"));
        // The program's own part of the window, to which the window manager adds a frame.
        if let Some([l, r, t, b]) = part.iter().find_map(|line| frame(line)) {
            (left, right, top, bottom) = (left - l, right + r, top - t, bottom + b);
        }
        let minimized = part.iter().any(|line| line.contains("window state: Iconic"));
        if !minimized && (right <= 0 || bottom <= 0 || left >= screen.width || top >= screen.height) {
            continue;
        }
        let process = value(part, "COMM").unwrap_or_default();
        windows.push(LinuxWindow { id, title, edges: [left, top, right, bottom], process, program: value(part, "EXE"), minimized });
    }
    // The script lists them from the back to the front.
    windows.reverse();
    windows.sort_by_key(|w| (w.id != active, w.minimized));
    windows
}

fn frame(line: &str) -> Option<[i32; 4]> {
    let edges: Vec<i32> = line.strip_prefix("_NET_FRAME_EXTENTS(CARDINAL) = ")?.split(',').map_while(|n| n.trim().parse().ok()).collect();
    edges.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Size = Size { width: 1440, height: 900 };
    const TWO: &str = "ID=4194311\nWINDOW=4194311\nX=15\nY=62\nWIDTH=640\nHEIGHT=480\nSCREEN=0\nNAME=Untitled 1 - Mousepad \n\
        _NET_FRAME_EXTENTS(CARDINAL) = 5, 5, 31, 5\nWM_STATE(WM_STATE):\n\t\twindow state: Normal\nCOMM=mousepad\nEXE=/usr/bin/mousepad\n\
        ID=8388615\nWINDOW=8388615\nX=100\nY=200\nWIDTH=30\nHEIGHT=40\nSCREEN=0\nNAME=a=b\n_NET_FRAME_EXTENTS:  not found.\nCOMM=\nEXE=\n";

    #[test]
    fn the_last_of_the_stack_is_the_first_of_the_list() {
        let windows = parse(&format!("{TWO}ACTIVE=\n"), SCREEN);
        let window = |id, title: &str, edges, process: &str, program: Option<&str>| LinuxWindow {
            id,
            title: title.into(),
            edges,
            process: process.into(),
            program: program.map(Into::into),
            minimized: false,
        };
        let mousepad = window(4194311, "Untitled 1 - Mousepad", [10, 31, 660, 547], "mousepad", Some("/usr/bin/mousepad"));
        assert_eq!(windows, [window(8388615, "a=b", [100, 200, 130, 240], "", None), mousepad.clone()]);
        assert_eq!(parse(&format!("{TWO}ACTIVE=4194311\n"), SCREEN)[0], mousepad);
    }

    #[test]
    fn minimized_ones_go_last_and_helpers_outside_the_screen_are_left_out() {
        let text = "ID=1\nX=5\nY=5\nWIDTH=9\nHEIGHT=9\nNAME=shown\nID=2\nX=5\nY=5\nWIDTH=9\nHEIGHT=9\nNAME=hidden\n\t\twindow state: Iconic\n\
            ID=3\nX=-1000\nY=-1000\nWIDTH=5\nHEIGHT=5\nNAME=Xfwm4\nACTIVE=\n";
        let windows: Vec<_> = parse(text, SCREEN).into_iter().map(|w| (w.title, w.minimized)).collect();
        assert_eq!(windows, [("shown".to_owned(), false), ("hidden".to_owned(), true)]);
        assert!(parse("", SCREEN).is_empty() && parse("ACTIVE=\n", SCREEN).is_empty());
    }
}
