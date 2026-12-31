using SideDesk.Core;

namespace SideDesk.Tests;

public sealed class WhenClosedTests : IDisposable
{
    readonly string _folder = Path.Combine(Path.GetTempPath(), "sidedesk-closing-" + Guid.NewGuid().ToString("N"));

    public void Dispose() { if (Directory.Exists(_folder)) Directory.Delete(_folder, true); }

    [Fact]
    public void Stays_in_the_tray_until_the_user_chooses_otherwise()
    {
        Assert.False(WhenClosed.Stops(_folder));
        Assert.False(WhenClosed.IsKnown(_folder));
        WhenClosed.Choose(_folder, stop: true);
        Assert.True(WhenClosed.Stops(_folder));
        WhenClosed.Choose(_folder, stop: false);
        Assert.False(WhenClosed.Stops(_folder));
        Assert.True(WhenClosed.IsKnown(_folder));
    }
}
