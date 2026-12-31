# The pipe between the engine and everyone else

`\\.\pipe\sidedesk-agent` (Windows) and `\\.\pipe\sidedesk-linux-<distro in lower case>`. Only the same Windows user may open it, from either session, also from a program run as administrator; not remote. A client makes sure that the pipe belongs to its user. Any number of connections, each served on its own, so a long wait on one never blocks another. One JSON object per line (`\n`), UTF-8, request then answer. Every answer has `ok`; a failure has `ok: false` and `error`, a sentence for the reader. A picture is about 3 MB of base64: write big buffers. Accept `\uXXXX` too.

Unknown fields are ignored. A line that isn't an object, or without a known `op`, is answered with an error, and the connection stays usable. Numbers out of range: an error that names the field and the range (`x must be from 0 to 1439`).

`route` in an answer is `real` (real input), `in-place` (messages) or `ignored` (nothing was done). Leave it out where nothing acts on the desk; the table says where the app and tests expect it.

## For agents

Fields every call can have: `layer` (key of the desk), `owner` (bool), `agent` (name of the client program), `agentPid`, `agentStarted` (.NET ticks, UTC), `agentChat` (text or null) with `agentFolder`. The last two count only together: a call with `agentFolder` replaces both, one without changes neither. Without `layer`, the key is `main`.

| op | fields | answer |
| --- | --- | --- |
| `ping` | | `session`, `pid`, `host` (pid in `host.json` when this agent started), `width`, `height` of the screen, `layers` (keys) |
| `launch` | `command`, `args`, `cwd` | `pid`, `note` (text or null: ended without a window), `shown` (bool), `console` (true for .bat/.cmd and console programs, null when unknown), `route` |
| `screenshot` | `most_bytes` | `png` (base64), or `jpeg` when the PNG file is larger than `most_bytes`: the best quality that fits, or else the smallest; `width`, `height`, `cursor` [x, y]: where the desk's pointer is, or where it left it; 0,0 before it was ever used, `route` |
| `windows` | | `windows`: list, front one first, of `title`, `process` (name without .exe), `rect` [left, top, right, bottom], `minimized`, `hwnd`. Only titled, visible windows of this desk, not the input-method host or language bar |
| `click` | `x`, `y`, `button` (left, right, middle), `count` 1 to 3, `modifiers` (`ctrl+shift`), `input` (`real`), `double` (true: this is the second click of a double click) | `route`, `changed` |
| `mouse_move` | `x`, `y`, `input` | `route` |
| `drag` | `path` (two or more [x, y]), `button`, `modifiers` | `route` |
| `scroll` | `x`, `y`, `direction` (up, down, left, right; default down), `amount` (notches, default 3), `modifiers`, `input` | `route`, `changed` |
| `key` | `keys`, `input` | `route`, `changed` |
| `type` | `text`, `input` | `route`, `changed` |
| `clipboard_read`, `clipboard_write` | `text` | `text` |
| `clipboard_formats` | | `formats`, a list as text; for finding faults, counts as reading |
| `settle` | `most_ms` 0 to 5000, default 1500 | |
| `ask_user` | `message` (cut at 400 characters), `wait_seconds` 1 to 50, default 50 | `note` (text for the agent), `waiting` (true: no answer yet) |
| `release` | | closes the desk |

- An action waits up to `heldWaitMs` while the user has the desk, or only `wait_ms` when the call has that number; it never waits longer because of it.
- An action that was held back because of the user is answered `ok: true, held: true, notice: <text>`. An action can also have a `notice` besides having been done (menu closed by another's turn, or a note of the user that the agent hasn't heard yet).
- When the user closed an agent's desk, that agent (`owner: true`) hears it once: the call under way, or else its next one with this `layer`, is answered `ok: false, closed: true` and does nothing. The one after that gets a new desk as usual.
- When an agent's desk ended by itself (Linux was shut down, its display server is gone), that agent hears it once too: its next call does nothing and is answered `ok: false` with an `error` that says so. `launch`, `screenshot` and `windows` go on in a new desk and say it in `notice`, or at the end of their `error`. `settle` and `workplace.*` fail as well, but the next call still tells it. Nothing is left to tell once the agent's connection has ended.
- `ask_user` that is told the answer to an *earlier* question has `waiting: false` too; the `note` says which question it belongs to.
- `ping`, `settle`, `display`, `front`, `config`, `logoff` are never held and not in the history.

## For the app, the host and tests

