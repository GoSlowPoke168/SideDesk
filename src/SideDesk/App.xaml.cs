using System.ComponentModel;
using System.Diagnostics;
using Microsoft.UI;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using SideDesk.Core;
using SideDesk.Core.Engine;
using SideDesk.Core.Linux;
using SideDesk.Core.Updates;
using SideDesk.Demo;
using SideDesk.Engine;
using SideDesk.Manage;
using Windows.Graphics;
using Windows.Security.Credentials;

namespace SideDesk;

public partial class App : Application
{
    readonly EventWaitHandle _show;
    readonly EventWaitHandle? _quit;
    readonly DemoOptions? _demo;
    readonly DispatcherQueue _ui = DispatcherQueue.GetForCurrentThread();
    Workspace _work = null!;
    WindowMemory _memory = null!;
    AgentNotifier? _notifier;
    Tray? _tray;
    string _data = null!;
    MainWindow _main = null!;
    readonly List<MiniWindow> _popOuts = [];
    bool _leaving, _stopping, _mainAway;

    /// <param name="quit">Set by the installer; null in the demo.</param>
    internal App(EventWaitHandle show, EventWaitHandle? quit, DemoOptions? demo)
    {
        InitializeComponent();
        (_show, _quit, _demo) = (show, quit, demo);
        if (demo is { Behind: true }) NeverActive.Start(demo.Log is { } log ? line => File.AppendAllText(log, line + Environment.NewLine) : null);
        if (demo?.Theme is { } theme) RequestedTheme = theme;
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var data = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), _demo is null ? "SideDesk" : "SideDesk demo");
        _data = data;
        _memory = new(data);
        IRecents recents;
        if (_demo is null)
        {
            var desktops = new Desktops(Path.Combine(AppContext.BaseDirectory, "engine"), new LinuxSetup(), data);
            var tasks = new TaskRunner(data);
            recents = new Recents(desktops, tasks, data);
            _work = new(desktops, tasks, new Connections(Path.Combine(AppContext.BaseDirectory, "engine", "SideDeskCli.exe")), AllowDesktopAsync);
            _notifier = new(key => { _work.Select(key); Open(); }, key => { _work.Select(key); Open(); _ = _main.TakeOverAsync(key); });
            _work.Changed += Notify;
        }
        else
        {
            var engine = new DemoEngine(_demo.Scene, _demo.Log);
            recents = engine.Recents;
            _work = new(engine, new DemoTasks(engine, _demo.Scene), new DemoConnections(_demo.Scene), () => Task.FromResult(true));
        }

        _main = new(_work, new(data), recents, data);
        _ = _main.OfferHelloAsync(async () => _demo is not null || await KeyCredentialManager.IsSupportedAsync());
        _main.PopOutWanted += PopOut;
        _main.AppWindow.Changed += (_, _) => SeeMain();
        _main.AppWindow.Closing += (_, e) => { e.Cancel = true; LeaveMain(); };
        if (_demo is null || _demo.Open.Contains("tray"))
        {
            _tray = new(WinRT.Interop.WindowNative.GetWindowHandle(_main), Open, Stop);
            _work.Changed += SayWhatIsOn;
            SayWhatIsOn();
        }
        Place(_main.AppWindow, _demo?.Size ?? (1200, 844));
        ThreadPool.RegisterWaitForSingleObject(_show, (_, _) => _ui.TryEnqueue(Open), null, Timeout.Infinite, executeOnlyOnce: false);
        if (_quit is not null) ThreadPool.RegisterWaitForSingleObject(_quit, (_, _) => _ui.TryEnqueue(CloseAll), null, Timeout.Infinite, executeOnlyOnce: true);
        StartUpdates(data);

        if (_demo is { Behind: true })
        {
            _main.AppWindow.Show(false);
            Native.SetWindowPos(WinRT.Interop.WindowNative.GetWindowHandle(_main), Native.Bottom, 0, 0, 0, 0, Native.NoMove | Native.NoSize | Native.NoActivate);
        }
        else Open();
        IdleMemory.WatchSelf();
        if (_demo is not null) _ui.TryEnqueue(DispatcherQueuePriority.Low, () => ShowParts(_demo.Open));
    }

    void StartUpdates(string data)
    {
        var demo = _demo?.Open;
        var updates = new Updates(data, Release.Number(typeof(App).Assembly.GetName().Version!.ToString())!, Path.Combine(Path.GetTempPath(), "SideDesk-update"), demo is null ? null : new DemoReleases(demo.Contains("update")));
        var news = updates.Start();
        _main.UseUpdates(updates, _demo is null ? StartSetup : null, _demo is not null || File.Exists(Path.Combine(AppContext.BaseDirectory, "unins000.exe")), news && _demo is null);
        if (demo is not null) { if (demo.Contains("update")) _ = CheckAndOffer(); return; }
        var look = _ui.CreateTimer();
        look.Interval = TimeSpan.FromSeconds(5);
        look.Tick += (_, _) => { look.Interval = TimeSpan.FromHours(1); if (updates.Due) _ = updates.CheckAsync(); };
        look.Start();

        async Task CheckAndOffer() { await updates.CheckAsync(); if (demo.Contains("offer")) await _main.OfferUpdateAsync(); }
    }

    /// <summary>The installer waits until this program has gone, and opens the new one.</summary>
    void StartSetup(string file)
    {
        using var setup = Process.Start(new ProcessStartInfo(file, $"/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /RELAUNCH=1 /WAITPID={Environment.ProcessId}") { UseShellExecute = false });
        CloseAll();
    }

    async void CloseAll()
    {
        await _main.LeaveAsync();
        foreach (var popOut in _popOuts.ToList()) popOut.Dismiss();
        Quit();
    }

    void ShowParts(string[] parts)
    {
        AgentView? Named(string name) => _work.Agents.FirstOrDefault(a => name == "own" ? a.Own : a.Tool == name);
        foreach (var name in new[] { "claude", "codex", "own" }) if (parts.Contains(name)) _work.Select(Named(name)?.Key);
        if (parts.Contains("history")) _main.ToggleHistory(true);
        if (parts.Contains("mini")) PopOut((_work.Selected ?? _work.Agents[0]).Key);
        if (parts.Contains("app")) _ = _main.OpenAppAsync(DeskSystem.Windows);
        if (parts.Contains("you") && _work.Selected is { } agent) _ = _main.TakeOverAsync(agent.Key);
        if (parts.Contains("task")) _ = _main.NewTaskAsync();
        if (parts.Contains("connect")) _ = _main.ConnectAsync(parts.Contains("connecting") ? "antigravity" : null, parts.Contains("other"));
        if (parts.Contains("stop")) _ = _main.StopAsync();
        if (parts.Contains("linux")) _ = _main.AddLinuxAsync();
        if (parts.Contains("full")) _main.ShowFull(true);
        if (parts.Contains("settings")) _main.OpenSettings();
        if (parts.Contains("news")) _ = _main.ShowNewsAsync();
        if (parts.Contains("tray")) _tray!.OpenMenu(_main.AppWindow.Position.X + 300, _main.AppWindow.Position.Y + 300, active: false);
    }


    void Open()
    {
        var window = WinRT.Interop.WindowNative.GetWindowHandle(_main);
        if (_main.AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } p) p.Restore();
        _main.Activate();
        Native.SetForegroundWindow(window);
    }

    /// <summary>Each agent can have a pop-out. The main window goes Home, and makes way when every agent has one.</summary>
    async void PopOut(string key)
    {
        if (_popOuts.Find(p => p.Key == key) is { } open) { open.AppWindow.MoveInZOrderAtTop(); return; }
        var popOut = new MiniWindow(_work, _memory, key);
        popOut.OpenWanted += () => { _work.Select(popOut.Key); Open(); popOut.Dismiss(); };
        popOut.Missing += () =>
        {
            // The last one stays, to say what became of the desktop and to show whoever comes next.
            if (_popOuts.Count > 1) { _popOuts.Remove(popOut); popOut.Dismiss(); }
            else if (_work.Agents.Count > 0) popOut.Key = _work.Agents[0].Key;
        };
        popOut.Closed += (_, _) =>
        {
            _popOuts.Remove(popOut);
            if (_popOuts.Count == 0 && !_main.AppWindow.IsVisible && _tray is null) Quit();
        };
        popOut.Appear(_popOuts.Count == 0 ? null : Beside(_popOuts[0]));
        _popOuts.Add(popOut);
        if (_work.Agents.Any(a => _popOuts.All(p => p.Key != a.Key))) { _work.Select(null); return; }
        await _main.LeaveAsync();
        _main.Minimize();
    }

    RectInt32 Beside(MiniWindow first)
    {
        var gap = (int)(12 * Native.GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(first)) / 96.0);
        return PopOutPlace.Next(DisplayArea.GetFromWindowId(first.AppWindow.Id, DisplayAreaFallback.Nearest).WorkArea, first.Place, [.. _popOuts.Select(p => p.Place)], gap);
    }

    /// <summary>A main window that comes back takes the agent it shows out of its pop-out; the others stay.</summary>
    void SeeMain()
    {
        var away = !_main.AppWindow.IsVisible || _main.Minimized;
        if (away == _mainAway) return;
        _mainAway = away;
        if (!away && _work.Selected is { } shown) _popOuts.Find(p => p.Key == shown.Key)?.Dismiss();
    }

    /// <summary>Agents keep working while SideDesk is in the tray. The demo has no icon there.</summary>
    async void LeaveMain()
    {
        if (_tray is not null && WhenClosed.Stops(_data)) { Stop(); return; }
        await _main.LeaveAsync();
        if (_tray is null && _popOuts.Count == 0) { Quit(); return; }
        _main.AppWindow.Hide();
        if (_tray is null || WhenClosed.IsKnown(_data)) return;
        _notifier?.Tell("SideDesk is still running", "Its icon is next to the clock, maybe behind the arrow there. In Settings you can choose that closing quits it.");
        try { WhenClosed.Choose(_data, stop: false); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    /// <summary>Ends SideDesk together with its desktops, unless the user keeps them.</summary>
    async void Stop()
    {
        if (_stopping) return;
        _stopping = true;
        if (_work.Agents.Count > 0) Open();
        if (await _main.TurnAllOffAsync()) CloseAll();
        else Open();
        _stopping = false;
    }

    void SayWhatIsOn()
    {
        List<string> on = [.. _work.Snapshot.Systems.Where(s => s.State == DesktopState.On).Select(s => s.Title)];
        _tray!.Say(on.Count == 0 ? "SideDesk" : $"SideDesk\n{string.Join(", ", on)} {(on.Count == 1 ? "is" : "are")} on");
    }

    async void Quit()
    {
        if (_leaving) return;
        _leaving = true;
        _main.AppWindow.Hide();
        _main.Retire();
        _work.Changed -= Notify;
        _notifier?.Dispose();
        _work.Changed -= SayWhatIsOn;
        _tray?.Dispose();
        await Task.WhenAny(_work.Engine.DisposeAsync().AsTask(), Task.Delay(3000));
        Exit();
    }

    void Notify() => _notifier!.Update(_work.Snapshot with { Agents = _work.Agents }, Native.GetForegroundWindow() == WinRT.Interop.WindowNative.GetWindowHandle(_main));

    static void Place(AppWindow window, (int Width, int Height) size)
    {
        var area = DisplayArea.GetFromWindowId(window.Id, DisplayAreaFallback.Primary).WorkArea;
        var scale = Native.GetDpiForWindow(Win32Interop.GetWindowFromWindowId(window.Id)) / 96.0;
        var width = Math.Min((int)(size.Width * scale), area.Width);
        var height = Math.Min((int)(size.Height * scale), area.Height);
        window.MoveAndResize(new RectInt32(area.X + (area.Width - width) / 2, area.Y + (area.Height - height) / 2, width, height));
    }

    /// <summary>Asks Windows to run this program once as an administrator to switch the feature on.</summary>
    static async Task<bool> AllowDesktopAsync()
    {
        try
        {
            using var process = Process.Start(new ProcessStartInfo(Environment.ProcessPath!, Program.AllowDesktopArgument) { UseShellExecute = true, Verb = "runas" });
            if (process is null) return false;
            await process.WaitForExitAsync();
            return process.ExitCode == 0;
        }
        catch (Win32Exception) { return false; }
    }
}
