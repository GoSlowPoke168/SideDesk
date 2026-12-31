---
name: sidedesk
description: Use a desktop in the background for anything with a window - run and test the app or page you are building, operate a browser, installer or dialog, look at how something renders - on Windows or Linux (WSL), through the sidedesk MCP tools. Use it whenever a task needs a GUI and the user hasn't asked to have it on their own screen.
---

# SideDesk

These tools control a desktop of 1440x900 pixels that belongs to you alone, so the user is not disturbed. Its files are the user's own: what you save or delete there is really saved or deleted. For anything that a command or a file edit can do, you don't need it.

## Work in rounds

If you already know what to do in the program, such as type into a new note, put `launch` first in `steps`. Otherwise `launch` alone shows you the first picture. From then on, one round is one `steps` call with everything you can foresee, and the picture that it returns:

```json
{"steps": [
  {"do": "click", "x": 640, "y": 212},
  {"do": "type", "text": "blue shoes"},
  {"do": "key", "keys": "enter"},
  {"do": "wait", "ms": 1000}
]}
```

End the round where you have to see something before you can decide. x and y are pixels in the latest picture. When all is finished, save and call `desktop_stop`.

Called alone, `click`, `type`, `key` and the like answer with one line and no picture. That line says that the input was sent, not that it had the effect you wanted: look with `screenshot`.

## When something is odd

| What you notice | What to do |
| --- | --- |
| The screen looks the same after an action | Look first; often that is right. If the program ignored it, repeat it with `"input": "real"`. |
| Some steps were not done | Send only what is still missing, starting from the new picture. |
| The user has taken over the desktop | Your action was not done, or only in part. Do what the answer says, and don't look for another way. |
| A shortcut is refused | It would reach other desktops too. The answer names what to use instead. |
| A login, captcha or payment comes up | `ask_user`, with what to do and where. Without an answer, call it again with the same message. Take a screenshot afterwards. Browsers have a profile of their own, so expect logins. Only Edge signs itself in with the user's Windows account. |
| The desktop is off | Only the user can turn it on, in SideDesk. Ask them; don't move to their screen. |

## Faster

- Long text, and on Linux any with accents or other scripts: `clipboard_write`, then `ctrl+v`. To read exactly: `ctrl+a ctrl+c`, then `clipboard_read`. The user's clipboard is a different one.
- A window is hidden behind another: `list_windows` finds it.
- A Linux program: `launch` it with `desktop` set to `linux`. All tools then work there, until you launch with `windows`.
