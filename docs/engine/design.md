# The engine's design

One program, three roles: `host` shows the agents' session, `agent` works in it, `linux <distro>` does the agent's work for one Linux in WSL, from the user's own session. `open <file>` and `agent again` are only for the agent itself: the first has Windows open something from inside a desk's job, the second is the start after a crash.

## Modules of `rust/crates/engine/src`

| Module | What it owns |
| --- | --- |
| `server` | the pipe: three waiting doors, one thread per connection. The end of a connection closes the desks it claimed last |
| `engine` | every operation that is the same on both systems, the answers, and `act`: the one way in which an action runs |
| `desks` | which desks there are, their places, owners, agents, the drag that the user left open. A place is taken from before its desk opens until after it has closed |
| `control` | who has a desk, whether the agent has to look first, the open request of `ask_user` and what became of the last one. No clock and no lock of its own |
| `deed` | what an action was, as data: `Deed::of` an input, `of_launch`, `json`. The only place that knows what of an action may be told |
| `history` | the last actions and, apart from them, the last events of a desk, so that many clicks don't push out who had control; what goes on now |
| `screen` | the seam: `Platform` (makes desks, answers what only it knows), `Screen` (one desk: `act`, `press`, `hover`, `bring_forward`, `launch`, `shot`, `frame`, `settle`, `windows`, `glance`, the clipboard, `close`) and `Drag` (a button that is down) |
| `fields`, `keys`, `fault` | reading requests, chords as codes, errors. The names of keys, the reading of chords and the refused shortcuts are in `shared/keys`, for the command line and Linux (`linux/keysyms`) too. `Fault::NotDone` (`ignored` and a `notice`) and `Fault::Held` (`held` and a `notice`) are answers, not errors; `Fault::Shut` (closed by the user) and `Fault::Over` (ended by itself) are told to the agent once, from `Desks.shut` and `Desks.ended` |
| `host/flow` | decides from what happened what the host does next, and which `Problem` (code and sentence) `host.json` names. `host/mod` does it, `host/sign_in` asks the user |
| `agent/*` | `Platform` and `Screen` for Windows, see below |
| `linux/*` | the same for WSL, see "Linux" |

Inside `agent`: `mod` (start, the window events, `display`, `logoff`), `desk` (a desk's `Screen`), `book` (which windows there are, and whose), `whose` (decides that for a new one), `kinds` (what sort of window), `placing` (where it should be), `keeper` (what was done to a window before, so when it is moved, filled or left alone), `stage` (real input: turn, keyboard, menus), `turn` (the queue), `hands` (an action as single events; lets go of everything when dropped), `launch` with `program` (what to start; when is it there), `quiet` (messages instead of real input), `boxes` (text put into Notepad's text box), `boards` (a clipboard per desk), `eyes` (pictures), `sizing` (how large the screen should be), `logon` (closes what no desk brought about in the first minutes).

Decisions are plain functions or structures that get the time and the facts as arguments: `whose::decide`, `placing::place`, `keeper::State`, `quiet::Kind`, `turn::Queue`, `sizing::Sizing`, `launch::next`, `program::Launcher`, `kinds`, `flow::Flow`, `flow::Proof`. Tests need no desktop for them, and `pretend.rs` stands in for a whole platform.

## How an action runs

1. `server` reads a line on the connection's thread; `engine.answer` parses it. A panic from here on becomes an error answer.
2. The fields are read first, so that a mistake makes no desk. Then the desk is found or opened (`Platform::open` waits for room on the screen).
3. `Engine::act` begins the row in the history, waits in `admit` while the user has the desk, and makes the `Order`: `check` fails once the client has gone, the desk is closing, or the user has come since. What only looks goes through `Engine::read`, without `admit`.
4. `Screen::act` → `Stage::act`: the chords are read, and the desk's earlier action is waited for (`Acting`). Then `Stage::quietly` is asked: it does the action with messages, or says None before anything was sent. Otherwise the turn is taken, the desk's clipboard put in place, what an earlier turn closed here is told or refused, the keyboard is brought to this desk.
5. `Hands` sends the events and calls `check` before each. For keys, `check` also makes sure that the window in front is this desk's. An error drops `Hands`, which releases what is held; what Windows refuses to release goes to `Stuck`, tried again every second.
6. When another desk waits, the programs that got the input are waited for (`Stage::wait_for_readers`). Otherwise the next desk does that in `begin`, before anything else, so a desk alone never waits.
7. The turn is dropped, the row ended, the answer written.

