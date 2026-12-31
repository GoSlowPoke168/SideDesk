using System.Collections.Concurrent;
using System.Text.Json.Nodes;
using SideDesk.Core;
using SideDesk.Core.Engine;

public sealed class DesktopsTests : IAsyncDisposable
{
    static readonly LinuxDistro Kali = new("kali-linux", "Kali Linux", true, [], true), Ubuntu = new("Ubuntu", "Ubuntu 24.04", false, [], true);

    readonly string _folder = Directory.CreateTempSubdirectory("sidedesk-test-").FullName;
    readonly FakeEngine _windows = new();
    readonly ConcurrentDictionary<string, FakeEngine> _linux = [];
    readonly List<Desktops> _made = [];

    static async Task Until(Func<bool> done) { for (var i = 0; i < 200 && !done(); i++) await Task.Delay(20); Assert.True(done()); }

    FakeEngine Engine(string name) => _linux.GetOrAdd(name, _ => new());

    Desktops New(params string[] running)
    {
        var all = new Desktops(new EngineClient(_windows, _windows.Pipe), null!, _folder, (name, title) => new EngineClient(Engine(name), Engine(name).Pipe, name, title), running, name => $"Title of {name}");
        _made.Add(all);
        return all;
    }

    public async ValueTask DisposeAsync()
    {
        foreach (var all in _made) await all.DisposeAsync();
        _windows.Dispose();
        foreach (var engine in _linux.Values) engine.Dispose();
        Directory.Delete(_folder, true);
    }

    static (string, DesktopState)[] Systems(IEngine all) => [.. all.Current.Systems.Select(s => (s.Title, s.State))];

    [Fact]
    public async Task Windows_and_each_added_Linux_have_a_state_of_their_own()
    {
        var all = New();
        Assert.Equal([("Windows", DesktopState.Off)], Systems(all));
        all.AddLinux(Kali);
        all.AddLinux(Ubuntu);
        all.AddLinux(Kali with { Name = "KALI-LINUX" });
        Engine("kali-linux").Layers = [FakeEngine.Layer("a")];
        Engine("kali-linux").On(9);
        Engine("Ubuntu").Report = new HostReport(true, "starting", null, 0);
        await Until(() => all.Current.Systems[2].State == DesktopState.Starting && all.Current.Agents.Count == 1);
        Assert.Equal([("Windows", DesktopState.Off), ("Kali Linux", DesktopState.On), ("Ubuntu 24.04", DesktopState.Starting)], Systems(all));
        Assert.Equal(DesktopState.Off, all.Current.State);
        var agent = all.Current.Agents[0];
        Assert.Equal(("linux:kali-linux:a", "Claude Code on Kali", (nint)9, "kali-linux", true), (agent.Key, agent.Name, agent.Source, agent.System, agent.Linux));
    }

    [Fact]
    public async Task Says_which_Linux_can_have_a_taskbar_and_remembers_it()
    {
        var all = New("kali-linux", "Ubuntu");
        Assert.All(all.Current.Systems, s => Assert.False(s.CanBeFull));
        File.WriteAllText(Path.Combine(_folder, "linux-kali-linux.json"), """{"pid":1,"state":"logged-in","full":true}""");
        Engine("kali-linux").On();
        await Until(() => all.Current.Systems[1].CanBeFull);
        Assert.Equal([false, true, false], New().Current.Systems.Select(s => s.CanBeFull));
    }

    [Fact]
    public async Task One_agent_can_have_a_screen_on_each_and_everything_goes_to_the_right_one()
    {
        var all = New("kali-linux", "Ubuntu");
        _windows.Layers = Engine("kali-linux").Layers = Engine("Ubuntu").Layers = [];
        _windows.Layers = [FakeEngine.Layer("a")];
        Engine("kali-linux").Layers = [FakeEngine.Layer("a")];
        Engine("Ubuntu").Layers = [FakeEngine.Layer("a")];
        _windows.On(7); Engine("kali-linux").On(9); Engine("Ubuntu").On(11);
        await Until(() => all.Current.Agents.Count == 3);
        Assert.Equal(["a", "linux:kali-linux:a", "linux:Ubuntu:a"], all.Current.Agents.Select(a => a.Key));

        await all.CloseAsync("linux:Ubuntu:a");
        await all.TakeOverAsync("linux:Ubuntu:a");
        await all.WindowsAsync("linux:Ubuntu:a");
        Assert.Empty(_windows.Asked);
        Assert.Empty(Engine("kali-linux").Asked);
        Assert.Equal(["a", "a", "a"], Engine("Ubuntu").Asked.Select(q => (string?)q["layer"]));
        await all.WindowsAsync("a");
        Assert.Equal("a", (string?)Assert.Single(_windows.Asked)["layer"]);
    }

