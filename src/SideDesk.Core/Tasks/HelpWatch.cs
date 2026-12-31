namespace SideDesk.Core;

/// <summary>Decides when an agent that needs the user is announced, and when that is taken back.</summary>
public sealed class HelpWatch
{
    readonly HashSet<string> _waiting = [];
    readonly HashSet<string> _announced = [];

    public (List<AgentView> Show, List<string> Remove) Update(IReadOnlyList<AgentView> agents, bool appInFront)
    {
        var waiting = agents.Where(a => a.State == AgentState.NeedsYou).ToList();
        var show = waiting.Where(a => _waiting.Add(a.Key) && !appInFront).ToList();
        _waiting.IntersectWith(waiting.Select(a => a.Key));
        var remove = _announced.Except(_waiting).ToList();
        _announced.IntersectWith(_waiting);
        _announced.UnionWith(show.Select(a => a.Key));
        return (show, remove);
    }
}