| op | fields | answer |
| --- | --- | --- |
| `display` | | Asked by the host over and over: answers at once with `width`, `height`, `scale` (100 or 150) when the screen should get another size, otherwise after about 30 s without them |
| `front` | | `front`: key of the desk that has the real keyboard, or null |
| `config` | `heldWaitMs`, `controlIdleMs`, `shrinkAfterMs` | the first two as they are now; shortens waits for tests |
| `logoff` | | ends the session (only ever the agents' own). Windows can ignore the request in a session's first minute, so ask up to 5 times, 3 s apart |
| `workplace.layers` | | `layers`, see below |
| `workplace.frame` | `layer`, `width` (default and at most the desk's), `quality` (of the JPEG, 1 to 100, with a default that suits a small preview); a senseless number is an error | `jpeg` (base64) |
| `workplace.activity` | `layer`, `count` (default: all) | `activity`, oldest first, see below |
| `workplace.windows` | `layer` | as `windows`, and `program` (path, when it can be read). Answers at once, also while a launch is going on |
| `workplace.open` | `viewer`, `layer`, `command`, `args`, `cwd`, `new`, `full` | `layer`, `note`. Starts something for the user, who then has control. Without `layer`: a desk of the user's own; the first one, or one more with `new: true`. Without `command` the desk just opens empty. If nothing came of it (start failed, or ended without a window on a desk made for it), everything is as before: `layer` is null when the desk made for it was taken back, and `note` says why. `full` means nothing on Windows |
| `workplace.close` | `layer` | closes that desk for the user, whoever works there |
| `workplace.control` | `layer`, `viewer`, `action`: `take` → `taken`, `holder`; `release` (with `note`) or `away` → `released`; `dismiss` (the request of `ask_user`) | |
| `workplace.input` | `layer`, `viewer`, `kind` and its fields | `route`, `shape` for moves |

`workplace.*` calls never make a desk (but `open`), never take a turn (but `input`), and need an existing `layer`, else an error. Control belongs to the `viewer`, not to the connection: it survives a new one.

Kinds of `workplace.input`, only for the viewer in control: `click` (`x`, `y`, `button`, `count`, `modifiers`, `double`), `down` (`x`, `y`, `button`, `modifiers`), `move` (`x`, `y`), `up` (`x`, `y`), `wheel` (`x`, `y`, `direction`, `amount`, `modifiers`, exactly as in the agents' `scroll`), `key` (`keys`), `text` (`text`; the app sends at most 500 characters at a time, so that control can change hands in between), `window` (`hwnd`: bring to the front). Modifiers other than ctrl, shift, alt are ignored. A move is dropped while others need the pointer (`route: ignored`), except over Chromium, which is told by message (`in-place`).

**Coordinates.** Agents: 1440x900 always. App (`workplace.*`, `tile`, `cursor` in `layers`): pixels of the session's screen, counted from the corner of the desk, so 2160x1350 in sharp mode. `rect` in window lists is always in the agents' pixels.

`shape` is one of `Arrow Text Wait Cross Up SizeNWSE SizeNESW SizeWE SizeNS Move No Hand Busy Help`.

### A desk in `workplace.layers`

`key`; `slot` (number of the place); `tile` [x, y, width, height] on the session's screen; `cursor` [x, y] or null; `shape` (only while the user has control, else null); `copies` (goes up whenever a program there puts something into the desk's clipboard, in whatever way; not for `clipboard_write`, pasted text or the change between desks; starts at 0 with each new desk); `label` (the client's name, or empty); `own` (bool); `window` (title of the front window or null); `agentPid`, `agentStarted`, `agentChat`, `agentFolder` (or null); `ops` (number of actions); `state`: `user`, `needs` (asked for the user), `working` (an action is going on or the last was under 15 s ago) or `idle`; `doing` (what goes on now, or null); `last` and `lastAgoMs` (the agent's last action that was not held, or null); `hasKeyboard`; `controller` (`agent` or `user`); `controlBy` (viewer or null); `help` (the open request or null) and `helpAgoMs`; `endedReason` (`user`, `idle` or `away`) and `endedAgoMs`, about the last time control went back.

The app asks this several times a second: it must be cheap, and must not wait for a desk that is busy.

### What was done

`doing`, `last` and the rows of the history describe an action as an object, so that the app can put it in words of its own, in any language. `do` names it, and only the fields that say more are there:

| `do` | more |
| --- | --- |
| `click` | `button` when it isn't the left one, `times` when more than one |
| `hold`, `let-go` | the user pressed or let go of a button; `button` as above |
| `point`, `drag`, `look`, `windows`, `front`, `read-clipboard`, `close` | |
| `scroll` | `to`: up, down, left, right |
| `keys` | `keys` as they were asked for |
| `type`, `write-clipboard` | `length` in characters, never the text |
| `start` | `program`: the name without its folder and without `.exe` |
| `browse` | `site`: only the host name of the address |
| `ask` | |

### A row of the history

`id` (rising), `at` (Unix ms), `by` (`agent` or `user`), and either an action or an event:

- action: `did` (an object as above), `ms`, `ok`, `route` (or `held`)
- event: `event`: `taken`, `returned`, `returned-idle`, `returned-away` (all `by: user`) or `asked` (`by: agent`, with `message`)

### Words that the app looks for in errors

`error 740` when a program needs administrator rights (Windows' error number 740 in the text), `another window` when another viewer has control, `are in use` when there is no place left.
