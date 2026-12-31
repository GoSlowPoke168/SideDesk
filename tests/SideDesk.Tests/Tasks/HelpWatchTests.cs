using SideDesk.Core;

namespace SideDesk.Tests.Tasks;

public class HelpWatchTests
{
    static AgentView Agent(string key, AgentState state) => new(key, key, state, "", "", null, default, null, null);

    static string Step(HelpWatch watch, bool inFront, params AgentView[] agents)
    {
        var (show, remove) = watch.Update(agents, inFront);
        return string.Join(" ", show.Select(a => "+" + a.Key).Concat(remove.Select(k => "-" + k)));
    }

    [Fact]
    public void Shows_once_and_removes_when_answered()
    {
        var watch = new HelpWatch();
        Assert.Equal("", Step(watch, false, Agent("a", AgentState.Working)));
        Assert.Equal("+a", Step(watch, false, Agent("a", AgentState.NeedsYou)));
        Assert.Equal("", Step(watch, false, Agent("a", AgentState.NeedsYou)));
        Assert.Equal("-a", Step(watch, false, Agent("a", AgentState.You)));
        Assert.Equal("+a", Step(watch, false, Agent("a", AgentState.NeedsYou)));
    }

    [Fact]
    public void Says_nothing_while_the_app_is_in_front_or_after_it_was_seen_there()
    {
        var watch = new HelpWatch();
        Assert.Equal("", Step(watch, true, Agent("a", AgentState.NeedsYou)));
        Assert.Equal("", Step(watch, false, Agent("a", AgentState.NeedsYou)));
    }

    [Fact]
    public void Removes_when_the_agent_leaves()
    {
        var watch = new HelpWatch();
        Assert.Equal("+a +b", Step(watch, false, Agent("a", AgentState.NeedsYou), Agent("b", AgentState.NeedsYou)));
        Assert.Equal("-a", Step(watch, false, Agent("b", AgentState.NeedsYou)));
        Assert.Equal("-b", Step(watch, false));
    }
}