    [Fact]
    public async Task A_system_can_be_named_for_turning_on_and_for_opening()
    {
        var all = New("kali-linux", "Ubuntu");
        var on = new List<string>();
        _windows.OnTurnOn = () => on.Add("windows");
        Engine("Ubuntu").OnTurnOn = () => { on.Add("Ubuntu"); Engine("Ubuntu").On(); };
        await all.TurnOnAsync("Ubuntu");
        await all.TurnOnAsync(DeskSystem.Windows);
        Assert.Equal(["Ubuntu", "windows"], on);

        Engine("Ubuntu").Answer = q => (string?)q["op"] == "workplace.open" ? new JsonObject { ["layer"] = "user-own-2" } : null;
        Assert.Equal("linux:Ubuntu:user-own-2", await all.NewOwnAsync("ubuntu"));
        await all.OpenAppOnAsync("Ubuntu", "Files", new AppStart("thunar", "", null));
        Assert.Equal([null, "thunar"], Engine("Ubuntu").Asked.Select(q => (string?)q["command"]));
        Assert.Empty(_windows.Asked);
        _windows.On();
        await all.OpenAppAsync("Notes", new AppStart("n.exe", "", null));
        Assert.Equal("n.exe", (string?)Assert.Single(_windows.Asked)["command"]);
    }

    [Fact]
    public async Task Remembers_what_was_added_and_forgets_what_was_removed()
    {
        var all = New();
        all.AddLinux(Kali);
        all.AddLinux(Ubuntu);
        Assert.Equal(["Windows", "Kali Linux", "Ubuntu 24.04"], New().Current.Systems.Select(s => s.Title));

        var off = 0;
        Engine("kali-linux").OnTurnOff = () => off++;
        await all.RemoveLinuxAsync("kali-linux");
        Assert.Equal(1, off);
        Assert.Equal(["Windows", "Ubuntu 24.04"], all.Current.Systems.Select(s => s.Title));
        Assert.Equal(["Windows", "Ubuntu 24.04"], New().Current.Systems.Select(s => s.Title));
        // The app can be a moment behind.
        Assert.False(await all.TakeOverAsync("linux:kali-linux:a"));

        all.AddLinux(Kali);
        Assert.Equal(["Windows", "Ubuntu 24.04", "Kali Linux"], all.Current.Systems.Select(s => s.Title));
    }

    [Fact]
    public void Takes_over_the_one_name_of_the_first_version_and_whatever_is_on()
    {
        File.WriteAllText(Path.Combine(_folder, "linux.txt"), "kali-linux");
        Assert.Equal(["Windows", "Title of kali-linux", "Title of Ubuntu"], New("Ubuntu", "Kali-Linux").Current.Systems.Select(s => s.Title));
        Assert.Equal("kali-linux\tTitle of kali-linux\r\nUbuntu\tTitle of Ubuntu\r\n", File.ReadAllText(Path.Combine(_folder, "linux.txt")));
    }

    [Fact]
    public async Task A_viewer_also_sees_what_is_added_later()
    {
        var all = New();
        all.SetViewing(5, true);
        all.AddLinux(Kali);
        Engine("kali-linux").On(9);
        await Until(() => !Engine("kali-linux").Views.IsEmpty);
        Assert.Equal(((nint)9, (nint)5, true), Engine("kali-linux").Views.First());
    }

    [Fact]
    public async Task A_viewer_sees_every_system_that_is_on()
    {
        var all = New("kali-linux", "Ubuntu");
        _windows.On(7); Engine("kali-linux").On(9); Engine("Ubuntu").On(11);
        await Until(() => all.Current.Systems.All(s => s.State == DesktopState.On));
        all.SetViewing(5, true);
        all.SetViewing(5, false);
        foreach (var (engine, window) in new[] { (_windows, 7), (Engine("kali-linux"), 9), (Engine("Ubuntu"), 11) })
            Assert.Equal([((nint)window, (nint)5, true), ((nint)window, (nint)5, false)], engine.Views);
    }

    [Fact]
    public async Task An_app_opens_on_the_own_screen_that_was_named()
    {
        var all = New("kali-linux");
        _windows.On(); Engine("kali-linux").On();
        await all.OpenAppAsync("Notes", new AppStart("n.exe", "", null), "user-own-2");
        await all.OpenAppAsync("Files", new AppStart("thunar", "", null), "linux:kali-linux:user-own-3");
        Assert.Equal("user-own-2", (string?)Assert.Single(_windows.Asked)["layer"]);
        Assert.Equal("user-own-3", (string?)Assert.Single(Engine("kali-linux").Asked)["layer"]);
    }

    [Fact]
    public async Task Tells_when_a_wallpaper_comes()
    {
        var all = New("kali-linux");
        string? told = null;
        all.Changed += now => told = now.Systems[1].Wallpaper;
        Assert.Null(all.Current.Systems[1].Wallpaper);
        var file = Path.Combine(_folder, "linux-kali-linux.jpg");
        File.WriteAllText(file + ".tmp", "");
        File.Move(file + ".tmp", file);
        await Until(() => told is not null);
        Assert.Equal(file, told);
    }
}
