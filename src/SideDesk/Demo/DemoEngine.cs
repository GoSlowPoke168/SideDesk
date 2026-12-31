using Microsoft.UI.Xaml;
using SideDesk.Core;
using SideDesk.Core.Engine;

namespace SideDesk.Demo;

/// <summary>
/// Stands in for the desktops: a hidden window with drawn screens, and agents that follow a script. The scenes "on" and "ubuntu" show
/// agents on Windows and Kali, "off" both turned off, "windowsonly" no Linux; "linuxfails" can't turn one on.
/// </summary>
sealed class DemoEngine : IDesktops
{
    const string Kali = "kali-linux", Nothing = "Nothing is open here yet. Use the icons at the bottom, or New for everything else.";
    public static readonly ProcessRef ClaudeProcess = new(-1, DateTime.UnixEpoch), CodexProcess = new(-2, DateTime.UnixEpoch);

    static readonly (string Text, int X, int Y)[] Steps =
    [
        ("Dragged", 1109, 368), ("Looked at the screen", 1109, 368), ("Clicked", 300, 372), ("Pressed Tab", 300, 372), ("Clicked", 1258, 136), ("Scrolled down", 850, 440),
    ];

    static readonly AgentTool[] Mixed = [.. AgentTools.All.Where(t => t.Program.Length > 0)];

    readonly string _scene;
    readonly string? _log;
    readonly DemoDesktop _desktop = new();
    readonly DispatcherTimer _clock = new() { Interval = TimeSpan.FromSeconds(2.5) };
    readonly List<AgentView> _agents = [];
    readonly Dictionary<string, List<HistoryEntry>> _history = [];
    readonly object _logGate = new();
    readonly List<DeskSystem> _systems = [new(DeskSystem.Windows, "Windows", DesktopState.On, null, DemoDesktop.FileOf(DemoScene.Empty))];
    string? _held;
    int _tick, _entry;

    public DemoEngine(string scene, string? log)
    {
        (_scene, _log, Setup, Recents) = (scene, log, new DemoLinux(scene), new(scene));
        if (scene is not ("windowsonly" or "wsl" or "restart" or "blocked" or "distro" or "packages")) AddLinux(DemoLinux.Kali);
        if (scene == "ubuntu") AddLinux(DemoLinux.Ubuntu);
        switch (scene)
        {
            case "off": Set(DeskSystem.Windows, DesktopState.Off); break;
            case "setting": Set(DeskSystem.Windows, DesktopState.SettingDisabled); break;
            case "password": Set(DeskSystem.Windows, DesktopState.WaitingForPassword); break;
            case "starting": Set(DeskSystem.Windows, DesktopState.Starting); break;
            case "failed": Set(DeskSystem.Windows, DesktopState.Failed, "That Windows password was not accepted. A PIN doesn't work here."); break;
            case "empty": break;
            case "linuxonly": Set(DeskSystem.Windows, DesktopState.Off); Set(Kali, DesktopState.On); AddOwn(Kali); break;
            case "on" or "ubuntu":
                AddClaude();
                Set(Kali, DesktopState.On);
                AddCodex("linux:kali-linux:codex", "Codex on Kali", true, Kali);
                AddOwn(Kali);
                Fill(_agents[^1].Key, "Terminal");
                Edit(_agents[^1].Key, Idle);
                break;
            default: AddAgents(); break;
        }
        _clock.Tick += (_, _) => Step();
        if (scene == "auto") _clock.Start();
        Publish();
    }

    public DesktopSnapshot Current { get; private set; } = DesktopSnapshot.Off;
    public event Action<DesktopSnapshot>? Changed;
    public event Action<string, PointerShape>? PointerChanged;

    public ILinuxSetup Setup { get; }
    public DemoRecents Recents { get; }

    public Task TurnOnAsync(CancellationToken cancel = default) => TurnOnAsync(DeskSystem.Windows, cancel);
    public Task TurnOffAsync() => TurnOffAsync(DeskSystem.Windows);

    public async Task TurnOnAsync(string system, CancellationToken cancel = default)
    {
        if (system == DeskSystem.Windows)
        {
            Set(system, DesktopState.WaitingForPassword);
            await Task.Delay(2000, cancel);
        }
        Set(system, DesktopState.Starting);
        await Task.Delay(2500, cancel);
        if (system != DeskSystem.Windows && _scene == "linuxfails") { Set(system, DesktopState.Failed, "WSL didn't answer. Try again in a moment."); return; }
        if (system == DeskSystem.Windows) AddAgents();
        Set(system, DesktopState.On);
    }

