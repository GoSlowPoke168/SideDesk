using Microsoft.UI.Dispatching;
using SideDesk.Core;

namespace SideDesk;

/// <summary>What all windows show: the newest state of the desktops and which one is open, if any. UI thread only.</summary>
public sealed class Workspace
{
    readonly DispatcherQueue _ui = DispatcherQueue.GetForCurrentThread();
    int _pending;

    public Workspace(IDesktops engine, ITaskRunner runner, IConnections connections, Func<Task<bool>> allowDesktop)
    {
        (Engine, Runner, Connections, AllowDesktopAsync) = (engine, runner, connections, allowDesktop);
        engine.Changed += _ => { if (Interlocked.Exchange(ref _pending, 1) == 0) _ui.TryEnqueue(Apply); };
        Snapshot = engine.Current;
    }

    public IDesktops Engine { get; }
    public ITaskRunner Runner { get; }
    public IConnections Connections { get; }

    /// <summary>Turns on the Windows feature the desktop needs, with an administrator's approval; false when refused.</summary>
    public Func<Task<bool>> AllowDesktopAsync { get; }
    public DesktopSnapshot Snapshot { get; private set; }

    /// <summary>Only of systems that are on, so nothing can show an agent of a desktop that is gone.</summary>
    public IReadOnlyList<AgentView> Agents => [.. Snapshot.Agents.Where(a => StateOf(a.System) == DesktopState.On)];

    /// <summary>The desktop that is open; null on Home.</summary>
    public AgentView? Selected { get; private set; }

    public event Action? Changed;

    public DeskSystem? System(string id) => Snapshot.Systems.FirstOrDefault(s => s.Id == id);
    public DesktopState StateOf(string system) => System(system)?.State ?? DesktopState.Off;

    /// <param name="key">Null for Home.</param>
    public void Select(string? key)
    {
        if (key == Selected?.Key || (key is not null && Agents.All(a => a.Key != key))) return;
        Selected = Agents.FirstOrDefault(a => a.Key == key);
        Changed?.Invoke();
    }

    void Apply()
    {
        Interlocked.Exchange(ref _pending, 0);
        Snapshot = Engine.Current;
        Selected = Agents.FirstOrDefault(a => a.Key == Selected?.Key);
        Changed?.Invoke();
    }
}