Only real input in `act`, `press` and `hover` takes a turn, and `hover` only one that is free.

## Menus that nobody asked for

Edge opens a small menu when text is selected, and its window looks like that of a context menu. So the action tells (`stage::aim`, `turn::Wanted`): what appears after a left double click, a left drag, text, or Ctrl with A, C, X or V is a by-product. A menu that was open before keeps its rank, and any other click starts anew. When a by-product is lost, only the mouse where it was is refused, not the next key.

## Whether a program has read its input

A program loses keys that it hasn't read when its window stops being the active one. Windows gives a thread its messages in the order sent, posted, input, paint. So `win/reading` has one pixel of a window of that thread painted anew (`RedrawWindow`) and looks whether that has happened (`GetUpdateRect`), which asks nothing of the program. Some programs paint of their own accord after each key, so `agent/reading` first wants as many answers to `WM_NULL` as messages were sent, because a program answers between two messages. A program that Windows notes no pixel for, or that hasn't painted after 100 ms, has to answer about twice as often instead; that is likely, not certain. In Windows 11's Notepad one thread has the window and another the text, and they pass the input on in ways of their own. There both have to answer, and then to use no processor cycles (`QueryThreadCycleTime`) for 70 ms. A program that takes no message for 300 ms is given up; one that goes on gets 8 ms more for each message, up to 4 s. After that the desk's agent gets a `notice`, in this answer or in the next. `take_keyboard` waits the same way for the new window to read that it is in front, before the first key.

## The user

- `workplace.input` counts in pixels of the session's screen, so `Order.actor` also says how to read the points. `check` fails once the viewer has lost control.
- `Control` counts how often the user has come. An action that began at another count stops, and a picture only counts as "looked" when it was begun at the present count while nobody had the desk.
- Input that can change the screen makes the agent look first; moving the pointer doesn't.
- A live drag is a `Box<dyn Drag>` in `Desk.drag`. Dropping it lets go of the button and ends the turn. It is dropped by `came_back` and `free_for_user`, by `Desks::close`, by the user's next press or click there, and by other input of theirs on another desk. Whoever ends control or closes a desk does that first and drops the drag then; `press` stores it first and asks `check` then, so none is left over.
- `Engine.users_mouse` puts the user's presses, clicks, keys and wheel in one row over all desks. Moves and releases don't take it.
- `watch` has a thread that sleeps until a desk is due to go back. It also lets go of a button on one of the user's own desks after that time, since those never go back.
- Requests of `ask_user` have numbers. An answer keeps the number and the words of its request, so it can say which one it belongs to; it is told once, to whoever asks or acts next. Asking the same again while it is open makes no new row.
- `Undo` takes back what `workplace.open` did when the start fails. A start that worked counts as input of the user, so the agent looks first.

## Whose window it is

`Book::shown` collects the `Clues` when a window appears, and `whose::decide` weighs them.

1. **Certain:** the window that owns it, then the job in which its program runs. The owner first, since one helper can show dialogs for several desks.
2. **Who could have brought it about:** desks with a launch that has no window yet, and desks that clicked, pressed a key or typed Enter lately. Scrolling, pointing and dragging open nothing. Nobody: the desk that has all windows of the program, else no desk.
3. **A message of a program** whose windows are all on one desk goes there, even while another desk is busy. A full window doesn't: another desk's click on a link opens those.
4. **Between several, sure signs come first:** the title or the program fits the name that was launched (for a Store app the program inside its frame); the desk has windows of this program; a folder was launched and it is Explorer's window; more letters of the name fit. A launch of a folder is never answered by another program. Then the weak ones: its launch can only be answered from outside (Windows opens it, or what was started has ended); the desk has windows of a program that all share; the window lies on the desk, unless that is the first one, where Windows puts what has no wish. A program that got its first window by a launch in the last 5 s opens its next there too, unless another launch fits by name.
5. **Two launches alike by the sure signs:** undecided (`Unsure`) while the window can't be seen, since the frame of a Store app comes early, without a title, and then for 1.5 s; asked again by both launches, then the weak signs and the older one. A program that has run for a second counts as one that opens its window itself. When both started the same, the older one gets the first window at once. Otherwise the last click.
6. **So that this is rare, a launch can wait for one before it** on another desk (`whose::must_wait`): a folder for a folder, what Windows opens for what Windows opens or for a program that has ended without a window; until that has its window, and for 2 s at most. A program never waits.