    public async Task TurnOffAsync(string system)
    {
        await Task.Delay(1500);
        if (_agents.Any(a => a.System == system && a.Key == _held)) _held = null;
        _agents.RemoveAll(a => a.System == system);
        Set(system, DesktopState.Off);
    }

    public void AddLinux(LinuxDistro distro)
    {
        if (_systems.All(s => s.Id != distro.Name)) _systems.Add(new(distro.Name, distro.Title, DesktopState.Off, null, distro.Name == Kali ? DemoDesktop.FileOf(DemoScene.LinuxEmpty) : null, distro.Name == Kali));
        Publish();
    }

    public async Task RemoveLinuxAsync(string system)
    {
        await TurnOffAsync(system);
        _systems.RemoveAll(s => s.Id == system);
        Publish();
    }

    void Set(string system, DesktopState state, string? error = null)
    {
        var index = _systems.FindIndex(s => s.Id == system);
        if (index >= 0) _systems[index] = _systems[index] with { State = state, Error = error };
        Publish();
    }

    public void SetViewing(nint viewerWindow, bool viewing) => Log($"viewing {viewing}");

    public async Task<bool> TakeOverAsync(string key)
    {
        await Task.Delay(120);
        if (_scene == "taken") return false;
        _held = key;
        Edit(key, a => a.Own ? a with { State = AgentState.You } : a with { State = AgentState.You, Headline = "You're in control", Detail = "", Help = null });
        Note(key, "Took over", true);
        Log("take " + key);
        // The engine gives control back by itself after a while without input.
        if (_scene == "timeout") _ = Task.Delay(1500).ContinueWith(_ => { _held = null; Edit(key, Idle); }, TaskScheduler.FromCurrentSynchronizationContext());
        // The worst case of a desktop that goes away: the snapshot still lists its agents.
        if (_scene == "drop") _ = Task.Delay(1500).ContinueWith(_ => Set(DeskSystem.Windows, DesktopState.Off), TaskScheduler.FromCurrentSynchronizationContext());
        return true;
    }

    public Task HandBackAsync(string key)
    {
        Log("hand back " + key);
        if (_held == key) { _held = null; Note(key, "Handed back", true); Edit(key, a => Idle(a)); }
        return Task.CompletedTask;
    }

    public Task DismissHelpAsync(string key)
    {
        Edit(key, a => Idle(a));
        return Task.CompletedTask;
    }

    public void Send(string key, UserInput input)
    {
        Log(input.ToString());
        if (input is UserInput.Front front) _windows = [.. _windows.OrderBy(w => w.Id != front.Window)];
        if (input is UserInput.Click click) Note(key, "Clicked", true);
        if (input is UserInput.Move move) PointerChanged?.Invoke(key, move.X < 400 ? PointerShape.SizeWE : move.X > 1040 ? PointerShape.Text : PointerShape.Hand);
    }

    public Task<IReadOnlyList<HistoryEntry>> HistoryAsync(string key, int count = 40) =>
        Task.FromResult<IReadOnlyList<HistoryEntry>>(_history.TryGetValue(key, out var h) ? h.AsEnumerable().Reverse().Take(count).ToList() : []);

    List<OpenWindow> _windows = [new(1, "Trail Planner", Path.Combine(Environment.SystemDirectory, "notepad.exe")), new(2, "Quarterly planning, final version 3 - Notes", null)];

    public Task<IReadOnlyList<OpenWindow>?> WindowsAsync(string key) => Task.FromResult<IReadOnlyList<OpenWindow>?>([.. _windows]);

    public Task<byte[]?> StillJpegAsync(string key, int? width = null)
    {
        var index = _agents.FindIndex(a => a.Key == key);
        return index < 0 ? Task.FromResult<byte[]?>(null) : _desktop.PictureAsync(Slot(_agents[index].Tile));
    }

    public Task<string?> OpenAppAsync(string name, AppStart app, string? key = null) => OpenAppAsync(DeskSystem.Windows, name, app, key);
    public Task<string?> OpenAppOnAsync(string system, string name, AppStart app) => OpenAppAsync(system, name, app, null);

