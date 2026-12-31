# Turning the Windows desktop on and off

Programs: `SideDeskEngine.exe` with `host` (in the user's session), `agent` (in the child session) or `linux <distro>`. Exit code 0 when one of the same kind runs already, 2 for wrong arguments. Mutexes: `Local\sidedesk-host`, `Local\sidedesk-agent`. DPI awareness: per monitor, version 2.

## host.json

`%LOCALAPPDATA%\SideDesk\host.json`: `pid`, `parentSession` (the user's session), `state`, `problem` (code or null), `detail` (a sentence for the user or null), `width`, `height`, `hwnd` (the host's window as a number). Replace it as a whole, never leave half a file; Windows refuses that for a moment while somebody reads it, so try again.

`state`: `connecting`, `credentials` (waiting for the user to sign in), `connected`, `logged-in`, `disconnected`, `stopped`, `error`.

A host counts as alive when `pid` is a running process whose name starts with `SideDeskEngine` (after an update, the running one is called something like `SideDeskEngine.old-1.exe`).

## The host

- It shows the child session with Microsoft's Remote Desktop control (`sidedesk_win::rdp`). Settings: server `localhost`, to a child session (`ConnectToChildSession`), 32-bit colour, network level authentication, size and scaling as in `desktops.md` (place for one desk at first). **Nothing of the user's session is shared:** no device, no clipboard, no sound. Windows keys stay with the user. It must not take the focus or show a bar. The small picture cache (`ClientProtocolSpec` 2) saves 80 MB.
- `leave_pointer_alone()` must be called, or the control moves the user's own mouse pointer.
- Its window is as large as the session's screen, invisible (alpha 0), click-through, never active, not in the taskbar, and must never be minimized, or Windows stops drawing the session. `sidedesk_win::host_window` is that window; the Linux engine uses it too (`linux/live.rs`).
- **`SideDesk.View`** (a name for `RegisterWindowMessage`): the app sends it to the window in `hwnd` when it starts or stops showing it live. wParam is the app's own window, lParam 1 for start and 0 for stop; there is no answer. The app shows it as a DWM thumbnail, and Windows only draws a window that overlaps the screen. So while there is a viewer, it lies at 0,0 behind all other windows, and otherwise off the screen. A viewer whose window is gone doesn't count. Windows limits the size of windows to that of the screen, unless `SWP_NOSENDCHANGING` is used.
- After the engine's window changed its size or the scaling, the control draws at a wrong size until it is resized once more; check that its child window `UIMainClass` has the right size.
- Tray icon (icon of the program): tooltip "Agent desktop is on"; menu "Open SideDesk" (only when `..\SideDesk.exe` exists) and "Turn off agent desktop".
- Closing the window from outside doesn't end it. Only the tray menu, the app and a sign-out do.

### Signing in

- Windows asks for the account's password in its own box (`CredUIPromptForWindowsCredentials`), in front and in the middle of the main screen, with the user's name filled in. `sign_in.rs` holds the rules (remembering the password with Windows Hello). A cancelled box ends the host with the state `error` and `problem: "cancelled"`.
- Never keep the password longer than needed; wipe every copy.
- Wrong password (reason 2055) or unknown user (2567): ask again as `sign_in.rs` says; Windows must not show a second box of its own (`no_second_prompt`). When it is given up, `problem` is `wrong-password` or `unknown-user`. Other codes: `not-started` (the connection could not even be started), `lost` (with Windows' numbers in `detail`, for a bug report).
- `extended` disconnect reasons: 2 the session was signed out by a program, 12 by the user, 5 somebody else took the connection.
- `LogonError` alone is not a failed sign-in; a disconnect is.

### Getting the agent to run in the new session

What is needed: the agent starts in the child session as early as possible, the user's own startup apps don't start a second time, the user's own settings stay as they were, and nothing of this outlives the start.

Facts about Windows that help:

- Per-user entries that run at logon: the value `UserInitMprLogonScript` in `HKCU\Environment` (early) and values in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (late, sometimes the only one that works). SideDesk's are the command `"<path>\SideDeskEngine.exe" agent`, in the second under the name `SideDeskAgent`; the app and older versions know them by that.
- The user can have a logon script of their own. SideDesk keeps it in `%LOCALAPPDATA%\SideDesk\logon-script.txt` meanwhile and puts it back (as an expandable text when it contains `%`), also after a crash. Entries that aren't SideDesk's are never removed.
- What has run at logon is noted per session number in volatile keys under `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\<number>`: `UserInitHasBeenRun` (the logon script), `RunStuffHasBeenRun` and `StartupHasBeenRun` (the user's startup apps). Numbers are used again, so an old note can be there.

- **Proof:** the agent answers `ping` with the `session` of the child session, and with `host` equal to this host's process id. An agent that says another `host`, or none, counts only when it goes on answering with the same `pid` for some seconds, so that a dying one of an earlier host is not taken for it. An agent of another session never counts. Answers count only while connected.
- Either sign is enough for `logged-in`: the control's `LoginComplete`, or the agent's proof.

### While it is on

- One thread asks `display` and changes the session's size accordingly, together with the window's.
- When Windows disconnects the session although nobody signed out (sleep), connect again without asking for the password: quickly at first, then less often, for as long as the session exists. The state stays `logged-in`. When the session is gone: `stopped`.
- When idle, memory goes back to Windows (`idle_memory.rs`).

## On and off, for the command line and the app

- **On** returns at once when the desktop is ready: host alive, state `connected` or `logged-in`, pipe reachable. Child sessions must be allowed (`wts.rs`), else an error that says to run `SideDeskCli enable` as administrator.
- The host outlives the caller and anything that is ended together with the caller, and holds none of its handles. After a crash of the host, turning on again keeps the open programs.
- Nobody should wait for something that can't come any more. Set limits for: a host that shows no sign of life, a session that is signed in but whose agent stays silent (repair it by a fresh one, once), and the whole, without the time the user takes to sign in. A cold start on a slow PC takes up to a minute. A pipe that belongs to somebody else, or that this program has no right to, is no silent agent: that fails at once and closes nothing. Every way in which it can fail ends early with an error that says why: `detail` of the state file, turned off meanwhile, or ended while starting.
- **Off** returns only when neither pipe nor host is left, or fails with a clear error. `logoff` is the friendly way. A program that refuses to close, or an agent that no longer answers, may not keep the desktop on: when it takes noticeably longer than Windows' own patience with programs at sign-out, sign the session out from outside. An agent whose pipe refuses us can't be asked, so there the session is signed out at once. A host that is still waiting for a password is ended. No start entry is left behind.

## Files of the app that the engine reads

All in `%LOCALAPPDATA%\SideDesk`: `quality.txt` (`sharpness.rs`: 100% or 150%), `signin.txt` and `signin.dat` (`sign_in.rs`), `agents.json` (`agent_tools.rs`).
