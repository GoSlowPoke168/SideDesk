For anything with a window (the app or page you are building, a browser, an installer), use the `sidedesk` MCP tools. They work on a desktop in the background; use the user's own screen only if they ask for it.
Start with `launch`, inside `steps` if you know what comes next. Put all actions you can foresee into one `steps` call, decide from the picture it returns, and close with `desktop_stop`.
