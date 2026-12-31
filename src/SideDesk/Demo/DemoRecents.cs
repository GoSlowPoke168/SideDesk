using SideDesk.Core;

namespace SideDesk.Demo;

/// <summary>Closed chats and desktops of every kind; none in the scene "norecents". What is closed in the demo is added.</summary>
sealed class DemoRecents : IRecents
{
    readonly List<RecentDesk> _all = [];

    public DemoRecents(string scene)
    {
        if (scene == "norecents") return;
        Add("Claude Code", "claude", new("demo-1", @"C:\Projects\trail-planner"), DeskSystem.Windows, "Drag a stop to a new place and check the distance.", 12);
        Add("Codex on Kali", "codex", new(null, @"C:\Projects\notes"), "kali-linux", "notes", 95);
        Add("My Windows", null, null, DeskSystem.Windows, "Notepad, Paint", 60 * 26, new("Notepad", @"C:\Windows\notepad.exe", new(@"C:\Windows\notepad.exe", "", null)), new("Paint", @"C:\Windows\System32\mspaint.exe", new("mspaint", "", null)));
        Add("My Kali", null, null, "kali-linux", "Terminal", 60 * 50, new AppChoice("Terminal", "", new("x-terminal-emulator", "", null)));
    }

    public IReadOnlyList<RecentDesk> Closed => [.. _all.OrderByDescending(r => r.LastUsed).Take(10)];
    public event Action? Changed;

    public void Remove(Guid id) { _all.RemoveAll(r => r.Id == id); Changed?.Invoke(); }
    public void Clear() { _all.Clear(); Changed?.Invoke(); }

    public void Opened(AgentSession session) { _all.RemoveAll(r => r.Session == session); Changed?.Invoke(); }

    public void Add(AgentView closed)
    {
        Add(closed.Name, closed.Tool, closed.Session, closed.System, closed.Session is { } session ? Path.GetFileName(session.Folder) : closed.Headline, 0);
        Changed?.Invoke();
    }

    void Add(string name, string? tool, AgentSession? session, string system, string title, int minutesAgo, params AppChoice[] apps) =>
        _all.Add(new(Guid.NewGuid(), name, tool, session, system, title, DateTimeOffset.Now.AddMinutes(-minutesAgo), apps));
}
