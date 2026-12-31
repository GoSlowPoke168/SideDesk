using System.Diagnostics;
using System.Text.Json.Nodes;
using SideDesk.Core;
using SideDesk.Core.Engine;

namespace SideDesk.Tests.Tasks;

public sealed class RecentsTests : IAsyncDisposable
{
    readonly Dummy _dummy = new();
    readonly string _data = Directory.CreateTempSubdirectory("sidedesk-test-").FullName;
    readonly FakeEngine _windows = new(), _kali = new();
    readonly List<Desktops> _made = [];
    TaskRunner? _runner;
    Desktops _desktops = null!;

    TaskRunner Runner => _runner ??= _dummy.Runner();

    async Task<Recents> New()
    {
        _desktops = new Desktops(new EngineClient(_windows, _windows.Pipe), null!, _data, (name, title) => new EngineClient(_kali, _kali.Pipe, name, title), ["kali-linux"], _ => "Kali Linux");
        _made.Add(_desktops);
        var recents = new Recents(_desktops, Runner, _data);
        await _desktops.LookAgain();
        return recents;
    }

    public async ValueTask DisposeAsync()
    {
        foreach (var desktops in _made) await desktops.DisposeAsync();
        _windows.Dispose();
        _kali.Dispose();
        _dummy.Dispose();
        Directory.Delete(_data, true);
    }

    static async Task Until(Func<bool> done) { for (var i = 0; i < 250 && !done(); i++) await Task.Delay(20); Assert.True(done()); }

    string Saved
    {
        get
        {
            // Without FileShare.Delete, reading would keep the app from replacing the file.
            try { using var reader = new StreamReader(new FileStream(Path.Combine(_data, "recent.json"), FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)); return reader.ReadToEnd(); }
            catch (IOException) { return ""; }
        }
    }

    static JsonObject Chat(ProcessRef agent, string? id, string folder, string key = "a", string label = "claude-code")
    {
        var layer = FakeEngine.Layer(key, label);
        (layer["agentPid"], layer["agentStarted"], layer["agentChat"], layer["agentFolder"]) = (agent.Id, agent.StartedUtc.Ticks, id, folder);
        return layer;
    }

    static JsonObject Own(string key = "user-own") { var layer = FakeEngine.Layer(key, ""); layer["own"] = true; return layer; }

    static void Kill(ProcessRef agent) { using var process = Process.GetProcessById(agent.Id); process.Kill(); process.WaitForExit(); }

    AgentTask Start(string prompt, string tool = "claude") => Runner.Start(AgentTools.ById(tool)!, _dummy.Folder("project " + tool), prompt);

    // ---- chats ----

    [Fact]
    public async Task A_chat_is_listed_once_its_agent_is_gone_and_not_when_only_its_screen_is()
    {
        var recents = await New();
        var task = Start("\n  Check that Pause works.  \nSecond line, which is private.");
        _windows.Layers = [Chat(task.Process, "s-1", task.Folder)];
        _windows.On();
        await Until(() => Saved.Contains("s-1"));
        _windows.Layers = [];
        await Until(() => _desktops.Current.Agents.Count == 0);
        Assert.Empty(recents.Closed);

        var told = 0;
        recents.Changed += () => told++;
        Kill(task.Process);
        // The end of its task can be told before the end of its process.
        await Until(() => told > 0);
        var closed = Assert.Single(recents.Closed);
        Assert.Equal(("Claude Code", "claude", new AgentSession("s-1", task.Folder), "", "Check that Pause works."), (closed.Name, closed.Tool, closed.Session, closed.System, closed.Title));
        Assert.DoesNotContain("private", Saved);
        Assert.Equal(recents.Closed.Select(c => c.Id), (await New()).Closed.Select(c => c.Id));
    }