A window without a desk is found by its place only, except while it is undecided. `logon::clean_up` asks it to close in the first three minutes, but not after a restart of the engine, and never one that came within 30 s of a click, a key or a launch without a window, or 10 s of the window of a launch: it could be the answer. It ends no program.

## Which programs are built on Chromium

`ThisPc::is_chromium`: `icudtl.dat`, `resources.pak` and a V8 snapshot beside the program or one folder below (browsers, VS Code), no `libcef.dll`, and the program itself has the function `IsSandboxedProcess`, by which Chromium's processes tell each other about the sandbox. Its helpers, installers and updaters lack that. A small starter counts when a program of the same name one folder below fits (Discord). Checked on 4400 programs of a PC: all browsers and Electron apps, WebView2, and nothing else.

## Refused shortcuts

`shared/keys::refusal`, for Windows only, sorted by what a shortcut does to others (`Harm`). With the Windows key only R, E, I, U, Pause and the key alone are allowed, because each version of Windows gives more of them a meaning, and unknown ones could reach all desks.

## Why these numbers

| What | Number | Why |
| --- | --- | --- |
| `launch`: a program that shows nothing | 5 s | a large one needs 3 to 4 s when it starts cold; a later window still lands on the desk |
| ... that Windows chooses | 12 s | the shell, the frame of a Store app and the app can start cold one after the other |
| ... behind a splash screen | 4 s from when it came | it is alive, and the agent sees that it loads |
| ... that has ended | 2 s | a running copy opens a window within one, on a slow PC two |
| A launch counts for new windows | 20 s | after that the agent goes on by clicking, which counts by itself |
| A launch waits for one like it | 2 s at most | most have their window by then |
| A click counts | 10 s, with windows of the program 30 s | a cold Store app; a slow page or a download |
| Turn: another desk's open menu | 20 s | a model needs 5 to 15 s from a picture to a click |
| Turn: a menu that nobody asked for | 1 s | as for the user; Edge shows one for text that was selected |
| ... when the user waits | 1 s | from then on a wait is felt |
| ... a menu that is still to come | 200 ms | slow programs need about that |
| Turn: input that isn't read yet | 300 ms without a sign, else 8 ms a message more, up to 4 s | Notepad takes a letter, which is three messages, with each picture of the screen; one that hangs may not hold up the others |
| ... two threads have rested | 70 ms | Notepad rests for up to 29 ms between two letters |
| Drag | 16 ms a move, 1 ms a pixel, 100 ms to 1 s; 250 ms rest | one move per picture of the screen; lists make room in about 200 ms |
| Corrections of a window | 12 in a row; rest 1 s, doubled up to 30 s | an animation is over in a second |
| ... in a row | within 500 ms, or 5 s when nothing was done on the desk | a person who presses Maximize again is slower than 500 ms; without one it can only be the program |
| `heldWaitMs` | 30 s | AI tools give up after 60 s, and the action itself takes time |
| `controlIdleMs` | 3 min | enough to fetch a code from the phone |
| A window that is raised over another desk's | 300 ms | its program does it within a few ms, unless it is busy |
| `most_bytes`: qualities | 92, 85, 75, 60, 45, 30, 15 | the first looks like the PNG; letters can still be read in the last |
| Preview quality | 75 | JPEG's usual; below it letters get shadows |
| History | 100 actions, 40 events | what the app shows; events are rare |
| Wheel | 100 notches | about a second; further goes the scroll bar |
| At logon | 3 min | tasks are often set to a minute or two after it |
| Host: connecting again | 1 s, doubled up to 30 s | after sleep it works within seconds; more than 30 s is too long for who has just come back |
| ... an agent of an earlier host | 7 s | Windows gives programs 5 s at sign-out |
| ... start entries | 60 s | the shell runs them within that |
| On: sign of life | 15 s | a virus scanner can hold a new program for ten |
| ... silent agent | 75 s | a cold start takes up to a minute |
| ... all | 180 s | longer than the silence, or that would never be repaired |
| Off: friendly, then forced | 15 s each | 3 s for the user's own programs, 5 s of Windows' patience, and some to end the rest |

