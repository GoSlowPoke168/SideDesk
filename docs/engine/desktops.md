# What the Windows desktops do

## The picture

Windows can open a second session for the same user inside the first, a *child session*. SideDesk shows it in an invisible window. All agents share that one session. Its screen is one large area that is divided into places of 1440x900 with 120 free pixels around each. **Every agent gets one place and must feel as if it were alone on a 1440x900 screen**: it can't see, address or move anything outside its place, and (0,0) is that place's top left corner.

`desk` below means one such place with everything that belongs to it. (On the pipe the field is called `layer`, for the app's sake.)

- Up to 12 desks, 3 per row. A new desk takes the lowest free place. When all are taken: an error that says so and contains `are in use`.
- The session's screen is only as large as the places in use need, because every pixel costs memory. It grows at once when a desk needs room (wait up to 10 s, then fail) and shrinks after 60 s of not needing it, unless a window that would not close is still in the part that would go. The agent process decides; the host changes the size (see `display` in `pipe.md`). Windows sometimes ignores a size change early in a session, so an unmet wish is repeated after 2 s.
- The session runs at 100% or 150% scaling ("sharp"). At 150% one of the agent's pixels is 1.5 x 1.5 pixels of the screen. Agents always count in 1440x900: convert going in (to the middle of the pixel) and coming out. Pictures for agents are always 1440x900.
- Size of the screen for n places: `columns*(1440+120)+120` by `rows*(900+120)+120+48` (the 48 is the shell's taskbar at the bottom, which nobody sees), times the scaling.
- A desk of the user's own has the key `user-own`, then `user-own-2` and so on; the lowest free number is used. No agent works there.

## The life of a desk

- A desk is made when it is first used. Whoever says `owner: true` on a pipe connection owns it: when that connection ends, for whatever reason, the desk is closed. If the same key was claimed again over a newer connection, the older one's end changes nothing.
- Closing ends every program that was started there, with everything those programs started, and asks windows to close that belong to programs outside (a folder window of the shell, a Store app). The shell itself and Windows' own helper surfaces must survive. Closing one desk must not make other agents wait for seconds.
- When the *user* closes a desk, theirs or an agent's, it first asks its windows to close normally and gives them up to 3 s, so that apps keep their settings.

## Windows belong to a desk

Whose window is it?

- What a desk started, directly or through its programs, is its own, wherever it opens. So are dialogs of its windows.
- A window from a program outside (the shell, a Store app, a copy that was already running) belongs to the desk that brought it about: by a launch that is still waiting for its window, or by a click or key a short while ago (a Store app can take several seconds to appear). When two desks could have done it, what is known about the program, the window's title or its place should decide, not only who was last. Which signs count, in what order and for how long is yours to design; a wrong guess is worse for agents than a late one.

What an agent may rely on:

- All of its windows are inside its desk, at a size that fits. A size that fits is left as it is. A position in a program's arguments or settings counts from the desk's corner, not from that of the screen.
- *Maximized* means filling the desk. Pressing Maximize again gives the window the smaller size it had before (three quarters of the desk, in the middle, if there was none). Doing this ten times leaves the size as it was.
- Nothing stays *minimized*: the agent has no way to bring it back.
- Dragging and resizing with the mouse feel as usual, and what was dragged over the edge of the desk is inside again after letting go. A window that fills the desk becomes smaller when its title bar is dragged and follows the pointer, as maximized windows do in Windows; when its *edge* is dragged, it is resized.
- What floats beside a window (menus, lists, tooltips), what belongs to the shell or to text input, and what never takes the focus keeps its place. But a menu or list may not stick out of the desk, since the rest of it couldn't be reached.

And:

- Correcting a window never activates it, and never waits for a program that hangs.
- Some programs undo every correction. Such a window is left alone for a while after a number of corrections in a row.
- Nothing known about a closed window may be applied to a later one: Windows gives handles out again.

### While Windows is still starting things

What Windows starts by itself after logon may not stay on the screen: windows of scheduled tasks and of start entries, and boxes that say that one of them crashed. They all have one thing in common: no desk brought them about. So, for the first minutes, close whatever appears outside of all desks and doesn't belong to the shell or to Windows' own surfaces, *in this session only*, whatever its name. Never touch what belongs to a desk, or could be the answer to something that was just done on one.

## Starting programs

`launch` takes a program (path, name on PATH, or a name registered under App Paths), a file of any kind, a folder, an address, with arguments and a working folder (ignored when it doesn't exist).

- The window must appear on the desk that asked, and never on the user's own screen or in another desk.
- **Folder:** open a new Explorer window for it even when one is open elsewhere.
- **Web address:** the user's default browser (registered for https), started here. When it can't be found, let the shell open it.
- **Document, other addresses:** opens with the program registered for it, and whatever starts then belongs to the desk.
- **Programs built on Chromium** (browsers, Electron apps) allow one copy per data folder. Recognise them by the files that Chromium brings along rather than by a list of names, so that every browser of that kind works; a program that isn't one must never get the switches. Give each desk its own with `--user-data-dir="%LOCALAPPDATA%\SideDesk\profiles\<program>-<place>"` and `--no-first-run`, unless the caller passes `--user-data-dir`. These folders exist on users' PCs and hold their logins, so their names stay. For the user's own desks `<place>` is `own`, `own-2` ...; for agents it is the number of the place, starting at 0.
- **Console programs and .bat/.cmd files** each get a window of their own, never a tab in a Windows Terminal that others share. (`conhost.exe <command line>` gives the classic console.)
- `launch` answers as soon as the window is there and usable. An agent shouldn't sit idle for a program that shows nothing: a few seconds is enough for most, longer when Windows chooses the program, which can be starting cold. A splash screen isn't the main window; wait a little for the real one. Choose the limits, and say in `design.md` why.
- When the program ended without a window, `note` says so in your own words, with the program's name. It has probably handed its work to a copy that was already running, whose window can still come: give it a moment first.
- The new window is on top on its desk and gets that desk's next keys, also when the program rearranges its windows while starting. Typing on other desks isn't disturbed.
- Two facts about Windows: a Store app can't join a job object that has other processes in it, and a program can start children before anyone has had time to put it into a job, unless it is created suspended.

## Mouse and keyboard

All desks of a session share a single pointer and keyboard. Two ways of acting:

1. **Real input** (`SendInput`): works in every program, but only one desk at a time can use it.
2. **Messages sent to the window** ("in place"): several desks can work at once, but not every program reacts.

What an agent notices must be the same either way. Rules:

- A desk acts without taking the keyboard from another one whenever the result is certain to be the same as with real input. Otherwise, and when in doubt, real input. A desk that has the keyboard anyway uses real input, except for text in Notepad. `input: "real"` always means real input.
- Where the result was measured to be the same (window class of the top-level window; "-" means real input):

  | Class | Left click, 1 to 3, with Ctrl or Shift | Text | Keys | Wheel | Hover |
  | --- | --- | --- | --- | --- | --- |
  | `#32770` (classic dialog) | on standard controls | in edit fields | yes | yes | - |
  | `CabinetWClass` (Explorer) | yes | in edit fields | yes | yes | - |
  | `Chrome_WidgetWin_1` (Chromium, Electron) | yes | yes | yes | yes | yes |
  | `ConsoleWindowClass` | yes | yes | yes | - | - |
  | `Notepad` (Windows 11) | - | in its text box | - | - | - |

  Standard controls are `Button`, `Edit`, `ListBox`, `Static`, `SysListView32`, `SysTabControl32` and `SysTreeView32`. Clicks count in the client area only, the wheel only without modifiers.
- Keys that never go as messages: the Windows and menu keys and F10; anything that touches the clipboard (Ctrl with C, V, X; Insert or Delete with Ctrl or Shift) or stops a console program (Ctrl+Pause); Alt with anything but F4, Home and the arrows; characters that need Shift.
- Nothing goes as a message to a window that doesn't respond, to a desk on which a menu or list is open, or while another desk holds Ctrl, Shift, Alt or a mouse button: programs ask Windows for those and would see them.
- Text and keys never go to a window other than the one the agent sees in front.
- After a click that opens a list or menu, that is open when the answer comes, and the next action can work in it. A click never takes effect twice, for example on a notice that came and went by itself.
- After an action done with messages, `changed` tells whether anything visible happened in the window (left out when that can't be told). `false` only when nothing happened within about 0.4 s. A blinking caret is not a change.
- Mixing both ways must feel like one keyboard and one pointer: text typed after a click goes where that click put the focus, also when a dialog has opened since.

### Taking turns at real input

- One action at a time, in the order of arrival. The user, working through the app, goes before waiting agents.
- Switching to another desk closes an open menu or list and breaks off a drag. So the turn of another desk waits while one is open: long enough for an agent to look at a picture and click in it, only briefly when the user is the one who waits. That holds as well for a menu that opens a little after the click.
- If one was closed all the same, that desk's next action tells its agent (`notice`), and input that was meant for the menu is refused, so that it can't hit what lies behind.
- A window of another desk that lies over the point is no target: the desk's own window is raised first, and when the point isn't this desk's within 0.3 s, the action fails instead of clicking.
- No key ever reaches another desk, even when a program grabs the foreground in the middle of a text. Programs may not take the foreground by themselves. If the keyboard can't be regained, the action fails with an error.
- Control can change hands during a long action: check before each key and each step of a drag, and stop.
- However an action ends, no key and no button stays down.
- Some shortcuts belong to Windows and not to the program in front: they would show something over all desks, switch to a window on another agent's desk, move windows about, lock the session or open Windows' secure screen. Go through Microsoft's list of keyboard shortcuts, sort them by what they do to *others*, and refuse those that harm them, with an error that names the shortcut and what to use instead. Those that only open an ordinary window, which then lands on the asking desk, are useful and stay allowed.

### Details that matter

- Key names: language models write keys the way they know them from browsers (`KeyboardEvent.key`: `ArrowLeft`, `Escape`, `PageDown`, `Control`, `Meta`), from Playwright and from xdotool (`Return`, `Page_Down`, `BackSpace`, `super`). Accept all of those for the keys that exist on a PC keyboard, whatever the case, also with `_` or a space left out. The app sends `backspace tab enter esc space pageup pagedown end home left up right down insert delete menu f1`...`f24 plus ctrl alt shift`. Group the table by what the keys are for. The same table should serve Windows, Linux and the check in the command line. Chords are joined with `+` and separated by spaces; `ctrl++` is Ctrl and the plus key. A capital letter means just its key. A character that needs Shift presses Shift too.
- Text is typed as Unicode, any language, with line breaks as Enter and tabs as Tab. 1000 characters should take about a second; a few milliseconds of pause every few characters, or programs lose some.
- A drag must be recognised by programs that need to see the path and a rest over the target before the release. Pace it by time, as a hand would: about one move for each picture a screen shows, short drags quickly, the longest in about a second. It can go from one window to another.
- Each notch of the wheel is one event, a few milliseconds apart.
- A click on the empty background of a desk closes an open menu, as it does in Windows, though nothing there can take the focus.
- A tooltip that a desk had by hovering is in its next picture, also when others used the pointer meanwhile. (Programs show one about 0.5 s after the pointer came to rest.)

### Clipboard

Each desk has its own clipboard, though the session has one: text, rich text, HTML, files and pictures. Copy in one desk, paste in another gives the other's own content. A "Copy" button of a web page clicked with messages counts too. Reading and writing a desk's clipboard text never waits for a turn. A clipboard that another program holds for a moment causes neither an error nor lost content.

## Pictures

- `screenshot`: the desk as it is on the screen now, PNG, 1440x900, with the pointer drawn in: as it looks when it is on this desk, otherwise an arrow where the desk left its own.
- Taking a picture never waits for a turn at the mouse.
- No screen (the PC slept, is locked, or Windows shows its secure desktop): wait up to 15 s, then an error that says what is probably the reason and to try again in a minute.
- `settle` answers when the picture has been still for 200 ms, apart from a blinking caret, or after the time that was asked for.

## The user takes over

The user can take a desk in the app and work in it.

- Only one viewer (window of the app) at a time has it. For the user's own desks a new viewer just takes it.
- While the user has it, calls that only read, `ask_user` and closing the desk work as always. All others wait a while for the desk to come back (less than the limits AI tools have for a call, of which 60 s is the shortest known) and are then answered as **not done** and dropped, in friendly words that tell the agent what to do next.
- After the user worked there, the agent's first action is answered as not done too, until it has taken a new picture: the screen has changed.
- Control goes back by itself when the user hasn't done anything for a few minutes, and when the viewer goes away. Never on the user's own desks.
- The user's clicks, keys and drags work like an agent's, but go first and appear in the history as theirs. Typed text is never kept, only its length.
- **Drags are live:** button down, moves and button up arrive one by one. The button stays down between them; the desk keeps its turn meanwhile. The user has one mouse, so any click, key, text or wheel of theirs on one desk ends a drag they left open on another. A new press first releases what is still down. If control ends or Windows refuses the release, try again every second until it is up.
- Moves without a button never make an agent wait: they move the real pointer only while nobody needs it; otherwise hovering goes to Chromium windows as a message or is dropped. The answer tells what the pointer looks like there, so the app can show the same shape (resize arrows at window edges included).

## Asking for the user

`ask_user` shows a message in the app and waits (1 to 50 s per call) until the user took the desk and gave it back (perhaps with a note), or dismissed the request. Then the agent is told which. No answer in time: say so, and the request stays open; asking the same again goes on waiting. Going on with other work closes the request. An answer to an older question must never pass for the answer to a new one: say that it belongs to the earlier one.

## History

For every desk keep what the app can show, which is about the last hundred lines, without letting a flood of actions push out the few notes about who had control: time, what, how long, whether it worked, by whom. A run of single typed characters by the user is one entry. Of a web address only the host name is kept.

## When something breaks

- The agent process crashes: it starts itself again, unless it ran less than 10 s.
- Only one agent process per session. It must refuse to run in the user's own session: `host.json` says which session is the user's.
