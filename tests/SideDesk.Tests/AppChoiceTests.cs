using SideDesk.Core;

public sealed class AppChoiceTests : IDisposable
{
    readonly string _folder = Directory.CreateTempSubdirectory("sidedesk test ").FullName;

    public void Dispose() => Directory.Delete(_folder, true);

    string Make(string name) { var file = Path.Combine(_folder, name); File.WriteAllText(file, ""); return file; }

    static AppChoice? Typed(string text) => AppChoice.Typed(text, _ => null);

    [Fact]
    public void Opens_a_program_by_its_path_with_or_without_quotes_and_arguments()
    {
        var exe = Make("my tool.exe");
        foreach (var text in new[] { exe, $"  \"{exe}\" ", exe[..^4] }) Assert.Equal(new AppChoice("my tool.exe", exe, new(exe, "", _folder), exe), Typed(text));
        foreach (var text in new[] { exe + " --a b", $"\"{exe}\" --a b" }) Assert.Equal(new AppStart(exe, "--a b", _folder), Typed(text)!.Start);
    }

    [Fact]
    public void Opens_folders_documents_and_scripts()
    {
        Assert.Equal(new AppStart(_folder, "", null), Typed(_folder)!.Start);
        var note = Make("a.txt");
        Assert.Equal(new AppStart(note, "", _folder), Typed(note)!.Start);
        var script = Make("run it.bat");
        Assert.Equal(new AppStart(script, "x", _folder), Typed(script + " x")!.Start);
    }

    [Fact]
    public void Follows_a_shortcut_to_its_program()
    {
        var (exe, link) = (Make("t.exe"), Make("Tool.lnk"));
        var choice = AppChoice.Typed(link, _ => (exe, "--p"))!;
        Assert.Equal(("Tool", new AppStart(exe, "--p", _folder)), (choice.Name, choice.Start));
        Assert.Equal(link, Typed(link)!.Start.Command);
    }

    [Fact]
    public void Finds_commands_like_the_run_box()
    {
        var system = Environment.GetFolderPath(Environment.SpecialFolder.System);
        Assert.Equal(Path.Combine(system, "cmd.exe"), Typed("cmd")!.Start.Command, ignoreCase: true);
        Assert.Equal("/k dir", Typed("cmd /k dir")!.Start.Args);
        Assert.Equal(Path.Combine(system, "services.msc"), Typed("services.msc")!.Start.Command, ignoreCase: true);
        Assert.Equal(system, Typed(@"%SystemRoot%\System32")!.Start.Command, ignoreCase: true);
    }

    [Theory]
    [InlineData("https://example.com", "Website")]
    [InlineData("ms-settings:display", "Part of Windows")]
    public void Opens_addresses(string text, string detail) => Assert.Equal((text, detail), (Typed(text)!.Start.Command, Typed(text)!.Detail));

    [Theory]
    [InlineData("")]
    [InlineData("  ")]
    [InlineData("\"")]
    [InlineData(".")]
    [InlineData("..")]
    [InlineData("no such program zz")]
    [InlineData(@"C:\no such\file.exe")]
    [InlineData(@"C:")]
    [InlineData(@"\")]
    [InlineData("a<b>|?*")]
    [InlineData("mailto:a@example.com")]
    public void Offers_nothing_for_anything_else(string text) => Assert.Null(Typed(text));
}