## Windows after they have opened

A window in full screen is as large as the screen with all desks, and browsers insist on that each time Windows asks them (`WM_WINDOWPOSCHANGING`), also when the window is only raised or gets the keyboard. `window::cover` (`Fix::Cover`) and `raise` leave that question out, `Stage::take_keyboard` waits until such a window has its desk's size again, and `Keeper` never leaves one alone for longer than 100 ms.

`Session::keep` is the only way in which a window is moved: for new ones, for every change of place that `windows` hears of, after a drag, and from `tidy` for those that `Keeper` wants to see again (`owed`). `Keeper::fix` gets the facts and says what to do; it never touches a window. "Maximized" is undone at once and turned into "fills its desk" (`Full`), with the size before it in `smaller`. While the desk holds a mouse button down, nothing of it is corrected but menus and new windows. What is minimized is looked at again after 300 ms, since a program may hide it then. A program that undoes corrections gets longer and longer rests (`Fight`). A full window that is dragged by its title bar gets its smaller size before the button goes down (`Stage::grip`, `shrink`), since Windows allows no other size during the drag; a live drag holds the press back until the pointer moves (`Waiting`).

## Messages

`quiet::Kind` is the table of `desktops.md`, narrower where the result wasn't certain: Ctrl and Shift clicks only in Chromium; keys only alone, so no Ctrl, Alt or Shift chords; in Explorer only the list and the tree; Enter and Tab in a text only in Chromium and consoles. All conditions are checked before the first message. After it an action never falls back to real input: it is done, or it fails and says so. The desk's pointer moves without claiming the real one. Windows doesn't report a window that opens then as the one in front, so `Book::opened_behind` notes it.

Notepad is apart from that table (`boxes`), because it loses typed letters when the keyboard leaves it, however long that waits. `win/text_box` puts the whole text in place of the selection with one `EM_REPLACESEL`, sent and not posted, so a real key that follows comes after it, and one undo takes it back. The selection and the length before and after tell what became of it: nothing has changed for certain, then it is typed; the caret is short of the end or it isn't clear, then a `notice` says so; no answer in time, then the action fails. Only the first is ever typed.

A sent message overtakes real input that isn't read yet, and Windows reports no focus for a window behind others. So the text box is noted in `Stage.text_boxes` where a wait for the desk's input has succeeded and the box had the keyboard, and forgotten when the desk's next real input begins. With such a note no turn is needed. Without one, as after a launch, the turn is taken, the desk's own input waited for and the focus looked at; if that isn't the text box, the text is typed.

## Clipboards

The thread `clipboard` alone opens the session's clipboard. Others leave their wishes in `Boards.state`, ring the bell and wait for `done`, never longer than a second. In its order: keep what a program has copied (for the desk of its process, else the one that acted last), take over what agents have written, give the desk with the turn its own. What is given is handed over only when a program asks (`win::clipboard`), which also tells `wait_until_pasted` that a paste has happened. For 300 ms after a paste nothing else is put there. A paste fails rather than giving another desk's content.

## Locks

None is held while a program is waited for or another thread's lock of the same list is needed further up. Order, outermost first:

