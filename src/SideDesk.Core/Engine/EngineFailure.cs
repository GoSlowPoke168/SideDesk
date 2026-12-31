namespace SideDesk.Core.Engine;

static class EngineFailure
{
    /// <summary>Why the host stopped, in words for the user; null when it left no reason.</summary>
    public static string? Words(HostReport host, bool wasOn) => (wasOn, host.State, host.Problem, host.Detail) switch
    {
        (true, _, _, _) => "The Windows desktops closed unexpectedly.",
        (_, not ("error" or "disconnected"), _, _) => null,
        (_, _, "wrong-password" or "unknown-user", _) => "That Windows password was not accepted. A PIN doesn't work here.",
        (_, _, _, { Length: > 0 } detail) => "The Windows desktops could not start: " + detail,
        _ => null,
    };
}
