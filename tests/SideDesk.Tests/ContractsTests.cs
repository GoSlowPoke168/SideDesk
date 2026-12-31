using SideDesk.Core;

public class ContractsTests
{
    [Fact]
    public void Off_has_no_agents() => Assert.Empty(DesktopSnapshot.Off.Agents);
}