    [Fact]
    public async Task A_chat_that_is_open_again_is_not_listed_and_stays_one_entry()
    {
        var recents = await New();
        var first = Start("Do it");
        _kali.Layers = [Chat(first.Process, "s-1", first.Folder)];
        _kali.On();
        await Until(() => Saved.Contains("s-1"));
        _dummy.Running(first.Folder);
        Kill(first.Process);
        // The stand-in for the tool ends when its files are there already.
        foreach (var file in Directory.GetFiles(first.Folder)) File.Delete(file);
        await Until(() => recents.Closed.Count == 1);
        Assert.Equal(("Claude Code on Kali", "kali-linux"), (recents.Closed[0].Name, recents.Closed[0].System));
        var id = recents.Closed[0].Id;

        // Already before it has a screen, or it would be opened twice.
        var second = Runner.Resume(AgentTools.ById("claude")!, recents.Closed[0].Session!);
        Assert.Empty(recents.Closed);
        _kali.Layers = [Chat(second.Process, "s-1", first.Folder)];
        await Until(() => Saved.Contains($"\"Id\":{second.Process.Id}"));
        Kill(second.Process);
        await Until(() => recents.Closed.Count == 1);
        Assert.Equal((id, "Do it"), (recents.Closed[0].Id, recents.Closed[0].Title));
    }

    [Fact]
    public async Task An_agent_that_starts_a_new_chat_is_listed_with_that_one()
    {
        var recents = await New();
        var task = Start("");
        _windows.Layers = [Chat(task.Process, "s-1", task.Folder)];
        _windows.On();
        await Until(() => Saved.Contains("s-1"));
        _windows.Layers = [Chat(task.Process, "s-2", task.Folder)];
        await Until(() => Saved.Contains("s-2"));
        Kill(task.Process);
        await Until(() => recents.Closed.Count == 1);
        Assert.Equal(("s-2", Path.GetFileName(task.Folder)), (recents.Closed[0].Session!.Id, recents.Closed[0].Title));
    }

    [Fact]
    public async Task Without_an_id_only_a_tool_with_a_list_to_pick_from_is_listed()
    {
        var recents = await New();
        var (codex, other) = (Start("", "codex"), Start("", "antigravity"));
        _windows.Layers = [Chat(codex.Process, null, codex.Folder, "a", "codex-mcp-client"), Chat(other.Process, null, other.Folder, "b", "antigravity")];
        _windows.On();
        await Until(() => Saved.Contains("antigravity") && Saved.Contains("codex"));
        Kill(codex.Process);
        Kill(other.Process);
        await Until(() => recents.Closed.Count == 1 && !Saved.Contains("antigravity"));
        Assert.Equal(new AgentSession(null, codex.Folder), recents.Closed[0].Session);
    }

    // ---- desktops of the user's own ----

    void AnswerOpen(FakeEngine engine, string key = "user-own") => engine.Answer = q =>
    {
        if ((string?)q["op"] != "workplace.open") return null;
        var layer = (string?)q["layer"] ?? key;
        if (!engine.Layers.Any(l => (string?)l!["key"] == layer)) engine.Layers = [.. engine.Layers.Select(l => l!.DeepClone()), Own(layer)];
        return new JsonObject { ["layer"] = layer, ["note"] = null };
    };

    [Fact]
    public async Task A_closed_desktop_is_listed_with_the_apps_the_user_opened()
    {
        var recents = await New();
        AnswerOpen(_kali, "user-own-2");
        _kali.On();
        await Until(() => _desktops.Current.Systems[1].State == DesktopState.On);
        var key = await _desktops.NewOwnAsync("kali-linux", full: true);
        // Before the app has seen the new desktop.
        foreach (var name in new[] { "Firefox", "Files", "Firefox" }) await _desktops.OpenAppAsync(name, new AppStart(name.ToLowerInvariant(), "", null), key);
        await Until(() => _desktops.Current.Agents.Count == 1);
        Assert.Empty(recents.Closed);
        _kali.Layers = [];
        await Until(() => recents.Closed.Count == 1);
        var closed = recents.Closed[0];
        Assert.Equal(("My Kali 2", null, null, "kali-linux", "Firefox, Files", true), (closed.Name, closed.Tool, closed.Session, closed.System, closed.Title, closed.Full));
        Assert.Equal(["firefox", "files"], closed.Apps.Select(a => a.Start.Command));

        // The same key is another desktop now.
        await _desktops.NewOwnAsync("kali-linux");
        await _desktops.OpenAppAsync("Paint", new AppStart("paint", "", null), key);
        await Until(() => _desktops.Current.Agents.Count == 1);
        Assert.Equal(closed.Id, Assert.Single(recents.Closed).Id);
        _kali.Layers = [];
        await Until(() => recents.Closed.Count == 2);
        Assert.Equal(["Paint", "Firefox, Files"], recents.Closed.Select(c => c.Title));
        Assert.False(recents.Closed[0].Full);
    }

