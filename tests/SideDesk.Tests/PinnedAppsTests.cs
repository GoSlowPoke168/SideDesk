using SideDesk.Core;

public sealed class PinnedAppsTests : IDisposable
{
    readonly string _folder = Path.Combine(Path.GetTempPath(), "sidedesk-icons-" + Guid.NewGuid());
    static readonly AppChoice Tool = new("Tool", @"C:\t.exe", new(@"C:\t.exe", "--a", @"C:\"));

    public void Dispose() { if (Directory.Exists(_folder)) Directory.Delete(_folder, true); }

    PinnedApps Open() => new(_folder);

    string[] Names() => [.. Open().All.Select(a => a.Name)];

    [Fact]
    public void Starts_with_the_usual_ones_that_are_on_this_pc()
    {
        Assert.Equal(["File Explorer", "Default browser", "PowerShell", "Command Prompt", "Settings"], Names());
        Assert.All(Open().All.Where(a => a.Start.Command.EndsWith(".exe")), a => Assert.True(File.Exists(a.Start.Command) && Directory.Exists(a.Start.Folder)));
    }

    [Fact]
    public void Remembers_what_was_added_moved_and_removed()
    {
        var pins = Open();
        pins.Add(Tool);
        pins.Add(Tool with { Name = "Again" });
        pins.Move(Tool, -1);
        pins.Move(Open().All[0], -1);
        pins.Remove(PinnedApps.Browser);
        Assert.Equal(["File Explorer", "PowerShell", "Command Prompt", "Tool", "Settings"], Names());
        Assert.Equal(Tool, Open().All[3]);
        pins.Add(PinnedApps.Browser);
        Assert.Equal(PinnedApps.Browser, Open().All[^1]);
    }

    [Fact]
    public void Can_be_empty()
    {
        var pins = Open();
        foreach (var app in pins.All.ToList()) pins.Remove(app);
        Assert.Empty(Names());
    }

    [Theory]
    [InlineData("not json", 5)]
    [InlineData("null", 5)]
    [InlineData("[null, {}, { \"Name\": \"x\" }]", 0)]
    public void A_damaged_file_or_entry_is_skipped(string text, int left)
    {
        Directory.CreateDirectory(_folder);
        File.WriteAllText(Path.Combine(_folder, "icons.json"), text);
        Assert.Equal(left, Names().Length);
    }
}
