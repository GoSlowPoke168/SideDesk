using System.Text.Json.Nodes;
using SideDesk.Core;
using SideDesk.Core.Engine;

public class EngineClientTests
{
    static async Task Until(Func<bool> done, int ms = 8000)
    {
        var until = Environment.TickCount64 + ms;
        while (!done()) { Assert.True(Environment.TickCount64 < until, "did not happen in time"); await Task.Delay(10); }
    }

    static Task Is(EngineClient client, DesktopState state) => Until(() => client.Current.State == state);

    // ---- states ----

    [Fact]
    public async Task Follows_a_start_from_off_to_on()
    {
        using var fake = new FakeEngine();
        await using var client = new EngineClient(fake, fake.Pipe);
        var seen = new List<DesktopState>();
        client.Changed += s => { lock (seen) seen.Add(s.State); };
        Assert.Equal(DesktopState.Off, client.Current.State);

        var go = new ManualResetEventSlim();
        fake.OnTurnOn = () => go.Wait();
        var on = client.TurnOnAsync();
        await Is(client, DesktopState.Starting);
        fake.Report = new HostReport(true, "credentials", null, 0);
        await Is(client, DesktopState.WaitingForPassword);
        fake.Report = new HostReport(true, "connecting", null, 0);
        await Is(client, DesktopState.Starting);
        fake.On();
        await Is(client, DesktopState.On);
        go.Set();
        await on;
        Assert.Equal(7, client.Current.SourceWindow);
        lock (seen) Assert.Equal([DesktopState.Starting, DesktopState.WaitingForPassword, DesktopState.Starting, DesktopState.On], seen);
    }