    [Fact]
    public async Task A_full_desktop_is_listed_also_when_only_its_own_menu_was_used()
    {
        var recents = await New();
        AnswerOpen(_kali);
        _kali.On();
        await Until(() => _desktops.Current.Systems[1].State == DesktopState.On);
        await _desktops.NewOwnAsync("kali-linux", full: true);
        await Until(() => _desktops.Current.Agents.Count == 1);
        await Task.Delay(500);
        var before = DateTimeOffset.Now;
        _kali.Layers = [];
        await Until(() => recents.Closed.Count == 1);
        Assert.Equal(("My Kali", "Full desktop", true, 0), (recents.Closed[0].Name, recents.Closed[0].Title, recents.Closed[0].Full, recents.Closed[0].Apps.Count));
        Assert.True(recents.Closed[0].LastUsed >= before);
    }

    [Fact]
    public async Task Neither_an_empty_desktop_nor_what_is_opened_on_an_agents_screen_is_listed()
    {
        var recents = await New();
        AnswerOpen(_windows);
        _windows.Layers = [FakeEngine.Layer("a")];
        _windows.On();
        await Until(() => _desktops.Current.Agents.Count == 1);
        await _desktops.OpenAppAsync("Notepad", new AppStart(@"C:\Windows\notepad.exe", "", null), "a");
        await _desktops.NewOwnAsync();
        await Until(() => _desktops.Current.Agents.Count == 2);
        _windows.Layers = [];
        await Until(() => _desktops.Current.Agents.Count == 0);
        await Until(() => Saved == "[]");
        Assert.Empty(recents.Closed);
    }

    [Fact]
    public async Task A_desktop_that_stayed_open_while_the_app_was_closed_keeps_its_apps()
    {
        await New();
        AnswerOpen(_windows);
        _windows.On();
        await Until(() => _desktops.Current.State == DesktopState.On);
        await _desktops.OpenAppAsync("Notepad", new AppStart(@"C:\Windows\notepad.exe", "", null));
        await _desktops.OpenAppAsync("Web", new AppStart("https://example.com", "", null));
        await _desktops.DisposeAsync();

        var recents = await New();
        await Until(() => _desktops.Current.Agents.Count == 1);
        Assert.Empty(recents.Closed);
        await _desktops.DisposeAsync();

        // Closed meanwhile, with the whole desktop.
        _windows.Report = new HostReport(false, null, null, 0);
        recents = await New();
        await Until(() => recents.Closed.Count == 1);
        Assert.Equal([("Notepad", @"C:\Windows\notepad.exe"), ("Web", "")], recents.Closed[0].Apps.Select(a => (a.Name, a.Place)));
    }

    [Fact]
    public async Task At_most_ten_newest_first_and_they_can_be_removed()
    {
        var recents = await New();
        AnswerOpen(_windows);
        _windows.On();
        await Until(() => _desktops.Current.State == DesktopState.On);
        for (var i = 1; i <= 12; i++)
        {
            await _desktops.NewOwnAsync();
            await _desktops.OpenAppAsync("App " + i, new AppStart("a.exe", "", null), "user-own");
        }
        _windows.Layers = [];
        await Until(() => recents.Closed.FirstOrDefault()?.Title == "App 12");
        Assert.Equal(Enumerable.Range(3, 10).Reverse().Select(i => "App " + i), recents.Closed.Select(c => c.Title));
        recents.Remove(recents.Closed[0].Id);
        Assert.Equal("App 11", recents.Closed[0].Title);
        recents.Clear();
        Assert.Empty(recents.Closed);
        Assert.Equal("[]", Saved);
    }

    [Theory]
    [InlineData("")]
    [InlineData("{}")]
    [InlineData("""[null,{"Desk":null},{"Desk":{"Name":"x"}},{"Desk":{"Name":"x","System":"","Title":"","Apps":[]}}]""")]
    public async Task A_damaged_file_is_as_empty(string text)
    {
        File.WriteAllText(Path.Combine(_data, "recent.json"), text);
        Assert.Empty((await New()).Closed);
    }
}
