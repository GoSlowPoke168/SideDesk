<p align="center">
  <img src="installer/logo.png" width="112" alt="">
</p>

<h1 align="center">SideDesk</h1>

<p align="center"><b>Your AI agents get their own desktops on your Windows PC. You keep your screen, mouse and keyboard.</b></p>

<p align="center">
  <a href="https://github.com/GoSlowPoke168/SideDesk/releases/latest"><img src="https://img.shields.io/badge/Download-SideDesk--Setup.exe-1492DE?style=for-the-badge" alt="Download SideDesk-Setup.exe"></a>
  <img src="https://img.shields.io/badge/Windows-11-1492DE?style=for-the-badge" alt="Windows 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-969696?style=for-the-badge" alt="GPL 3.0 license"></a>
</p>

<p align="center">
  <img src="docs/images/home.png" width="820" alt="Home, with Claude Code on a Windows desktop and Codex on a Kali Linux desktop"><br>
  <sub>Home shows every desktop live. Here Codex needs help with a sign-in.</sub>
</p>

Claude Code, ChatGPT, Codex and other agents open apps, click, type and take screenshots there, with your real files and programs.

## What it does

- **A screen for each agent.** Several work at once without getting in each other's way.
- **Watch or take over.** Open a desktop large, full screen or in a small window on top. **Take over** gives you its mouse and keyboard until you hand it back.
- **Close any of them.** The X closes a desktop, not the chat. It opens again when the agent needs it.
- **Off until you turn it on.** Agents can't start a desktop. Windows asks for your password, or for Windows Hello if you choose that.
- **Linux too.** Add Kali, Ubuntu or another Linux from WSL beside Windows. SideDesk helps you set WSL up if it's missing.
- **Pick up where you left off.** Resume a closed chat and its apps open again.

<p align="center">
  <img src="docs/images/desktop.png" width="820" alt="A desktop open in SideDesk while Claude Code tests a hiking route planner"><br>
  <sub>One desktop, open large.</sub>
</p>

## Get started

1. Download **[SideDesk-Setup.exe](https://github.com/GoSlowPoke168/SideDesk/releases/latest)** and run it. It needs no administrator.
2. Turn on **Windows** in SideDesk and sign in with your Windows password. The first time, Windows asks an administrator to allow a second desktop.
3. Select the plug icon and connect your AI tool. Restart its open chats.
4. Ask it for something with a window: "Open my app on your desktop and test the sign-in page."

> [!NOTE]
> SideDesk isn't code-signed yet, so Windows may say "Windows protected your PC". Select **More info**, then **Run anyway**.

> [!WARNING]
> The desktops are not a sandbox. Agents act as you, on your real files.

**Connects with one click:** Claude Code, ChatGPT and Codex, Antigravity, OpenCode, Claude Desktop, VS Code, Cursor and Windsurf. Any other tool that supports MCP can use the settings that the Connect window shows.

## Good to know

- Your Windows account needs a password. A PIN alone can't sign in to the second desktop.
- Agents can't control apps that run as administrator.
- Browsers there have profiles of their own, without your logins. Only Edge signs itself in with your Windows account, so agents that use it can reach your synced data.
- Closing SideDesk keeps it in the system tray, so agents keep working. **Settings** can make closing quit it, which turns its desktops off.
- Turning Windows off, or updating SideDesk, closes the apps open on its desktops. A browser on your own screen may flicker for a moment.
- SideDesk asks GitHub for a new version once a day. **Settings** can turn that off.
- To remove it, use Windows' **Installed apps**. Your AI tools are disconnected first.

<details>
<summary><b>How it works</b></summary>

SideDesk uses a Windows [child session](https://learn.microsoft.com/en-us/windows/win32/termserv/child-sessions): a second logon of your account on the same PC, with its own desktop and input. Linux desktops run in WSL.

| Folder | What it is |
| --- | --- |
| `src/SideDesk` | The app (C#, WinUI 3). `SideDesk.exe --demo` shows it with made-up agents. |
| `src/SideDesk.Core` | What the app does without its windows: the engine's client, tasks, updates, Linux setup |
| `rust/crates/engine` | Holds the desktops, does the input and takes the pictures (Rust) |
| `rust/crates/cli` | The MCP server (`SideDeskCli mcp`) and the commands |
| `rust/crates/shared`, `rust/crates/win` | Code used by both, and all calls into Windows |
| `installer` | The setup wizard, and what checks it on GitHub |

More in [how the engine works](docs/engine).

</details>

<details>
<summary><b>Build it yourself</b></summary>

You need the [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0) and [Rust](https://rustup.rs).

```powershell
.\install.ps1                      # build and install for your account
dotnet test tests\SideDesk.Tests   # test the app
cd rust; cargo test                # test the engine
installer\build.ps1                # make dist\SideDesk-Setup.exe, with Inno Setup 6 (6.7 or newer)
```

</details>

## License

[GPL 3.0](LICENSE): use, change and share it freely, but keep the credit and share your source code under the same license. Details are in [COPYRIGHT.txt](COPYRIGHT.txt).