    [Fact]
    public async Task Logged_in_without_an_answer_is_still_starting()
    {
        using var fake = new FakeEngine { Report = new HostReport(true, "logged-in", null, 0) };
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.Starting);
    }

    [Fact]
    public async Task Says_when_the_windows_setting_is_off()
    {
        using var fake = new FakeEngine { SettingEnabled = false, OnTurnOn = () => throw new InvalidOperationException() };
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.SettingDisabled);
        await client.TurnOnAsync();
        await Is(client, DesktopState.SettingDisabled);
    }

    [Fact]
    public async Task An_error_from_an_earlier_run_is_not_a_failure()
    {
        using var fake = new FakeEngine { Report = new HostReport(false, "error", "old news", 0) };
        await using var client = new EngineClient(fake, fake.Pipe);
        await Task.Delay(700);
        Assert.Equal(DesktopState.Off, client.Current.State);
    }

    [Theory]
    [InlineData("cancelled", "The sign-in was cancelled.", DesktopState.Off, null)]
    [InlineData("wrong-password", "The logon attempt failed.", DesktopState.Failed, "That Windows password was not accepted. A PIN doesn't work here.")]
    [InlineData("lost", "An internal error has occurred.", DesktopState.Failed, "The Windows desktops could not start: An internal error has occurred.")]
    [InlineData("lost", "", DesktopState.Failed, "The Windows desktops could not start.")]
    public async Task A_start_that_fails_says_why(string problem, string detail, DesktopState state, string? error)
    {
        using var fake = new FakeEngine();
        fake.OnTurnOn = () => { fake.Report = new HostReport(false, "error", detail, 0, problem); throw new InvalidOperationException("The Windows desktops could not start."); };
        await using var client = new EngineClient(fake, fake.Pipe);
        await client.TurnOnAsync();
        await Task.Delay(100);
        await Is(client, state);
        Assert.Equal(error, client.Current.Error);
        await Task.Delay(500);
        Assert.Equal((state, error), (client.Current.State, client.Current.Error));
    }

    [Fact]
    public async Task A_failed_start_can_be_tried_again()
    {
        using var fake = new FakeEngine { OnTurnOn = () => throw new InvalidOperationException("The agent desktop didn't start.") };
        await using var client = new EngineClient(fake, fake.Pipe);
        await client.TurnOnAsync();
        await Is(client, DesktopState.Failed);
        Assert.Equal("The Windows desktops could not start.", client.Current.Error);
        fake.OnTurnOn = () => fake.On();
        await client.TurnOnAsync();
        await Is(client, DesktopState.On);
    }

    [Fact]
    public async Task A_host_that_dies_while_on_is_a_failure()
    {
        using var fake = new FakeEngine().On();
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.On);
        fake.Report = new HostReport(false, "logged-in", null, 7);
        await Is(client, DesktopState.Failed);
        Assert.Equal("The Windows desktops closed unexpectedly.", client.Current.Error);
        Assert.Equal(0, client.Current.SourceWindow);
    }

    [Fact]
    public async Task Turning_off_is_off_and_not_a_failure()
    {
        using var fake = new FakeEngine().On();
        fake.OnTurnOff = () => { Thread.Sleep(600); fake.Drop(); Thread.Sleep(600); fake.Report = new HostReport(false, "disconnected", "whatever", 7); };
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.On);
        var seen = new List<DesktopState>();
        client.Changed += s => { lock (seen) seen.Add(s.State); };
        await client.TurnOffAsync();
        await Task.Delay(700);
        lock (seen) Assert.Equal([DesktopState.Off], seen);
    }

    [Fact]
    public async Task Turned_off_from_the_tray_is_off()
    {
        using var fake = new FakeEngine().On();
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.On);
        fake.Drop();
        fake.Report = new HostReport(false, "stopped", null, 7);
        await Is(client, DesktopState.Off);
    }

    // ---- agents ----

    [Fact]
    public async Task Two_agents_of_one_name_are_told_apart()
    {
        using var fake = new FakeEngine { Layers = new JsonArray(FakeEngine.Layer("a"), FakeEngine.Layer("b")) }.On();
        await using var client = new EngineClient(fake, fake.Pipe);
        await Until(() => client.Current.Agents.Count == 2);
        Assert.Equal(["Claude Code", "Claude Code 2"], client.Current.Agents.Select(a => a.Name));
        fake.Layers = new JsonArray(FakeEngine.Layer("b"));
        await Until(() => client.Current.Agents.Count == 1);
        Assert.Equal("Claude Code 2", client.Current.Agents[0].Name);
    }

    [Fact]
    public async Task Says_nothing_when_nothing_changed()
    {
        using var fake = new FakeEngine { Layers = new JsonArray(FakeEngine.Layer("a")) }.On();
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.On);
        var changes = 0;
        client.Changed += _ => changes++;
        await Task.Delay(1300);
        Assert.Equal(0, changes);
    }

    [Fact]
    public async Task A_short_break_keeps_the_agents_and_reconnects()
    {
        using var fake = new FakeEngine { Layers = new JsonArray(FakeEngine.Layer("a")) }.On();
        await using var client = new EngineClient(fake, fake.Pipe);
        await Until(() => client.Current.Agents.Count == 1);
        var changes = new List<DesktopSnapshot>();
        client.Changed += s => { lock (changes) changes.Add(s); };
        fake.Drop();
        await Task.Delay(1200);
        fake.Layers = new JsonArray(FakeEngine.Layer("a"), FakeEngine.Layer("b", "codex"));
        fake.On();
        await Until(() => client.Current.Agents.Count == 2);
        lock (changes) Assert.All(changes, c => Assert.Equal(DesktopState.On, c.State));
        client.Send("a", new UserInput.Key("enter"));
        await Until(() => fake.Kinds.Contains("key"));
    }

    [Fact]
    public async Task A_long_silence_is_a_failure()
    {
        using var fake = new FakeEngine().On();
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.On);
        fake.Drop();
        await Until(() => client.Current.State == DesktopState.Failed, 9000);
        Assert.Equal("The Windows desktops stopped answering.", client.Current.Error);
    }

    // ---- control and input ----

    [Fact]
    public async Task Control_and_input_arrive_in_order_from_one_viewer()
    {
        using var fake = new FakeEngine().On();
        fake.Answer = q => (string?)q["action"] == "take" ? new JsonObject { ["taken"] = true } : null;
        await using var client = new EngineClient(fake, fake.Pipe);
        var take = client.TakeOverAsync("a");
        client.Send("a", new UserInput.Down(1, 2, "left"));
        client.Send("a", new UserInput.Move(3, 4));
        client.Send("a", new UserInput.Up(5, 6, "left"));
        client.Send("a", new UserInput.Click(7, 8, "right", 1, "ctrl"));
        client.Send("a", new UserInput.Key("ctrl+s"));
        client.Send("a", new UserInput.Text("hi"));
        await client.HandBackAsync("a");
        Assert.True(await take);
        Assert.Equal(["take", "down", "move", "up", "click", "key", "text", "release"], fake.Kinds);
        Assert.Single(fake.Asked.Select(q => (string?)q["viewer"]).Distinct());
        var click = fake.Asked.ElementAt(4);
        Assert.Equal((7, 8, "right", 1, "ctrl"), ((int)click["x"]!, (int)click["y"]!, (string)click["button"]!, (int)click["count"]!, (string)click["modifiers"]!));
    }

    [Fact]
    public async Task A_double_click_is_two_clicks_and_not_three()
    {
        using var fake = new FakeEngine().On();
        await using var client = new EngineClient(fake, fake.Pipe);
        client.Send("a", new UserInput.Click(1, 1, "left", 1, null));
        client.Send("a", new UserInput.Click(1, 1, "left", 2, null));
        await Until(() => fake.Kinds.Length == 2);
        Assert.Equal([(1, false), (1, true)], fake.Asked.Select(q => ((int)q["count"]!, (bool?)q["double"] == true)));
    }

    [Fact]
    public async Task Waiting_moves_are_merged_but_never_across_a_click()
    {
        using var fake = new FakeEngine().On();
        var go = new ManualResetEventSlim();
        fake.Answer = q => { if ((string?)q["kind"] == "key") go.Wait(); return null; };
        await using var client = new EngineClient(fake, fake.Pipe);
        client.Send("a", new UserInput.Key("a"));
        await Until(() => fake.Kinds.Length == 1);
        for (var i = 0; i < 500; i++) client.Send("a", new UserInput.Move(i, 0));
        client.Send("a", new UserInput.Click(1, 1, "left", 1, null));
        for (var i = 0; i < 500; i++) client.Send("a", new UserInput.Move(i, 1));
        client.Send("b", new UserInput.Move(9, 9));
        go.Set();
        await Until(() => fake.Kinds.Length == 5);
        await Task.Delay(100);
        Assert.Equal(["key", "move", "click", "move", "move"], fake.Kinds);
        Assert.Equal((499, 0), ((int)fake.Asked.ElementAt(1)["x"]!, (int)fake.Asked.ElementAt(1)["y"]!));
        Assert.Equal((499, 1), ((int)fake.Asked.ElementAt(3)["x"]!, (int)fake.Asked.ElementAt(3)["y"]!));
    }

    [Fact]
    public async Task Scrolling_says_where_and_how_far()
    {
        using var fake = new FakeEngine().On();
        await using var client = new EngineClient(fake, fake.Pipe);
        client.Send("a", new UserInput.Wheel(1, 2, "left", 3, "ctrl"));
        await Until(() => fake.Kinds.Contains("wheel"));
        var wheel = fake.Asked.Single(q => (string?)q["kind"] == "wheel");
        Assert.Equal((1, 2, "left", 3, "ctrl"), ((int)wheel["x"]!, (int)wheel["y"]!, (string)wheel["direction"]!, (int)wheel["amount"]!, (string)wheel["modifiers"]!));
    }

    [Fact]
    public async Task Long_text_is_split_without_breaking_a_character()
    {
        using var fake = new FakeEngine().On();
        await using var client = new EngineClient(fake, fake.Pipe);
        var text = new string('x', 499) + "\U0001F600" + new string('y', 10);
        client.Send("a", new UserInput.Text(text));
        await Until(() => fake.Kinds.Length == 2);
        var parts = fake.Asked.Select(q => (string)q["text"]!).ToArray();
        Assert.Equal(499, parts[0].Length);
        Assert.Equal(text, string.Concat(parts));
    }

    [Fact]
    public async Task Taking_over_can_be_refused()
    {
        using var fake = new FakeEngine().On();
        fake.Answer = q => (string?)q["action"] == "take" ? new JsonObject { ["taken"] = false, ["holder"] = "someone" } : null;
        await using var client = new EngineClient(fake, fake.Pipe);
        Assert.False(await client.TakeOverAsync("a"));
    }

    [Fact]
    public async Task Without_an_engine_control_and_input_do_not_throw()
    {
        using var fake = new FakeEngine();
        await using var client = new EngineClient(fake, fake.Pipe);
        client.Send("a", new UserInput.Key("a"));
        Assert.False(await client.TakeOverAsync("a"));
        await client.HandBackAsync("a");
        await client.DismissHelpAsync("a");
        await Assert.ThrowsAsync<IOException>(() => client.HistoryAsync("a"));
        Assert.Null(await client.StillJpegAsync("a"));
    }

    [Fact]
    public async Task Closing_gives_back_what_is_held()
    {
        using var fake = new FakeEngine().On();
        fake.Answer = q => (string?)q["action"] == "take" ? new JsonObject { ["taken"] = true } : null;
        var client = new EngineClient(fake, fake.Pipe);
        await client.TakeOverAsync("a");
        await client.TakeOverAsync("b");
        await client.HandBackAsync("b");
        await client.DisposeAsync();
        var last = fake.Asked.Last();
        Assert.Equal(["take", "take", "release", "away"], fake.Kinds);
        Assert.Equal(("a", (string?)fake.Asked.First()["viewer"]), ((string?)last["layer"], (string?)last["viewer"]));
        await client.DisposeAsync();
        Assert.Equal(4, fake.Kinds.Length);
    }

    [Fact]
    public async Task Closing_is_quick_and_gives_back_even_when_an_input_is_stuck()
    {
        using var fake = new FakeEngine().On();
        var never = new ManualResetEventSlim();
        fake.Answer = q => { if ((string?)q["kind"] == "click") never.Wait(); return (string?)q["action"] == "take" ? new JsonObject { ["taken"] = true } : null; };
        var client = new EngineClient(fake, fake.Pipe);
        await client.TakeOverAsync("a");
        for (var i = 0; i < 5; i++) client.Send("a", new UserInput.Click(1, 1, "left", 1, null));
        await Until(() => fake.Kinds.Contains("click"));
        var started = Environment.TickCount64;
        await client.DisposeAsync();
        Assert.InRange(Environment.TickCount64 - started, 0, 3000);
        Assert.Equal(["take", "click", "away"], fake.Kinds);
        never.Set();
    }

    [Fact]
    public async Task The_pointers_shape_is_passed_on()
    {
        using var fake = new FakeEngine().On();
        fake.Answer = q => (string?)q["kind"] == "move" ? new JsonObject { ["shape"] = (int)q["x"]! == 1 ? "SizeWE" : "SomethingNew" } : null;
        await using var client = new EngineClient(fake, fake.Pipe);
        var seen = new System.Collections.Concurrent.ConcurrentQueue<(string, PointerShape)>();
        client.PointerChanged += (key, shape) => seen.Enqueue((key, shape));
        client.Send("a", new UserInput.Move(1, 1));
        await Until(() => seen.Count == 1);
        client.Send("a", new UserInput.Move(2, 1));
        await Until(() => seen.Count == 2);
        Assert.Equal([("a", PointerShape.SizeWE), ("a", PointerShape.Arrow)], seen);
    }

    [Fact]
    public async Task A_held_key_does_not_pile_up_but_separate_presses_all_count()
    {
        using var fake = new FakeEngine().On();
        var first = new ManualResetEventSlim();
        fake.Answer = q => { if ((string?)q["kind"] == "down") first.Wait(); return null; };
        await using var client = new EngineClient(fake, fake.Pipe);
        client.Send("a", new UserInput.Down(1, 1, "left"));
        await Until(() => fake.Kinds.Contains("down"));
        client.Send("a", new UserInput.Key("backspace"));
        for (var i = 0; i < 20; i++) client.Send("a", new UserInput.Key("backspace", IsRepeat: true));
        client.Send("a", new UserInput.Key("backspace"));
        client.Send("a", new UserInput.Text("a"));
        client.Send("a", new UserInput.Text("b"));
        first.Set();
        await Until(() => fake.Kinds.Contains("text"));
        await Task.Delay(100);
        Assert.Equal(["down", "key", "key", "text"], fake.Kinds);
        Assert.Equal("ab", (string?)fake.Asked.Last()["text"]);
    }

    // ---- watching ----

    [Fact]
    public async Task Viewers_are_told_to_every_new_host_window()
    {
        using var fake = new FakeEngine();
        var client = new EngineClient(fake, fake.Pipe);
        client.SetViewing(100, true);
        client.SetViewing(200, true);
        client.SetViewing(200, false);
        Assert.Empty(fake.Views);
        fake.On(7);
        await Until(() => fake.Views.Count == 1);
        fake.Report = fake.Report with { Window = 8 };
        await Until(() => fake.Views.Count == 2);
        client.SetViewing(100, true);
        await client.DisposeAsync();
        Assert.Equal([(7, 100, true), (8, 100, true), (8, 100, false)], fake.Views);
    }

    [Fact]
    public async Task Reads_history_and_a_still_picture()
    {
        using var fake = new FakeEngine { Layers = new JsonArray(FakeEngine.Layer("a")) }.On();
        fake.Answer = q => (string?)q["op"] switch
        {
            "workplace.activity" => new JsonObject { ["activity"] = new JsonArray(new JsonObject { ["id"] = 1, ["at"] = 5, ["by"] = "agent", ["did"] = new JsonObject { ["do"] = "keys", ["keys"] = "enter" }, ["ok"] = true }) },
            "workplace.frame" => new JsonObject { ["jpeg"] = Convert.ToBase64String([1, 2, 3]) },
            _ => null,
        };
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.On);
        Assert.Equal("Pressed Enter", Assert.Single(await client.HistoryAsync("a")).Text);
        Assert.Equal([1, 2, 3], await client.StillJpegAsync("a"));
    }

    [Fact]
    public async Task Windows_are_listed_and_put_in_front()
    {
        using var fake = new FakeEngine().On();
        fake.Answer = q => (string?)q["op"] == "workplace.windows"
            ? new JsonObject { ["windows"] = new JsonArray(new JsonObject { ["hwnd"] = 5000000000, ["title"] = "Notes", ["program"] = @"C:\n.exe" }, new JsonObject { ["hwnd"] = 7, ["title"] = "Run" }) } : null;
        await using var client = new EngineClient(fake, fake.Pipe);
        Assert.Equal([new OpenWindow(5000000000, "Notes", @"C:\n.exe"), new OpenWindow(7, "Run", null)], await client.WindowsAsync("a"));
        client.Send("a", new UserInput.Front(7));
        for (var i = 0; i < 100 && !fake.Asked.Any(q => (string?)q["kind"] == "window"); i++) await Task.Delay(20);
        Assert.Equal(7, (long)Assert.Single(fake.Asked, q => (string?)q["kind"] == "window")["hwnd"]!);
    }

    [Fact]
    public async Task Opens_an_app_on_the_users_own_screen_and_closes_it()
    {
        using var fake = new FakeEngine { Layers = [FakeEngine.Layer("a")] }.On();
        await using var client = new EngineClient(fake, fake.Pipe);
        await Is(client, DesktopState.On);

        Assert.Null(await client.OpenAppAsync("Notes", new AppStart(@"C:\n.exe", "/a", @"C:\")));
        var asked = Assert.Single(fake.Asked);
        Assert.False(asked.ContainsKey("layer"));
        Assert.Equal((@"C:\n.exe", "/a", @"C:\"), ((string)asked["command"]!, (string)asked["args"]!, (string)asked["cwd"]!));

        var own = FakeEngine.Layer("mine", "");
        (own["own"], own["controller"], own["controlBy"], own["window"]) = (true, "user", (string)asked["viewer"]!, "a.txt - Notes");
        fake.Layers = [FakeEngine.Layer("a"), own];
        await Until(() => client.Current.Agents.Count == 2);
        var view = client.Current.Agents[1];
        Assert.Equal(("My Windows", AgentState.You, "Notes", true), (view.Name, view.State, view.Headline, view.Own));
        await client.CloseAsync("mine");
        Assert.Equal("mine", (string?)fake.Asked.Last(q => (string?)q["op"] == "workplace.close")["layer"]);
        await client.OpenAppAsync("Notes", new AppStart("n", "", null), "a");
        Assert.Equal("a", (string?)fake.Asked.Last()["layer"]);
    }

    [Fact]
    public async Task Opens_an_empty_desktop_for_the_user()
    {
        using var fake = new FakeEngine().On();
        await using var client = new EngineClient(fake, fake.Pipe);
        fake.Answer = q => (string?)q["op"] == "workplace.open" ? new JsonObject { ["layer"] = "mine" } : null;
        Assert.Equal("mine", await client.NewOwnAsync());
        var asked = Assert.Single(fake.Asked);
        Assert.Equal(("workplace.open", true, false), ((string)asked["op"]!, (bool)asked["new"]!, asked.ContainsKey("command")));

        var own = FakeEngine.Layer("mine", "");
        own["own"] = true;
        fake.Layers = [own];
        await Until(() => client.Current.Agents.Count == 1);
        Assert.Equal(("My Windows", "Your own Windows desktop"), (client.Current.Agents[0].Name, client.Current.Agents[0].Headline));
        Assert.StartsWith("Nothing is open here yet.", client.Current.Agents[0].Detail);
    }

    [Fact]
    public async Task Several_own_desktops_have_a_number_and_keep_their_names()
    {
        using var fake = new FakeEngine();
        await using var client = new EngineClient(fake, fake.Pipe, "kali-linux", "Kali Linux");
        static JsonObject Own(string key) { var own = FakeEngine.Layer(key, ""); own["own"] = true; return own; }
        fake.Layers = [Own("user-own"), Own("user-own-2"), FakeEngine.Layer("a")];
        fake.On();
        await Until(() => client.Current.Agents.Count == 3);
        Assert.Equal(["My Kali", "My Kali 2", "Claude Code on Kali"], client.Current.Agents.Select(a => a.Name));
        Assert.All(client.Current.Agents, a => Assert.Equal("kali-linux", a.System));
        fake.Layers = [Own("user-own-2")];
        await Until(() => client.Current.Agents.Count == 1);
        Assert.Equal("My Kali 2", client.Current.Agents[0].Name);
        await using var later = new EngineClient(fake, fake.Pipe, "kali-linux", "Kali Linux");
        await Until(() => later.Current.Agents.Count == 1);
        Assert.Equal("My Kali 2", later.Current.Agents[0].Name);
    }

    [Theory]
    [InlineData("regedit did not start: error 740", "Notes needs administrator rights, so it can't open on the Windows desktops.")]
    [InlineData("there is no room for another desktop: 12 are in use", "There's no room for another desktop on Windows. Close one or stop an agent first.")]
    [InlineData("another window is using it", "Another SideDesk window has control of this desktop.")]
    [InlineData("n did not start: error 5", "Notes couldn't be opened.")]
    public async Task Says_why_an_app_did_not_open(string error, string words)
    {
        using var fake = new FakeEngine().On();
        fake.Answer = q => (string?)q["op"] == "workplace.open" ? throw new Exception(error) : null;
        await using var client = new EngineClient(fake, fake.Pipe);
        Assert.Equal(words, (await Assert.ThrowsAsync<InvalidOperationException>(() => client.OpenAppAsync("Notes", new AppStart("n", "", null)))).Message);
    }

    [Fact]
    public async Task Says_when_an_app_closed_without_a_window()
    {
        using var fake = new FakeEngine().On();
        fake.Answer = q => (string?)q["op"] == "workplace.open" ? new JsonObject { ["note"] = "n has ended" } : null;
        await using var client = new EngineClient(fake, fake.Pipe);
        Assert.Equal("Notes started, but closed again before a window came.", await client.OpenAppAsync("Notes", new AppStart("n", "", null)));
    }
}