1. `Desks.places`
2. `Engine.users_mouse`
3. `Desk.drag`; it and the one before are held while the system acts, so nobody may want them who has one from below
4. `Desks.shut`, `Desks.ended`, then `Desk.agent`, `Desk.owner`, `Desk.control`, `Desk.history` (one at a time)
5. `Sizing` (asks `Book` whether a part of the screen is empty)
6. `Eyes` (held for one look at the screen)
7. `Book.pages`, `Turns.queue`, the pointers, lost and wanted menus, unread input, slow desks, text boxes, last clicks, `Stage.acting`, `Keeper`, `Boards.state` and `Stuck` of `Stage` (one at a time)

A turn is not a lock but a guard, `Turn`, taken without holding any of these. `Acting` (one action per desk) is another one, taken before the turn.

## Threads of the agent

The connections; `windows` (Windows tells it of all windows; it must never wait for a program, so moving a window is always asynchronous); `backdrop`; `tidy` (looks again at windows that `Keeper` owes something or whose desk wasn't clear, and tries stuck releases, every second at least); `clipboard`, which may end without harm: clipboards then say that they can't be used; the memory watcher; `watch` (gives desks back); three doors of the pipe. A panic about one event is caught there, inside the callback, because it may not reach Windows. If `windows` or `tidy` ends all the same, or the program breaks, the engine starts itself again, unless it ran less than 10 s.

The host has the window's thread (the only one that touches the Remote Desktop control and `Flow`), one for the sign-in and one that talks to the agent. The two others put a letter into `Mail` and wake the window.

## Linux

Inside `linux`: `mod` (start, the state file, `logoff`, `Platform` and `Screen`), `desktop` (one desktop: its start and end, `launch`, input, drags), `shell` with `desktop.sh` (what runs in WSL and answers questions), `rfb` (picture, pointer, keys and clipboard over the display server's connection), `keysyms`, `window_list`, `pointer_shapes`, `wallpaper` with `x_background`, `live` (the window that the app shows).

- **Session:** `run` calls `leave_session_alone()` first. The only window it touches is its own.
- **Start:** the state file says `starting` as soon as the window is there. A second thread looks into WSL (25 s at most, less than the command line waits), opens the pipe, connects to it once and only then says `logged-in`. Whatever fails there becomes `error` with its words, and the program ends with 1.
- **State:** `Linux::say` is the only way to change it. It writes nothing after `stopped` or `error`. A sign-out says `stopped` too.
- **Input:** `LinuxDesktop` is the `Device` of `Hands`. Codes are X11 key symbols there, except `ENTER` and `TAB`; only text that is all ASCII goes that way. `LinuxDesktop::text` hands any other to xdotool through the script as a whole, 24 characters at a time with a look at control before each, and waits for the display server first, so that the order holds. The next key over the connection comes 50 ms after xdotool at the earliest, or a program could miss the last character. There are no turns: `LinuxDesktop.input` is held for one action, and `hover` gives up when it is taken. Each message about the pointer carries place and buttons, so both are kept.
- **Pictures and clipboard:** right after an input they wait until the picture rests (100 ms, 700 ms at most), because nothing tells when a program has dealt with it.
- **`launch`:** `desktop::next` decides. `check` is asked until the program has ended and never again, since bash forgets how it ended. The windows are looked at after `check`, so that the last one isn't missed.
- **Ends:** `Ending` tells `Opening.ended` when the script or the display server is gone. `close` takes that back first.
- **`logoff`:** `Places` counts desktops from before they open until they have closed. `turn_off` lets no new one in and closes all until none is counted, so one that was just being opened is closed too.
- **Locks:** `LinuxDesktop.input` before `pointer` and the locks of `Rfb`; `Linux.places` and `Linux.report` alone. `report` is held while the file is written, so that the last word stays the last.
- **Threads:** the main one has the window; `doors` the pipe; each desktop has one for the script's answers and one for the picture.
- **Tests:** `Outside` is all that reaches WSL and the disk. With `desktop::tests::pretend`, `live::tests::pretend` and `rfb::tests::Server` a whole engine runs without either.

## Not built yet

- **Tooltips:** `desktops.md` wants a tooltip in the desk's next picture also when others used the pointer meanwhile. Nothing does that yet; the picture would have to be taken before the turn ends.
