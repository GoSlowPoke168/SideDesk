# Linux engine, desktop switching and chats: the exact texts

The commit ids in brackets only say when something came; ignore them.

### Linux engine

It answers the same messages on its own pipe, `sidedesk-linux-<distro>` with the name in lower case (`e018166`; one `sidedesk-linux` for all before). All of this is since `3bf2e95` unless noted.

| Operation | Difference from the Windows engine |
| --- | --- |
| `ping` | Answers `session`, `width`, `height`, `layers` and `distro`, without `pid` and `host`. |
| `launch` | `command` is a shell line, a program, a file, a folder or a web address; answers `pid`, `note`, and `shown` false when no window has come after 5 s. |
| `windows`, `workplace.windows` | Both give `title`, `process`, `rect`, `minimized`, `hwnd` (the X window id) and `program` (path or null), with the window in front first. |
| `click`, `drag`, `scroll`, `key`, `type`, `mouse_move` | Always real input with `route: "real"`; `input` and `double` are ignored, `changed` is never sent, and no key chord is refused for acting on the whole screen. |
| `screenshot`, `clipboard_read`, `clipboard_write` | No `route` in the answer. |
| `config` | Knows `heldWaitMs` and `controlIdleMs`, not `shrinkAfterMs`. |
| `logoff` | Answers, closes all desktops, writes the state `stopped` and exits. |
| `workplace.layers` | `tile` is the place in the engine's window: 3 columns, 8 pixels apart, 6 desktops at most; `hasKeyboard` is always false. |
| `workplace.close` | Presses Alt+F4 in each window and waits up to 2 seconds before it ends the desktop. |
| `display`, `front`, `clipboard_formats` | Not there: `unknown op <name>`. |

`ask_user`, `workplace.activity`, `workplace.frame`, `workplace.control`, `workplace.input`, `held` work as in the Windows engine; `notice` comes together with `held`, and with an action that was done when there is news from the user.

## Command line for Linux

| Arguments | What it does | Since |
| --- | --- | --- |
| `up linux <distro>` | Turns that Linux on and prints `<distro> ready`. | `f9b7a07`, text `e018166` |
| `down all` | Turns off Windows and every Linux that is on; exits with 1 when one stays on. | `4e5a975` |
| `end-helpers` | Ends every other `SideDeskCli.exe` that was started from the same folder. | `4e5a975` |
| `down linux` | Turns off the one that is on; does nothing when none is, and fails when there are several. | `f9b7a07`, several `e018166` |
| `down linux <distro>` | Turns that one off. | `e018166` |
| `call <op> [json] --linux`, `shot <file.png> --linux` | Uses the Linux that is on; fails when none or several are. | `f9b7a07`, several `e018166` |
| `call ... --linux=<distro>`, `shot ... --linux=<distro>` | Uses that one. | `e018166` |
| `status` | `linux` is a list with `{ "ready": bool, "host": <its state file> }` for each Linux that has a state file. | `f9b7a07`, list `e018166` |

The installer runs `status`, `down all`, `disconnect all`, `disable` and `end-helpers` of the version that is installed, so an engine in place of this one needs all five. It looks for `"hostAlive":true` and `"ready":true` in the text of `status`.

Errors of `up linux` and `down linux`; the app shows them as they are when a Linux can't be turned on, except the one with the seconds:

| Text | Since |
| --- | --- |
| `Linux can't be turned on from inside the Windows desktops. Turn it on in SideDesk on your own desktop.` | `f9b7a07`, wording `e018166` |
| `"<distro>" isn't the name of a Linux on this PC.` | `f9b7a07` |
| `detail` of the state file, or `Linux did not start.` | `f9b7a07` |
| `Linux was turned off.` | `f9b7a07` |
| `Linux closed while it was starting.` | `f9b7a07` |
| `Linux was not ready after 30 seconds.` | `f9b7a07` |
| `Linux did not turn off.` | `f9b7a07` |

`Linux is already on with <distro>. Turn it off first.` is gone (`e018166`).

Without a name, the errors of `--linux` and `down linux` are `Linux is off, and only the user can turn it on. Ask them to turn it on in SideDesk, then try again.` and `More than one Linux is on. Say which: <names>.` (`e018166`).

## MCP tools