    async Task<string?> OpenAppAsync(string system, string name, AppStart app, string? key)
    {
        Log($"open {name} on {key ?? "own of " + system}: {app}");
        if (name.Contains("Registry")) throw new InvalidOperationException($"{name} needs administrator rights, so it can't open on the Windows desktops.");
        key ??= _agents.Find(a => a.Own && a.System == system)?.Key ?? await NewOwnAsync(system);
        await Task.Delay(name.Contains("Paint") ? 7000 : 400);
        Fill(key, name);
        return null;
    }

    public Task<string> NewOwnAsync(bool full = false) => NewOwnAsync(DeskSystem.Windows, full);

    public async Task<string> NewOwnAsync(string system, bool full = false)
    {
        var on = _systems.Find(s => s.Id == system)!;
        if (on.State != DesktopState.On) throw new InvalidOperationException($"{on.Title} is off.");
        if (_agents.Count == DemoDesktop.Room) throw new InvalidOperationException($"There's no room for another desktop on {AgentWords.Short(on.Title)}. Close one or stop an agent first.");
        await Task.Delay(300);
        Log($"new own on {system} full {full}");
        return AddOwn(system);
    }

    public Task CloseAsync(string key)
    {
        if (_agents.Find(a => a.Key == key) is { } closed && _agents.Remove(closed) && closed.Own) Recents.Add(closed);
        Log($"close {key}");
        Publish();
        return Task.CompletedTask;
    }

    string AddOwn(string system)
    {
        var (first, name) = ((system == DeskSystem.Windows ? "" : $"linux:{system}:") + "user-own", AgentWords.OwnName(_systems.Find(s => s.Id == system)!.Title));
        var (key, shown) = (first, name);
        for (var n = 2; _agents.Any(a => a.Key == key); n++) (key, shown) = ($"{first}-{n}", $"{name} {n}");
        Add(key, shown, AgentState.You, $"Your own {name[3..]} desktop", Nothing, null, null, null, system == DeskSystem.Windows ? DemoScene.Empty : DemoScene.LinuxEmpty, null, system);
        _agents[^1] = _agents[^1] with { Own = true };
        Publish();
        return key;
    }

    /// <summary>An app has opened on that screen.</summary>
    void Fill(string key, string app)
    {
        if (_agents.Find(a => a.Key == key) is not { Own: true } own) return;
        _desktop.Put(Slot(own.Tile), own.Linux ? DemoScene.Terminal : DemoScene.Notes);
        Edit(key, a => a with { Headline = app, Detail = $"Only you use this one. Its apps close when you turn {(own.Linux ? AgentWords.Short(_systems.Find(s => s.Id == own.System)!.Title) : "the Windows desktops")} off." });
    }

    public ValueTask DisposeAsync()
    {
        Log("disposed");
        _clock.Stop();
        _desktop.Close();
        return ValueTask.CompletedTask;
    }

    public void Remove(ProcessRef process)
    {
        if (_agents.Find(a => a.Agent == process) is { } gone && _agents.Remove(gone)) Recents.Add(gone);
        Publish();
    }

    void AddAgents()
    {
        AddClaude();
        if (_scene is "on" or "ubuntu") return;
        AddCodex("codex", "Codex", _scene == "needs", DeskSystem.Windows);
        if (_scene == "long")
        {
            _agents[0] = _agents[0] with { State = AgentState.NeedsYou, Name = "Visual Studio Code Insiders", Headline = "Visual Studio Code Insiders is waiting for you", Detail = "Last: Opened C:\\Users\\Public\\Documents\\Quarterly planning\\Budget overview, final version 3.xlsx", Agent = null, Tool = null,
                Help = "The page asks for a code from your phone, and after that it wants to know whether this computer should be remembered. Enter the code yourself, choose whichever answer you prefer, and hand back when the overview page is open." };
        }
        if (_scene == "linux")
        {
            Set(Kali, DesktopState.On);
            Add("linux:kali-linux:claude", "Claude Code on Kali", AgentState.Working, "Claude Code on Kali is working in Terminal", "Typed 12 characters", null, new(420, 300), ClaudeProcess, DemoScene.Terminal, "claude", Kali);
        }
        if (_scene == "many") for (var i = 2; i < 12; i++) Add("a" + i, Mixed[i % Mixed.Length].Name + (i < Mixed.Length ? "" : $" {i / Mixed.Length + 1}"), (AgentState)(i % 3), "Working", "Clicked", i % 3 == 2 ? "Pick one of the two layouts." : null, null, null, i % 2 == 0 ? DemoScene.Trail : DemoScene.Notes, Mixed[i % Mixed.Length].Id);
    }

