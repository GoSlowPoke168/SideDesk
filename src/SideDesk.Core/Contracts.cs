namespace SideDesk.Core;

public enum DesktopState { Off, SettingDisabled, WaitingForPassword, Starting, On, Failed }

public enum AgentState { Working, Idle, NeedsYou, You }

/// <summary>An agent's screen on the shared desktop, in the source window's client pixels.</summary>
public readonly record struct Tile(int X, int Y, int Width, int Height);

public readonly record struct PointerSpot(int X, int Y);

/// <summary>What the pointer looks like over the app that it points at.</summary>
public enum PointerShape { Arrow, Text, Hand, SizeWE, SizeNS, SizeNWSE, SizeNESW, Move, Wait, Busy, Cross, No, Help, Up }

public sealed record AgentView(
    string Key, string Name, AgentState State, string Headline, string Detail, string? Help,
    Tile Tile, PointerSpot? Pointer,
    /// <summary>Null when the agent is not a terminal session that can be stopped on its own.</summary>
    ProcessRef? Agent,
    /// <summary>The <see cref="AgentTool"/> it is, or null for one SideDesk does not know.</summary>
    string? Tool = null,
    /// <summary>The user's own screen, where no agent works.</summary>
    bool Own = false,
    /// <summary>The window that shows this screen, when it isn't the snapshot's <see cref="DesktopSnapshot.SourceWindow"/>.</summary>
    nint Source = 0,
    /// <summary>The id of the <see cref="DeskSystem"/> it is on.</summary>
    string System = DeskSystem.Windows,
    AgentSession? Session = null,
    /// <summary>Goes up whenever a program there copies something.</summary>
    long Copies = 0)
{
    public bool Linux => System != DeskSystem.Windows;
}

/// <summary>A chat with an AI tool, as the tool itself knows it.</summary>
/// <param name="Id">Null when it isn't known. The tool then lists the chats of that folder to pick from.</param>
public sealed record AgentSession(string? Id, string Folder);

/// <summary>Windows or one Linux, each with desktops of its own that are turned on and off together.</summary>
/// <param name="Id"><see cref="Windows"/>, or the name of the Linux in WSL.</param>
/// <param name="Title">As the user knows it, such as "Kali Linux".</param>
/// <param name="Wallpaper">A picture file of its background, when one is known.</param>
/// <param name="CanBeFull">Whether a desktop there can have the system's own taskbar and menu. Known once it has been on.</param>
public sealed record DeskSystem(string Id, string Title, DesktopState State, string? Error = null, string? Wallpaper = null, bool CanBeFull = false)
{
    public const string Windows = "";
}

/// <summary>Start time guards against a reused process id.</summary>
public readonly record struct ProcessRef(int Id, DateTime StartedUtc);

public sealed record DesktopSnapshot(DesktopState State, string? Error, nint SourceWindow, IReadOnlyList<AgentView> Agents)
{
    /// <summary>Windows first, then each Linux in the order in which the user added it. Empty from an engine of a single system.</summary>
    public IReadOnlyList<DeskSystem> Systems { get; init; } = [];

    public static readonly DesktopSnapshot Off = new(DesktopState.Off, null, 0, []);
    public nint SourceOf(AgentView agent) => agent.Source != 0 ? agent.Source : SourceWindow;
}

public sealed record HistoryEntry(long Id, DateTimeOffset At, string Text, bool ByUser, bool Failed);

/// <param name="Program">The path of its program, when that is known.</param>
public sealed record OpenWindow(long Id, string Title, string? Program);

/// <summary>One input while the user has control. Coordinates are pixels of the agent's screen (<see cref="Tile"/>).</summary>
public abstract record UserInput
{
    public sealed record Down(int X, int Y, string Button, string? Modifiers = null) : UserInput;
    public sealed record Move(int X, int Y) : UserInput;
    public sealed record Up(int X, int Y, string Button) : UserInput;
    /// <summary>Count is 2 for the second click of a double one, whose first was sent before.</summary>
    public sealed record Click(int X, int Y, string Button, int Count, string? Modifiers) : UserInput;
    public sealed record Wheel(int X, int Y, string Direction, int Amount, string? Modifiers = null) : UserInput;
    /// <param name="IsRepeat">Sent by a key that is being held down.</param>
    public sealed record Key(string Keys, bool IsRepeat = false) : UserInput;
    public sealed record Text(string Value) : UserInput;
    /// <summary>Puts one of the agent's open windows in front.</summary>
    public sealed record Front(long Window) : UserInput;
}

public interface IEngine : IAsyncDisposable
{
    DesktopSnapshot Current { get; }

    /// <summary>Raised on a background thread, only when something changed.</summary>
    event Action<DesktopSnapshot>? Changed;

    /// <summary>The pointer's shape on the screen of the agent the user controls. Raised on a background thread.</summary>
    event Action<string, PointerShape>? PointerChanged;

