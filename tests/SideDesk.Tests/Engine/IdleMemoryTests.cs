using System.Diagnostics;
using SideDesk.Engine;

public class IdleMemoryTests
{
    /// <summary>The list is only read after the call has returned, so nothing that it needs may be closed by then.</summary>
    [Fact]
    public void The_programs_of_this_session_can_be_read_later()
    {
        var programs = IdleMemory.OfThisSession();
        Assert.Contains(Environment.ProcessId, programs.Select(p => p.Id));
    }
}
