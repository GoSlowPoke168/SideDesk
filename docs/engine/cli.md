# SideDeskCli.exe

What the user and the installer type, and the MCP server that AI tools start. UTF-8 in and out. Errors go to the error output as one sentence, exit code 1; unknown arguments print the usage, exit code 2.

| Arguments | What it does |
| --- | --- |
| `mcp` | The MCP server on standard input and output |
| `connect [tool\|all]`, `disconnect [tool\|all]` | Sets SideDesk up in AI tools (`connector.rs`, `agent_tools.rs` do the work). Without a name: a list of the tools with `connected`, `not connected` or that the settings can't be read, how to change one, and the setting that any other MCP tool can use. `all` means the tools on this PC (for disconnect also the ones that are gone but still have a setting). One that fails doesn't stop the others; exit code 1 then |
| `up`, `down` | Windows on (says so when it is ready) and off, see `host.md` |
| `up linux <distro>`, `down linux [distro]`, `down all` | See `linux.md` |
| `status` | One line of JSON: `childSessionsEnabled`, `hostAlive`, `host` (its state file or null), `agentReachable`, `linux` (list of `ready` and `host`) |
| `shot <file.png>` | Turns Windows on if needed and saves a picture |
| `call <op> [json]` | One request over the pipe, prints the answer |
| `... --linux[=distro]` | For `shot` and `call`: that Linux, or the only one that is on. It is never turned on by this |
| `enable`, `disable` | Allows child sessions in Windows; needs administrator rights |
| `end-helpers` | Ends every other `SideDeskCli.exe` that was started from the same folder (also one whose file was renamed meanwhile), so that an update can replace it |
| `tidy` | Not in the usage text. When no host is alive, takes back the start entries that a crash left behind, the user's own logon script included; otherwise does nothing. The app runs it once when it starts |

The installer depends on `status`, `down all`, `disconnect all`, `disable`, `end-helpers`, and on the texts `"hostAlive":true` and `"ready":true` in `status`.

## The MCP server

JSON-RPC, one message per line. `initialize` (answer with the client's `protocolVersion`, or `2025-06-18`; `serverInfo.name` is `sidedesk`; `capabilities.tools`; `instructions`), `ping`, `tools/list`, `tools/call`; other requests: error -32601; unknown tool: -32602. Notifications get no answer. `notifications/cancelled` ends a wait at once and its request gets no answer. Lines that aren't JSON are skipped. When the input ends, everything is given back.

- The server holds one desk for each chat that calls, under a random key `agent-<8 hex digits>`, `owner: true` on every call but `release`. Each has a connection of its own, open for the life of the server, because the desk closes with it. If the engine was restarted, connect again once.
- Codex, Antigravity and OpenCode name the chat with each call, and OpenCode runs one server for several. Calls from before a name belong to the first chat that is named; a later call without one goes to the chat that called last. With any other tool there is a single desk.
- `agent` is the client's name from `initialize`, but `chatgpt` when that is Codex inside the ChatGPT app (a `ChatGPT.exe` among the processes above); `agentPid`/`agentStarted` come from `agent_process.rs`; `agentChat`/`agentFolder` from `chat.rs`.
- Requests are handled one after another, but reading goes on meanwhile, for the cancelling and for `ping`, which is answered at once.
- Every `screenshot` for a tool has `most_bytes` 700000, because Claude Desktop takes no answer over 1 MB; a `jpeg` in the answer goes on as `image/jpeg`. `shot` sends none and gets a PNG.

### Tools

Names, descriptions and `instructions` are in `tools.rs`, written for a language model: when to use a tool, what it answers, what to do next. The texts about several desktops are described in `chats-and-linux-texts.md`.

| Tool | Fields (bold: required) | Answers |
| --- | --- | --- |
| `screenshot` | | picture and a line with its size and the pointer's place |
| `click` | **x**, **y**, button, count, modifiers, input | text |
| `mouse_move` | **x**, **y**, input | text |
| `drag` | **path**, button, modifiers | text |
| `scroll` | **x**, **y**, direction, amount, input | text |
| `key` | **keys**, input | text |
| `type` | **text**, input | text |
| `launch` | **command**, args, cwd, desktop (windows, linux: like `switch_desktop` first) | picture and text once the desk rests; an error with `note` when the program ended without a window; if `shown` is false, say that no window has come yet, and on Windows that some Store apps (Notepad) take half a minute or don't come while the user has them open |
| `steps` | **steps**: 1 to 20 of `{"do": ...}` with the fields of that tool; `do` is click, mouse_move, drag, scroll, key, type, launch, clipboard_write or wait (`ms`, up to 10000) | one picture at the end |
| `list_windows` | | the list as JSON text |
| `clipboard_read` | | the text |
| `clipboard_write` | **text** | text |
| `ask_user` | **message** | the engine's note |
| `switch_desktop` | **to** (windows, linux), distro | text |
| `desktop_stop` | | text |

What the model must learn from descriptions, instructions and answers:

- The desk is its own 1440x900 screen on a desktop in the background. The user doesn't see it on their screen, other agents don't share it, but the disk is the same: **a file that is changed or deleted there is changed or deleted for the user**.
- Use these tools for anything with a window, unless the user wants it on their own screen or a command line does the job.
- Start with `launch`, which already answers with a picture. Coordinates are pixels of the last picture. `steps` is much faster than single calls whenever the next two or more actions are known.
- Programs built on Chromium don't know the user's logins there, since each desk has a data folder of its own for them. Edge is the exception: it signs itself in with the Windows account. `ask_user` is for what only the user can or may do, such as signing in, proving to be human or paying. If there is no answer yet, call it again; afterwards, look at the screen.
- `input: "real"` is for a program that ignored an action. On `changed: false` the answer tells the model that the action may have had no effect, and how to find out or force it.
- Shortcuts that Windows itself handles for everybody are refused; which ones is in `desktops.md`.
- An action that was held back is no error: pass on the engine's `notice`.
- Only the user can turn a desktop on: ask them to open SideDesk from the Start menu.

`steps`: check all of them first, so that a mistake in a later one leaves nothing half done. After each, wait until the desk rests (up to 600 ms), except after a `type` that another step follows. Stop after a `launch` with `shown` false, and at the first that fails (say which, that the later ones weren't done, and add a picture) or is held (say so; **no picture**, because looking would count as the agent having seen what the user did). After 40 s stop with what is done so far; `wait_ms` in each request is what is left of them, so that no step waits longer for the user. A step without an answer after 50 s is told as begun, without a picture, and a last picture is waited for until 54 s: Codex gives up after 60. A cancelled call stops before the next step. Collect hints of steps that changed nothing visibly. If no picture can be had at the end, what was done is still reported as done.

`ask_user` waits up to 50 s, in short calls to the engine so that cancelling works.

A desktop that the user closed (`closed: true`): the call that finds out opens nothing and is no error; it says so and names the programs. The next call starts them again as for a chat that is opened again, then does its own work. `desktop_stop` forgets them.

### Several desktops

`switch_desktop` moves all other tools to a Linux desktop or back; what is open on the other one stays open. Exact texts and cases, and everything about chats that are opened again, are in the sections "MCP tools" and "Chats" of `chats-and-linux-texts.md`; `open_apps.rs`, `chat.rs` and `runs_commands.rs` do the bookkeeping.

## The skill

`skills/sidedesk/SKILL.md` teaches the same to an AI tool that reads skills, and `skills/AGENTS-snippet.md` is a note of two lines for an `AGENTS.md`.