    void AddClaude()
    {
        Add("claude", "Claude Code", AgentState.Working, "Claude Code is working in Trail Planner", "Dragged", null, new(1109, 368), ClaudeProcess, DemoScene.Trail, "claude");
        foreach (var (text, i) in new[] { "Opened Trail Planner", "Clicked", "Typed 10 characters", "Looked at the screen", "Dragged" }.Select((t, i) => (t, i))) Note("claude", text, false, i - 6);
    }

    void AddCodex(string key, string name, bool needsYou, string system)
    {
        if (needsYou) Add(key, name, AgentState.NeedsYou, name + " is waiting for you", "Last: Opened the notes site", "Sign in to the notes site, then hand back.", new(720, 540), CodexProcess, DemoScene.SignIn, "codex", system);
        else Add(key, name, AgentState.Idle, name + " is idle", "Last: Looked at the screen", null, new(260, 210), CodexProcess, DemoScene.Notes, "codex", system);
        foreach (var (text, i) in new[] { "Opened the notes site", "Clicked", "Scrolled down", "Looked at the screen" }.Select((t, i) => (t, i))) Note(key, text, false, i - 9);
    }

    void Add(string key, string name, AgentState state, string headline, string detail, string? help, PointerSpot? pointer, ProcessRef? process, DemoScene scene, string? tool, string system = DeskSystem.Windows)
    {
        var slot = Enumerable.Range(0, DemoDesktop.Room).First(n => _agents.All(a => Slot(a.Tile) != n));
        _desktop.Put(slot, scene);
        _agents.Add(new(key, name, state, headline, detail, help, DemoDesktop.TileOf(slot), pointer, process, tool, Source: system == DeskSystem.Windows ? 0 : _desktop.Handle, System: system,
            Session: tool is null ? null : new("demo-" + key, key == "claude" ? @"C:\Projects\trail-planner" : @"C:\Projects\notes")));
    }

    void Step()
    {
        if (_systems[0].State != DesktopState.On || _agents.Count == 0) return;
        _tick++;
        var step = Steps[_tick % Steps.Length];
        if (_held != "claude")
        {
            Edit("claude", a => a with { State = AgentState.Working, Headline = "Claude Code is working in Trail Planner", Detail = step.Text, Pointer = new(step.X, step.Y) });
            Note("claude", step.Text, false);
        }
        if (_tick == 6 && _held != "codex")
        {
            _desktop.Put(1, DemoScene.SignIn);
            Edit("codex", a => a with { State = AgentState.NeedsYou, Headline = "Codex is waiting for you", Detail = "Last: Opened the notes site", Help = "Sign in to the notes site, then hand back." });
        }
    }

    static AgentView Idle(AgentView a) => a.Own ? a with { State = AgentState.Idle } : a with { State = AgentState.Idle, Headline = a.Name + " is idle", Detail = "Last: Looked at the screen", Help = null };

    static int Slot(Tile tile) => tile.X / 1560 + tile.Y / 1020 * 4;

    void Edit(string key, Func<AgentView, AgentView> change)
    {
        var index = _agents.FindIndex(a => a.Key == key);
        if (index < 0) return;
        _agents[index] = change(_agents[index]);
        Publish();
    }

    void Note(string key, string text, bool byUser, int minutes = 0)
    {
        if (!_history.TryGetValue(key, out var list)) _history[key] = list = [];
        list.Add(new(++_entry, DateTimeOffset.Now.AddMinutes(minutes), text, byUser, false));
    }

    void Publish()
    {
        var windows = _systems[0];
        Current = new(windows.State, windows.Error, windows.State == DesktopState.On ? _desktop.Handle : 0, [.. _agents]) { Systems = [.. _systems] };
        var now = Current;
        Task.Run(() => Changed?.Invoke(now));
    }

    void Log(string line)
    {
        if (_log is not null) lock (_logGate) File.AppendAllText(_log, line + Environment.NewLine);
    }
}
