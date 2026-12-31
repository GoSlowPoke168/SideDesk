using System.Collections.Concurrent;
using SideDesk.Core.Linux;
using SideDesk.Engine;

namespace SideDesk.Core.Engine;

/// <summary>The Windows and all Linux desktops as one. The state is that of Windows; Linux screens are listed whatever it is.</summary>
public sealed class Desktops : IDesktops
{
    /// <summary>In front of the name of the Linux and the key there, because one agent can have a screen on each under the same key.</summary>
    const string Prefix = "linux:";
    static readonly string WindowsWallpaper = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"Microsoft\Windows\Themes\TranscodedWallpaper");

    static readonly EngineLink Link = new();

    sealed record Linux(string Name, string Title, EngineClient Engine) { public bool CanBeFull { get; set; } }

    readonly EngineClient _windows;
    readonly LinuxList _list;
    readonly string _folder;
    readonly Func<string, string, EngineClient> _open;
    readonly FileSystemWatcher _wallpapers;
    readonly object _gate = new(), _telling = new();
    readonly HashSet<nint> _viewers = [];
    volatile IReadOnlyList<Linux> _linux = [];
    /// <summary>Also of a Linux that was removed, because the app may still hold a key of it.</summary>
    readonly ConcurrentDictionary<string, EngineClient> _engines = new(StringComparer.OrdinalIgnoreCase);

    public Desktops(string engineDir, ILinuxSetup setup, string folder)
        : this(new EngineClient(engineDir), setup, folder, (name, title) => new EngineClient(new LinuxHost(engineDir, name), Link.LinuxPipe(name), name, title), [.. Link.RunningLinux().Select(l => l.Distro!)], TitleOf) { }

    /// <param name="running">Each Linux whose engine is on already, for example because the app was closed meanwhile.</param>
    internal Desktops(EngineClient windows, ILinuxSetup setup, string folder, Func<string, string, EngineClient> open, IReadOnlyList<string> running, Func<string, string> titleOf)
    {
        (_windows, Setup, _folder, _list, _open) = (windows, setup, folder, new(folder), open);
        windows.Changed += _ => Tell();
        windows.PointerChanged += (key, shape) => PointerChanged?.Invoke(key, shape);
        windows.Opened += (key, app, full) => Opened?.Invoke(DeskSystem.Windows, key, app, full);
        var kept = _list.Read();
        foreach (var (name, title) in kept) Add(name, title ?? titleOf(name));
        foreach (var name in running) Add(name, titleOf(name));
        Directory.CreateDirectory(folder);
        if (!kept.SequenceEqual(_linux.Select(l => (l.Name, (string?)l.Title))))
            try { Keep(); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        _wallpapers = new(folder, "linux-*.jpg") { EnableRaisingEvents = true };
        _wallpapers.Created += (_, _) => Tell();
        _wallpapers.Renamed += (_, _) => Tell();
    }

    static string TitleOf(string name) => LinuxCheck.Look(WslFacts.Read(), null).Distros.FirstOrDefault(d => LinuxCheck.Same(d.Name, name))?.Title ?? name;

    public event Action<DesktopSnapshot>? Changed;
    public event Action<string, PointerShape>? PointerChanged;

    /// <summary>As <see cref="EngineClient.Opened"/>, after the id of the system.</summary>
    internal event Action<string, string, AppChoice?, bool>? Opened;
    internal Task LookAgain() => Task.WhenAll(_linux.Select(l => l.Engine).Append(_windows).Select(e => e.LookAgain()));

    public DesktopSnapshot Current
    {
        get
        {
            var windows = _windows.Current;
            var linux = _linux.Select(l => (l.Name, l.Title, l.CanBeFull, Now: l.Engine.Current)).ToList();
            return windows with
            {
                Agents = [.. windows.Agents, .. linux.SelectMany(l => l.Now.Agents.Select(a => a with { Key = KeyOf(l.Name, a.Key), Source = l.Now.SourceWindow }))],
                Systems = [new(DeskSystem.Windows, "Windows", windows.State, windows.Error, IfThere(WindowsWallpaper)),
                    .. linux.Select(l => new DeskSystem(l.Name, l.Title, l.Now.State, l.Now.Error, IfThere(new EngineLink { DataFolder = _folder }.LinuxWallpaperFile(l.Name)), l.CanBeFull))],
            };
        }
    }

    static string? IfThere(string file) => File.Exists(file) ? file : null;
    static string KeyOf(string linux, string key) => $"{Prefix}{linux}:{key}";

    /// <summary>One at a time, so that the last one told is the newest.</summary>
    void Tell() { lock (_telling) Changed?.Invoke(Current); }

    (EngineClient Engine, string Key) Of(string key) =>
        key.StartsWith(Prefix, StringComparison.Ordinal) && key.Split(':', 3) is [_, var name, var rest] ? (_engines[name], rest) : (_windows, key);

    EngineClient On(string system) => system == DeskSystem.Windows ? _windows : _engines[system];

    public Task TurnOnAsync(CancellationToken cancel = default) => _windows.TurnOnAsync(cancel);
    public Task TurnOffAsync() => _windows.TurnOffAsync();
    public Task TurnOnAsync(string system, CancellationToken cancel = default) => On(system).TurnOnAsync(cancel);
    public Task TurnOffAsync(string system) => On(system).TurnOffAsync();

    public void SetViewing(nint viewerWindow, bool viewing)
    {
        lock (_gate)
        {
            if (viewing) _viewers.Add(viewerWindow); else _viewers.Remove(viewerWindow);
            _windows.SetViewing(viewerWindow, viewing);
            foreach (var linux in _linux) linux.Engine.SetViewing(viewerWindow, viewing);
        }
    }

    public Task<bool> TakeOverAsync(string key) { var at = Of(key); return at.Engine.TakeOverAsync(at.Key); }
    public Task HandBackAsync(string key) { var at = Of(key); return at.Engine.HandBackAsync(at.Key); }
    public Task DismissHelpAsync(string key) { var at = Of(key); return at.Engine.DismissHelpAsync(at.Key); }
    public void Send(string key, UserInput input) { var at = Of(key); at.Engine.Send(at.Key, input); }
    public Task<IReadOnlyList<HistoryEntry>> HistoryAsync(string key, int count = 40) { var at = Of(key); return at.Engine.HistoryAsync(at.Key, count); }
    public Task<IReadOnlyList<OpenWindow>?> WindowsAsync(string key) { var at = Of(key); return at.Engine.WindowsAsync(at.Key); }
    public Task<byte[]?> StillJpegAsync(string key, int? width = null) { var at = Of(key); return at.Engine.StillJpegAsync(at.Key, width); }
    public Task CloseAsync(string key) { var at = Of(key); return at.Engine.CloseAsync(at.Key); }

    public Task<string?> OpenAppAsync(string name, AppStart app, string? key = null) { var at = Of(key ?? ""); return at.Engine.OpenAppAsync(name, app, key is null ? null : at.Key); }
    public Task<string?> OpenAppOnAsync(string system, string name, AppStart app) => On(system).OpenAppAsync(name, app);
    public Task<string> NewOwnAsync(bool full = false) => _windows.NewOwnAsync(full);

    public async Task<string> NewOwnAsync(string system, bool full = false)
    {
        var key = await On(system).NewOwnAsync(full).ConfigureAwait(false);
        return system == DeskSystem.Windows ? key : KeyOf(_linux.First(l => LinuxCheck.Same(l.Name, system)).Name, key);
    }

    // ---- which Linux there are ----

    public ILinuxSetup Setup { get; }

    public void AddLinux(LinuxDistro distro)
    {
        if (!Add(distro.Name, distro.Title)) return;
        Keep();
        // Not on the caller's thread, which is the one that shows it.
        Task.Run(Tell);
    }

    bool Add(string name, string title)
    {
        lock (_gate)
        {
            if (_linux.Any(l => LinuxCheck.Same(l.Name, name))) return false;
            var engine = _engines[name] = _open(name, title);
            var linux = new Linux(name, title, engine) { CanBeFull = CanBeFull(name) };
            engine.Changed += _ => { linux.CanBeFull = CanBeFull(name); Tell(); };
            engine.PointerChanged += (key, shape) => PointerChanged?.Invoke(KeyOf(name, key), shape);
            engine.Opened += (key, app, full) => Opened?.Invoke(name, KeyOf(name, key), app, full);
            foreach (var viewer in _viewers) engine.SetViewing(viewer, true);
            _linux = [.. _linux, linux];
            return true;
        }
    }

    /// <summary>The engine looked when it was last turned on, and its report stays there.</summary>
    bool CanBeFull(string name) => new EngineLink { DataFolder = _folder }.Linux(name)?.Full == true;

    void Keep() { lock (_gate) _list.Write(_linux.Select(l => (l.Name, l.Title))); }

    public async Task RemoveLinuxAsync(string system)
    {
        if (_linux.FirstOrDefault(l => LinuxCheck.Same(l.Name, system)) is not { } gone) return;
        await gone.Engine.TurnOffAsync().ConfigureAwait(false);
        lock (_gate) _linux = [.. _linux.Where(l => l != gone)];
        Tell();
        await gone.Engine.DisposeAsync().ConfigureAwait(false);
        Keep();
    }

    public async ValueTask DisposeAsync()
    {
        _wallpapers.Dispose();
        await Task.WhenAll(_linux.Select(l => l.Engine).Append(_windows).Select(e => e.DisposeAsync().AsTask())).ConfigureAwait(false);
    }
}
