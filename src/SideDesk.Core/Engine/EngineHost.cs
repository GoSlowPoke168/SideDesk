using System.Runtime.InteropServices;
using SideDesk.Engine;

namespace SideDesk.Core.Engine;

/// <summary>What the host process says about itself in host.json.</summary>
readonly record struct HostReport(bool Alive, string? State, string? Detail, nint Window, string? Problem = null)
{
    public static HostReport Of(EngineState? state) => state is null ? default : new(state.IsAlive(), state.State, state.Detail, state.Window, state.Problem);
}

/// <summary>Everything that reaches the one real desktop, so that tests can stand in for it.</summary>
interface IEngineHost
{
    bool SettingEnabled { get; }
    HostReport Read();
    /// <summary>Returns when the desktop is ready; throws when it cannot be.</summary>
    Task TurnOnAsync();
    Task TurnOffAsync();
    void SetViewing(nint host, nint viewer, bool viewing) => Viewing.Tell(host, viewer, viewing);
}

/// <summary>Tells an engine's window whether someone watches it.</summary>
static class Viewing
{
    static readonly uint Message = RegisterWindowMessage(EngineLink.ViewMessage);

    public static void Tell(nint host, nint viewer, bool viewing) => PostMessage(host, Message, viewer, viewing ? 1 : 0);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll")] static extern bool PostMessage(nint window, uint message, nint wParam, nint lParam);
}

sealed class EngineHost : IEngineHost
{
    static readonly EngineLink Link = new();
    readonly EngineSwitch _switch;

    public EngineHost(string engineDir)
    {
        _switch = new(engineDir);
        _ = TidyAsync();
    }

    async Task TidyAsync() { try { await _switch.Tidy().ConfigureAwait(false); } catch (InvalidOperationException e) { System.Diagnostics.Debug.WriteLine(e); } }

    public bool SettingEnabled => EngineLink.AreChildSessionsAllowed();
    public HostReport Read() => HostReport.Of(Link.Windows());
    public Task TurnOnAsync() => _switch.TurnOnWindows();
    public Task TurnOffAsync() => _switch.TurnOffWindows();
}