    /// <summary>Failure is reported through the snapshot; only cancelling throws.</summary>
    Task TurnOnAsync(CancellationToken cancel = default);
    Task TurnOffAsync();

    /// <summary>While any lease is held the source window is drawn; without one the live view is blank.</summary>
    void SetViewing(nint viewerWindow, bool viewing);

    /// <summary>Whether this window has it now.</summary>
    Task<bool> TakeOverAsync(string key);
    Task HandBackAsync(string key);
    Task DismissHelpAsync(string key);

    /// <summary>Queued and sent in order. Never blocks the caller.</summary>
    void Send(string key, UserInput input);

    /// <summary>Newest first. Throws IOException when the desktop cannot be reached.</summary>
    Task<IReadOnlyList<HistoryEntry>> HistoryAsync(string key, int count = 40);

    /// <summary>The agent's open windows, the one in front first; null when the desktop cannot be reached.</summary>
    Task<IReadOnlyList<OpenWindow>?> WindowsAsync(string key);
    Task<byte[]?> StillJpegAsync(string key, int? width = null);

    /// <summary>
    /// Opens an app on a screen, or without a key on the user's first own one, which is made if there is none. The user then has control there. Returns what to tell the user when no window came up.
    /// Throws InvalidOperationException with words for the user when it can't start.
    /// </summary>
    Task<string?> OpenAppAsync(string name, AppStart app, string? key = null);

    /// <summary>Makes one more screen of the user's own, with nothing on it, and returns its key. Throws InvalidOperationException with words for the user.</summary>
    /// <param name="full">With the system's own taskbar and menu, where <see cref="DeskSystem.CanBeFull"/>.</param>
    Task<string> NewOwnAsync(bool full = false);

    /// <summary>Closes a screen and every app on it. An agent that worked there keeps running, and gets the screen back when it needs it.</summary>
    Task CloseAsync(string key);
}

/// <param name="Tool">The id of its <see cref="AgentTool"/>.</param>
/// <param name="Session">The closed chat it opened again.</param>
public sealed record AgentTask(Guid Id, string Tool, string Folder, string Prompt, ProcessRef Process, AgentSession? Session = null);

public interface ITaskRunner
{
    /// <summary>The tools on this PC that can be given a task.</summary>
    IReadOnlyList<AgentTool> Tools { get; }

    /// <summary>Opens a normal terminal window on the user's own desktop.</summary>
    /// <param name="system">The id of the <see cref="DeskSystem"/> that the agent is told to work on.</param>
    AgentTask Start(AgentTool tool, string folder, string prompt, string system = DeskSystem.Windows);

    /// <summary>Opens a closed chat again, or the tool's own list to pick from. Throws InvalidOperationException with words for the user.</summary>
    AgentTask Resume(AgentTool tool, AgentSession session);
    IReadOnlyList<AgentTask> Running { get; }

    /// <summary>Most recently used first.</summary>
    IReadOnlyList<string> RecentFolders { get; }

    /// <summary>The started task that a connected agent belongs to, or null when the user started it themselves.</summary>
    AgentTask? Owning(ProcessRef agent);
    Task StopAsync(ProcessRef agent);
    event Action? Changed;
}

/// <summary>A closed chat, or a closed desktop of the user's own.</summary>
/// <param name="Name">As it was shown, such as "Claude Code" or "My Kali 2".</param>
/// <param name="Tool">The id of its <see cref="AgentTool"/>; null for a desktop of the user's own.</param>
/// <param name="System">The id of the <see cref="DeskSystem"/> it was on.</param>
/// <param name="Title">The first line of its task, else the name of its folder; the apps of an own desktop, or "Full desktop".</param>
/// <param name="Apps">What the user opened on their own desktop.</param>
/// <param name="Full">Whether that desktop had a taskbar and menu.</param>
public sealed record RecentDesk(Guid Id, string Name, string? Tool, AgentSession? Session, string System, string Title, DateTimeOffset LastUsed, IReadOnlyList<AppChoice> Apps, bool Full = false);

public interface IRecents
{
    /// <summary>What can be opened again, newest first, at most 10. A chat that is open again is not in it.</summary>
    IReadOnlyList<RecentDesk> Closed { get; }

    /// <summary>Raised on a background thread.</summary>
    event Action? Changed;
    void Remove(Guid id);
    void Clear();
}

/// <summary>A tool on this PC, and whether it has been told how to use the agent desktop.</summary>
public sealed record AgentLink(AgentTool Tool, bool Connected);

public interface IConnections
{
    /// <summary>Only tools that are on this PC.</summary>
    Task<IReadOnlyList<AgentLink>> ListAsync();

    /// <summary>Changes the tool's own settings. Throws InvalidOperationException with words for the user.</summary>
    Task ConnectAsync(AgentTool tool);
    Task DisconnectAsync(AgentTool tool);

    /// <summary>The settings to paste into any other tool that supports MCP.</summary>
    string OtherSetup { get; }
}