| Tool | Change | Since |
| --- | --- | --- |
| `steps` | `steps`: up to 20 of `click`, `mouse_move`, `drag`, `scroll`, `key`, `type`, `launch`, `clipboard_write` and `wait` (`ms`), named in `do`; answers one picture. Stops at the first that fails or is held. | 1.0.0 |
| `launch` | Answers with a picture. | 1.0.0 |
| `switch_desktop` | `to` is `windows` or `linux`; all other tools then work on that desktop, and what is open on the other one stays open. | `f9b7a07` |
| `switch_desktop` | `distro` (optional): `Which Linux, by its name in WSL. Only needed when more than one is on.` Upper and lower case are the same. | `e018166` |
| Every tool | The next result after a chat was opened again has one more text item at the end, see [Chats](#chats). | `888ca18` |

The description of `switch_desktop` (`f9b7a07`): `Only for Linux programs (WSL): switch to linux before you open or test one, and all other tools then work on a Linux desktop until you switch back. What you have open on the other desktop stays open.`

The `instructions` in the answer to `initialize` end with `It is a Windows desktop; for a Linux program, set desktop to linux in launch.` (`f9b7a07`).

What `switch_desktop` answers (`e018166`):

| Case | Text |
| --- | --- |
| Windows | `Your tools now work on the Windows desktop.` |
| Linux | `Your tools now work on a Linux desktop in <distro>. launch takes a Linux command, path or URL.` |
| No Linux is on | `Linux is off, and only the user can turn it on. Ask them to turn it on in SideDesk, then try again.` |
| Several are on, no `distro` | `More than one Linux is on: <names>. Call switch_desktop again with distro set to one of them.` |
| That one is off | `<distro> isn't on, and only the user can turn it on in SideDesk. On now: <names>.` |

- The errors, and the one for Windows being off, end with ` Your tools still work on the Windows desktop.` or ` Your tools still work on <distro>.` when the current desktop is on.
- Any tool on a Linux that is off answers with the text above and the distro's name in place of `Linux` (`e018166`).
- Any tool on Windows while that is off and a Linux is on adds ` Linux is on: for a Linux program, set desktop to linux in launch.` to its usual text (`e018166`).

The MCP server sends `agentChat` and `agentFolder` with each call (`e018166`). The id must match `^[A-Za-z0-9][\w-]{0,99}$`, otherwise it is null.

| Tool | Chat | Folder |
| --- | --- | --- |
| Claude Code | `sessionId` in `sessions\<agentPid>.json` in `CLAUDE_CONFIG_DIR`, or in `%USERPROFILE%\.claude`; otherwise `CLAUDE_CODE_SESSION_ID` | `cwd` in that file; otherwise `CLAUDE_PROJECT_DIR`, then the server's own folder |
| Codex | `_meta["sessionId"]` of the call | the server's own folder |
| Antigravity | `_meta["antigravity.google/conversation_id"]` | the server's own folder |
| OpenCode | `_meta["ai.opencode/sessionID"]` | the server's own folder |
| Others | null | the server's own folder |

Claude's file is read as far as it goes, since its end can be missing (`888ca18`); when it can't be read, the chat found before still counts (`f32aa87`).

## Files

All are in `%LOCALAPPDATA%\SideDesk`; `<distro>` is in lower case.

| Name | Format | Written by | Read by | Since |
| --- | --- | --- | --- | --- |
| `linux-<distro>.json` | JSON, see below | Linux engine; who starts the engine deletes it first | app, command line | `e018166` (`linux.json` before) |
| `linux-<distro>.jpg` | JPEG, 960x600, that Linux's wallpaper; missing when none was found | Linux engine, at each start | app, which also watches for it to appear | `e018166` |
| `chats\<tool>-<chat>.json` | JSON, see below | MCP server | MCP server; the app deletes it | `888ca18` |
| `profiles\<browser>-own`, `-own-2` and so on | Browser profile, one for each desktop of the user's own | Windows engine | browser | `e018166` (only `-own` before) |

`linux.txt` and `recent.json` belong to the app; the engine doesn't use them.

### linux-&lt;distro&gt;.json

- It has the fields of `host.json` (`pid`, `parentSession`, `state`, `detail`, `width`, `height`, `hwnd`), and `distro` and `full`.
- `state` is `starting`, `logged-in`, `error` or `stopped`; `detail` is the error text.
- `full` (bool) says whether a desktop there can have a taskbar and menu; it is looked up when the engine starts (`e018166`), and once more when a desktop is opened with `full` while it is false (`82abdf1`).
- The command line takes the engine as running only while `pid` is a `SideDeskEngine` process that started before the file was last written.

### Chats

```json
{"Desk":"windows","Apps":[{"Desk":"windows","Command":"notepad","Args":"a.txt","Cwd":null,"Runs":false}]}
```

- `<tool>` is the tool's id, such as `claude`, and `<chat>` the chat's id; a chat without an id has no file.
- `Desk` is `windows` or the name of a Linux in WSL: at the top where the tools worked last, in `Apps` where the program is.
- `Runs` is false only for what is known to be harmless: known apps, terminals without arguments, documents, folders, web pages, and on Windows a program with its own windows, without arguments and not named like an installer. The rules are in `runs_commands.rs` and use `console` from `launch` (`f32aa87`).
- The file is made with the first program or the first switch to Linux, and is emptied when the last program is closed while the tools are on Windows.
- When Claude Code's chat changes while the server runs, such as with `/clear`, what is still open goes into the new chat's file too. Chats that are named with each call have their own desks instead, and going from one to another closes nothing and says nothing.
- It is written when a program was started without a `note` or `held`, when a program's windows are found closed after a tool call, and after `switch_desktop` and `desktop_stop`.
- A program without a window is dropped at the earliest 15 seconds after its start.
- **Lock:** the MCP server keeps the file open with sharing for reading and deleting only, so a second copy of the same chat opens nothing again and doesn't write. A server that finds the file taken tries again at each call for 30 seconds, for when the chat's old server is still ending (`f32aa87`).
- **Clean-up:** opening a chat that has a file deletes every chat file that wasn't written for 30 days, also its own.
- The app deletes the file when the user removes the chat from the list of closed ones, or clears that list.

When a chat is opened again:

- Claude Code's chat is looked for every half second for 30 seconds after `initialize`, and its programs are opened only once `tools/list` was answered (`f32aa87`); for the other tools it happens at their first call.
- The tools work on the desktop in `Desk` again if that is on.
- Every program with `Runs` false that passes the rules once more is started again with `launch`; the others are only named (second check `9aa2566`).
- A program that is still open, because the user went to another chat of Claude Code and back, isn't opened again (`f32aa87`).
- Programs on a desktop that is off stay in the file and are opened at the first call after it is on.

The extra text item (`888ca18`, last sentence `af038c5`), with only the parts that apply:

```text
This chat was closed and has been opened again, and its desktop with it. Opened again: <programs>. Not started again, because they run commands: <programs>. Could not be opened again: <programs>. Your tools work on the Windows desktop. The screen looks different than before.
```

- On Linux it says `a Linux desktop in <distro>` instead of `the Windows desktop`.
- Programs are separated by `; ` and cut at 100 characters.
- If the call was cancelled, the text comes with the next one; several texts are separated by a line break (`f32aa87`).
- If the last desktop is off and there is no program to name: `This chat was closed and has been opened again. Your tools worked on <desktop> before, which is off now.`

## Texts the app reads

The parts of error texts that the app looks for are the same as in `3bf2e95`: `error 740`, `another window` and `are in use` from `workplace.open`. What is wrong with the Windows desktop is in `problem` of `host.json` (`host.md`).

| What | How the app uses it | Since |
| --- | --- | --- |
| Key `user-own-<n>` | The number after `own-` goes into the name of the desktop. | `e018166` |
| `full` in `linux-<distro>.json` | When false, the app offers to add the programs first. | `e018166`, the offer `b9fe1bc` |
| `agentChat`, `agentFolder` | To list a closed chat and open it again. | `e018166` |
| Errors of `workplace.open` on Linux | Shown as they are, except the three above. | `3bf2e95` |
| `detail` in `linux-<distro>.json` | Shown as it is. | `3bf2e95` |

Texts of the Linux engine that the user can see this way (`3bf2e95`); "open" is the error of `workplace.open`, "both" is that and `detail`:

| Where | Text |
| --- | --- |
| both | `WSL didn't answer. Try again in a moment.` |
| both | `<distro> needs these packages for a desktop: <packages>.` |
| both | `There is no Linux called <distro> in WSL.` |
| both | `WSL couldn't start.` or `WSL couldn't start: <what WSL said>` |
| `detail` | `SideDesk's own connection could not be opened. Try again in a moment.` |
| open | `The Linux display server didn't start: <reason>` |
| open | `The desktop's display server gave no answer. Try again in a moment.` |
| open | `This Linux is being turned off.` |
| open | `This desktop was closed.` or `This desktop doesn't answer. Try again in a moment.` |
| open | `there is no folder <folder>` |
| open | `no web browser is installed in this Linux` |
| open | `that is a Windows program, which would open on the user's own screen` |
| open | `<program> did not start: <reason>` |

`note` from `launch` is the same sentence as on Windows, followed by what the program printed, if anything. `<program>` is the first word of the line without its folder, `The web browser` for an address, or `The command` when the shell would make something else of that word.

`type` and the user's typing fail with `Typing broke off before the end of the text: <reason>. Take a screenshot to see how far it came.` when xdotool failed or hung; it types every text with a character outside ASCII. After 25 s the reason is `it took too long`. A text that would take over 20 s is refused before its first character: `Nothing was typed: this text would take about <n> s, too long for one call.`, and then the way over the clipboard.

### Linux

- A Linux can't be turned on from inside the agent's Windows session, because WSL would end it when that session logs off (`f9b7a07`).
- A desktop is 1440x900 and has its own pointer, keyboard and clipboard, so nothing waits for a turn (`3bf2e95`).
- Without `full` it has a window manager only; with it, XFCE's taskbar and menu, unless programs for them are missing, which gives no error (`e018166`).
- The taskbar isn't in the list of windows (`e018166`).
- The wallpaper is drawn after the desktop is open, so the first pictures can be without it (`e018166`).
- A desktop that ends on its own, for example because WSL was shut down, disappears from the layers (`3bf2e95`).
- `hwnd` is one window for all desktops of that Linux, which grows with them and takes the message `SideDesk.View` like the Windows host's (`3bf2e95`).
